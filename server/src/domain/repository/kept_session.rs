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
    domain::{session_from_row, session_row_from_sql, sql_error, DomainResult, SessionRow},
    lru_map::LruMap,
    storage::kept_rows::{self, FollowedTable, Mark, View},
};

const TABLE: FollowedTable = FollowedTable::Sessions;
/// Chats kept; past this the one asked about longest ago goes. The lists ask for every chat that is
/// not closed, so this is more than a long-used computer has of those (about 400).
const KEPT_SESSIONS: usize = 2_048;
/// A longer list is read from the database: keeping it would push out the chats at work.
const LONGEST_KEPT_LIST: usize = KEPT_SESSIONS / 4 * 3;
/// A chat is read again after this long although no write was seen, for a person who edits the
/// database by hand. As long as `storage::kept_rows` waits: every minute, this read about 1,600 chats
/// on a server with nothing to do, 19 MB (the coordinators' threads and the open chats).
const RECHECK_EVERY: Duration = Duration::from_secs(300);

/// A chat as its row says, with a hash of the row's stored columns.
#[derive(Clone)]
pub(crate) struct StoredSession {
    pub(crate) hash: u64,
    /// The error of a row that cannot be read as a chat.
    pub(crate) session: DomainResult<Arc<Value>>,
}

struct Kept {
    server_id: String,
    key: Key,
    /// Taken before the row was read.
    mark: Mark,
    read_at: Instant,
    hash: u64,
    session: Arc<Value>,
}

impl Kept {
    fn stored(&self) -> StoredSession {
        StoredSession {
            hash: self.hash,
            session: Ok(Arc::clone(&self.session)),
        }
    }
}

/// Database, project and chat.
type Key = (String, String, String);
/// Database and row.
type RowKey = (String, i64);

/// The kept chats by row, as the lists ask for them, and the row of each chat.
struct KeptSessions {
    by_row: LruMap<RowKey, Kept>,
    rows: LruMap<Key, i64>,
}

impl KeptSessions {
    fn of(&mut self, key: &Key) -> Option<(i64, &Kept)> {
        let row = *self.rows.get(key)?;
        // Another chat can have the row by now.
        let kept = self.by_row.get(&(key.0.clone(), row))?;
        (kept.key == *key).then_some((row, kept))
    }

    fn keep(&mut self, row: i64, kept: Kept) {
        let row_key = (kept.key.0.clone(), row);
        if self
            .by_row
            .get(&row_key)
            .is_none_or(|before| before.mark <= kept.mark)
        {
            self.rows.insert(kept.key.clone(), row);
            self.by_row.insert(row_key, kept);
        }
    }
}

fn kept_sessions() -> MutexGuard<'static, KeptSessions> {
    static KEPT: LazyLock<Mutex<KeptSessions>> = LazyLock::new(|| {
        Mutex::new(KeptSessions {
            by_row: LruMap::new(KEPT_SESSIONS),
            rows: LruMap::new(KEPT_SESSIONS),
        })
    });
    KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Which chats a list holds.
#[derive(Clone, Copy)]
pub(crate) enum Listed {
    /// Every chat that is not closed.
    Live,
    /// Those, and the closed ones a person pinned, parked, starred or tagged.
    Presented,
    Running,
}

impl Listed {
    /// The query for their rows, answered from indexes.
    fn rows(self) -> &'static str {
        match self {
            Self::Live => {
                "SELECT rowid FROM sessions WHERE lifecycleState IN ('running', 'sleeping', 'missing', 'unknown')"
            }
            Self::Presented => {
                "SELECT rowid FROM sessions WHERE lifecycleState IN ('running', 'sleeping', 'missing', 'unknown')
                 UNION ALL
                 SELECT rowid FROM sessions
                 WHERE +lifecycleState = 'stopped'
                   AND (isPinned = 1 OR isParked = 1 OR isFavorite = 1 OR (sessionTag IS NOT NULL AND sessionTag <> ''))"
            }
            Self::Running => "SELECT rowid FROM sessions WHERE lifecycleState = 'running'",
        }
    }
}

/// The moment a read transaction on `db` is about to begin, for `read_frame_session` inside it.
/// `None` when a read is already going on, which fixed an earlier moment.
pub(crate) fn before_read_transaction(db: &Connection) -> Option<Mark> {
    TABLE.before_read_transaction(db)
}

fn key(db: &Connection, project_id: &str, session_id: &str) -> Key {
    (
        db.path().unwrap_or_default().to_string(),
        project_id.to_string(),
        session_id.to_string(),
    )
}

/// The kept chat, if it is what `db` would read now.
fn still_stored(row: i64, kept: &Kept, view: Option<View>, begun: Option<Mark>) -> bool {
    kept.read_at.elapsed() < RECHECK_EVERY && TABLE.still_holds(row, kept.mark, view, begun)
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
    if let Some((row, kept)) = kept_sessions().of(&key(db, project_id, session_id)) {
        if still_stored(row, kept, view, begun) {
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
    if let Some((row, kept)) = kept_sessions().of(&key(db, project_id, session_id)) {
        if still_stored(row, kept, view, None) {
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

/// The chat as it is kept, if that is what `db` would read now.
pub(crate) fn kept_session(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Option<Arc<Value>> {
    let view = kept_rows::view(db);
    let mut sessions = kept_sessions();
    let (row, kept) = sessions.of(&key(db, project_id, session_id))?;
    still_stored(row, kept, view, None).then(|| Arc::clone(&kept.session))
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
    let known = kept_sessions()
        .of(&key(db, project_id, session_id))
        .filter(|(_, kept)| kept.server_id == server_id)
        .map(|(row, kept)| (still_stored(row, kept, view, None), kept.stored()));
    if let Some((true, stored)) = known {
        return Ok(Some(stored));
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
                .query_row(params![project_id, session_id], read_row)
                .optional()
        })
        .map_err(sql_error)?;
    let Some(read) = read else {
        return Ok(None);
    };
    Ok(Some(keep_read(
        db,
        server_id,
        read,
        known.map(|(_, stored)| stored),
        mark,
    )))
}

/// The chats of a list, the one changed last first, as the database holds them now. `None` where
/// `db` sees an older moment or its own uncommitted rows, and for a very long list: the caller runs
/// its own query.
///
/// CDXC:ServerDaemon 2026-12-27 WHY:
/// Every app, phone and linked computer that asks for the chats, and a dozen background loops, read the whole row of each chat that is not closed, about 270 MB a minute for 320 chats with 40 of them working (issue #2587). An index names the rows; only the ones written since are read.
pub(crate) fn list_kept_sessions(
    db: &Connection,
    server_id: &str,
    listed: Listed,
) -> Option<DomainResult<Vec<Arc<Value>>>> {
    let begun = before_read_transaction(db)?;
    let transaction = db.unchecked_transaction().ok()?;
    let rows: Vec<i64> = transaction
        .prepare_cached(listed.rows())
        .ok()?
        .query_map([], |row| row.get(0))
        .ok()?
        .collect::<rusqlite::Result<_>>()
        .ok()?;
    if rows.len() > LONGEST_KEPT_LIST {
        return None;
    }
    let list = || -> DomainResult<Vec<Arc<Value>>> {
        let db_path = db.path().unwrap_or_default().to_string();
        let mut sessions = Vec::with_capacity(rows.len());
        let mut misses: Vec<(i64, Option<StoredSession>)> = Vec::new();
        {
            // Lock order matches `still_stored`: `kept_sessions()` first, then `CHANGES[Sessions]`.
            let mut kept_map = kept_sessions();
            let changes = TABLE.lock_changes();
            let mut place = (db_path.clone(), 0);
            for row in rows {
                place.1 = row;
                let known = kept_map
                    .by_row
                    .get(&place)
                    .filter(|kept| kept.server_id == server_id)
                    .map(|kept| {
                        let unchanged = kept.read_at.elapsed() < RECHECK_EVERY
                            && changes.still_holds(row, kept.mark, Some(View::Fixed), Some(begun));
                        (unchanged, kept.stored())
                    });
                match known {
                    Some((true, stored)) => sessions.push(stored.session?),
                    known => misses.push((row, known.map(|(_, stored)| stored))),
                }
            }
        }
        if !misses.is_empty() {
            let mut statement = transaction
                .prepare_cached("SELECT rowid AS keptRow, * FROM sessions WHERE rowid = ?1")
                .map_err(sql_error)?;
            let mut to_keep: Vec<(i64, Kept)> = Vec::with_capacity(misses.len());
            for (row, known) in misses {
                let (read_rowid, hash, columns) =
                    statement.query_row([row], read_row).map_err(sql_error)?;
                let session_key = (
                    db_path.clone(),
                    columns.project_id.clone(),
                    columns.session_id.clone(),
                );
                let session = match known {
                    Some(known) if known.hash == hash => known.session?,
                    _ => Arc::new(session_from_row(server_id, columns)?),
                };
                to_keep.push((
                    read_rowid,
                    Kept {
                        server_id: server_id.to_string(),
                        key: session_key,
                        mark: begun,
                        read_at: Instant::now(),
                        hash,
                        session: Arc::clone(&session),
                    },
                ));
                sessions.push(session);
            }
            let mut kept_map = kept_sessions();
            for (read_rowid, kept_entry) in to_keep {
                kept_map.keep(read_rowid, kept_entry);
            }
        }
        let text = |session: &Arc<Value>, name: &str| -> &str {
            session
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        sessions.sort_by(|a, b| {
            text(b, "updatedAt")
                .cmp(text(a, "updatedAt"))
                .then_with(|| text(a, "projectId").cmp(text(b, "projectId")))
                .then_with(|| text(a, "sessionId").cmp(text(b, "sessionId")))
        });
        Ok(sessions)
    };
    Some(list())
}

/// A row read from the database: its place, the hash of its columns and the columns.
type ReadRow = (i64, u64, SessionRow);

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReadRow> {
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
    Ok((row.get(0)?, hasher.finish(), session_row_from_sql(row)?))
}

/// The chat of a row just read, kept when `mark` was taken before the read. `known` is the chat as
/// it was kept before.
fn keep_read(
    db: &Connection,
    server_id: &str,
    (row, hash, columns): ReadRow,
    known: Option<StoredSession>,
    mark: Option<Mark>,
) -> StoredSession {
    let key = key(db, &columns.project_id, &columns.session_id);
    let session = match known {
        // Written, but with the same words.
        Some(known) if known.hash == hash => known.session,
        _ => session_from_row(server_id, columns).map(Arc::new),
    };
    if let (Some(mark), Ok(session)) = (mark, &session) {
        kept_sessions().keep(
            row,
            Kept {
                server_id: server_id.to_string(),
                key,
                mark,
                read_at: Instant::now(),
                hash,
                session: Arc::clone(session),
            },
        );
    }
    StoredSession { hash, session }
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
                        let before = CHATS.map(|chat| stored(&db, chat));
                        let repository = DomainRepository::new(&db, "S1");
                        let lists = [
                            repository.list_sessions_excluding_stopped(None).unwrap(),
                            repository.running_sessions().unwrap().to_vec(),
                        ];
                        let after = CHATS.map(|chat| stored(&db, chat));
                        for list in lists {
                            for (chat, listed) in list.iter().enumerate() {
                                assert_eq!(listed["sessionId"], CHATS[chat]);
                                let listed = turns(listed);
                                assert!(
                                    before[chat] <= listed && listed <= after[chat],
                                    "an old chat in a list"
                                );
                            }
                        }
                        // A frame's read transaction sees one moment, and so must its chat.
                        // `begun` itself is `None` while another test renumbers its own rows.
                        assert_eq!(kept_rows::view(&db), Some(View::Latest));
                        let begun = before_read_transaction(&db);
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
