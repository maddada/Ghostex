//! A chat the user deleted, for as long as its Undo runs: marked, out of every list, and otherwise
//! untouched, so Undo gives it back exactly as it was. The removal itself
//! (server/session_delete_http.rs) comes once the time is over.
//!
//! CDXC:Sessions 2026-12-31 DECISION:
//! User (GitHub #3529): Delete in a chat's menu, "but please make it i need to click twice and we need to have undo in the toast". Undo has to bring the chat back whole (its place, name, Space, waiting messages, notes, numbers, compactions, forks and coordinator links), also when Ghostex or the server restarts in between: a chat is either still there or deleted, never half.
//!
//! CDXC:Sessions 2026-12-31 WHY:
//! - Nothing of the chat is taken away before the time is over: a removal that had to be put back piece by piece would miss whatever hangs off a chat next year.
//! - The mark is a `metadata` row of its own and not a key in the chat's `runtimeSettings`: hooks and titles read those settings and write them back whole, so one that read them before an Undo would bring the mark back, and with it the removal.
//! - An older Ghostex doesn't know the mark and shows the chat again: still there. If the chat is used there, the mark is dropped at the next start ([`load`]).

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        LazyLock, Mutex, MutexGuard, PoisonError,
    },
};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::domain::{sql_error, DomainStateError};
use crate::session_chat_queue::with_write_tx;

pub const DELETE_ENDPOINT: &str = "/api/deleteSession";
pub const UNDO_ENDPOINT: &str = "/api/undoDeleteSession";

/// How long a deleted chat can come back. The app shows its Undo for ten seconds
/// (native_sidebar/delete_chat.rs); the rest is room for a slow connection to another computer.
pub(crate) const UNDO_FOR_MS: i64 = 60_000;

const METADATA_PREFIX: &str = "sessionDelete:";
const GONE: &str = "This chat was deleted.";

/// Project and chat.
pub(crate) type Key = (String, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) at_ms: i64,
    /// Undo works until its removal starts, which is not before this.
    pub(crate) until_ms: i64,
    /// The app said that it offered the Undo ([`shown`]). Without that the chat comes back.
    pub(crate) shown: bool,
    /// Its removal has started: there is no way back, and a restart finishes it.
    pub(crate) going: bool,
}

/// The marks in the database, for the many readers that ask about every chat.
fn marks() -> MutexGuard<'static, HashMap<Key, Mark>> {
    static MARKS: LazyLock<Mutex<HashMap<Key, Mark>>> = LazyLock::new(Mutex::default);
    MARKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Held over a change of a mark in the database and here, so the two never tell apart: a Delete that
/// crosses an Undo is before or after it.
fn changing() -> MutexGuard<'static, ()> {
    static CHANGING: Mutex<()> = Mutex::new(());
    CHANGING.lock().unwrap_or_else(PoisonError::into_inner)
}

static MARKED: AtomicUsize = AtomicUsize::new(0);

fn keep(key: &Key, mark: Option<Mark>) {
    let mut marks = marks();
    match mark {
        Some(mark) => marks.insert(key.clone(), mark),
        None => marks.remove(key),
    };
    MARKED.store(marks.len(), Ordering::Release);
}

/// Whether the user deleted this chat: no list shows it, nothing is sent to it.
pub(crate) fn is_deleted(project_id: &str, session_id: &str) -> bool {
    MARKED.load(Ordering::Acquire) > 0
        && marks().contains_key(&(project_id.to_string(), session_id.to_string()))
}

/// [`is_deleted`] of a chat's row.
pub(crate) fn is_deleted_session(session: &Value) -> bool {
    let id = |key: &str| session.get(key).and_then(Value::as_str);
    MARKED.load(Ordering::Acquire) > 0
        && id("projectId")
            .zip(id("sessionId"))
            .is_some_and(|(project, session)| is_deleted(project, session))
}

pub(crate) fn gone() -> DomainStateError {
    DomainStateError::not_found(GONE)
}

fn metadata_key(key: &Key) -> String {
    format!("{METADATA_PREFIX}{}:{}", key.0, key.1)
}

fn write(db: &Connection, key: &Key, mark: Mark) -> Result<(), DomainStateError> {
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            metadata_key(key),
            json!({ "at": mark.at_ms, "until": mark.until_ms, "shown": mark.shown, "going": mark.going }).to_string(),
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

fn mark_from(value: &str) -> Option<Mark> {
    let value: Value = serde_json::from_str(value).ok()?;
    Some(Mark {
        at_ms: value["at"].as_i64()?,
        until_ms: value["until"].as_i64()?,
        shown: value["shown"] == true,
        going: value["going"] == true,
    })
}

fn stored(db: &Connection, key: &Key) -> Result<Option<Mark>, DomainStateError> {
    let value: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [metadata_key(key)],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql_error)?;
    Ok(value.as_deref().and_then(mark_from))
}

/// Marks a chat as deleted, and says whether it wasn't yet. A second Delete keeps the first one's
/// time.
pub(crate) fn mark(
    db: &Connection,
    key: &Key,
    now_ms: i64,
) -> Result<(Mark, bool), DomainStateError> {
    let _changing = changing();
    let (mark, new) = with_write_tx(db, |db| {
        if let Some(mark) = stored(db, key)? {
            return Ok((mark, false));
        }
        let mark = Mark {
            at_ms: now_ms,
            until_ms: now_ms + UNDO_FOR_MS,
            shown: false,
            going: false,
        };
        write(db, key, mark)?;
        Ok((mark, true))
    })?;
    keep(key, Some(mark));
    Ok((mark, new))
}

/// The app offers the Undo of the Delete that was answered with `until_ms`.
///
/// CDXC:Sessions 2026-12-31 WHY:
/// A Delete can be stuck on the way until the app gave up on it, said that the chat wasn't deleted and took it back. It then arrives after that Undo, and the chat would go without the user ever seeing one. So a chat goes only after this second word, which names its Delete; a time sent with the Delete would need the clocks of two computers to agree.
pub(crate) fn shown(db: &Connection, key: &Key, until_ms: i64) -> Result<(), DomainStateError> {
    let _changing = changing();
    let mark = with_write_tx(db, |db| {
        let Some(mark) = stored(db, key)?.filter(|mark| mark.until_ms == until_ms) else {
            return Ok(None);
        };
        let mark = Mark {
            shown: true,
            ..mark
        };
        write(db, key, mark)?;
        Ok(Some(mark))
    })?;
    if mark.is_some() {
        keep(key, mark);
    }
    Ok(())
}

/// Undo: takes the mark off. An error once the removal has started or is done. A chat that is there
/// and not marked is what Undo asks for.
pub(crate) fn unmark(db: &Connection, key: &Key) -> Result<(), DomainStateError> {
    let _changing = changing();
    with_write_tx(db, |db| {
        if stored(db, key)?.is_some_and(|mark| mark.going) || !session_exists(db, key)? {
            return Err(gone());
        }
        forget(db, key)
    })?;
    keep(key, None);
    Ok(())
}

/// The removal begins, if the time is over and nobody took it back. From here on there is no Undo.
/// The database decides: a mark that is only here goes, and the chat is back. So is one whose Undo
/// no app offered.
pub(crate) fn begin_removal(
    db: &Connection,
    key: &Key,
    now_ms: i64,
) -> Result<bool, DomainStateError> {
    let _changing = changing();
    let (mark, begun) = with_write_tx(db, |db| {
        let Some(mark) = stored(db, key)? else {
            return Ok((None, false));
        };
        if !mark.going && now_ms < mark.until_ms {
            return Ok((Some(mark), false));
        }
        if !mark.going && !mark.shown {
            forget(db, key)?;
            return Ok((None, false));
        }
        let mark = Mark {
            going: true,
            ..mark
        };
        write(db, key, mark)?;
        Ok((Some(mark), true))
    })?;
    keep(key, mark);
    Ok(begun)
}

fn forget(db: &Connection, key: &Key) -> Result<(), DomainStateError> {
    db.execute("DELETE FROM metadata WHERE key = ?1", [metadata_key(key)])
        .map_err(sql_error)?;
    Ok(())
}

/// Where a chat's words are kept beside its row: what the user typed and never sent, what was sent,
/// and the files and pages it showed.
///
/// CDXC:Sessions 2026-12-31 WHY: `/api/removeSession` leaves them, and the prompt history lists
/// every draft in there, so an unsent text would come up again after its chat was deleted (GitHub
/// #3529). The user's note is not among them: it belongs to the agent's conversation, which stays
/// (domain/repository/session_notes.rs).
const WORDS: &[&str] = &[
    "session_chat_drafts",
    "session_chat_draft_versions",
    "session_chat_draft_recovery",
    "session_chat_draft_handoffs",
    "session_chat_delivered_drafts",
    "session_chat_first_messages",
    "session_chat_send_requests",
    "session_chat_user_sends",
    "session_chat_resources",
];

fn forget_words(db: &Connection, key: &Key) -> Result<(), DomainStateError> {
    for table in WORDS {
        // One of them is only made with the first message (session_chat_send/sender_mark.rs).
        if db.table_exists(None, *table).map_err(sql_error)? {
            db.execute(
                &format!("DELETE FROM {table} WHERE projectId = ?1 AND sessionId = ?2"),
                [&key.0, &key.1],
            )
            .map_err(sql_error)?;
        }
    }
    Ok(())
}

/// The chat is gone, with everything outside the database too. Its words go with its mark, which
/// stays until then, so a restart finishes the rest.
pub(crate) fn removed(db: &Connection, key: &Key) -> Result<(), DomainStateError> {
    let _changing = changing();
    with_write_tx(db, |db| {
        forget_words(db, key)?;
        forget(db, key)
    })?;
    keep(key, None);
    Ok(())
}

/// A mark that is only in memory, which a crossed Delete and Undo must not leave.
#[cfg(test)]
pub(crate) fn mark_in_memory_only(key: &Key) {
    let mark = Mark {
        at_ms: 0,
        until_ms: 0,
        shown: false,
        going: false,
    };
    keep(key, Some(mark));
}

/// What a stopped server forgets of a mark; [`load`] reads it again.
#[cfg(test)]
pub(crate) fn server_stopped(key: &Key) {
    keep(key, None);
}

fn session_exists(db: &Connection, key: &Key) -> Result<bool, DomainStateError> {
    db.prepare_cached("SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2")
        .and_then(|mut statement| statement.exists([&key.0, &key.1]))
        .map_err(sql_error)
}

/// Reads the marks a stopped server left, before anything asks about a chat, and answers them. One
/// of a chat that went without it, or that an older Ghostex showed again and the user went on with,
/// is dropped.
pub(crate) fn load(db: &Connection) -> Result<Vec<(Key, Mark)>, DomainStateError> {
    let rows: Vec<(String, String)> = db
        .prepare("SELECT key, value FROM metadata WHERE key >= ?1 AND key < ?2")
        .and_then(|mut statement| {
            // `;` follows `:`, so this is every key with the prefix, read from the index.
            let after = METADATA_PREFIX.replace(':', ";");
            let rows = statement.query_map([METADATA_PREFIX, after.as_str()], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
            rows.collect()
        })
        .map_err(sql_error)?;
    let mut left = Vec::new();
    for (stored_key, value) in rows {
        let key = stored_key
            .strip_prefix(METADATA_PREFIX)
            .and_then(|ids| ids.split_once(':'))
            .map(|(project, session)| (project.to_string(), session.to_string()));
        let keeps = match (&key, mark_from(&value)) {
            (Some(key), Some(mark)) => {
                (mark.going || !used_after(db, key, mark.until_ms)?).then(|| (key.clone(), mark))
            }
            _ => None,
        };
        match keeps {
            Some((key, mark)) if mark.going || session_exists(db, &key)? => {
                keep(&key, Some(mark));
                left.push((key, mark));
            }
            _ => {
                db.execute("DELETE FROM metadata WHERE key = ?1", [&stored_key])
                    .map_err(sql_error)?;
            }
        }
    }
    Ok(left)
}

/// Whether the chat did something after its Undo was over. This server removes it then, so it was
/// one that doesn't know the mark.
fn used_after(db: &Connection, key: &Key, until_ms: i64) -> Result<bool, DomainStateError> {
    let last: Option<String> = db
        .query_row(
            "SELECT lastActiveAt FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            [&key.0, &key.1],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql_error)?
        .flatten();
    Ok(last
        .as_deref()
        .and_then(crate::session_status::parse_iso_ms)
        .is_some_and(|last| last > until_ms))
}

/// The requests that would start, change or end a chat, or put something into it. A deleted one
/// answers them as the chat that it will be in a moment: gone. What its agent still reports about
/// itself goes on being kept, so an Undo misses nothing of it.
const REFUSED: &[&str] = &[
    "/api/answerSessionChatPrompt",
    "/api/clearSessionConversation",
    "/api/compactSessionConversation",
    "/api/killSession",
    "/api/moveSessionToProject",
    "/api/packChatMove",
    "/api/queueSessionChatPrompt",
    "/api/reloadSessionAgent",
    "/api/removeSession",
    "/api/restorePreviousSession",
    "/api/sendSessionChatMessage",
    "/api/sendSessionEnter",
    "/api/sendSessionMessage",
    "/api/sendSessionText",
    "/api/settleSession",
    "/api/sleepSession",
    "/api/snoozeSession",
    "/api/startSessionProvider",
    "/api/switchChatAgent",
    "/api/switchSessionAcpToCli",
    "/api/switchSessionAgent",
    "/api/switchSessionCliToAcp",
    "/api/transitionSession",
    "/api/updateSession",
    "/api/updateSessionChatQueuedPrompt",
    "/api/wakeSession",
];

/// Why this request doesn't go through: its chat was deleted.
pub(crate) fn refused(path: &str, body: &Value) -> Option<DomainStateError> {
    (REFUSED.contains(&path) && is_deleted_session(&body["params"])).then(gone)
}

/// The same for a start from inside the server, which no request names: an agent must not come back
/// while its chat is removed.
pub(crate) fn refused_start(path: &str, params: &Map<String, Value>) -> Option<DomainStateError> {
    let starts = matches!(path, "/api/wakeSession" | "/api/startSessionProvider");
    let id = |key: &str| params.get(key).and_then(Value::as_str);
    let (project, session) = id("projectId").zip(id("sessionId"))?;
    (starts && is_deleted(project, session)).then(gone)
}

/// The project and chat a request names.
pub(crate) fn key_of(params: &Map<String, Value>) -> Result<Key, DomainStateError> {
    let id = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
    };
    id("projectId")
        .zip(id("sessionId"))
        .ok_or_else(|| DomainStateError::bad_request("Which chat? Name its project and its id."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refused_request_exists() {
        let known = include_str!("protocol.rs");
        for path in REFUSED {
            assert!(
                known.contains(&format!("\"{path}\"")),
                "{path} doesn't exist"
            );
        }
    }
}
