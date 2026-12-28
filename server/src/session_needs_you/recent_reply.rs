//! What the user still says about something in the Inbox's Recent: more words about it (Reply) or
//! another answer (Change my answer). It goes to whoever asked.
//!
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User: "i answered this card in my inbox but now i can't see which worker sent this or reply about it or anything please give me 3 dots on those "Recent" ones with a menu of actions". A Reply goes to the thread that sent the card, and opens it again when it was closed. When that thread is gone, or runs on another computer, it goes to the coordinator, and the menu said so before (gx-chat-core extras/recent_menu.rs).
//! SEE-ALSO: packages/gx-chat-core/src/transcript/card_reply.rs reads the words this writes.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Map, Value};

use crate::coordinators::SessionKey;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

use super::api::{bad, session_of};

/// The `item` such a call names on `/api/coordinatorBoard`.
pub(crate) const RECENT_ITEM: &str = "recent";
const MAX_WORDS: usize = 20_000;
const MAX_ABOUT: usize = 300;
/// How many sends are remembered, so one that is sent again after a lost answer goes out once.
const KEPT_SENDS: usize = 200;

fn text(params: &Value, key: &str) -> String {
    params[key].as_str().unwrap_or_default().trim().to_string()
}

/// On one line and without the quotes that would end it in the message.
fn quoted(words: &str) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = words.replace('"', "'");
    if words.chars().count() <= MAX_ABOUT {
        return words;
    }
    let cut: String = words.chars().take(MAX_ABOUT - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

fn sent() -> &'static Mutex<VecDeque<(String, Value)>> {
    static SENT: OnceLock<Mutex<VecDeque<(String, Value)>>> = OnceLock::new();
    SENT.get_or_init(Default::default)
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
pub(super) fn handle(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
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
    let mut kept = sent()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, answer)) = kept
        .iter()
        .find(|(id, _)| !request.is_empty() && *id == request)
    {
        return Ok(answer.clone());
    }
    let about = &params["about"];
    let title = quoted(&text(about, "title"));
    let target = target_of(db, repository, &chat, &params["thread"])?;
    let from = quoted(&text(&params["thread"], "title"));
    let from = (!target.thread && !from.is_empty()).then(|| format!("from thread \"{from}\""));
    let message = match text(&params, "op").as_str() {
        "reply" => {
            let answer = quoted(&text(about, "answer"));
            let named = [
                Some(quoted(&text(about, "reference"))).filter(|name| !name.is_empty()),
                from,
                (!answer.is_empty()).then(|| format!("their answer was \"{answer}\"")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
            let named = match named.as_str() {
                "" => String::new(),
                named => format!(" ({named})"),
            };
            format!("The user replied about \"{title}\"{named}: {words}")
        }
        "change" => {
            let ask = &params["ask"];
            let changed = crate::coordinators::change_ask_answer(
                db,
                &chat,
                &text(ask, "item"),
                &text(ask, "tag"),
                &words,
            )?;
            let named = [
                Some(changed.tag),
                from,
                Some(format!("it was \"{}\"", quoted(&changed.was))),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
            format!("The user changed their answer to \"{title}\" ({named}): {words}")
        }
        other => return Err(bad(format!("Recent takes no {other}."))),
    };
    let reopened = super::thread::tell(db, repository, &target.key, &message)?;
    if target.thread {
        let line: String = message.chars().take(400).collect();
        crate::coordinators::record_coordinator_digest(
            db,
            &chat,
            &format!(
                "Sent straight to thread \"{}\"{}: {line}",
                target.title,
                if reopened { ", which it reopened" } else { "" }
            ),
        );
    }
    let answer = json!({
        "sentTo": target.title,
        "toThread": target.thread,
        "reopened": reopened,
    });
    if !request.is_empty() {
        kept.push_back((request, answer.clone()));
        while kept.len() > KEPT_SENDS {
            kept.pop_front();
        }
    }
    drop(kept);
    let (project_id, session_id) = &target.key;
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
    let _ = crate::server::schedule_presentation_session_delta(
        state, db, repository, project_id, session_id,
    );
    for (project_id, session_id) in [&target.key, &chat] {
        crate::server::republish_session_chat(state, project_id, session_id);
    }
    Ok(answer)
}
