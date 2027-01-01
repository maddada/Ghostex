//! `/api/readInbox` and `/api/updateInbox`: the Inbox of every project on this computer
//! (`crate::inbox_list`), and what a click on it does.
//!
//! An answer waits out its Undo here, not in the client, so closing the app never loses it. When it
//! goes out, the session's chat is read again and the row must still offer what it offered when it
//! was shown; then the chat's own rules run the command (`headless.rs` in gx-chat-core) and every
//! call it makes goes through the whole gate again (`handle_http_request_inner`) with the headers
//! the click came with, so the Inbox lets nobody do anything they could not do in the chat.
//!
//! CDXC:Inbox 2026-12-23 WHY:
//! A row names an approval only by its id, and a session can ask for something else under the
//! pointer. `offer` is a print of the words and answers the reader saw, checked before the wait and
//! again after it, so Allow never lands on another command.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    body::to_bytes,
    http::{HeaderMap, StatusCode},
};
use ghostex_gx_chat_core::{headless, RpcOutcome};
use serde_json::{json, Value};

use crate::inbox_list::{self, Answering, INBOX_READ_ENDPOINT, INBOX_UPDATE_ENDPOINT};
use crate::protocol::{rpc_error, rpc_success_of};
use crate::security::Principal;
use crate::session_chat_send_requests::{self as ledger, Begin, SendRequestKey};

use super::{routed_json, AppState, RoutedResponse};

const MAX_WAIT: Duration = Duration::from_millis(INBOX_MAX_WAIT_MS);
/// The same, for the clients (`waitsMs` in the list). One without it waits 30 seconds at most.
pub(crate) const INBOX_MAX_WAIT_MS: u64 = 90_000;
/// How many calls one command may lead to.
const MAX_CALLS: usize = 8;
/// When an answered row's chat is looked at again (about nine seconds in all).
const SETTLES_MS: [u64; 5] = [300, 600, 1_200, 2_400, 4_800];
const CHANGED: &str = "This changed since you saw it. Look at it again.";
const FAILED: &str = "Your answer didn't go through. Try again.";

const CANT_SAY: &str =
    "Couldn't check whether your answer was sent. Look in the chat before you send it again.";

/// How long an answer that was undone or went out is remembered, for a call that comes late.
const REMEMBERED_FOR: Duration = Duration::from_secs(10 * 60);

/// An answer that can be undone, by the id the client gave it.
enum Undoable {
    /// Being checked, or waiting out its Undo: whoever takes the mark, Undo or the wait running
    /// out, decides.
    Waiting(Answering),
    Undone(Instant),
    /// It went out, and what came of that once it is known.
    Sent(Instant, Option<Went>),
}

/// The message an answer became, as far as it became one, or why it was refused.
type Went = Result<Value, String>;

/// CDXC:Inbox 2026-12-24 WHY: the client offers Undo at the click, and each call travels on its
/// own. An Undo that got here before its answer, or while the answer's chat was still being read,
/// used to find nothing, say "Too late", and the answer went out five seconds later all the same.
/// So an answer is known from its first moment, and an Undo for one not here yet is kept for it.
fn undoable() -> std::sync::MutexGuard<'static, HashMap<String, Undoable>> {
    static UNDOABLE: OnceLock<Mutex<HashMap<String, Undoable>>> = OnceLock::new();
    let mut undoable = UNDOABLE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    undoable.retain(|_, answer| match answer {
        Undoable::Waiting(_) => true,
        Undoable::Undone(at) | Undoable::Sent(at, _) => at.elapsed() < REMEMBERED_FOR,
    });
    undoable
}

/// The entry of the answer `answer_id` in the send ledger, which outlives a restart and
/// `REMEMBERED_FOR`. `None` for an answer without an id, or from a client that doesn't say whose
/// it is.
fn entry_of(project_id: &str, session_id: &str, answer_id: &str) -> Option<SendRequestKey> {
    (!answer_id.is_empty() && !session_id.is_empty()).then(|| {
        let name = format!("inbox-answer-{answer_id}");
        SendRequestKey::new(project_id, session_id, &name)
    })
}

/// What the ledger has of an answer: the message it became, or `None` in it when gxserver stopped
/// while it went out. An error when it can't be read: then nobody may say it was not sent.
async fn on_disk(
    state: &Arc<AppState>,
    entry: Option<SendRequestKey>,
) -> Result<Option<Option<Value>>, String> {
    let Some(entry) = entry else {
        return Ok(None);
    };
    let paths = state.paths.clone();
    crate::server::blocking_section(move || ledger::on_disk(&paths, &entry))
        .await
        .map_err(|_| CANT_SAY.to_string())
}

/// Undo: `false` when the answer went out already.
fn undo(answer_id: &str) -> bool {
    if answer_id.is_empty() {
        return false;
    }
    let mut undoable = undoable();
    if matches!(undoable.get(answer_id), Some(Undoable::Sent(..))) {
        return false;
    }
    let taken = undoable.insert(answer_id.to_string(), Undoable::Undone(Instant::now()));
    drop(undoable);
    // Its mark goes before the list is made again, so its row is back in it.
    drop(taken);
    true
}

/// The mark of an answer whose wait is over, which goes out now; `None` when it was undone.
fn take_to_send(answer_id: &str) -> Option<Answering> {
    let mut undoable = undoable();
    if !matches!(undoable.get(answer_id), Some(Undoable::Waiting(_))) {
        return None;
    }
    match undoable.insert(answer_id.to_string(), Undoable::Sent(Instant::now(), None)) {
        Some(Undoable::Waiting(mark)) => Some(mark),
        _ => None,
    }
}

/// Keeps what came of an answer that went out, for [`outcome`].
fn note_went(answer_id: &str, went: Went) {
    if let Some(Undoable::Sent(_, known)) = undoable().get_mut(answer_id) {
        *known = Some(went);
    }
}

/// What became of an answer, for the app that gave it: it keeps the answer until it knows, and
/// shows its message in the chat meanwhile. Waits a while for one on its way. `unknown` for one
/// that never went out here, also when a restart lost it while it waited: that one is to be given
/// again. `cut` for one that was going out when gxserver stopped: it may have arrived.
///
/// CDXC:Inbox 2026-12-29 WHY: an answer waits in memory here, so one a restart lost used to be gone
/// without a word, while its app had long shown it as sent. And one that did go out was `unknown`
/// after ten minutes or a restart, so an app opened again later said it was not sent, and the
/// reader sent it twice. What went out is in the send ledger.
async fn outcome(state: &Arc<AppState>, params: &Value) -> Result<Value, String> {
    let answer_id = &text(params, "answerId")[..];
    const LOOK_EVERY: Duration = Duration::from_millis(50);
    const LONGEST: Duration = Duration::from_secs(8);
    let asked = Instant::now();
    loop {
        let known = match undoable().get(answer_id) {
            None => break,
            Some(Undoable::Undone(_)) => Some(json!({ "answer": "undone" })),
            Some(Undoable::Sent(_, Some(Ok(message)))) => {
                Some(json!({ "answer": "sent", "message": message }))
            }
            Some(Undoable::Sent(_, Some(Err(words)))) => {
                Some(json!({ "answer": "refused", "words": words }))
            }
            Some(Undoable::Waiting(_) | Undoable::Sent(_, None)) => None,
        };
        match known {
            Some(known) => return Ok(known),
            None if asked.elapsed() >= LONGEST => return Ok(json!({ "answer": "waiting" })),
            None => tokio::time::sleep(LOOK_EVERY).await,
        }
    }
    let (project, session) = (text(params, "projectId"), text(params, "sessionId"));
    let known = on_disk(state, entry_of(&project, &session, answer_id)).await?;
    Ok(match known {
        Some(Some(message)) => json!({ "answer": "sent", "message": message }),
        Some(None) => json!({ "answer": "cut" }),
        None => json!({ "answer": "unknown" }),
    })
}

/// The mark of an answer that was refused before it could wait, forgotten so it can be given again;
/// `None` when it was undone.
fn take_refused(answer_id: &str) -> Option<Answering> {
    let mut undoable = undoable();
    if !matches!(undoable.get(answer_id), Some(Undoable::Waiting(_))) {
        return None;
    }
    match undoable.remove(answer_id) {
        Some(Undoable::Waiting(mark)) => Some(mark),
        _ => None,
    }
}

struct Answer {
    project_id: String,
    session_id: String,
    item: String,
    offer: String,
    command: Value,
    /// What the client calls it; empty for one that can't be undone or asked after.
    id: String,
}

pub(super) async fn route(
    state: &Arc<AppState>,
    caller: &Principal,
    headers: &HeaderMap,
    path: &str,
    request_id: &str,
    body_json: &Value,
) -> Option<RoutedResponse> {
    if !matches!(path, INBOX_READ_ENDPOINT | INBOX_UPDATE_ENDPOINT) {
        return None;
    }
    let refuse = |status: StatusCode, code: &str, message: &str| {
        routed_json(
            Some(path.to_string()),
            status,
            rpc_error(code, message, Some(request_id.to_string())),
        )
    };
    if !caller.is_owner_device() {
        return Some(refuse(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only your own devices can open the Inbox.",
        ));
    }
    // On a task of its own: an answer reads its chat and goes through the whole gate again, which
    // is more than is left of the stack this deep inside a request.
    // Check in the request task, where the caller context is available. The cached
    // list is shared, so filter only this response, including replies to updates.
    let include_saved = caller.is_users_own_caller();
    let (state, headers, body_json) = (state.clone(), headers.clone(), body_json.clone());
    let read = path == INBOX_READ_ENDPOINT;
    let result = tokio::spawn(async move {
        if read && body_json["params"]["fresh"] == true {
            // Something just happened in a chat, a sent Live page: the last look is too old.
            inbox_list::refresh(&state).await
        } else if read {
            inbox_list::wanted(&state).await
        } else {
            update(&state, &headers, &body_json, include_saved).await
        }
    })
    .await
    .unwrap_or_else(|_| Err(FAILED.to_string()));
    Some(match result {
        Ok(mut result) => {
            if !include_saved {
                for project in result["projects"].as_array_mut().into_iter().flatten() {
                    if let Some(pings) = project["pings"].as_array_mut() {
                        // Saved answers are always read, so the unread counts stay valid.
                        pings.retain(|item| item["kind"] != "savedAnswer");
                    }
                }
            }
            routed_json(
                Some(path.to_string()),
                StatusCode::OK,
                rpc_success_of(request_id.to_string(), result),
            )
        }
        Err(message) => refuse(StatusCode::CONFLICT, "inboxRefused", &message),
    })
}

/// Reads what is muted again and sends the rows of the projects it changed. Never called with the
/// presentation event sequence held, which it takes for each row.
pub(crate) fn publish_mutes(state: &AppState) {
    if let Err(error) = try_publish_mutes(state) {
        eprintln!("[mutes] what is muted could not be read again: {error}");
    }
}

pub(crate) fn try_publish_mutes(state: &AppState) -> Result<(), String> {
    // One at a time: an answer read before a newer choice must not land after it. It holds the
    // projects whose rows could not be sent, for the next time.
    static PUBLISHING: std::sync::Mutex<std::collections::BTreeSet<String>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut unsent = PUBLISHING.lock().unwrap_or_else(|held| held.into_inner());
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(|e| e.to_string())?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    unsent.extend(inbox_list::refresh_mutes(&db, &state.paths)?);
    if unsent.is_empty() {
        return Ok(());
    }
    let mut failed = None;
    for project_id in std::mem::take(&mut *unsent) {
        // The choice outlives a project that was deleted.
        if matches!(
            repository.get_project_without_session_history(&project_id),
            Ok(None)
        ) {
            continue;
        }
        // What came while it was muted is old news: in the bell already read, and never told again.
        let read = match inbox_list::mute_of(&project_id, None) == (false, false) {
            true => {
                crate::notification_feed::store::mark_project_notifications_read(&db, &project_id)
                    .map(drop)
            }
            false => Ok(()),
        };
        let sent = read.and_then(|()| {
            crate::server::schedule_presentation_project_delta(
                state,
                &db,
                &repository,
                &project_id,
                "projectUpdated",
            )
            .map(drop)
        });
        if let Err(error) = sent {
            failed = Some(error.message);
            unsent.insert(project_id);
        }
    }
    crate::notification_feed::broadcast_notification_feed_changed(state);
    inbox_list::hurry();
    failed.map_or(Ok(()), Err)
}

/// Mutes one Space or unmutes it, leaving everything else in the document as it is.
fn mute_space(state: &AppState, space_id: &str, muted: bool) -> Result<(), String> {
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(|e| e.to_string())?;
    {
        // Held from the read on, so an edit of the Spaces made meanwhile isn't undone.
        let _sequence =
            crate::server::lock_presentation_event_sequence(state).map_err(|e| e.message)?;
        let mut spaces = crate::sidebar_spaces::read_sidebar_spaces(&db).map_err(|e| e.message)?;
        if !spaces["spaces"][space_id].is_object() {
            return Err("This space is gone.".to_string());
        }
        spaces["spaces"][space_id]["muted"] = json!(muted);
        let params = serde_json::Map::from_iter([("state".to_string(), spaces)]);
        let spaces =
            crate::sidebar_spaces::update_sidebar_spaces(&db, &params).map_err(|e| e.message)?;
        let revision =
            crate::presentation::increment_presentation_revision(&db).map_err(|e| e.message)?;
        state.event_hub.broadcast(json!({
            "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
            "revision": revision,
            "serverId": state.metadata.server_id.clone(),
            "sidebarSpaces": spaces,
            "sidebarSpacesEnabled":
                crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths),
            "type": "sidebarSpacesChanged",
        }));
    }
    crate::settings_sync::nudge_settings_sync();
    try_publish_mutes(state).map_err(not_applied)
}

fn not_applied(error: String) -> String {
    format!("Your choice was saved but not applied yet. Try again: {error}")
}

fn text(params: &Value, name: &str) -> String {
    params[name].as_str().unwrap_or_default().to_string()
}

/// `{op: "mute", projectId, muted}`, `{op: "projects", leftOut: {id: bool}}`, `{op:
/// "markPingsRead", projectId}`, `{op: "rate", projectId, sessionId, item, priority}` (the user's own
/// rating of a suggestion), `{op: "removeAnswers", items, removed}`, `{op: "answer",
/// projectId, sessionId, item, offer, command, answerId, waitMs}`, `{op: "undo", projectId,
/// sessionId, answerId}`, `{op: "outcome", projectId, sessionId, answerId}` ([`outcome`], which
/// gives no list) and `{op: "restore", projectId, sessionId, item}`, a seen item unread again (the list says
/// `restores`), or a snoozed or dismissed one open again (`restoresClosed`); each gives the list as it is then.
async fn update(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    users_own: bool,
) -> Result<Value, String> {
    let params = &body_json["params"];
    let kept = |result: std::io::Result<()>| {
        result.map_err(|error| format!("Your choice could not be saved: {error}"))
    };
    match text(params, "op").as_str() {
        "mute" => {
            kept(inbox_list::set_muted(
                &state.paths,
                &text(params, "projectId"),
                params["muted"] == true,
            ))?;
            let of = state.clone();
            crate::server::blocking_section(move || try_publish_mutes(&of).map_err(not_applied))
                .await?;
        }
        "muteSpace" => {
            let (of, space, muted) = (
                state.clone(),
                text(params, "spaceId"),
                params["muted"] == true,
            );
            crate::server::blocking_section(move || mute_space(&of, &space, muted)).await?;
        }
        "projects" => {
            let left_out: Vec<(String, bool)> = params["leftOut"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, held)| (id.clone(), *held == true))
                .collect();
            kept(inbox_list::set_left_out(&state.paths, &left_out))?;
        }
        "removeAnswers" if users_own => {
            let ids: Vec<String> = (params["items"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let removed = params["removed"] != false;
            kept(inbox_list::set_answers_removed(&state.paths, &ids, removed))?;
        }
        "markPingsRead" => {
            let project_id = text(params, "projectId");
            let mut unanswered = Vec::new();
            for (session_id, keys) in inbox_list::unread_pings(&project_id) {
                let answer = Answer {
                    project_id: project_id.clone(),
                    session_id,
                    item: String::new(),
                    offer: String::new(),
                    command: json!({ "type": "inboxPings", "op": "read", "keys": keys }),
                    id: String::new(),
                };
                match inbox_list::chat_of(state, &answer.project_id, &answer.session_id).await {
                    Some(chat) => mark_read(chat, state, headers, body_json, &answer).await?,
                    None => unanswered.push(answer.session_id),
                }
            }
            let list = inbox_list::refresh(state).await?;
            // One deleted since has no pings left to mark; one still listed could not be read.
            let left = inbox_list::unread_pings(&project_id);
            if left.iter().any(|(session, _)| unanswered.contains(session)) {
                return Err("Some pings could not be marked as read. Try again.".to_string());
            }
            return Ok(list);
        }
        "undo" => {
            let id = text(params, "answerId");
            let entry = entry_of(&text(params, "projectId"), &text(params, "sessionId"), &id);
            let forgotten = !undoable().contains_key(&id);
            let sent = match forgotten {
                true => on_disk(state, entry).await,
                false => Ok(None),
            };
            let late = matches!(sent, Ok(Some(_))) || !undo(&id);
            // Undone here all the same, should it only come now.
            sent?;
            if late {
                return Err("Too late to undo. Your answer was already sent.".to_string());
            }
        }
        "outcome" => return outcome(state, params).await,
        "answer" => {
            return answer(state, headers, body_json, params).await;
        }
        "restore" => restore(state, headers, body_json, params).await?,
        "rate" => {
            let (of, params) = (state.clone(), params.clone());
            crate::server::blocking_section(move || rate(&of, &params)).await?;
        }
        _ => return Err("The Inbox doesn't know this request.".to_string()),
    }
    inbox_list::refresh(state).await
}

async fn answer(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    params: &Value,
) -> Result<Value, String> {
    let answer = Answer {
        project_id: text(params, "projectId"),
        session_id: text(params, "sessionId"),
        item: text(params, "item"),
        offer: text(params, "offer"),
        command: params["command"].clone(),
        id: text(params, "answerId"),
    };
    let answer_id = answer.id.clone();
    let wait = Duration::from_millis(params["waitMs"].as_u64().unwrap_or(0)).min(MAX_WAIT);
    let mark = || {
        inbox_list::mark_answered(&answer.project_id, &answer.session_id, &answer.item)
            .ok_or("This is already answered.")
    };
    if answer_id.is_empty() {
        let mark = mark()?;
        still_offered(state, &answer).await?;
        send(state, headers, body_json, &answer).await?;
        tokio::spawn(let_go(state.clone(), answer, mark));
        return inbox_list::refresh(state).await;
    }
    // Sent before a restart, or long ago: an item that is open again would take it a second time.
    let entry = entry_of(&answer.project_id, &answer.session_id, &answer_id);
    if let Some(Some(_)) = on_disk(state, entry).await? {
        return Err("This is already answered.".to_string());
    }
    let undone = {
        let mut undoable = undoable();
        match undoable.get(&answer_id) {
            Some(Undoable::Undone(_)) => true,
            Some(_) => return Err("This is already answered.".to_string()),
            None => {
                undoable.insert(answer_id.clone(), Undoable::Waiting(mark()?));
                false
            }
        }
    };
    if undone {
        return inbox_list::refresh(state).await;
    }
    // Refused now, while the reader looks at it, rather than after the wait.
    if let Err(words) = still_offered(state, &answer).await {
        // An answer undone meanwhile has nothing left to refuse.
        let Some(mark) = take_refused(&answer_id) else {
            return inbox_list::refresh(state).await;
        };
        drop(mark);
        return Err(words);
    }
    if wait.is_zero() {
        let Some(mark) = take_to_send(&answer_id) else {
            return inbox_list::refresh(state).await;
        };
        let went = send_on_record(state, headers, body_json, &answer).await;
        note_went(&answer_id, went.clone());
        went?;
        tokio::spawn(let_go(state.clone(), answer, mark));
        return inbox_list::refresh(state).await;
    }
    let (state_later, headers, body_json) = (state.clone(), headers.clone(), body_json.clone());
    tokio::spawn(async move {
        let state = state_later;
        tokio::time::sleep(wait).await;
        let Some(mark) = take_to_send(&answer_id) else {
            return;
        };
        let went = send_on_record(&state, &headers, &body_json, &answer).await;
        note_went(&answer_id, went.clone());
        match went {
            Ok(_) => let_go(state, answer, mark).await,
            Err(words) => {
                inbox_list::note_refusal(&mark, &words);
                drop(mark);
                let _ = inbox_list::refresh(&state).await;
            }
        }
    });
    inbox_list::refresh(state).await
}

/// Marks a seen item unread again, as Mark as unread does in its chat.
async fn restore(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    params: &Value,
) -> Result<(), String> {
    let mut answer = Answer {
        project_id: text(params, "projectId"),
        session_id: text(params, "sessionId"),
        item: text(params, "item"),
        offer: String::new(),
        command: Value::Null,
        id: String::new(),
    };
    if let Some(page) = inbox_list::answered_page(&answer.item) {
        let (of, page) = (state.clone(), page.to_string());
        let back = crate::server::blocking_section(move || {
            crate::visual_pages::bring_back_answers(&of, &page)
        });
        if !back.await {
            return Err("This can't be brought back any more.".to_string());
        }
        inbox_list::unmark(&answer.project_id, &answer.session_id, &answer.item);
        return Ok(());
    }
    let chat = inbox_list::chat_of(state, &answer.project_id, &answer.session_id)
        .await
        .ok_or("This chat could not be read. Open it and mark it unread there.")?;
    let item = answer.item.clone();
    let (chat, command) = apart(chat, move |chat| chat.restores(&item)).await?;
    answer.command = command.ok_or("This can't be brought back any more.")?;
    run_on(chat, state, headers, body_json, &answer).await?;
    inbox_list::unmark(&answer.project_id, &answer.session_id, &answer.item);
    Ok(())
}

/// Keeps an answered row out of the list until its chat no longer offers what was answered: an
/// approval stays open there until its agent has taken the answer, and the row would come back for
/// that moment.
#[crate::one_copy]
async fn let_go(state: Arc<AppState>, answer: Answer, mark: Answering) {
    for wait in SETTLES_MS {
        if still_offered(&state, &answer).await.is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(wait)).await;
    }
    drop(mark);
    let _ = inbox_list::refresh(&state).await;
}

/// The session's chat, when the row still offers this answer.
async fn checked_chat(
    state: &AppState,
    answer: &Answer,
) -> Result<Box<headless::HeadlessChat>, String> {
    let chat = inbox_list::chat_of(state, &answer.project_id, &answer.session_id)
        .await
        .ok_or("This chat could not be read. Open it and answer there.")?;
    let (chat, items) = apart(chat, |chat| chat.items().unwrap_or_default()).await?;
    let item = ["pings", "finished", "snoozed", "suggestions"]
        .iter()
        .flat_map(|field| items[*field].as_array().into_iter().flatten())
        .find(|item| item["id"] == answer.item.as_str())
        .ok_or("This is already answered.")?;
    if inbox_list::offer_print(item) != answer.offer || !headless::offers(item, &answer.command) {
        return Err(CHANGED.to_string());
    }
    Ok(chat)
}

/// The chat's rules, run off the async workers: they work through the whole chat.
async fn apart<T: Send + 'static>(
    mut chat: Box<headless::HeadlessChat>,
    run: impl FnOnce(&mut headless::HeadlessChat) -> T + Send + 'static,
) -> Result<(Box<headless::HeadlessChat>, T), String> {
    tokio::task::spawn_blocking(move || {
        let answer = run(&mut chat);
        (chat, answer)
    })
    .await
    .map_err(|_| FAILED.to_string())
}

/// Whether the Seen of a shared page's answers is still offered; `None` for any other answer. No
/// chat has that item, so none is read for it.
async fn checked_page(state: &Arc<AppState>, answer: &Answer) -> Option<Result<String, String>> {
    let page = inbox_list::answered_page(&answer.item)?.to_string();
    let (state, item) = (state.clone(), answer.item.clone());
    let item =
        crate::server::blocking_section(move || inbox_list::page_answers_item(&state, &item));
    Some(match item.await {
        None => Err("This is already answered.".to_string()),
        Some(item)
            if inbox_list::offer_print(&item) != answer.offer
                || !headless::offers(&item, &answer.command) =>
        {
            Err(CHANGED.to_string())
        }
        Some(_) => Ok(page),
    })
}

/// Whether the row still offers this answer.
async fn still_offered(state: &Arc<AppState>, answer: &Answer) -> Result<(), String> {
    match checked_page(state, answer).await {
        Some(page) => page.map(drop),
        None => checked_chat(state, answer).await.map(drop),
    }
}

/// The ids of the calls the answer `answer_id` makes.
///
/// CDXC:Inbox 2026-12-29 WHY: an app that does not hear what became of an answer gives it again, and
/// by then this gxserver may have forgotten it (a restart, or `REMEMBERED_FOR`). An item
/// that is open again by then (Mark as unread) would take it, and the reply would reach the agent
/// twice. Under the same ids the send ledger (session_chat_send_requests.rs), which is on disk,
/// sends it once.
fn ids_of(answer_id: &str) -> [u128; 2] {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(answer_id.as_bytes());
    let half = |from: usize| {
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&hash[from..from + 16]);
        u128::from_be_bytes(bytes)
    };
    [half(0), half(16)]
}

/// The calls gxserver sends once for each `sendRequestId`.
const SENT_ONCE: [&str; 3] = [
    "answerSessionChatPrompt",
    "sendSessionChatMessage",
    "queueSessionChatPrompt",
];

/// Sends an answer and keeps what came of it in the ledger, for [`outcome`]. One cut off by a
/// restart goes again: its calls have the ids they had (`ids_of`).
async fn send_on_record(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    answer: &Answer,
) -> Went {
    let mut attempt = None;
    if let Some(entry) = entry_of(&answer.project_id, &answer.session_id, &answer.id) {
        let paths = state.paths.clone();
        let begun = crate::server::blocking_section(move || {
            match ledger::begin(&paths, &entry, INBOX_UPDATE_ENDPOINT, &[]) {
                Ok(Begin::Interrupted { .. }) => {
                    ledger::begin_again(&paths, &entry, INBOX_UPDATE_ENDPOINT, &[])
                }
                begun => begun,
            }
        });
        match begun.await {
            Ok(Begin::Send(begun)) => attempt = Some(begun),
            Ok(Begin::Sent(message)) => return Ok(message),
            // Better sent without its entry than not at all.
            _ => {}
        }
    }
    let went = send(state, headers, body_json, answer).await;
    if let Some(attempt) = attempt {
        let came = match &went {
            Ok(message) => ledger::Outcome::Sent(message.clone()),
            Err(_) => ledger::Outcome::Refused,
        };
        crate::server::blocking_section(move || attempt.settle(came)).await;
    }
    went
}

async fn send(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    answer: &Answer,
) -> Went {
    if let Some(page) = checked_page(state, answer).await {
        let (state, page) = (state.clone(), page?);
        crate::server::blocking_section(move || {
            crate::visual_pages::note_answers_seen(&state, &page);
        })
        .await;
        return Ok(Value::Null);
    }
    let mut chat = checked_chat(state, answer).await?;
    if !answer.id.is_empty() {
        chat.named_by(ids_of(&answer.id));
    }
    run_on(chat, state, headers, body_json, answer).await
}

/// The user's own rating of a suggestion, which leaves it where it waits.
fn rate(state: &AppState, params: &Value) -> Result<(), String> {
    let failed = |error: String| format!("The rating could not be saved: {error}");
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| failed(error.to_string()))?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    crate::session_needs_you::rate_suggestion(
        state,
        &db,
        &repository,
        (&text(params, "projectId"), &text(params, "sessionId")),
        text(params, "item").trim_start_matches("status-note:"),
        &text(params, "priority"),
    )
    .map(|_| ())
    .map_err(|error| failed(error.to_string()))
}

/// Marks a chat's pings read. Already read on another device since the list was made, there is
/// nothing to call.
async fn mark_read(
    chat: Box<headless::HeadlessChat>,
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    answer: &Answer,
) -> Result<(), String> {
    let command = answer.command.clone();
    let (chat, calls) = apart(chat, move |chat| chat.run(&command)).await?;
    if calls.is_empty() && chat.refusal().is_none() {
        return Ok(());
    }
    (carry_on(chat, calls, state, headers, body_json, answer).await).map(drop)
}

async fn run_on(
    chat: Box<headless::HeadlessChat>,
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    answer: &Answer,
) -> Went {
    let command = answer.command.clone();
    let (chat, calls) = apart(chat, move |chat| chat.run(&command)).await?;
    carry_on(chat, calls, state, headers, body_json, answer).await
}

/// Whether the call is an Allow or a Deny that was refused because it has happened already: the row
/// goes, and nothing failed.
fn already_as_pressed(params: &Value, message: &str) -> bool {
    let send = params["approvalSend"].as_str();
    let denies = send.is_none_or(|send| {
        send.is_empty() || send == crate::session_chat_send::SESSION_CHAT_INTERRUPT
    });
    params["kind"] == "approval"
        && ghostex_gx_protocol::over_approval::already_as_pressed(message, !denies)
}

/// Makes the calls a command asked for, and the ones their answers ask for. Gives the message they
/// became.
#[crate::one_copy]
async fn carry_on(
    mut chat: Box<headless::HeadlessChat>,
    calls: Vec<headless::Call>,
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    answer: &Answer,
) -> Went {
    let mut calls: std::collections::VecDeque<headless::Call> = calls.into();
    if calls.is_empty() {
        return Err(chat.refusal().unwrap_or(FAILED).to_string());
    }
    let mut made = 0;
    let mut failed = None;
    let mut message = Value::Null;
    while let Some(call) = calls.pop_front() {
        made += 1;
        if made > MAX_CALLS {
            break;
        }
        let outcome = carry_out(state, headers, body_json, answer, &call, made).await;
        // Only quiets the dots, which a computer with an older Ghostex can't: the row is snoozed.
        let quiets = call.params["kind"] == crate::session_snoozed_waits::SNOOZE_WAIT_KIND;
        if let (RpcOutcome::Err { message, .. }, false) = (&outcome, quiets) {
            if !already_as_pressed(&call.params, message) {
                failed = Some(message.clone());
            }
        }
        if let RpcOutcome::Ok { result } = &outcome {
            if result["message"].is_string() || result["queuedPromptId"].is_string() {
                message = json!({
                    "message": result["message"],
                    "queuedPromptId": result["queuedPromptId"],
                    "toThread": result["toThread"],
                });
            }
        }
        let id = call.id;
        let (settled, next) = apart(chat, move |chat| chat.settle(id, outcome)).await?;
        chat = settled;
        calls.extend(next);
    }
    match (chat.refusal(), failed) {
        (Some(words), _) => Err(words.to_string()),
        (None, Some(words)) if !words.trim().is_empty() => Err(words),
        (None, Some(_)) => Err(FAILED.to_string()),
        (None, None) => Ok(message),
    }
}

async fn carry_out(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    body_json: &Value,
    answer: &Answer,
    call: &headless::Call,
    nth: usize,
) -> RpcOutcome {
    let refused = |code: Option<String>, message: String| RpcOutcome::Err {
        code,
        message,
        endpoint: Some(format!("/api/{}", call.method)),
    };
    let mut params = call.params.as_object().cloned().unwrap_or_default();
    // As a chat's own host stamps them on every call.
    params.insert("projectId".to_string(), json!(answer.project_id));
    params.insert("sessionId".to_string(), json!(answer.session_id));
    if !answer.id.is_empty() && SENT_ONCE.contains(&call.method.as_str()) {
        (params.entry("sendRequestId"))
            .or_insert_with(|| json!(format!("inbox-{}-{nth}", answer.id)));
    }
    let Some(request) = super::held_answers::request_for(headers, &call.method, body_json, params)
    else {
        return refused(None, FAILED.to_string());
    };
    let gate = super::http_dispatch::handle_http_request_inner(state.clone(), request);
    // On a task of its own, as any request is: this one is already inside another.
    let response = match tokio::spawn(gate).await {
        Ok(Ok(response)) => response,
        Ok(Err(never)) => match never {},
        Err(_) => return refused(None, FAILED.to_string()),
    };
    let ok = response.status().is_success();
    let body: Value = to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    if ok {
        return RpcOutcome::Ok {
            result: body["result"].clone(),
        };
    }
    let field = |name: &str| {
        body[name]
            .as_str()
            .or_else(|| body["error"][name].as_str())
            .map(str::to_string)
    };
    // A refusal without a code reads as Ghostex not answering at all.
    let code = field("code").or_else(|| body["error"].as_str().map(str::to_string));
    refused(code, field("message").unwrap_or_default())
}
