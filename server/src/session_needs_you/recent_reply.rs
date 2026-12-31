//! What the user still says about something in the Inbox's Recent: more words about it (Reply) or
//! another answer (Change my answer). It goes to whoever asked.
//!
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User: "i answered this card in my inbox but now i can't see which worker sent this or reply about it or anything please give me 3 dots on those "Recent" ones with a menu of actions". A Reply goes to the thread that sent the card, and opens it again when it was closed. When that thread is gone, or runs on another computer, it goes to the coordinator, and the menu said so before (gx-chat-core extras/recent_menu.rs).
//! SEE-ALSO: packages/gx-chat-core/src/transcript/card_reply.rs reads the words this writes.

use std::sync::{Mutex, OnceLock};

use ghostex_gx_protocol::card_words;
use serde_json::{json, Map, Value};

use crate::coordinators::SessionKey;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_send_requests::{
    self as send_ledger, Attempt, Begin, Outcome, SendRequestKey,
};

use super::api::{bad, session_of};

/// The `item` such a call names on `/api/coordinatorBoard`.
pub(crate) const RECENT_ITEM: &str = "recent";
const MAX_WORDS: usize = 20_000;

fn text(params: &Value, key: &str) -> String {
    params[key].as_str().unwrap_or_default().trim().to_string()
}

/// Where it goes: the thread that asked while it can take a message, else the chat itself.
struct Target {
    key: SessionKey,
    title: String,
    thread: bool,
}

fn target_of(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    chat: &SessionKey,
    thread: &Value,
) -> Result<Target, DomainStateError> {
    let key = (text(thread, "projectId"), text(thread, "sessionId"));
    if text(thread, "serverId").is_empty() && !key.1.is_empty() && key != *chat {
        let own = crate::coordinators::read_thread(db, &key.0, &key.1)?
            .is_some_and(|record| record.coordinator_key() == *chat);
        if let Some(session) = repository.get_session(&key.0, &key.1)?.filter(|session| {
            own && crate::work_mode::cleaned_thread_wake_refusal(session).is_none()
        }) {
            return Ok(Target {
                title: crate::coordinators::thread_title_of(&session),
                key,
                thread: true,
            });
        }
    }
    let session = session_of(repository, &chat.0, &chat.1)?;
    Ok(Target {
        title: crate::coordinators::thread_title_of(&session),
        key: chat.clone(),
        thread: false,
    })
}

/// `op: "reply"` (`text`, `about: {title, reference, answer}`, `thread`) and `op: "change"` (`text`
/// is the new answer, `ask: {item, tag}`).
///
/// CDXC:Inbox 2026-12-28 WHY: a chat sends a reply again by itself when no answer came back, so it
/// goes through the send ledger (session_chat_send_requests.rs), which still knows it after a
/// gxserver restart.
pub(super) fn handle(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    // One at a time: a repeat waits for the one it repeats, and then finds its result.
    static SENDING: OnceLock<Mutex<()>> = OnceLock::new();
    let _sending = (SENDING.get_or_init(Default::default).lock())
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let params = Value::Object(params.clone());
    let chat = (text(&params, "projectId"), text(&params, "sessionId"));
    let words = text(&params, "text");
    if words.is_empty() {
        return Err(bad("Write a reply first."));
    }
    if words.chars().count() > MAX_WORDS {
        return Err(bad("This reply is too long to send."));
    }
    let request = text(&params, "sendRequestId");
    if request.is_empty() {
        return send(state, db, repository, &params, &chat, &words, None);
    }
    let key = SendRequestKey::new(&chat.0, &chat.1, &request);
    let needles = [words.clone()];
    match send_ledger::begin(&state.paths, &key, "/api/coordinatorBoard", &needles)? {
        Begin::Sent(answer) => Ok(answer),
        Begin::Send(attempt) => {
            let sent = send(
                state,
                db,
                repository,
                &params,
                &chat,
                &words,
                Some(&attempt),
            );
            attempt.settle(match &sent {
                Ok(answer) => Outcome::Sent(answer.clone()),
                Err(_) => Outcome::Refused,
            });
            sent
        }
        Begin::TakenBack => Err(send_ledger::taken_back()),
        // Ghostex stopped in the middle of it, so it may be in the chat already.
        Begin::Interrupted { .. } | Begin::InFlight(_) => Err(bad(
            "Ghostex restarted while sending it. Check the chat before you send it again.",
        )),
    }
}

fn send(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Value,
    chat: &SessionKey,
    words: &str,
    attempt: Option<&Attempt>,
) -> Result<Value, DomainStateError> {
    let about = &params["about"];
    let title = text(about, "title");
    let target = target_of(db, repository, chat, &params["thread"])?;
    let from = if target.thread {
        String::new()
    } else {
        text(&params["thread"], "title")
    };
    let message = match text(params, "op").as_str() {
        "reply" => card_words::recent(
            &title,
            &text(about, "reference"),
            &from,
            &text(about, "answer"),
            words,
        ),
        "change" => {
            let ask = &params["ask"];
            let (item, tag) = (text(ask, "item"), text(ask, "tag"));
            let changed = crate::coordinators::change_ask_answer(db, chat, &item, &tag, words)?;
            card_words::recent_change(&title, &changed.tag, &from, &changed.was, words)
        }
        other => return Err(bad(format!("Recent takes no {other}."))),
    };
    let answer = |prompt_id: &str, reopened: bool| {
        json!({
            "sentTo": target.title,
            "toThread": target.thread,
            "reopened": reopened,
            "message": message,
            "queuedPromptId": prompt_id,
        })
    };
    let told = super::thread::tell(
        db,
        repository,
        &target.key,
        &message,
        true,
        |db, prompt_id| {
            attempt.map_or(Ok(()), |attempt| {
                attempt.sent_with(db, &answer(prompt_id, false))
            })
        },
    )?;
    if target.thread {
        let line: String = message.chars().take(400).collect();
        crate::coordinators::record_coordinator_digest(
            db,
            chat,
            &format!(
                "Sent straight to thread \"{}\"{}: {line}",
                target.title,
                if told.reopened {
                    ", which it reopened"
                } else {
                    ""
                }
            ),
        );
    }
    let (project_id, session_id) = &target.key;
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
    let _ = crate::server::schedule_presentation_session_delta(
        state, db, repository, project_id, session_id,
    );
    for (project_id, session_id) in [&target.key, chat] {
        crate::server::republish_session_chat(state, project_id, session_id);
    }
    Ok(answer(&told.prompt_id, told.reopened))
}
