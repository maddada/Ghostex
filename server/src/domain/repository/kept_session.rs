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
    time::{Duration, Instant},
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
const KEPT_SESSIONS: usize = 256;
/// A chat is read again after this long although no write was seen, for a person who edits the
/// database by hand.
const RECHECK_EVERY: Duration = Duration::from_secs(60);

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
    read_at: Instant,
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
    if kept.read_at.elapsed() >= RECHECK_EVERY {
        return false;
    }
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

/// The chat for a caller that does not know this server's id and reads nothing made from it
/// (`globalRef`, `zmxName`). `None` when there is no such chat or its row cannot be read as one.
pub(crate) fn read_any_session(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> rusqlite::Result<Option<Arc<Value>>> {
    let view = kept_rows::view(db);
    if let Some(kept) = kept_sessions().get(&key(db, project_id, session_id)) {
        if still_stored(kept, view, None) {
            return Ok(Some(Arc::clone(&kept.session)));
        }
    }
    let read = db
        .prepare_cached("SELECT * FROM sessions WHERE projectId = ?1 AND sessionId = ?2")?
        .query_row(params![project_id, session_id], |row| {
            Ok(session_row_from_sql(row).ok())
        })
        .optional()?;
    Ok(read
        .flatten()
        .and_then(|row| session_from_row("", row).ok())
        .map(Arc::new))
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
                    read_at: Instant::now(),
                    hash,
                    session: Arc::clone(session),
                },
            );
        }
    }
    Ok(Some(StoredSession { hash, session }))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::{
        domain::DomainRepository,
        paths::get_gxserver_paths,
        storage::{initialize_gxserver_storage, open_gxserver_database},
    };

    const PROJECT: &str = "P1";
    const CHATS: [&str; 3] = ["G1", "G2", "G3"];

    fn stored(db: &Connection, chat: &str) -> i64 {
        db.prepare_cached(
            "SELECT json_extract(runtimeSettingsJson, '$.turns') FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        )
        .unwrap()
        .query_row([PROJECT, chat], |row| row.get(0))
        .unwrap()
    }

    fn turns(session: &Value) -> i64 {
        session["runtimeSettings"]["turns"].as_i64().unwrap()
    }

    /// Nearly every change to a chat reads it, changes it and writes it back, so a chat kept too
    /// long would undo what was written since. This writes, rolls back and reads from many
    /// connections at once and compares with what the database itself says.
    #[test]
    fn a_kept_chat_is_the_chat_the_database_holds() {
        let folder = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(folder.path().to_path_buf()));
        initialize_gxserver_storage(&paths).unwrap();
        let open = || open_gxserver_database(&paths).unwrap();
        let ask = |db: &Connection, chat: &str| {
            let repository = DomainRepository::new(db, "S1");
            turns(
                &repository
                    .get_shared_session(PROJECT, chat)
                    .unwrap()
                    .unwrap(),
            )
        };
        {
            let db = open();
            db.execute_batch(
                "INSERT INTO projects (projectId, name, createdAt, updatedAt) VALUES ('P1', 'One', '1', '1');",
            )
            .unwrap();
            for chat in CHATS {
                db.execute(
                    "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson, zmxName, runtimeSettingsJson, createdAt, updatedAt)
                     VALUES (?1, ?2, 'agent', 'Chat', 'running', '{}', ?2, '{\"turns\":0}', '1', '1')",
                    [PROJECT, chat],
                )
                .unwrap();
            }
        }
        let over = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for writer in 0..3_usize {
                let (open, ask, over) = (&open, &ask, &over);
                scope.spawn(move || {
                    for turn in 0..250_usize {
                        let mut db = open();
                        let chat = CHATS[(turn + writer) % CHATS.len()];
                        let transaction = db
                            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                            .unwrap();
                        transaction
                            .execute(
                                "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.turns', ?3) WHERE projectId = ?1 AND sessionId = ?2",
                                params![PROJECT, chat, ask(&transaction, chat) + 1],
                            )
                            .unwrap();
                        for chat in CHATS {
                            assert_eq!(ask(&transaction, chat), stored(&transaction, chat));
                        }
                        if turn % 5 == 0 {
                            transaction.rollback().unwrap();
                        } else {
                            transaction.commit().unwrap();
                        }
                        // Some connections are used again before their marks are released.
                        if turn % 3 == 0 {
                            ask(&db, chat);
                        }
                    }
                    over.store(true, Ordering::Relaxed);
                });
            }
            for reader in 0..4_usize {
                let (open, ask, over) = (&open, &ask, &over);
                scope.spawn(move || {
                    let mut turn = reader;
                    while !over.load(Ordering::Relaxed) {
                        turn += 1;
                        let db = open();
                        let chat = CHATS[turn % CHATS.len()];
                        let before = stored(&db, chat);
                        let kept = ask(&db, chat);
                        assert!(before <= kept && kept <= stored(&db, chat), "an old chat");
                        // A frame's read transaction sees one moment, and so must its chat.
                        let begun = before_read_transaction(&db);
                        assert!(begun.is_some());
                        let moment = db.unchecked_transaction().unwrap();
                        let first = stored(&moment, chat);
                        ask(&open(), chat);
                        let frame = read_frame_session(&moment, PROJECT, chat, begun).unwrap();
                        assert_eq!(turns(&frame), first, "another moment");
                        assert_eq!(ask(&moment, chat), first, "another moment");
                    }
                });
            }
        });
        // 250 writes each, a fifth of them rolled back: none was lost.
        let db = open();
        assert_eq!(
            CHATS.iter().map(|chat| ask(&db, chat)).sum::<i64>(),
            3 * 200
        );
    }
}
