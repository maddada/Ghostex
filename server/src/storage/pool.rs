use std::{
    collections::{HashMap, HashSet},
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    thread::ThreadId,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use rusqlite::Connection;

use super::apply_wal_durability;

/// The busy wait every borrow gets unless it asks for its own: spent in turn (`fair_busy`). A pooled connection is reset to it on each borrow, because a caller may have changed it for its own statements.
pub(super) const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);

/// Open connections kept for reuse.
const POOLED_CONNECTIONS_MAX_IDLE: usize = 10;
/// Connections kept warm indefinitely when the server is quiet; burst connections above this count
/// are trimmed once they sit idle for `POOLED_CONNECTION_IDLE_TTL` so post-burst SQLite page
/// caches do not linger forever.
const POOLED_CONNECTIONS_WARM_IDLE: usize = 4;
const POOLED_CONNECTION_IDLE_TTL: Duration = Duration::from_secs(60);
/// Maximum concurrent distinct-thread checkouts of `state.db` connections. Additional threads wait
/// cleanly on a condvar instead of opening dozens of throwaway SQLite connections (each holding up
/// to 3 `state.db*` descriptors). Nested checkouts on a thread that already holds a connection
/// bypass the wait so re-entrant call chains can never deadlock.
const POOLED_CONNECTIONS_MAX_ACTIVE: usize = 16;

#[derive(Default)]
struct ActivePoolState {
    active_slots: usize,
    held_by_thread: HashMap<ThreadId, usize>,
}

struct ActivePoolGate {
    state: Mutex<ActivePoolState>,
    available: Condvar,
}

fn active_pool_gate() -> &'static ActivePoolGate {
    static GATE: OnceLock<ActivePoolGate> = OnceLock::new();
    GATE.get_or_init(|| ActivePoolGate {
        state: Mutex::new(ActivePoolState::default()),
        available: Condvar::new(),
    })
}

struct ActivePermit {
    owner_thread: ThreadId,
    owns_slot: bool,
}

impl ActivePermit {
    fn acquire() -> Self {
        let gate = active_pool_gate();
        let tid = std::thread::current().id();
        let mut state = gate
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.held_by_thread.get(&tid).copied().unwrap_or(0) > 0 {
            *state.held_by_thread.entry(tid).or_insert(0) += 1;
            return Self {
                owner_thread: tid,
                owns_slot: false,
            };
        }
        while state.active_slots >= POOLED_CONNECTIONS_MAX_ACTIVE {
            state = gate
                .available
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        state.active_slots += 1;
        *state.held_by_thread.entry(tid).or_insert(0) += 1;
        Self {
            owner_thread: tid,
            owns_slot: true,
        }
    }
}

impl Drop for ActivePermit {
    fn drop(&mut self) {
        let gate = active_pool_gate();
        let mut state = gate
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(count) = state.held_by_thread.get_mut(&self.owner_thread) {
            if *count <= 1 {
                state.held_by_thread.remove(&self.owner_thread);
            } else {
                *count -= 1;
            }
        }
        if self.owns_slot {
            state.active_slots = state.active_slots.saturating_sub(1);
            gate.available.notify_one();
        }
    }
}

/// Room for every hot statement the repositories prepare with `prepare_cached`.
const POOLED_STATEMENT_CACHE_CAPACITY: usize = 64;

struct PooledConnection {
    connection: Connection,
    work_items_dirty: Arc<AtomicBool>,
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
    path: PathBuf,
    permit: Option<ActivePermit>,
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

impl Drop for GxserverDatabase {
    fn drop(&mut self) {
        // A turn in the busy queue this thread still holds ends with its connection.
        super::fair_busy::release_current_thread();
        let Some(connection) = self.connection.take() else {
            if self.work_items_dirty.swap(false, Ordering::AcqRel) {
                crate::coordinators::note_work_items_write_finished();
            }
            drop(self.permit.take());
            return;
        };
        if !connection.is_autocommit() {
            // Closing an uncommitted connection rolls back its transaction first, then clears any
            // active-writer mark so `WORK_ITEMS_ACTIVE_WRITERS` can never leak.
            drop(connection);
            if self.work_items_dirty.swap(false, Ordering::AcqRel) {
                crate::coordinators::note_work_items_write_finished();
            }
            drop(self.permit.take());
            return;
        }
        // `is_autocommit()` is true, so any write on this connection has already committed to WAL.
        // Bump the generation strictly post-commit and release the active-writer hold.
        if self.work_items_dirty.swap(false, Ordering::AcqRel) {
            crate::coordinators::note_work_items_write_finished();
        }
        let now = Instant::now();
        let pooled = PooledConnection {
            connection,
            work_items_dirty: Arc::clone(&self.work_items_dirty),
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
        // Release the active checkout permit after returning the connection to `POOL` so any woken
        // waiter immediately reuses the pooled connection instead of opening a fresh one.
        drop(self.permit.take());
        drop(evicted);
    }
}

/// Borrows a pooled connection to `path`, or opens a new one with the state.db PRAGMAs when none is idle.
pub(super) fn borrow_gxserver_database(
    path: &Path,
    busy_timeout: Option<Duration>,
) -> Result<GxserverDatabase> {
    let permit = ActivePermit::acquire();
    let pooled = {
        let mut pool = POOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.as_mut()
            .filter(|pool| pool.path == path)
            .and_then(|pool| pool.idle.pop())
    };
    // rusqlite 0.41+: installing a hook or busy handler needs `&mut Connection`.
    let (mut connection, work_items_dirty) = match pooled {
        Some(pooled) => (pooled.connection, pooled.work_items_dirty),
        None => {
            let mut connection = open_unpooled_gxserver_database(path, busy_timeout)?;
            connection.set_prepared_statement_cache_capacity(POOLED_STATEMENT_CACHE_CAPACITY);
            let work_items_dirty = Arc::new(AtomicBool::new(false));
            // A write that commits or rolls back ends its thread's turn in the busy queue.
            connection.commit_hook(Some(|| {
                super::fair_busy::release_current_thread();
                false
            }))?;
            let dirty_for_rollback = Arc::clone(&work_items_dirty);
            connection.rollback_hook(Some(move || {
                super::fair_busy::release_current_thread();
                if dirty_for_rollback.swap(false, Ordering::AcqRel) {
                    crate::coordinators::note_work_items_write_finished();
                }
            }))?;
            let dirty_for_update = Arc::clone(&work_items_dirty);
            connection.update_hook(Some(
                move |_action: rusqlite::hooks::Action, _db: &str, table: &str, _rowid: i64| {
                    if table == "coordinator_work_items" {
                        if !dirty_for_update.swap(true, Ordering::AcqRel) {
                            crate::coordinators::note_work_items_write_started();
                        } else {
                            crate::coordinators::note_work_items_written();
                        }
                    }
                },
            ))?;
            (connection, work_items_dirty)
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
        path: path.to_path_buf(),
        permit: Some(permit),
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
    // A turn the PRAGMAs took in the busy queue ends here, not when the connection is first used.
    super::fair_busy::release_current_thread();
    Ok(db)
}
