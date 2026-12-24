//! Dismiss on a Live page, beyond the chat it was pressed in: a thread's page also waits in its
//! coordinator's Inbox, so the page leaves (and with Recent's Mark as unread comes back to) every
//! chat that shows it, the agent that made it hears of it too, and a line of work that waited for
//! its answers goes on.
//!
//! CDXC:LivePages 2026-12-24 DECISION:
//! User picked one sorted Inbox menu in which Withdraw page is Dismiss (gx-chat-core
//! `extras/inbox_menu.rs`), so Dismiss does here what Withdraw page did, with Recent's 24 hours in
//! place of its 10-second Undo. Phones from before it still withdraw (`user_actions.rs`).

use rusqlite::Connection;
use serde_json::Value;

use super::{
    questions::{stored_page_asks, stored_page_questions},
    store::{is_page_id, read_record},
    user_actions::{chats_for_page, resolve_page_target},
};
use crate::server::AppState;

type Chat = (String, String);

/// The page's record when `id` is a Live page of this server that asks something. One that only
/// waits to be seen is seen chat by chat: a coordinator's news is not its thread's.
fn page(state: &AppState, id: &str) -> Option<Value> {
    let dir = &state.paths.root_dir;
    is_page_id(id)
        .then(|| read_record(dir, id))
        .flatten()
        .filter(|record| stored_page_asks(dir, id).unwrap_or(record["awaitsSeen"] != true))
}

/// How the agent hears of page `id` when the page's own window dismissed it: that window knows
/// neither its Q tags nor which chat lists it.
pub(crate) fn dismissal_name(state: &AppState, id: &str) -> Option<String> {
    let dir = &state.paths.root_dir;
    let record = is_page_id(id).then(|| read_record(dir, id)).flatten()?;
    let tags: Vec<String> = stored_page_questions(dir, id)
        .map(|questions| questions.iter().map(|asked| asked.tag.clone()).collect())
        .unwrap_or_default();
    Some(ghostex_gx_chat_core::questions::later::dismissal_name_of(
        record["title"].as_str().unwrap_or("Live page"),
        &tags,
        stored_page_asks(dir, id) == Some(false),
    ))
}

/// The chat of the agent that made the page, when it is on this server and is not `pressed_in`,
/// whose own agent the caller tells.
fn maker(state: &AppState, db: &Connection, record: &Value, pressed_in: &Chat) -> Option<Chat> {
    let server_id = state.metadata.server_id.as_str();
    resolve_page_target(db, server_id, record)
        .filter(|target| target.server_id == server_id && target.state != "closed")
        .map(|target| (target.project_id, target.session_id))
        .filter(|chat| chat != pressed_in)
}

/// The user dismissed page `id` in `pressed_in`, where it is already gone; `name` is how the agent
/// hears of it. Blocking.
pub(crate) fn dismiss_elsewhere(
    state: &AppState,
    pressed_in: &Chat,
    id: &str,
    name: &str,
) -> anyhow::Result<()> {
    let Some(record) = page(state, id) else {
        return Ok(());
    };
    let chats = {
        let db = crate::storage::open_gxserver_database(&state.paths)?;
        let chats = chats_for_page(&db, id, &record);
        for chat in &chats {
            crate::coordinators::clear_wait_for_dismissed_page(&db, chat, id);
        }
        if let Some((project_id, session_id)) = maker(state, &db, &record, pressed_in) {
            crate::session_chat_dismissed::record(&db, &project_id, &session_id, name);
        }
        chats
    };
    for (project_id, session_id) in chats.iter().filter(|chat| *chat != pressed_in) {
        crate::session_chat_open_questions::set_removed(state, project_id, session_id, id)?;
    }
    Ok(())
}

/// The same page marked unread again. Blocking.
pub(crate) fn reopen_elsewhere(
    state: &AppState,
    pressed_in: &Chat,
    id: &str,
    name: &str,
) -> anyhow::Result<()> {
    let Some(record) = page(state, id) else {
        return Ok(());
    };
    let chats = {
        let db = crate::storage::open_gxserver_database(&state.paths)?;
        if let Some((project_id, session_id)) = maker(state, &db, &record, pressed_in) {
            crate::session_chat_dismissed::reopen(&db, &project_id, &session_id, name);
        }
        chats_for_page(&db, id, &record)
    };
    for (project_id, session_id) in chats.iter().filter(|chat| *chat != pressed_in) {
        crate::session_chat_open_questions::unset_removed(state, project_id, session_id, id)?;
    }
    Ok(())
}
