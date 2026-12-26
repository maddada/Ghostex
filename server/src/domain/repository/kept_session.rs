//! The chats read last, kept in memory until their row is written.
//!
//! CDXC:ServerDaemon 2026-12-27 WHY:
//! Nearly everything the server does for a chat starts with its row: the queue looks at each waiting
//! message twice a second, and a hook, a frame, a title and a send each read it several times. With
//! 40 working agents one row was read about 80 times a second while it changed once in ten seconds,
//! 800 MB a minute (issue #2587). `storage::kept_rows` says why a kept row is never an old one.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, LazyLock, Mutex, MutexGuard},
};

use rusqlite::{params, types::ValueRef, Connection, OptionalExtension};
use serde_json::Value;

use crate::{
    domain::{session_from_row, session_row_from_sql, sql_error, DomainResult},
    lru_map::LruMap,
    storage::kept_rows::{self, FollowedTable, Mark, View},
};

const TABLE: FollowedTable = FollowedTable::Sessions;
/// Chats kept; past this the one asked about longest ago goes.
const KEPT_SESSIONS: usize = 512;

/// A chat as its row says, with a hash of the row's stored columns.
#[derive(Clone)]
pub(crate) struct StoredSession {
    pub(crate) hash: u64,
    /// The error of a row that cannot be read as a chat.
    pub(crate) session: DomainResult<Arc<Value>>,
}

struct Kept {
    server_id: String,
    row: i64,
    /// Taken before the row was read.
    mark: Mark,
    hash: u64,
    session: Arc<Value>,
}

/// Database, project and chat.
type Key = (String, String, String);

fn kept_sessions() -> MutexGuard<'static, LruMap<Key, Kept>> {
    static KEPT: LazyLock<Mutex<LruMap<Key, Kept>>> =
        LazyLock::new(|| Mutex::new(LruMap::new(KEPT_SESSIONS)));
    KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The moment a read transaction on `db` is about to begin, for `read_frame_session` inside it.
/// `None` when a read is already going on, which fixed an earlier moment.
pub(crate) fn before_read_transaction(db: &Connection) -> Option<Mark> {
    (kept_rows::view(db) == Some(View::Latest))
        .then(|| TABLE.mark())
        .flatten()
}

fn key(db: &Connection, project_id: &str, session_id: &str) -> Key {
    (
        db.path().unwrap_or_default().to_string(),
        project_id.to_string(),
        session_id.to_string(),
    )
}

/// The kept chat, if it is what `db` would read now.
fn still_stored(kept: &Kept, view: Option<View>, begun: Option<Mark>) -> bool {
    let since = match view {
        Some(View::Latest | View::Writing) => Some(kept.mark),
        // Unchanged up to now since both moments: the same in between, where this read is.
        Some(View::Fixed) => begun.map(|begun| begun.min(kept.mark)),
        None => None,
    };
    since.is_some_and(|since| TABLE.unchanged(kept.row, since))
}

/// The chat for a frame, inside the read transaction `begun` was taken for: the whole chat, or only
/// its agent, creation and settings, which are read even from a row another column spoils. `None`
/// when there is no such chat.
pub(crate) fn read_frame_session(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    begun: Option<Mark>,
) -> Option<Arc<Value>> {
    let view = kept_rows::view(db);
    if let Some(kept) = kept_sessions().get(&key(db, project_id, session_id)) {
        if still_stored(kept, view, begun) {
            return Some(Arc::clone(&kept.session));
        }
    }
    let json = |row: &rusqlite::Row<'_>, index: usize| -> Value {
        row.get::<_, String>(index)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or(Value::Null)
    };
    db.prepare_cached(
        "SELECT agentId, createdAt, launchSettingsJson, runtimeSettingsJson FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
    )
    .and_then(|mut statement| {
        statement.query_row(params![project_id, session_id], |row| {
            Ok(Arc::new(serde_json::json!({
                "projectId": project_id,
                "sessionId": session_id,
                "agentId": row.get::<_, Option<String>>(0)?,
                "createdAt": row.get::<_, String>(1)?,
                "launchSettings": json(row, 2),
                "runtimeSettings": json(row, 3),
            })))
        })
    })
    .ok()
}

/// A setting that holds JSON, as the value itself or as its text.
pub(crate) fn json_setting(runtime: &Value, name: &str) -> Option<Value> {
    match runtime.get(name)? {
        Value::String(text) => serde_json::from_str(text).ok(),
        value @ (Value::Object(_) | Value::Array(_)) => Some(value.clone()),
        _ => None,
    }
}

/// A setting that is on or off, stored as a boolean or as 0 and 1.
pub(crate) fn flag_setting(runtime: &Value, name: &str) -> Option<i64> {
    match runtime.get(name)? {
        Value::Bool(on) => Some(i64::from(*on)),
        value => value.as_i64(),
    }
}

/// The chat's row as `db` sees it now, `None` when there is none.
pub(crate) fn read_stored_session(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> DomainResult<Option<StoredSession>> {
    let view = kept_rows::view(db);
    let key = key(db, project_id, session_id);
    let mut known = None;
    if view.is_some() {
        if let Some(kept) = kept_sessions()
            .get(&key)
            .filter(|kept| kept.server_id == server_id)
        {
            let session = StoredSession {
                hash: kept.hash,
                session: Ok(Arc::clone(&kept.session)),
            };
            if still_stored(kept, view, None) {
                return Ok(Some(session));
            }
            known = Some((kept.hash, Arc::clone(&kept.session)));
        }
    }
    let mark = match view {
        Some(View::Latest) => TABLE.mark(),
        // Rows not committed yet, or an older moment.
        Some(View::Writing | View::Fixed) | None => None,
    };
    let read = db
        .prepare_cached(
            "SELECT rowid AS keptRow, * FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        )
        .and_then(|mut statement| {
            statement
                .query_row(params![project_id, session_id], |row| {
                    let mut hasher = DefaultHasher::new();
                    for index in 1..row.as_ref().column_count() {
                        match row.get_ref(index)? {
                            ValueRef::Null => 0_u8.hash(&mut hasher),
                            ValueRef::Integer(value) => (1_u8, value).hash(&mut hasher),
                            ValueRef::Real(value) => (2_u8, value.to_bits()).hash(&mut hasher),
                            ValueRef::Text(bytes) => (3_u8, bytes).hash(&mut hasher),
                            ValueRef::Blob(bytes) => (4_u8, bytes).hash(&mut hasher),
                        }
                    }
                    Ok((
                        row.get::<_, i64>(0)?,
                        hasher.finish(),
                        session_row_from_sql(row)?,
                    ))
                })
                .optional()
        })
        .map_err(sql_error)?;
    let Some((row, hash, stored)) = read else {
        return Ok(None);
    };
    let session = match known {
        // Written, but with the same words.
        Some((known, session)) if known == hash => Ok(session),
        _ => session_from_row(server_id, stored).map(Arc::new),
    };
    if let (Some(mark), Ok(session)) = (mark, &session) {
        let mut kept = kept_sessions();
        if kept.get(&key).is_none_or(|kept| kept.mark <= mark) {
            kept.insert(
                key,
                Kept {
                    server_id: server_id.to_string(),
                    row,
                    mark,
                    hash,
                    session: Arc::clone(session),
                },
            );
        }
    }
    Ok(Some(StoredSession { hash, session }))
}
