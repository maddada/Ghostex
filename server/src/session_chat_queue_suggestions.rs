//! A queued suggestion's row in a chat's queue: one ordinary row of `session_chat_queued_prompts`
//! whose `suggestions` column names the suggestion. The suggestion's own record decides what the row
//! says (session_needs_you/suggestion_queue.rs, which is the only writer); this file stores it, and
//! the queue (session_chat_queue.rs) orders, pauses and sends it like any other row. A row an older
//! gxserver wrote can hold several.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::domain::DomainStateError;
use crate::session_chat_queue::{
    append_prompt, bump_queue_version, set_prompt_paused, SESSION_CHAT_QUEUE_STATE_QUEUED,
    SESSION_CHAT_QUEUE_STATE_SENDING,
};

/// The longest a row waits for its Undo, whatever a client asks for.
pub(crate) const MAX_UNDO_MS: i64 = 60_000;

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
    /// When the user put the last one in. Only an older gxserver reads it.
    pub(crate) last_queued_at: String,
    pub(crate) items: Vec<QueuedSuggestion>,
    /// Until when the Undo of Queue all can still take it back; it goes out after that.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) hold_until: String,
    /// The row's text is the user's own version of the message, which nothing writes over.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) edited: bool,
}

impl Entry {
    /// `None` for a message. A column that can't be read is still an entry: it is never mistaken
    /// for the user's own words.
    pub(crate) fn decode(column: Option<String>) -> Option<Self> {
        column.map(|column| serde_json::from_str(&column).unwrap_or_default())
    }

    pub(crate) fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Whether the Undo of a row held until `hold_until` is still offered. A clock that was set back
/// never makes it longer.
pub(crate) fn is_held(hold_until: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(hold_until).is_ok_and(|until| {
        let left = until.signed_duration_since(chrono::Utc::now());
        (1..=MAX_UNDO_MS).contains(&left.num_milliseconds())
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

    /// Whether the several suggestions an older gxserver put in it can each get a row of their own:
    /// it waits, its words are Ghostex's, and it was never on its way, so the agent can't have it.
    pub(crate) fn can_be_split(
        &self,
        db: &Connection,
        project_id: &str,
        session_id: &str,
    ) -> Result<bool, DomainStateError> {
        if self.state != SESSION_CHAT_QUEUE_STATE_QUEUED
            || self.startup_send
            || self.error_message.is_some()
            || self.entry.edited
        {
            return Ok(false);
        }
        db.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM session_chat_send_requests
             WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3)",
            params![project_id, session_id, delivery_request_id(&self.id)],
            |row| row.get(0),
        )
        .map_err(sql_error)
    }
}

/// The id a row's delivery has in the send ledger (session_chat_queue.rs `deliver_once`).
pub(crate) fn delivery_request_id(prompt_id: &str) -> String {
    format!("queuedPrompt:{prompt_id}")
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

/// Chats with a row that holds several suggestions, from an older gxserver.
pub(crate) fn chats_with_shared_rows(
    db: &Connection,
) -> Result<Vec<(String, String)>, DomainStateError> {
    let mut statement = db
        .prepare(
            "SELECT DISTINCT projectId, sessionId FROM session_chat_queued_prompts
             WHERE suggestions IS NOT NULL AND json_valid(suggestions)
               AND json_array_length(suggestions, '$.items') > 1",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(sql_error)?;
    rows.collect::<Result<_, _>>().map_err(sql_error)
}

/// Puts a new entry at the end of the queue and returns its row's id. A `paused` one is never there
/// unpaused: the caller's transaction has both writes.
pub(crate) fn add_entry(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
    entry: &Entry,
    paused: bool,
) -> Result<String, DomainStateError> {
    let (images, column) = (&[], entry.encode());
    let row = append_prompt(
        None,
        db,
        project_id,
        session_id,
        text,
        false,
        images,
        None,
        Some(&column),
    )?;
    if paused {
        set_prompt_paused(db, project_id, session_id, &row.id, true)?;
    }
    Ok(row.id)
}

/// Puts row `id` right behind row `after`, paused as that one is.
pub(crate) fn put_behind(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
    after: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE session_chat_queued_prompts
         SET paused = (SELECT paused FROM session_chat_queued_prompts WHERE promptId = ?2)
         WHERE promptId = ?1",
        params![id, after],
    )
    .map_err(sql_error)?;
    let mut order: Vec<String> = db
        .prepare_cached(
            "SELECT promptId FROM session_chat_queued_prompts
             WHERE projectId = ?1 AND sessionId = ?2 AND promptId != ?3
             ORDER BY position, createdAt, promptId",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![project_id, session_id, id], |row| row.get(0))?
                .collect()
        })
        .map_err(sql_error)?;
    let place = (order.iter().position(|row| row == after)).map_or(order.len(), |at| at + 1);
    order.insert(place, id.to_string());
    for (position, id) in order.iter().enumerate() {
        db.execute(
            "UPDATE session_chat_queued_prompts SET position = ?2 WHERE promptId = ?1",
            params![id, position as i64],
        )
        .map_err(sql_error)?;
    }
    Ok(())
}

/// The user changed row `prompt_id`'s text where it waits, when it is an entry.
pub(crate) fn mark_edited(db: &Connection, prompt_id: &str) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE session_chat_queued_prompts
         SET suggestions = json_set(suggestions, '$.edited', json('true'))
         WHERE promptId = ?1 AND suggestions IS NOT NULL AND json_valid(suggestions)",
        params![prompt_id],
    )
    .map(|_| ())
    .map_err(sql_error)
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
    let entry = Entry {
        hold_until: row.entry.hold_until.clone(),
        edited: row.entry.edited,
        ..entry.clone()
    };
    let text = if entry.edited { &row.text } else { text };
    if row.is_going() || (row.text == text && row.entry == entry) {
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
