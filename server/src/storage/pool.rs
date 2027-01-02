use std::{
    collections::HashSet,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use rusqlite::Connection;

mod write_timing;
use write_timing::WriteTiming;

use super::kept_rows::RowWrites;
use super::{apply_wal_durability, sort_in_memory};

/// The busy wait every borrow gets unless it asks for its own: spent in turn (`fair_busy`). A pooled connection is reset to it on each borrow, because a caller may have changed it for its own statements.
pub(super) const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);

/// Open connections kept for reuse.
const POOLED_CONNECTIONS_MAX_IDLE: usize = 16;
/// Connections kept warm indefinitely when the server is quiet; burst connections above this count
/// are trimmed once they sit idle for `POOLED_CONNECTION_IDLE_TTL` so post-burst SQLite page
/// caches do not linger forever.
const POOLED_CONNECTIONS_WARM_IDLE: usize = 4;
const POOLED_CONNECTION_IDLE_TTL: Duration = Duration::from_secs(15);

/// Room for every hot statement the repositories prepare with `prepare_cached`.
const POOLED_STATEMENT_CACHE_CAPACITY: usize = 64;

struct PooledConnection {
    /// Before `connection`, so a connection is unfollowed before its handle is free for another one.
    row_writes: Arc<RowWrites>,
    timing: Arc<WriteTiming>,
    connection: Connection,
    work_items_dirty: Arc<AtomicBool>,
    coordinator_threads_dirty: Arc<AtomicBool>,
    remote_threads_dirty: Arc<AtomicBool>,
    sessions_dirty: Arc<AtomicBool>,
    notification_feed_dirty: Arc<AtomicBool>,
    any_write_dirty: Arc<AtomicBool>,
    presentation_snapshot_dirty: Arc<AtomicBool>,
    global_sidebar_commands_dirty: Arc<AtomicBool>,
    presentation_db_track: Arc<crate::presentation::PresentationDbWriteTrack>,
    last_used: Instant,
}

struct ConnectionPool {
    path: PathBuf,
    idle: Vec<PooledConnection>,
}

/// One pool, for the state.db this process opened last: gxserver and the CLI only ever open one, and a test that moves to a new temporary database simply replaces it.
static POOL: Mutex<Option<ConnectionPool>> = Mutex::new(None);

/// A state.db connection borrowed from the pool. It derefs to `Connection`, so it is used exactly like one, and goes back to the pool when dropped.
///
/// CDXC:ServerDaemon 2026-10-23 WHY:
/// Every storage call used to open its own connection: a file open, three PRAGMA round trips, a fresh parse of the whole schema on the first statement and a cold page cache, paid several times a second by the background tasks and once per open chat per second by the chat follower's live-state read. Connections now return to a small pool when the borrower drops them, so a call reuses an open connection whose schema, page cache and cached statements are already warm. A connection that comes back inside an open transaction is closed instead of pooled, and each borrow resets the busy timeout, the only per-connection setting callers change.
pub struct GxserverDatabase {
    connection: Option<Connection>,
    work_items_dirty: Arc<AtomicBool>,
    coordinator_threads_dirty: Arc<AtomicBool>,
    remote_threads_dirty: Arc<AtomicBool>,
    sessions_dirty: Arc<AtomicBool>,
    notification_feed_dirty: Arc<AtomicBool>,
    any_write_dirty: Arc<AtomicBool>,
    presentation_snapshot_dirty: Arc<AtomicBool>,
    global_sidebar_commands_dirty: Arc<AtomicBool>,
    presentation_db_track: Arc<crate::presentation::PresentationDbWriteTrack>,
    row_writes: Arc<RowWrites>,
    timing: Arc<WriteTiming>,
    path: PathBuf,
}

impl Deref for GxserverDatabase {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.connection
            .as_ref()
            .expect("pooled connection is present until drop")
    }
}

impl DerefMut for GxserverDatabase {
    fn deref_mut(&mut self) -> &mut Connection {
        self.connection
            .as_mut()
            .expect("pooled connection is present until drop")
    }
}

impl GxserverDatabase {
    /// Release the cache holds between completed units of a long-lived job.
    /// The SQLite commit hook itself runs too early to make rows visible.
    pub(crate) fn finish_committed_writes(&self) {
        if !self.is_autocommit() {
            return;
        }
        self.release_marks();
    }

    fn release_marks(&self) {
        self.row_writes.finish();
        self.timing.report(&self.path);
        if self.work_items_dirty.swap(false, Ordering::AcqRel) {
            crate::coordinators::note_work_items_write_finished();
        }
        if self.coordinator_threads_dirty.swap(false, Ordering::AcqRel) {
            crate::coordinators::note_coordinator_threads_write_finished();
        }
        if self.remote_threads_dirty.swap(false, Ordering::AcqRel) {
            crate::coordinators::note_remote_threads_write_finished();
        }
        if self.sessions_dirty.swap(false, Ordering::AcqRel) {
            crate::domain::note_sessions_write_finished();
        }
        if self.notification_feed_dirty.swap(false, Ordering::AcqRel) {
            crate::notification_feed::store::note_notification_feed_write_finished();
        }
        if self
            .presentation_snapshot_dirty
            .swap(false, Ordering::AcqRel)
        {
            self.presentation_db_track
                .note_presentation_write_finished();
        }
        if self
            .global_sidebar_commands_dirty
            .swap(false, Ordering::AcqRel)
        {
            self.presentation_db_track
                .note_global_sidebar_commands_write_finished();
        }
        if self.any_write_dirty.swap(false, Ordering::AcqRel) {
            self.presentation_db_track.note_any_pooled_write();
        }
    }
}

impl Drop for GxserverDatabase {
    fn drop(&mut self) {
        // A turn in the busy queue this thread still holds ends with its connection.
        super::fair_busy::release_current_thread();
        let Some(connection) = self.connection.take() else {
            self.release_marks();
            return;
        };
        if !connection.is_autocommit() {
            // Closing an uncommitted connection rolls back its transaction first, then clears any
            // active-writer marks so `*_ACTIVE_WRITERS` can never leak.
            drop(connection);
            self.release_marks();
            return;
        }
        // `is_autocommit()` is true, so any write on this connection has already committed to WAL.
        // Bump generations strictly post-commit and release active-writer holds.
        self.release_marks();
        let now = Instant::now();
        let pooled = PooledConnection {
            connection,
            work_items_dirty: Arc::clone(&self.work_items_dirty),
            coordinator_threads_dirty: Arc::clone(&self.coordinator_threads_dirty),
            remote_threads_dirty: Arc::clone(&self.remote_threads_dirty),
            sessions_dirty: Arc::clone(&self.sessions_dirty),
            notification_feed_dirty: Arc::clone(&self.notification_feed_dirty),
            any_write_dirty: Arc::clone(&self.any_write_dirty),
            presentation_snapshot_dirty: Arc::clone(&self.presentation_snapshot_dirty),
            global_sidebar_commands_dirty: Arc::clone(&self.global_sidebar_commands_dirty),
            presentation_db_track: Arc::clone(&self.presentation_db_track),
            row_writes: Arc::clone(&self.row_writes),
            timing: Arc::clone(&self.timing),
            last_used: now,
        };
        let path = std::mem::take(&mut self.path);
        let mut evicted = Vec::new();
        {
            let mut pool = POOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(current) = pool.as_mut().filter(|current| current.path == path) {
                if current.idle.len() < POOLED_CONNECTIONS_MAX_IDLE {
                    current.idle.push(pooled);
                } else {
                    evicted.push(pooled);
                }
                // `idle` is LIFO (hot connections are pushed/popped at the back), so the stalest
                // burst connections sit at index 0. Evict stale entries above the warm baseline
                // and close them outside the pool lock.
                let mut trim_count = 0usize;
                while current.idle.len().saturating_sub(trim_count) > POOLED_CONNECTIONS_WARM_IDLE
                    && now.saturating_duration_since(current.idle[trim_count].last_used)
                        >= POOLED_CONNECTION_IDLE_TTL
                {
                    trim_count += 1;
                }
                if trim_count > 0 {
                    evicted.extend(current.idle.drain(..trim_count));
                }
            } else {
                // Closing the previous database's connections can wait for the lock to be released.
                if let Some(replaced) = pool.replace(ConnectionPool {
                    path,
                    idle: vec![pooled],
                }) {
                    evicted.extend(replaced.idle);
                }
            }
        }
        drop(evicted);
    }
}

/// Borrows a pooled connection to `path`, or opens a new one with the state.db PRAGMAs when none is idle.
pub(super) fn borrow_gxserver_database(
    path: &Path,
    busy_timeout: Option<Duration>,
) -> Result<GxserverDatabase> {
    let pooled = {
        let mut pool = POOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.as_mut()
            .filter(|pool| pool.path == path)
            .and_then(|pool| pool.idle.pop())
    };
    // rusqlite 0.41+: installing a hook or busy handler needs `&mut Connection`.
    let (
        mut connection,
        work_items_dirty,
        coordinator_threads_dirty,
        remote_threads_dirty,
        sessions_dirty,
        notification_feed_dirty,
        any_write_dirty,
        presentation_snapshot_dirty,
        global_sidebar_commands_dirty,
        presentation_db_track,
        row_writes,
        timing,
    ) = match pooled {
        Some(pooled) => (
            pooled.connection,
            pooled.work_items_dirty,
            pooled.coordinator_threads_dirty,
            pooled.remote_threads_dirty,
            pooled.sessions_dirty,
            pooled.notification_feed_dirty,
            pooled.any_write_dirty,
            pooled.presentation_snapshot_dirty,
            pooled.global_sidebar_commands_dirty,
            pooled.presentation_db_track,
            pooled.row_writes,
            pooled.timing,
        ),
        None => {
            let mut connection = open_unpooled_gxserver_database(path, busy_timeout)?;
            connection.set_prepared_statement_cache_capacity(POOLED_STATEMENT_CACHE_CAPACITY);
            let work_items_dirty = Arc::new(AtomicBool::new(false));
            let coordinator_threads_dirty = Arc::new(AtomicBool::new(false));
            let remote_threads_dirty = Arc::new(AtomicBool::new(false));
            let sessions_dirty = Arc::new(AtomicBool::new(false));
            let notification_feed_dirty = Arc::new(AtomicBool::new(false));
            let any_write_dirty = Arc::new(AtomicBool::new(false));
            let presentation_snapshot_dirty = Arc::new(AtomicBool::new(false));
            let global_sidebar_commands_dirty = Arc::new(AtomicBool::new(false));
            let presentation_db_track = crate::presentation::presentation_db_write_track(
                connection.path().unwrap_or_default(),
            );
            let row_writes = RowWrites::of(&connection);
            // A write that commits or rolls back ends its thread's turn in the busy queue.
            let timing = Arc::new(WriteTiming::default());
            let commit = Arc::clone(&timing);
            let rollback = Arc::clone(&timing);
            let update = Arc::clone(&timing);
            connection.commit_hook(Some(move || {
                commit.ended();
                super::fair_busy::release_current_thread();
                false
            }))?;
            let dirty_for_rollback = Arc::clone(&work_items_dirty);
            let threads_dirty_for_rollback = Arc::clone(&coordinator_threads_dirty);
            let remote_threads_dirty_for_rollback = Arc::clone(&remote_threads_dirty);
            let sessions_dirty_for_rollback = Arc::clone(&sessions_dirty);
            let notif_dirty_for_rollback = Arc::clone(&notification_feed_dirty);
            let any_dirty_for_rollback = Arc::clone(&any_write_dirty);
            let pres_dirty_for_rollback = Arc::clone(&presentation_snapshot_dirty);
            let global_cmds_dirty_for_rollback = Arc::clone(&global_sidebar_commands_dirty);
            let pres_track_for_rollback = Arc::clone(&presentation_db_track);
            let row_writes_for_rollback = Arc::clone(&row_writes);
            connection.rollback_hook(Some(move || {
                super::fair_busy::release_current_thread();
                rollback.ended();
                row_writes_for_rollback.finish();
                if dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    crate::coordinators::note_work_items_write_finished();
                }
                if threads_dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    crate::coordinators::note_coordinator_threads_write_finished();
                }
                if remote_threads_dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    crate::coordinators::note_remote_threads_write_finished();
                }
                if sessions_dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    crate::domain::note_sessions_write_finished();
                }
                if notif_dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    crate::notification_feed::store::note_notification_feed_write_finished();
                }
                if pres_dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    pres_track_for_rollback.note_presentation_write_finished();
                }
                if global_cmds_dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    pres_track_for_rollback.note_global_sidebar_commands_write_finished();
                }
                if any_dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    pres_track_for_rollback.note_any_pooled_write();
                }
            }))?;
            let dirty_for_update = Arc::clone(&work_items_dirty);
            let threads_dirty_for_update = Arc::clone(&coordinator_threads_dirty);
            let remote_threads_dirty_for_update = Arc::clone(&remote_threads_dirty);
            let sessions_dirty_for_update = Arc::clone(&sessions_dirty);
            let notif_dirty_for_update = Arc::clone(&notification_feed_dirty);
            let any_dirty_for_update = Arc::clone(&any_write_dirty);
            let pres_dirty_for_update = Arc::clone(&presentation_snapshot_dirty);
            let global_cmds_dirty_for_update = Arc::clone(&global_sidebar_commands_dirty);
            let pres_track_for_update = Arc::clone(&presentation_db_track);
            let row_writes_for_update = Arc::clone(&row_writes);
            connection.update_hook(Some(
                move |_action: rusqlite::hooks::Action, db: &str, table: &str, rowid: i64| {
                    if db == "main" {
                        update.changed(table);
                    }
                    row_writes_for_update.note(table, rowid);
                    if !any_dirty_for_update.swap(true, Ordering::AcqRel) {
                        pres_track_for_update.note_any_pooled_write();
                    }
                    if crate::presentation::is_presentation_snapshot_table(table) {
                        if !pres_dirty_for_update.swap(true, Ordering::AcqRel) {
                            pres_track_for_update.note_presentation_write_started();
                        } else {
                            pres_track_for_update.note_presentation_written();
                        }
                    } else if table == "global_sidebar_commands" {
                        if !global_cmds_dirty_for_update.swap(true, Ordering::AcqRel) {
                            pres_track_for_update.note_global_sidebar_commands_write_started();
                        } else {
                            pres_track_for_update.note_global_sidebar_commands_written();
                        }
                    }
                    if table == "coordinator_work_items" {
                        if !dirty_for_update.swap(true, Ordering::AcqRel) {
                            crate::coordinators::note_work_items_write_started();
                        } else {
                            crate::coordinators::note_work_items_written();
                        }
                    } else if table == "coordinator_threads" {
                        if !threads_dirty_for_update.swap(true, Ordering::AcqRel) {
                            crate::coordinators::note_coordinator_threads_write_started();
                        } else {
                            crate::coordinators::note_coordinator_threads_written();
                        }
                    } else if table == "coordinator_remote_threads" {
                        if !remote_threads_dirty_for_update.swap(true, Ordering::AcqRel) {
                            crate::coordinators::note_remote_threads_write_started();
                        } else {
                            crate::coordinators::note_remote_threads_written();
                        }
                    } else if table == "sessions" {
                        if !sessions_dirty_for_update.swap(true, Ordering::AcqRel) {
                            crate::domain::note_sessions_write_started();
                        } else {
                            crate::domain::note_sessions_written();
                        }
                    } else if table == "notification_feed" {
                        if !notif_dirty_for_update.swap(true, Ordering::AcqRel) {
                            crate::notification_feed::store::note_notification_feed_write_started();
                        } else {
                            crate::notification_feed::store::note_notification_feed_written();
                        }
                    }
                },
            ))?;
            (
                connection,
                work_items_dirty,
                coordinator_threads_dirty,
                remote_threads_dirty,
                sessions_dirty,
                notification_feed_dirty,
                any_write_dirty,
                presentation_snapshot_dirty,
                global_sidebar_commands_dirty,
                presentation_db_track,
                row_writes,
                timing,
            )
        }
    };
    // The default wait is taken in turn (`fair_busy`); a caller's own timeout keeps SQLite's.
    match busy_timeout {
        Some(busy_timeout) => connection.busy_timeout(busy_timeout)?,
        None => connection.busy_handler(Some(super::fair_busy::busy))?,
    }
    Ok(GxserverDatabase {
        connection: Some(connection),
        work_items_dirty,
        coordinator_threads_dirty,
        remote_threads_dirty,
        sessions_dirty,
        notification_feed_dirty,
        any_write_dirty,
        presentation_snapshot_dirty,
        global_sidebar_commands_dirty,
        presentation_db_track,
        row_writes,
        timing,
        path: path.to_path_buf(),
    })
}

/// state.db files this process already switched to WAL. WAL mode is stored in the database file, so later connections skip the `journal_mode` PRAGMA, which needs a lock and could fail with SQLITE_BUSY while another connection writes.
static WAL_CONFIRMED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// A plain connection with the state.db PRAGMAs. The busy wait (the caller's timeout, or the fair default) is installed before the PRAGMAs so they wait for a concurrent writer as well.
pub(super) fn open_unpooled_gxserver_database(
    path: &Path,
    busy_timeout: Option<Duration>,
) -> Result<Connection> {
    let mut db = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
    match busy_timeout {
        Some(busy_timeout) => db.busy_timeout(busy_timeout)?,
        None => db.busy_handler(Some(super::fair_busy::busy))?,
    }
    db.pragma_update(None, "foreign_keys", "ON")?;
    let wal_confirmed = WAL_CONFIRMED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|confirmed| confirmed.contains(path));
    if !wal_confirmed {
        let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        if mode.eq_ignore_ascii_case("wal") {
            WAL_CONFIRMED
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashSet::new)
                .insert(path.to_path_buf());
        }
    }
    apply_wal_durability(&db)?;
    sort_in_memory(&db)?;
    // A turn the PRAGMAs took in the busy queue ends here, not when the connection is first used.
    super::fair_busy::release_current_thread();
    Ok(db)
}
