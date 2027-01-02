//! Pause on a message this gxserver may not have yet, named by the `sendRequestId` it is queued
//! under, and Pause on one that is just being handed to the agent.
//!
//! CDXC:SessionChat 2026-12-30 WHY:
//! User: "i just tried queue then pause something to stash it but i had to wait before i could press the pause button". A row had to exist here, and its id had to be back at the chat, before a press counted: two trips on a chat of another computer, in which an agent that became free took the message. The chat now sends the pause at the press. One that overtakes the message is kept here and the message is stored paused; the scheduler never sees it unpaused, because the wish is read in the transaction that stores the row.
//! A message already claimed for the agent is taken back when nothing of it was typed yet: its hand-over checks are the ones a failed rewind uses (`session_chat_queue::delivery_still_wanted`).
//! SEE-ALSO: packages/gx-chat-core/src/composer/queue_early.rs

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;
use crate::session_chat_send_requests::{read_send_request_id, SendRequestKey};

/// How many messages keep the name they were queued under, over all chats.
const NAMES: usize = 1_000;
/// How long a pause waits for its message, and how many wait at most.
const WISH_TTL: Duration = Duration::from_secs(10 * 60);
const WISHES: usize = 200;
/// How long a Pause waits to hear whether a message being handed over could be taken back.
const TAKE_BACK_WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Early {
    /// The messages queued lately, by the row each became, and those rows, the newest last.
    names: HashMap<String, SendRequestKey>,
    rows: VecDeque<String>,
    /// Pauses (or their undoing) whose message is not here yet.
    wishes: Vec<(SendRequestKey, bool, Instant)>,
    /// Rows being handed over that the user paused meanwhile.
    taken_back: HashSet<String>,
}

fn early() -> MutexGuard<'static, Early> {
    static EARLY: OnceLock<Mutex<Early>> = OnceLock::new();
    EARLY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn key_of(
    project_id: &str,
    session_id: &str,
    params: &Map<String, Value>,
) -> Result<Option<SendRequestKey>, DomainStateError> {
    Ok(
        read_send_request_id(params)?
            .map(|name| SendRequestKey::new(project_id, session_id, &name)),
    )
}

/// What a message became here, undone unless its row is kept ([`Stored::kept`]): with the row rolled
/// back, a pause that waits for the message waits for its next try, and nothing is named after a row
/// that is not there.
#[must_use]
pub(crate) struct Stored {
    /// Whether the message starts paused: its call says so, or a pause that overtook it does, which
    /// is the newer one.
    pub(crate) paused: bool,
    prompt_id: String,
    wish: Option<(SendRequestKey, bool, Instant)>,
    kept: bool,
}

impl Stored {
    /// The row is committed.
    pub(crate) fn kept(mut self) {
        self.kept = true;
    }
}

impl Drop for Stored {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        let mut early = early();
        early.names.remove(&self.prompt_id);
        early.rows.retain(|row| *row != self.prompt_id);
        if let Some(wish) = self.wish.take() {
            if early.wishes.iter().all(|(own, ..)| *own != wish.0) {
                early.wishes.push(wish);
            }
        }
    }
}

/// Names the row the message of these queue params became, and takes the pause that waited for it.
/// Call it in the transaction that stores the row, so a pause either finds the row or is found here,
/// and hold the answer until that transaction is committed.
pub(crate) fn stored(
    project_id: &str,
    session_id: &str,
    params: &Map<String, Value>,
    prompt_id: &str,
) -> Result<Stored, DomainStateError> {
    let mut stored = Stored {
        paused: params.get("paused").and_then(Value::as_bool) == Some(true),
        prompt_id: prompt_id.to_string(),
        wish: None,
        kept: false,
    };
    let Some(key) = key_of(project_id, session_id, params)? else {
        return Ok(stored);
    };
    let mut early = early();
    if let Some(at) = early.wishes.iter().position(|(own, ..)| *own == key) {
        let wish = early.wishes.remove(at);
        stored.paused = wish.1;
        stored.wish = Some(wish);
    }
    early.names.insert(prompt_id.to_string(), key);
    early.rows.push_back(prompt_id.to_string());
    while early.rows.len() > NAMES {
        if let Some(oldest) = early.rows.pop_front() {
            early.names.remove(&oldest);
        }
    }
    Ok(stored)
}

/// Whether the message of these queue params will start paused, before it is stored.
pub(crate) fn will_start_paused(
    project_id: &str,
    session_id: &str,
    params: &Map<String, Value>,
) -> bool {
    let wish = (key_of(project_id, session_id, params).ok().flatten()).and_then(|key| {
        let early = early();
        let wish = early.wishes.iter().find(|(own, ..)| *own == key);
        wish.map(|(_, paused, _)| *paused)
    });
    wish.unwrap_or_else(|| params.get("paused").and_then(Value::as_bool) == Some(true))
}

/// The name row `prompt_id` was queued under, for the chat that drew it before it had a row.
pub(crate) fn name_of(prompt_id: &str) -> Option<String> {
    (early().names.get(prompt_id)).map(|key| key.send_request_id.clone())
}

/// The row a pause named by its message goes to, or `None` when the message is not here yet and the
/// pause is kept for it. In the transaction that pauses the row.
pub(crate) fn row_for_pause(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    params: &Map<String, Value>,
    paused: bool,
) -> Result<Option<String>, DomainStateError> {
    let key = key_of(project_id, session_id, params)?.ok_or_else(|| {
        DomainStateError::bad_request("updateSessionChatQueuedPrompt requires promptId.")
    })?;
    if let Some(id) = named_row(db, &key)? {
        return Ok(Some(id));
    }
    let wishes = &mut early().wishes;
    wishes.retain(|(own, _, at)| *own != key && at.elapsed() < WISH_TTL);
    if wishes.len() >= WISHES {
        wishes.remove(0);
    }
    wishes.push((key, paused, Instant::now()));
    Ok(None)
}

fn named_row(db: &Connection, key: &SendRequestKey) -> Result<Option<String>, DomainStateError> {
    let known = (early().names.iter())
        .find(|(_, own)| *own == key)
        .map(|(id, _)| id.clone());
    if known.is_some() {
        return Ok(known);
    }
    // Queued before the last start of this gxserver: the send ledger has the answer it got.
    let answer: Option<Option<String>> = db
        .query_row(
            "SELECT response FROM session_chat_send_requests
             WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3 AND state = 'sent'",
            params![key.project_id, key.session_id, key.send_request_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(crate::session_chat_queue::sql_error)?;
    Ok(answer
        .flatten()
        .and_then(|answer| serde_json::from_str::<Value>(&answer).ok())
        .and_then(|answer| answer["prompt"]["id"].as_str().map(str::to_string)))
}

/// Whether the user paused the row after it was claimed for the agent.
pub(crate) fn is_taken_back(prompt_id: &str) -> bool {
    early().taken_back.contains(prompt_id)
}

/// The delivery of the row ended, one way or the other.
pub(crate) fn delivery_over(prompt_id: &str) {
    early().taken_back.remove(prompt_id);
}

/// Stop can arrive while a claimed row waits for its send record or for the host to pick it up.
/// Ask its delivery to pause only if nothing was submitted. A submitted send still settles normally.
pub(crate) fn take_back_on_stop(state: &AppState, project_id: &str, session_id: &str) {
    use crate::session_chat_queue as queue;
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(snapshot) = queue::read_snapshot(&db, project_id, session_id) else {
        return;
    };
    let mut withdraw = false;
    for row in snapshot.queue {
        if row.state != queue::SESSION_CHAT_QUEUE_STATE_SENDING {
            continue;
        }
        early().taken_back.insert(row.id.clone());
        if queue::is_being_sent(&db, &row.id) {
            withdraw = true;
        } else {
            // It settled between the snapshot and the request.
            delivery_over(&row.id);
        }
    }
    if withdraw {
        crate::pi_chat_channel::withdraw_unwanted(project_id, session_id);
    }
}

/// Pause on a row that is on its way to the agent: its delivery is asked to stop, and this waits
/// until it has gone in or is back in the queue, paused. The endpoint then answers for the row as it
/// stands, with a refusal for one the agent has. One the user sent with Send now goes in.
pub(crate) async fn take_back_for_pause(state: &Arc<AppState>, params: &Map<String, Value>) {
    if params.get("paused").and_then(Value::as_bool) != Some(true) {
        return;
    }
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return;
    };
    let Ok(key) = key_of(&project_id, &session_id, params) else {
        return;
    };
    let paths = state.paths.clone();
    let named = text("promptId");
    let sending = move || {
        let db = crate::storage::open_gxserver_database(&paths).ok()?;
        let id = match (&named, &key) {
            (Some(id), _) => id.clone(),
            (None, Some(key)) => named_row(&db, key).ok()??,
            (None, None) => return None,
        };
        crate::session_chat_queue::is_being_sent(&db, &id).then_some(id)
    };
    let look = || crate::server::blocking_section(sending.clone());
    let Some(id) = look().await else {
        return;
    };
    early().taken_back.insert(id.clone());
    crate::pi_chat_channel::withdraw_unwanted(&project_id, &session_id);
    let until = Instant::now() + TAKE_BACK_WAIT;
    while look().await.is_some() {
        if Instant::now() >= until {
            // Its delivery still decides, and ends the wish (`delivery_over`).
            return;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    // Over before the wish was noted, perhaps: a later delivery must not find it.
    delivery_over(&id);
}
