//! What a chat's agent was handed in the turn a move stops, and what of it nobody knows it took.
//!
//! CDXC:SessionChat 2026-12-30 WHY:
//! An agent keeps a message that comes while it works in its memory and writes it down later. A
//! move that stops it then left such a message behind without a word (W1503). Claude and OpenCode
//! can be asked afterwards (session_chat_native_watch.rs `put_back`), so theirs is sent again. Of
//! the others (Codex, Grok, Antigravity and every agent in a terminal) nobody can tell, so sending
//! it could do the work twice: it comes along as "Maybe not received", which never goes out by
//! itself. The user sends it again or removes it.
//! The list is in memory only: a restart of gxserver during the turn is not covered.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use ghostex_gx_chat_core::session::appended_notes::without_added_notes;
use rusqlite::Connection;
use serde_json::Value;

use super::switch::refuse;
use crate::domain::DomainStateError;
use crate::server::AppState;
use crate::session_chat_native_watch::{self as native_watch, Written};
use crate::session_chat_queue::{self as queue, SessionChatQueuedPrompt};

pub(crate) use ghostex_gx_chat_core::composer::delivery_words::MAYBE_NOT_RECEIVED;

type Key = (String, String);

/// How many a chat keeps, and for how long: a turn can take an hour.
const KEPT: usize = 30;
const KEPT_MS: i64 = 60 * 60 * 1000;
/// A turn is noted as begun a moment after its message was handed over.
const SLACK_MS: i64 = 20_000;

#[derive(Clone)]
struct Handed {
    /// As written, and as the agent got it, without Ghostex's notes.
    text: String,
    delivered: String,
    images: Vec<String>,
    at_ms: i64,
}

fn all() -> MutexGuard<'static, HashMap<Key, Vec<Handed>>> {
    static ALL: OnceLock<Mutex<HashMap<Key, Vec<Handed>>>> = OnceLock::new();
    ALL.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// The agent of this chat is being handed a message: as written, with its pills written out, and as
/// the agent gets it.
pub(crate) fn note(key: &Key, words: [&str; 3], images: &[String], at_ms: i64) {
    // A command the agent runs itself leaves no row to look for.
    if (words.iter()).any(|text| text.trim_start().starts_with(['/', '!'])) {
        return;
    }
    let [text, delivered, _] = words;
    let mut all = all();
    all.retain(|_, handed| {
        handed.retain(|one| at_ms - one.at_ms < KEPT_MS);
        !handed.is_empty()
    });
    let handed = all.entry(key.clone()).or_default();
    handed.push(Handed {
        text: text.to_string(),
        delivered: delivered.to_string(),
        images: images.to_vec(),
        at_ms,
    });
    if handed.len() > KEPT {
        handed.remove(0);
    }
}

/// The messages handed over since `since_ms` never got there: whoever sent them has them still.
pub(crate) fn forget(key: &Key, since_ms: i64) {
    if let Some(handed) = all().get_mut(key) {
        handed.retain(|one| one.at_ms < since_ms);
    }
}

/// The chat right before a move stops its agent.
#[derive(Clone, Copy)]
pub(crate) struct Before {
    /// The user had pressed Stop, and nothing was sent since. The move's own stop leaves the same
    /// mark.
    pub(crate) stopped: bool,
    /// What was handed over from here on may still be in the agent's memory.
    pub(crate) turn_began_ms: i64,
}

impl Before {
    /// For a chat whose agent was stopped a while ago: all that is kept.
    pub(crate) fn whole(session: &Value) -> Self {
        Self {
            turn_began_ms: 0,
            ..Self::of(session)
        }
    }

    pub(crate) fn of(session: &Value) -> Self {
        let now = chrono::Utc::now().timestamp_millis();
        let activity = |key: &str| session.pointer(&format!("/activity/{key}"));
        let works = activity("activity").and_then(Value::as_str) == Some("working");
        let began = activity("workingStartedAt")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis());
        Self {
            stopped: activity("userInterrupted") == Some(&Value::Bool(true)),
            // One that works since nobody knows when: all that is kept.
            turn_began_ms: match works {
                true => began.unwrap_or_default() - SLACK_MS,
                false => now - SLACK_MS,
            },
        }
    }
}

/// BLOCKING. The agent of the chat `session` is stopped: what it was handed and never wrote down
/// waits in the queue again, as one to send or as "Maybe not received". `had` names the words that
/// need neither, `stopped` proves that the agent is gone.
pub(crate) fn bring_back(
    state: &AppState,
    db: &Connection,
    session: &Value,
    before: Before,
    had: impl Fn(&str) -> bool,
    stopped: impl FnOnce() -> bool,
) -> Result<(), DomainStateError> {
    if !native_watch::put_back(state, db, session, before.stopped, &had, stopped)? {
        return Err(refuse("Its agent still runs. Try again in a moment."));
    }
    let of = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let key = (of("projectId").to_string(), of("sessionId").to_string());
    let handed = all().get(&key).cloned().unwrap_or_default();
    for one in handed {
        if one.at_ms < before.turn_began_ms || had(&one.text) {
            continue;
        }
        let waits = queue::read_snapshot(db, &key.0, &key.1)?
            .queue
            .iter()
            .any(|row| {
                // One that waited for a restarted agent is noted twice, once with the notes.
                let row = (plain(&row.text), row.image_paths.len());
                [&one.text, &one.delivered]
                    .into_iter()
                    .any(|text| row == (plain(text), one.images.len()))
            });
        let written = || {
            native_watch::written_down(session, &one.text, &one.delivered, &one.images, one.at_ms)
        };
        if waits || matches!(written(), Written::Yes) {
            continue;
        }
        let id = put(Some(&state.paths), db, &key, &one.text, &one.images)?;
        // Retry looks into the transcript from here on.
        queue::date_session_chat_queued_prompt(&state.paths, &id, one.at_ms)?;
    }
    all().remove(&key);
    Ok(())
}

fn plain(text: &str) -> String {
    without_added_notes(text).trim().to_string()
}

/// Puts a message into the chat as "Maybe not received" and answers its id. In one step: a chat
/// whose agent starts would be sent it otherwise.
pub(crate) fn put(
    paths: Option<&crate::paths::GxserverPaths>,
    db: &Connection,
    key: &Key,
    text: &str,
    images: &[String],
) -> Result<String, DomainStateError> {
    queue::with_write_tx(db, |db| {
        // As a message that was sent: it shows in the chat, and nothing waits behind it.
        let row = queue::append_prompt(paths, db, &key.0, &key.1, text, true, images, None, None)?;
        queue::fail_prompt(db, &key.0, &key.1, &row.id, MAYBE_NOT_RECEIVED)?;
        Ok(row.id)
    })
}

pub(crate) fn is_marked(row: &SessionChatQueuedPrompt) -> bool {
    row.state == queue::SESSION_CHAT_QUEUE_STATE_FAILED
        && row.error_message.as_deref() == Some(MAYBE_NOT_RECEIVED)
}
