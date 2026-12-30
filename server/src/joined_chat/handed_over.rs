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
use std::sync::atomic::{AtomicU64, Ordering};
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
/// How far back an idle chat is looked at, and what went to another conversation.
const SLACK_MS: i64 = 20_000;

#[derive(Clone)]
struct Handed {
    /// As written, and as the agent got it, without Ghostex's notes.
    text: String,
    delivered: String,
    images: Vec<String>,
    at_ms: i64,
    went_to: Conversation,
    by: u64,
}

/// One send to an agent. When it fails, only what it noted itself is forgotten: another one that
/// began later can have gone through before it.
pub(crate) struct Handing(u64);

impl Handing {
    pub(crate) fn begin() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Which agent of the chat, in which of its conversations: `/clear` and a change of the agent leave
/// a chat with a transcript that never had the messages from before.
#[derive(Clone, PartialEq)]
struct Conversation {
    agent: String,
    id: String,
}

impl Conversation {
    fn of(session: &Value) -> Self {
        let id = session.pointer("/runtimeSettings/agentSessionId");
        Self {
            agent: crate::session_chat_follower::session_chat_agent_for_session(session)
                .unwrap_or_default(),
            id: id.and_then(Value::as_str).unwrap_or_default().to_string(),
        }
    }

    /// The first message of a conversation is sent before it has an id.
    fn is(&self, now: &Self) -> bool {
        self.agent == now.agent && (self.id.is_empty() || self.id == now.id)
    }
}

fn all() -> MutexGuard<'static, HashMap<Key, Vec<Handed>>> {
    static ALL: OnceLock<Mutex<HashMap<Key, Vec<Handed>>>> = OnceLock::new();
    ALL.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// The agent of this chat is being handed a message: as written, with its pills written out, and as
/// the agent gets it.
pub(crate) fn note(by: &Handing, session: &Value, words: [&str; 3], images: &[String], at_ms: i64) {
    if words.into_iter().any(runs_itself) {
        return;
    }
    let of = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let key = (of("projectId").to_string(), of("sessionId").to_string());
    let [text, delivered, _] = words;
    let mut all = all();
    all.retain(|_, handed| {
        handed.retain(|one| at_ms - one.at_ms < KEPT_MS);
        !handed.is_empty()
    });
    let handed = all.entry(key).or_default();
    handed.push(Handed {
        text: text.to_string(),
        delivered: delivered.to_string(),
        images: images.to_vec(),
        at_ms,
        went_to: Conversation::of(session),
        by: by.0,
    });
    if handed.len() > KEPT {
        handed.remove(0);
    }
}

/// A command the agent runs itself leaves no row to look for. A path at the start is none.
fn runs_itself(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or_default();
    first.starts_with('!')
        || first
            .strip_prefix('/')
            .is_some_and(|name| !name.contains('/'))
}

/// The message of this send never got there: whoever sent it has it still.
pub(crate) fn forget(key: &Key, by: &Handing) {
    if let Some(handed) = all().get_mut(key) {
        handed.retain(|one| one.by != by.0);
    }
}

/// The chat right before a move stops its agent.
#[derive(Clone, Copy)]
pub(crate) struct Before {
    /// The user had pressed Stop, and nothing was sent since. The move's own stop leaves the same
    /// mark.
    pub(crate) stopped: bool,
    /// What was handed over from here on may still be in the agent's memory.
    from_ms: i64,
    /// What was handed over from here on counts whatever conversation it names: the chat learns the
    /// id of a new one a moment later.
    recent_ms: i64,
}

impl Before {
    /// Only an agent that surely has nothing to do has taken in all but its last message. One that
    /// waits for an answer or was stopped can hold one from long before: all that is kept is looked
    /// at, and what the agent wrote down is left out there.
    pub(crate) async fn of(session: &Value) -> Self {
        let now = crate::presentation::now_iso();
        let all = Self::all(session);
        // An agent known by its title is shown as idle once that stands still, as in a long tool.
        let stored = session.pointer("/runtimeSettings/agentActivity/activity");
        let idle = !all.stopped
            && stored.is_none_or(|activity| activity == "idle")
            && crate::presentation::presentation_activity(session, &now) == "idle"
            && !crate::session_chat_queue_runtime::agent_is_busy(session).await;
        Self {
            from_ms: match idle {
                true => all.recent_ms,
                false => 0,
            },
            ..all
        }
    }

    /// For a chat of which nobody knows any more what its agent was doing.
    pub(crate) fn all(session: &Value) -> Self {
        let mark = session.pointer("/runtimeSettings/agentActivity/userInterrupted");
        Self {
            stopped: mark == Some(&Value::Bool(true)),
            from_ms: 0,
            recent_ms: chrono::Utc::now().timestamp_millis() - SLACK_MS,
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
    stopped: impl Fn() -> bool,
) -> Result<(), DomainStateError> {
    let of = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let key = (of("projectId").to_string(), of("sessionId").to_string());
    let handed = all().get(&key).cloned().unwrap_or_default();
    // Until it is gone it may still write one down.
    if !handed.is_empty() && !stopped()
        || !native_watch::put_back(state, db, session, before.stopped, &had, &stopped)?
    {
        return Err(refuse("Its agent still runs. Try again in a moment."));
    }
    let now = Conversation::of(session);
    for one in handed {
        let elsewhere = !one.went_to.is(&now) && one.at_ms < before.recent_ms;
        if one.at_ms < before.from_ms || elsewhere || had(&one.text) {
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
        let (text, images) = native_watch::with_what_is_left(&one.text, &one.images);
        let id = put(Some(&state.paths), db, &key, &text, &images)?;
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
