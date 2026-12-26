//! Small tables kept in memory: a reader gets the rows as the database holds them now, but reads
//! from SQLite only the rows written since the last look.
//!
//! CDXC:ServerDaemon 2026-12-27 WHY:
//! The coordinator tables are read by the 2 second tick, by every sidebar update and by every
//! question sweep. Their readers kept a list until anything in the table was written, then read the
//! whole table again: with 40 working agents one thread's new report cost 6 MB of reads, and one
//! open write transaction made every reader skip its list meanwhile, about 1.7 GB a minute
//! (issue #2587). SQLite's page cache does not help, because each commit empties the cache of every
//! other connection. SQLite names each row it writes (`update_hook`), so a reader needs only those.
//!
//! Why a reader never sees an old row:
//! - A row is `open` from the moment it is written, before its commit, until its connection is done
//!   with the transaction. An open row is read from the database by everyone, every time.
//! - When the write is over (committed or rolled back) the row gets the next number (`Changes::at`).
//!   Kept rows carry the number from before their read began, so any later number means "read again".
//! - The reads happen in one read transaction, begun before the changed rows are asked for: whatever
//!   that transaction can see was open or numbered by then, so the kept and the new rows together
//!   are exactly the table as that transaction sees it.
//!
//! Inside a caller's own write transaction (nobody else can commit then) its own rows are open, so
//! it sees its uncommitted values; nothing of that is kept. Inside a read transaction, on a
//! connection without the hook, or for a database in memory, `kept` answers `None` and the caller
//! runs its own query.
//!
//! Only this process writes the file. `RECHECK_EVERY` still reads a table whole now and then, for a
//! person who edits it by hand.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use rusqlite::{Connection, Row, TransactionState};

/// How often a kept table is read whole although no write was seen.
const RECHECK_EVERY: Duration = Duration::from_secs(300);
/// Databases kept at once per table (parallel tests open many in one process).
const MAX_DATABASES: usize = 4;
/// More changed rows than this are read with one query over the table.
const MAX_SINGLE_READS: usize = 64;

/// The tables whose written rows are followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FollowedTable {
    CoordinatorThreads,
    CoordinatorWorkItems,
    Coordinators,
}

const TABLES: [(&str, FollowedTable); 3] = [
    ("coordinator_threads", FollowedTable::CoordinatorThreads),
    (
        "coordinator_work_items",
        FollowedTable::CoordinatorWorkItems,
    ),
    ("coordinators", FollowedTable::Coordinators),
];

#[derive(Default)]
struct Changes {
    /// The number of the latest finished write.
    at: u64,
    /// Rows kept with a lower number than this must all be read again.
    from: u64,
    /// The number of the latest finished write of each row.
    finished: HashMap<i64, u64>,
    /// Rows written by a transaction that is not over yet, with how many connections wrote them.
    open: HashMap<i64, usize>,
    /// Rows are being renumbered (`VACUUM`): nothing kept can be trusted.
    renumbering: bool,
}

static CHANGES: LazyLock<[Mutex<Changes>; TABLES.len()]> = LazyLock::new(Default::default);

fn changes(table: FollowedTable) -> MutexGuard<'static, Changes> {
    CHANGES[table as usize]
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

enum Changed {
    Nothing,
    Rows(Vec<i64>),
    Everything,
    Unknown,
}

impl Changes {
    fn since(&self, at: u64) -> Changed {
        if self.renumbering {
            return Changed::Unknown;
        }
        if at < self.from {
            return Changed::Everything;
        }
        if at == self.at && self.open.is_empty() {
            return Changed::Nothing;
        }
        let finished = self.finished.iter().filter_map(|(row, number)| {
            (*number > at && !self.open.contains_key(row)).then_some(*row)
        });
        Changed::Rows(finished.chain(self.open.keys().copied()).collect())
    }
}

/// The rows one pooled connection has written since its marks were last released.
pub(super) struct RowWrites {
    connection: usize,
    rows: Mutex<HashSet<(FollowedTable, i64)>>,
}

/// The connections whose writes are followed, by their SQLite handle.
static FOLLOWED: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

fn handle(db: &Connection) -> usize {
    // SAFETY: the pointer is only compared, never followed.
    unsafe { db.handle() as usize }
}

fn followed_connections() -> MutexGuard<'static, Option<HashSet<usize>>> {
    FOLLOWED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl RowWrites {
    pub(super) fn of(db: &Connection) -> Arc<Self> {
        let connection = handle(db);
        followed_connections()
            .get_or_insert_with(HashSet::new)
            .insert(connection);
        Arc::new(Self {
            connection,
            rows: Mutex::default(),
        })
    }

    /// Called by SQLite for each row this connection writes, before the write commits.
    pub(super) fn note(&self, table: &str, row: i64) {
        let Some((_, table)) = TABLES.iter().find(|(name, _)| *name == table) else {
            return;
        };
        let mut rows = self
            .rows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if rows.insert((*table, row)) {
            *changes(*table).open.entry(row).or_default() += 1;
        }
    }

    /// The transaction is over: its rows are what the database holds from now on.
    pub(super) fn finish(&self) {
        let mut rows = self
            .rows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (table, row) in rows.drain() {
            let mut changes = changes(table);
            changes.at += 1;
            let at = changes.at;
            changes.finished.insert(row, at);
            if let Some(writers) = changes.open.get_mut(&row) {
                *writers -= 1;
                if *writers == 0 {
                    changes.open.remove(&row);
                }
            }
        }
    }
}

impl Drop for RowWrites {
    fn drop(&mut self) {
        self.finish();
        if let Some(followed) = followed_connections().as_mut() {
            followed.remove(&self.connection);
        }
    }
}

/// Held while SQLite may give rows new numbers.
pub(super) struct Renumbering;

impl Renumbering {
    pub(super) fn begin() -> Self {
        for (_, table) in TABLES {
            changes(table).renumbering = true;
        }
        Self
    }
}

impl Drop for Renumbering {
    fn drop(&mut self) {
        for (_, table) in TABLES {
            let mut changes = changes(table);
            changes.renumbering = false;
            changes.at += 1;
            changes.from = changes.at;
            changes.finished.clear();
        }
    }
}

pub(crate) type Rows<R> = BTreeMap<i64, Arc<R>>;

/// A table kept in memory, in the shape its readers want.
pub(crate) trait KeptTable: Send + Sync + Sized + 'static {
    type Row: PartialEq + Send + Sync + 'static;
    const TABLE: FollowedTable;
    const NAME: &'static str;
    const COLUMNS: &'static str;

    fn store() -> &'static Store<Self>;
    fn read(row: &Row<'_>) -> rusqlite::Result<Self::Row>;
    /// The readers' shape of `rows`; `before` is the last one, whose unchanged parts can be used
    /// again. Called only when a row changed.
    fn shape(rows: &Rows<Self::Row>, before: Option<&Self>) -> Self;
}

pub(crate) struct Store<T: KeptTable>(Mutex<Vec<Kept<T>>>);

impl<T: KeptTable> Store<T> {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }
}

struct Kept<T: KeptTable> {
    database: String,
    at: u64,
    read_whole: Instant,
    rows: Rows<T::Row>,
    shape: Arc<T>,
}

/// The table as `db` sees it now; `None` when it cannot be kept for this connection, or when a row
/// cannot be read (the caller's own query then answers, or fails, as it always did).
pub(crate) fn kept<T: KeptTable>(db: &Connection) -> Option<Arc<T>> {
    let database = db.path().filter(|path| !path.is_empty())?;
    if !followed_connections()
        .as_ref()
        .is_some_and(|followed| followed.contains(&handle(db)))
    {
        return None;
    }
    let writing = !db.is_autocommit();
    if writing
        && !matches!(
            db.transaction_state(None::<&str>),
            Ok(TransactionState::Write)
        )
    {
        return None;
    }
    let mut store = T::store()
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let index = store.iter().position(|kept| kept.database == database);
    let current = index.map(|index| &store[index]);
    let recheck = current.is_some_and(|kept| kept.read_whole.elapsed() >= RECHECK_EVERY);
    if let Some(kept) = current.filter(|_| !recheck) {
        if matches!(changes(T::TABLE).since(kept.at), Changed::Nothing) {
            return Some(Arc::clone(&kept.shape));
        }
    }

    let before = changes(T::TABLE).at;
    let snapshot = if writing {
        None
    } else {
        let transaction = db.unchecked_transaction().ok()?;
        // The transaction sees the database as of its first read, so that read comes first.
        transaction
            .query_row("SELECT 1 FROM sqlite_schema LIMIT 1", [], |_| Ok(()))
            .ok()?;
        Some(transaction)
    };
    let changed = match current {
        Some(kept) => changes(T::TABLE).since(kept.at),
        None if changes(T::TABLE).renumbering => Changed::Unknown,
        None => Changed::Everything,
    };
    let changed = match changed {
        Changed::Unknown => return None,
        Changed::Rows(rows) if rows.len() > MAX_SINGLE_READS => Changed::Everything,
        _ if recheck => Changed::Everything,
        changed => changed,
    };
    let read_whole = matches!(changed, Changed::Everything);
    let rows = match changed {
        Changed::Everything => read_all::<T>(db)?,
        Changed::Rows(changed) => {
            let mut rows = current?.rows.clone();
            for row in changed {
                match read_one::<T>(db, row)? {
                    Some(value) => rows.insert(row, Arc::new(value)),
                    None => rows.remove(&row),
                };
            }
            rows
        }
        Changed::Nothing | Changed::Unknown => current?.rows.clone(),
    };
    drop(snapshot);
    let same = current.is_some_and(|kept| {
        kept.rows.len() == rows.len()
            && kept
                .rows
                .iter()
                .zip(&rows)
                .all(|((left, a), (right, b))| left == right && (Arc::ptr_eq(a, b) || a == b))
    });
    let shape = match current {
        Some(kept) if same => Arc::clone(&kept.shape),
        current => Arc::new(T::shape(&rows, current.map(|kept| &*kept.shape))),
    };
    if writing {
        return Some(shape);
    }
    let read_whole = match current {
        Some(kept) if !read_whole => kept.read_whole,
        _ => Instant::now(),
    };
    let next = Kept {
        database: database.to_string(),
        at: before,
        read_whole,
        // The rows the shape was built from stay, so an unchanged row is one row in memory.
        rows: match current {
            Some(_) if same => std::mem::take(&mut store[index?].rows),
            _ => rows,
        },
        shape: Arc::clone(&shape),
    };
    match index {
        Some(index) => store[index] = next,
        None => {
            if store.len() >= MAX_DATABASES {
                store.remove(0);
            }
            store.push(next);
        }
    }
    Some(shape)
}

fn read_all<T: KeptTable>(db: &Connection) -> Option<Rows<T::Row>> {
    db.prepare_cached(&format!(
        "SELECT rowid AS keptRow, {} FROM {}",
        T::COLUMNS,
        T::NAME
    ))
    .ok()?
    .query_map([], |row| Ok((row.get(0)?, Arc::new(T::read(row)?))))
    .ok()?
    .collect::<rusqlite::Result<_>>()
    .ok()
}

/// `None` when the row cannot be read, `Some(None)` when it is gone.
fn read_one<T: KeptTable>(db: &Connection, row: i64) -> Option<Option<T::Row>> {
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT rowid AS keptRow, {} FROM {} WHERE rowid = ?1",
            T::COLUMNS,
            T::NAME
        ))
        .ok()?;
    let mut rows = statement.query([row]).ok()?;
    match rows.next().ok()? {
        Some(row) => Some(Some(T::read(row).ok()?)),
        None => Some(None),
    }
}
