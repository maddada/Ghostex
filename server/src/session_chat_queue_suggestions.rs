//! The queued suggestions' entry in a chat's queue: one ordinary row of
//! `session_chat_queued_prompts` whose `suggestions` column names what is in it. The suggestions'
//! own record decides what an entry holds (session_needs_you/suggestion_queue.rs, which is the only
//! writer); this file stores it, and the queue (session_chat_queue.rs) orders, pauses and sends it
//! like any other row.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::domain::DomainStateError;
use crate::session_chat_queue::{
    append_prompt, bump_queue_version, SESSION_CHAT_QUEUE_STATE_QUEUED,
    SESSION_CHAT_QUEUE_STATE_SENDING,
};

/// An entry goes this long after the last suggestion the user put in it.
const QUIET_SECONDS: i64 = 60;

/// What a waiting entry's status chip says, and its tooltip.
pub(crate) const WAIT_LABEL: &str = "Waiting";
pub(crate) const WAIT_REASON: &str = ghostex_gx_protocol::suggestion_types::QUEUE_HINT;

/// One suggestion of an entry, as the chat lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueuedSuggestion {
    /// `S3`, the suggestion's own id.
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub suggestion_type: String,
    /// The user's words about it, which the entry's message carries.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

/// The `suggestions` column.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Entry {
    /// When the user put the last one in.
    pub(crate) last_queued_at: String,
    pub(crate) items: Vec<QueuedSuggestion>,
}

impl Entry {
    /// `None` for a message. A column that can't be read is still an entry: it is never mistaken
    /// for the user's own words.
    pub(crate) fn decode(column: Option<String>) -> Option<Self> {
        column.map(|column| serde_json::from_str(&column).unwrap_or_default())
    }

    fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// When the last one was put in and what is in it, of an entry's column; `None` and nothing for
    /// a message's.
    pub(crate) fn decode_parts(column: Option<String>) -> (Option<String>, Vec<QueuedSuggestion>) {
        let entry = Self::decode(column).map(|entry| (entry.last_queued_at, entry.items));
        entry.map_or((None, Vec::new()), |(at, items)| (Some(at), items))
    }
}

/// Whether the minute after the last one is still running. A clock that was set back never makes it
/// longer.
pub(crate) fn is_early(last_queued_at: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(last_queued_at).is_ok_and(|last| {
        let since = chrono::Utc::now().signed_duration_since(last).num_seconds();
        (0..QUIET_SECONDS).contains(&since)
    })
}

/// A stored entry.
pub(crate) struct EntryRow {
    pub(crate) id: String,
    state: String,
    paused: bool,
    startup_send: bool,
    /// Set on a row that was not sent, and on one a restart cut off.
    error_message: Option<String>,
    text: String,
    entry: Entry,
}

impl EntryRow {
    /// Whether it is on its way to the agent, so nothing in it can change.
    pub(crate) fn is_going(&self) -> bool {
        self.state == SESSION_CHAT_QUEUE_STATE_SENDING
    }

    /// Whether another suggestion can join it: it waits, and the agent has seen nothing of it.
    pub(crate) fn takes_more(&self) -> bool {
        self.state == SESSION_CHAT_QUEUE_STATE_QUEUED
            && !self.paused
            && !self.startup_send
            && self.error_message.is_none()
    }
}

fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError::corrupt_state(error.to_string())
}

/// The chat's entries, in the queue's order.
pub(crate) fn read_entries(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Vec<EntryRow>, DomainStateError> {
    let mut statement = db
        .prepare_cached(
            "SELECT promptId, state, paused, startupSend, errorMessage, text, suggestions
             FROM session_chat_queued_prompts
             WHERE projectId = ?1 AND sessionId = ?2 AND suggestions IS NOT NULL
             ORDER BY position, createdAt, promptId",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map(params![project_id, session_id], |row| {
            Ok(EntryRow {
                id: row.get(0)?,
                state: row.get(1)?,
                paused: row.get(2)?,
                startup_send: row.get(3)?,
                error_message: row.get(4)?,
                text: row.get(5)?,
                entry: Entry::decode(row.get(6)?).unwrap_or_default(),
            })
        })
        .map_err(sql_error)?;
    rows.collect::<Result<_, _>>().map_err(sql_error)
}

/// Whether row `prompt_id` of the queue is an entry.
pub(crate) fn is_entry(db: &Connection, prompt_id: &str) -> bool {
    db.query_row(
        "SELECT suggestions IS NOT NULL FROM session_chat_queued_prompts WHERE promptId = ?1",
        params![prompt_id],
        |row| row.get(0),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// Puts a new entry at the end of the queue and returns its row's id.
pub(crate) fn add_entry(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
    entry: &Entry,
) -> Result<String, DomainStateError> {
    let (images, column) = (&[], entry.encode());
    append_prompt(
        None,
        db,
        project_id,
        session_id,
        text,
        false,
        images,
        None,
        Some(&column),
    )
    .map(|row| row.id)
}

/// Writes what `row` holds now, or takes it out of the queue with nothing left in it.
pub(crate) fn set_entry(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    row: &EntryRow,
    text: &str,
    entry: &Entry,
) -> Result<(), DomainStateError> {
    if row.is_going() || (row.text == text && row.entry == *entry) {
        return Ok(());
    }
    let version = bump_queue_version(db, project_id, session_id)? as i64;
    if entry.items.is_empty() {
        db.execute(
            "DELETE FROM session_chat_queued_prompts WHERE promptId = ?1 AND state != 'sending'",
            params![row.id],
        )
    } else {
        db.execute(
            "UPDATE session_chat_queued_prompts
             SET text = ?2, suggestions = ?3, updatedAt = ?4, version = ?5
             WHERE promptId = ?1 AND state != 'sending'",
            params![
                row.id,
                text,
                entry.encode(),
                crate::presentation::now_iso(),
                version
            ],
        )
    }
    .map(|_| ())
    .map_err(sql_error)
}

/// Moves the message `prompt_id` up past the entries it stands right behind.
///
/// CDXC:Coordinators 2026-12-27 WHY: an agent can work for hours on what an entry asks for, and the
/// user's own message queued after it would wait all that time. So a message goes ahead of the
/// entries at the end of the queue; where the user drags them after that is where they stay.
pub(crate) fn put_ahead_of_entries(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<(), DomainStateError> {
    let mut statement = db
        .prepare_cached(
            "SELECT promptId, position, suggestions IS NOT NULL AND paused = 0 AND state != 'sending'
             FROM session_chat_queued_prompts
             WHERE projectId = ?1 AND sessionId = ?2
             ORDER BY position, createdAt, promptId",
        )
        .map_err(sql_error)?;
    let rows: Vec<(String, i64, bool)> = statement
        .query_map(params![project_id, session_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .and_then(Iterator::collect)
        .map_err(sql_error)?;
    let Some(at) = rows.iter().position(|(id, _, _)| id == prompt_id) else {
        return Ok(());
    };
    let entries = rows[..at].iter().rev().take_while(|row| row.2).count();
    if entries == 0 {
        return Ok(());
    }
    let first = at - entries;
    let mut order: Vec<&(String, i64, bool)> = rows[first..=at].iter().collect();
    order.rotate_right(1);
    for (place, (id, _, _)) in order.into_iter().enumerate() {
        db.execute(
            "UPDATE session_chat_queued_prompts SET position = ?2 WHERE promptId = ?1",
            params![id, rows[first + place].1],
        )
        .map_err(sql_error)?;
    }
    Ok(())
}
