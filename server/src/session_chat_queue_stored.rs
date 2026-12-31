//! What the database holds of a chat's queue, kept in memory until one of its tables is written.
//!
//! CDXC:ServerDaemon 2026-12-27 WHY:
//! A chat's queue is part of every frame, title and activity the server sends, and the scheduler
//! looks at each waiting message twice a second. Each look asked nine tables, nearly always for
//! nothing: 45 MB a minute with 40 working agents (issue #2587). `storage::kept_rows` says why what
//! is kept is never old. The nine are followed as one table: SQLite names a written row by its
//! number only, not by its chat, and all of them together are written far less often than read.
//! What is not in the database (why a message waits, a GBot's card) is added on every read.

use std::{
    sync::{Arc, LazyLock, Mutex, MutexGuard},
    time::Instant,
};

use ghostex_gx_protocol::{InboxDelivery, SecretLine};
use rusqlite::{params, Connection};

use crate::{
    domain::DomainStateError,
    lru_map::LruMap,
    session_chat_first_message::FirstMessage,
    session_chat_model_selection::PendingModelSelection,
    session_chat_queue::{
        split_restart_mark, sql_error, SessionChatDraft, SessionChatQueuedPrompt,
    },
    storage::kept_rows::{self, FollowedTable, Mark, View, RECHECK_EVERY},
};

const TABLE: FollowedTable = FollowedTable::ChatQueues;
/// The ten tables are followed as one row (`FollowedTable::ChatQueues`).
const ROW: i64 = 0;
/// Chats kept; past this the one asked about longest ago goes.
const KEPT_CHATS: usize = 1_024;

#[derive(Clone, Debug)]
pub(crate) struct StoredQueue {
    pub(crate) version: i64,
    /// Without what each waits for.
    pub(crate) prompts: Vec<SessionChatQueuedPrompt>,
    pub(crate) draft: Option<SessionChatDraft>,
    pub(crate) model_selection: Option<PendingModelSelection>,
    pub(crate) agent_restarted_at: Vec<i64>,
    pub(crate) secret_lines: Vec<SecretLine>,
    pub(crate) inbox_deliveries: Arc<Vec<InboxDelivery>>,
    /// Moves with `inbox_deliveries`, so a poll compares a number and not the list.
    pub(crate) inbox_deliveries_digest: u64,
    /// Without a GBot's words for its card.
    pub(crate) first_message: Option<FirstMessage>,
}

struct Kept {
    /// Taken before the read.
    mark: Mark,
    read_at: Instant,
    stored: Arc<StoredQueue>,
}

/// Database, project and chat.
type Key = (String, String, String);

fn kept_queues() -> MutexGuard<'static, LruMap<Key, Kept>> {
    static KEPT: LazyLock<Mutex<LruMap<Key, Kept>>> =
        LazyLock::new(|| Mutex::new(LruMap::new(KEPT_CHATS)));
    KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The moment a read transaction on `db` is about to begin, for `read_with` inside it.
pub(crate) fn before_read_transaction(db: &Connection) -> Option<Mark> {
    TABLE.before_read_transaction(db)
}

/// The chat's queue as `db` sees it now, inside the read transaction `begun` was taken for or the
/// caller's own transaction, with what `beside` reads from `db` at the same moment.
///
/// A transaction has no moment of its own before it first reads from the database, so what `beside`
/// reads can be newer than a queue from memory. The queue is looked at again after it: if it was
/// written since, both are read from the database.
pub(crate) fn read_with<T>(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    begun: Option<Mark>,
    beside: impl Fn() -> T,
) -> Result<(Arc<StoredQueue>, T), DomainStateError> {
    let key = (
        db.path().unwrap_or_default().to_string(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let view = kept_rows::view(db);
    if let Some(stored) = kept_queue(&key, view, begun) {
        let other = beside();
        if kept_queue(&key, view, begun).is_some_and(|again| Arc::ptr_eq(&again, &stored)) {
            return Ok((stored, other));
        }
    }
    let stored = read_and_keep(db, key, begun)?;
    Ok((stored, beside()))
}

fn kept_queue(key: &Key, view: Option<View>, begun: Option<Mark>) -> Option<Arc<StoredQueue>> {
    let mut queues = kept_queues();
    let kept = queues.get(key)?;
    (kept.read_at.elapsed() < RECHECK_EVERY && TABLE.still_holds(ROW, kept.mark, view, begun))
        .then(|| Arc::clone(&kept.stored))
}

fn read_and_keep(
    db: &Connection,
    key: Key,
    begun: Option<Mark>,
) -> Result<Arc<StoredQueue>, DomainStateError> {
    let read_at = Instant::now();
    let (stored, whole) = read_from_database(db, &key.1, &key.2)?;
    let stored = Arc::new(stored);
    if let Some(mark) = begun.filter(|_| whole) {
        let mut kept = kept_queues();
        if kept.get(&key).is_none_or(|before| before.mark <= mark) {
            kept.insert(
                key,
                Kept {
                    mark,
                    read_at,
                    stored: Arc::clone(&stored),
                },
            );
        }
    }
    Ok(stored)
}

/// Whether no message waits in the chat's queue, read whole and now.
pub(crate) fn is_surely_empty(db: &Connection, project_id: &str, session_id: &str) -> bool {
    matches!(
        read_from_database(db, project_id, session_id),
        Ok((queue, true)) if queue.prompts.is_empty()
    )
}

/// The chat's queue, and whether every part of it could be read. A part that could not is empty for
/// this once, and nothing is kept.
fn read_from_database(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<(StoredQueue, bool), DomainStateError> {
    let mut whole = true;
    let model_selection = part(
        crate::session_chat_model_selection::read_pending_checked(db, project_id, session_id),
        &mut whole,
    );
    let version = db
        .prepare_cached(
            r#"
            SELECT COALESCE(
                (SELECT version FROM session_chat_queue_versions WHERE projectId = ?1 AND sessionId = ?2),
                (SELECT MAX(version) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2),
                0
            )
            "#,
        )
        .and_then(|mut statement| {
            statement.query_row(params![project_id, session_id], |row| row.get(0))
        })
        .map_err(sql_error)?;
    let prompts = db
        .prepare_cached(
            r#"
            SELECT promptId, text, state, errorMessage, createdAt, updatedAt, startupSend,
              imagePaths, version, paused, compactReason, suggestions, comesBack
            FROM session_chat_queued_prompts
            WHERE projectId = ?1 AND sessionId = ?2
            ORDER BY position, createdAt, promptId
            "#,
        )
        .and_then(|mut statement| {
            let rows = statement.query_map(params![project_id, session_id], |row| {
                let state: String = row.get(2)?;
                let version: i64 = row.get(8)?;
                let (error_message, after_restart) = split_restart_mark(&state, row.get(3)?);
                Ok(SessionChatQueuedPrompt {
                    send_now: false,
                    slow_start: None,
                    wait_reason: None,
                    wait_label: None,
                    id: row.get(0)?,
                    text: row.get(1)?,
                    state,
                    error_message,
                    after_restart,
                    created_at: row.get(4)?,
                    updated_at: row.get(5)?,
                    startup_send: row.get(6)?,
                    image_paths: crate::session_chat_queue_attachments::decode(row.get(7)?),
                    version: u64::try_from(version).ok(),
                    paused: row.get(9)?,
                    comes_back: row.get(12)?,
                    send_request_id: None,
                    compact_reason: row.get(10)?,
                    suggestions: Vec::new(),
                    suggestion_edited: false,
                    hold_until: String::new(),
                }
                .with_entry(row.get(11)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(sql_error)?;
    let inbox_deliveries = part(
        crate::inbox_deliveries::read_stored(db, project_id, session_id),
        &mut whole,
    );
    let stored = StoredQueue {
        version,
        prompts,
        draft: crate::session_chat_draft_versions::read(db, project_id, session_id)?,
        model_selection,
        agent_restarted_at: part(
            crate::session_chat_agent_restarts::read_agent_restarted_at(db, project_id, session_id),
            &mut whole,
        ),
        secret_lines: part(
            crate::secret_requests::read_stored_secret_lines(db, project_id, session_id),
            &mut whole,
        ),
        inbox_deliveries_digest: crate::inbox_deliveries::digest(&inbox_deliveries),
        inbox_deliveries: Arc::new(inbox_deliveries),
        first_message: part(
            crate::session_chat_first_message::read_stored(db, project_id, session_id),
            &mut whole,
        ),
    };
    Ok((stored, whole))
}

fn part<T: Default>(read: rusqlite::Result<T>, whole: &mut bool) -> T {
    read.unwrap_or_else(|_| {
        *whole = false;
        T::default()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        time::Duration,
    };

    use rusqlite::{Transaction, TransactionBehavior};

    use super::*;
    use crate::{
        paths::{get_gxserver_paths, GxserverPaths},
        storage::{initialize_gxserver_storage, open_gxserver_database},
    };

    pub(crate) const PROJECT: &str = "P1";
    pub(crate) const CHATS: usize = 6;

    pub(crate) fn pick(seed: &mut u64, below: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % below as u64) as usize
    }

    /// One write to one of the nine tables, as Ghostex writes them.
    pub(crate) fn write_something(db: &Connection, seed: &mut u64) {
        let chat = format!("G{}", pick(seed, CHATS));
        let id = format!("{chat}-{}", pick(seed, 5));
        let (number, text) = (pick(seed, 50) as i64, format!("text {}", pick(seed, 1000)));
        let state = ["queued", "sending", "failed"][pick(seed, 3)];
        let write = [
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, errorMessage, createdAt, updatedAt, version, paused)
             VALUES (?3, ?1, ?2, ?4, ?5, ?6, NULL, '1', '1', ?4, ?4 % 2) ON CONFLICT(promptId) DO UPDATE SET position = excluded.position, text = excluded.text, state = excluded.state",
            "UPDATE session_chat_queued_prompts SET state = ?6, errorMessage = ?5, paused = ?4 % 2 WHERE promptId = ?3",
            "DELETE FROM session_chat_queued_prompts WHERE promptId = ?3",
            "INSERT INTO session_chat_queue_versions (projectId, sessionId, version) VALUES (?1, ?2, ?4) ON CONFLICT(projectId, sessionId) DO UPDATE SET version = version + 1",
            "INSERT OR REPLACE INTO session_chat_model_selections (projectId, sessionId, selectionId, model, effort, state) VALUES (?1, ?2, ?3, ?5, 'high', ?6)",
            "DELETE FROM session_chat_model_selections WHERE projectId = ?1 AND sessionId = ?2",
            "INSERT INTO session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt, draftId, revision) VALUES (?1, ?2, ?5, 'c', '1', ?3, ?4)
             ON CONFLICT(projectId, sessionId) DO UPDATE SET content = excluded.content, draftId = excluded.draftId, revision = excluded.revision",
            "INSERT OR REPLACE INTO session_chat_draft_versions (projectId, sessionId, draftId, revision, content, originClientId, updatedAt, consumed) VALUES (?1, ?2, ?3, ?4, ?5, 'c', '1', ?4 % 3)",
            "INSERT OR REPLACE INTO session_chat_delivered_drafts (id, projectId, sessionId, content, deliveredAt) VALUES (?3, ?1, ?2, ?5, ?4)",
            "DELETE FROM session_chat_delivered_drafts WHERE id = ?3",
            "INSERT INTO session_agent_restarts (projectId, sessionId, restartedAtMs) VALUES (?1, ?2, ?4)",
            "DELETE FROM session_agent_restarts WHERE projectId = ?1 AND sessionId = ?2 AND restartedAtMs < ?4",
            "INSERT OR REPLACE INTO session_secret_lines (projectId, sessionId, lineId, label, outcome, atMs) VALUES (?1, ?2, ?3, ?5, 'saved', ?4)",
            "INSERT OR REPLACE INTO session_chat_first_messages (projectId, sessionId, text, state, createdAt, updatedAt) VALUES (?1, ?2, ?5, 'waiting', '1', '1')",
            "DELETE FROM session_chat_first_messages WHERE projectId = ?1 AND sessionId = ?2",
        ][pick(seed, 15)];
        let mut statement = db.prepare_cached(write).unwrap();
        for (place, value) in [
            (1, &PROJECT as &dyn rusqlite::ToSql),
            (2, &chat),
            (3, &id),
            (4, &number),
            (5, &text),
            (6, &state),
        ] {
            if place <= statement.parameter_count() {
                statement.raw_bind_parameter(place, value).unwrap();
            }
        }
        statement.raw_execute().unwrap();
    }

    pub(crate) fn a_database(folder: &tempfile::TempDir) -> GxserverPaths {
        let paths = get_gxserver_paths(Some(folder.path().to_path_buf()));
        initialize_gxserver_storage(&paths).unwrap();
        paths
    }

    /// An old queue would send a message twice, show one that is gone or lose a draft.
    #[test]
    fn a_kept_queue_is_the_queue_the_database_holds() {
        let folder = tempfile::tempdir().unwrap();
        let paths = a_database(&folder);
        let (over, looks) = (AtomicBool::new(false), AtomicUsize::new(0));
        let look = |db: &Connection, chat: &str, begun: Option<Mark>| {
            let (read, held) = read_with(db, PROJECT, chat, begun, || {
                read_from_database(db, PROJECT, chat).unwrap().0
            })
            .unwrap();
            assert_eq!(format!("{read:?}"), format!("{held:?}"), "an old queue");
            looks.fetch_add(1, Ordering::Relaxed);
        };
        std::thread::scope(|threads| {
            for writer in 0..2_u64 {
                let (paths, over, look) = (&paths, &over, &look);
                threads.spawn(move || {
                    let mut seed = 77 + writer;
                    for _ in 0..600 {
                        let mut db = open_gxserver_database(paths).unwrap();
                        let writing =
                            Transaction::new_unchecked(&db, TransactionBehavior::Immediate)
                                .unwrap();
                        for _ in 0..=pick(&mut seed, 3) {
                            write_something(&writing, &mut seed);
                        }
                        look(&writing, &format!("G{}", pick(&mut seed, CHATS)), None);
                        if pick(&mut seed, 5) == 0 {
                            writing.rollback().unwrap();
                        } else {
                            writing.commit().unwrap();
                        }
                        look_alone(&mut db, look, &mut seed);
                        drop(db);
                        // A server at work is quiet most of the time, and only then is anything kept.
                        std::thread::sleep(Duration::from_micros(pick(&mut seed, 2_000) as u64));
                    }
                    over.store(true, Ordering::Relaxed);
                });
            }
            for reader in 0..2_u64 {
                let (paths, over, look) = (&paths, &over, &look);
                threads.spawn(move || {
                    let mut seed = 990 + reader;
                    while !over.load(Ordering::Relaxed) {
                        let mut db = open_gxserver_database(paths).unwrap();
                        look_alone(&mut db, look, &mut seed);
                    }
                });
            }
        });
        assert!(looks.load(Ordering::Relaxed) > 2_000);

        // With nobody writing, the second look at a chat is answered from memory.
        let db = open_gxserver_database(&paths).unwrap();
        for chat in (0..CHATS).map(|chat| format!("G{chat}")) {
            let begun = before_read_transaction(&db);
            let reading = db.unchecked_transaction().unwrap();
            look(&reading, &chat, begun);
            drop(reading);
            let begun = before_read_transaction(&db);
            let key = (db.path().unwrap().to_string(), PROJECT.to_string(), chat);
            let known = kept_queues()
                .get(&key)
                .is_some_and(|kept| TABLE.still_holds(ROW, kept.mark, kept_rows::view(&db), begun));
            assert!(known, "nothing kept of {}", key.2);
        }
    }

    /// Two looks inside one read transaction, with others writing in between.
    fn look_alone(
        db: &mut Connection,
        look: &impl Fn(&Connection, &str, Option<Mark>),
        seed: &mut u64,
    ) {
        let begun = before_read_transaction(db);
        let reading = db.unchecked_transaction().unwrap();
        for _ in 0..2 {
            look(&reading, &format!("G{}", pick(seed, CHATS)), begun);
        }
    }
}
