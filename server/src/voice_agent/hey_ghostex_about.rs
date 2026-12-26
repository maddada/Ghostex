//! What each chat works on, so the small model can tell which one a spoken request is for
//! (`hey_ghostex.rs`).
//!
//! - `/api/heyGhostexAbout` `{sessions: [{projectId, sessionId}]}` answers `{about: [{projectId,
//!   sessionId, lines}]}`: what the user last asked a chat, and a coordinator's open work. The app
//!   asks every connected computer for its own chats when a talk begins and sends the lines along with
//!   `/api/heyGhostexPick`; a computer with an older Ghostex answers an error, and its chats go by
//!   their names as before.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User: "we need to make the detection of which agent to send to flawless please", by the small model ("so it's fast"). It knew the chats by their names only, and names say little about what a request is about.

use serde_json::{json, Value};

use crate::coordinators::{
    extract_recordable_request_text, list_all_work_items, list_user_requests, WorkItem,
};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat::{SessionChatBlock, SessionChatRole};

const MOST_CHATS: usize = 80;
const MOST_ASKED: usize = 4;
const MOST_WORK: usize = 10;
/// Reading a transcript takes a moment, so only the first chats get theirs read; the app sends the
/// ones used last first.
const MOST_TRANSCRIPTS: usize = 24;
const LINE: usize = 140;

fn line(text: &str) -> String {
    // The app's own note at the end (hey_ghostex/send.rs).
    let notes = ["(Spoken with Hey Ghostex", "(Typed with Hey Ghostex"];
    let end = notes.iter().filter_map(|note| text.find(note)).min();
    let text = &text[..end.unwrap_or(text.len())];
    let text = without_link_targets(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    let words = words.join(" ");
    match words.char_indices().nth(LINE) {
        Some((end, _)) => format!("{}\u{2026}", &words[..end]),
        None => words,
    }
}

/// "[Image #1](/home/me/Pictures/…png)" is "[Image #1]": the path says nothing and takes the room of
/// the words.
fn without_link_targets(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("](") {
        let (before, target) = rest.split_at(start + 1);
        kept.push_str(before);
        match target.find(')') {
            Some(end) => rest = &target[end + 1..],
            None => {
                rest = target;
                break;
            }
        }
    }
    kept.push_str(rest);
    kept
}

fn open_work(items: &[WorkItem]) -> Vec<String> {
    let mut open: Vec<&WorkItem> = items
        .iter()
        .filter(|item| item.finished_at.is_none() && item.dropped_at.is_none())
        .filter(|item| !item.title.trim().is_empty())
        .collect();
    open.sort_by(|one, other| other.updated_at.cmp(&one.updated_at));
    open.into_iter()
        .take(MOST_WORK)
        .map(|item| format!("Open work: {}", line(&item.title)))
        .collect()
}

/// What the user last wrote to a chat, the newest first.
fn asked(session: &Value) -> Vec<String> {
    crate::session_chat_question_resend::transcript_tail(session)
        .unwrap_or_default()
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::User)
        .filter_map(|message| {
            let text: Vec<&str> = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            extract_recordable_request_text(&text.join("\n"))
        })
        .take(MOST_ASKED)
        .map(|text| format!("Asked: {}", line(&text)))
        .collect()
}

/// Blocking.
pub(super) fn about(state: &AppState, params: &Value) -> Result<Value, DomainStateError> {
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let work = list_all_work_items(&db);
    let mut transcripts = 0;
    let mut about = Vec::new();
    for session in params["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MOST_CHATS)
    {
        let id = |key: &str| session[key].as_str().unwrap_or_default().to_string();
        let key = (id("projectId"), id("sessionId"));
        let requests = list_user_requests(&db, &key).unwrap_or_default();
        let mut lines: Vec<String> = requests
            .iter()
            .rev()
            .take(MOST_ASKED)
            .map(|request| format!("Asked: {}", line(&request.text)))
            .collect();
        if lines.is_empty() && transcripts < MOST_TRANSCRIPTS {
            transcripts += 1;
            if let Some(session) = repository.get_session(&key.0, &key.1)? {
                lines = asked(&session);
            }
        }
        lines.extend(
            work.get(&key)
                .map(|items| open_work(items))
                .unwrap_or_default(),
        );
        if !lines.is_empty() {
            about.push(json!({"projectId": key.0, "sessionId": key.1, "lines": lines}));
        }
    }
    Ok(json!({"about": about}))
}
