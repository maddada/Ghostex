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
//! it sees its uncommitted values; nothing of that is kept. While a read is still going on (a read
//! transaction, or a query whose rows are still being taken) the connection sees an older moment, so
//! there, on a connection without the hook, or for a database in memory, `kept` answers `None` and
//! the caller runs its own query.
//!
//! For one row on its own (a chat, `domain::repository::kept_session`), a reader takes a `Mark` before
//! it reads and asks `FollowedTable::unchanged` later, by the same rule.
//!
//! Only this process writes the file, and every writer must take its connection from the pool: one
//! opened on its own has no hook. SQLite does not name the row an `INSERT OR REPLACE` removes, so
//! these tables are never written that way. `RECHECK_EVERY` still reads a table whole now and then,
//! for a person who edits it by hand.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, LazyLock, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

use rusqlite::{Connection, Row, TransactionState};

/// How often a kept table is read whole although no write was seen.
pub(crate) const RECHECK_EVERY: Duration = Duration::from_secs(300);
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
    Sessions,
    SessionChatResources,
    RemoteThreads,
    /// What is waiting in each chat (`session_chat_queue_stored`): nine small tables followed as
    /// one, with every row as row 0.
    ChatQueues,
}

const TABLES: [(&str, FollowedTable); 15] = [
    ("coordinator_threads", FollowedTable::CoordinatorThreads),
    (
        "coordinator_work_items",
        FollowedTable::CoordinatorWorkItems,
    ),
    ("coordinators", FollowedTable::Coordinators),
    ("sessions", FollowedTable::Sessions),
    (
        "session_chat_resources",
        FollowedTable::SessionChatResources,
    ),
    ("coordinator_remote_threads", FollowedTable::RemoteThreads),
    ("session_chat_queued_prompts", FollowedTable::ChatQueues),
    ("session_chat_queue_versions", FollowedTable::ChatQueues),
    ("session_chat_model_selections", FollowedTable::ChatQueues),
    ("session_chat_drafts", FollowedTable::ChatQueues),
    ("session_chat_draft_versions", FollowedTable::ChatQueues),
    ("session_chat_delivered_drafts", FollowedTable::ChatQueues),
    ("session_agent_restarts", FollowedTable::ChatQueues),
    ("session_secret_lines", FollowedTable::ChatQueues),
    ("session_chat_first_messages", FollowedTable::ChatQueues),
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

/// A moment in a table's writes: a read begun after it was taken sees every write finished by then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Mark(u64);

impl FollowedTable {
    /// Taken before a read; `None` while rows are being renumbered.
    pub(crate) fn mark(self) -> Option<Mark> {
        let changes = changes(self);
        (!changes.renumbering).then_some(Mark(changes.at))
    }

    /// The moment a read transaction on `db` is about to begin, for `still_holds` inside it. `None`
    /// when a read is already going on, which fixed an earlier moment.
    pub(crate) fn before_read_transaction(self, db: &Connection) -> Option<Mark> {
        (view(db) == Some(View::Latest))
            .then(|| self.mark())
            .flatten()
    }

    /// Whether `row`, read after `mark`, is what a connection with this `view` would read now.
    /// `begun` is from `before_read_transaction`, for the transaction it is in.
    pub(crate) fn still_holds(
        self,
        row: i64,
        mark: Mark,
        view: Option<View>,
        begun: Option<Mark>,
    ) -> bool {
        let since = match view {
            Some(View::Latest | View::Writing) => Some(mark),
            // Unchanged up to now since both moments: the same in between, where this read is.
            Some(View::Fixed) => begun.map(|begun| begun.min(mark)),
            None => None,
        };
        since.is_some_and(|since| self.unchanged(row, since))
    }

    /// Whether nobody wrote `row` since `mark`, and nobody is writing it now.
    pub(crate) fn unchanged(self, row: i64, mark: Mark) -> bool {
        self.lock_changes().unchanged(row, mark)
    }

    /// Holds this table's change state across a batch of `still_holds` / `unchanged` checks so a
    /// list lookup locks once instead of once per row.
    pub(crate) fn lock_changes(self) -> ChangesLock {
        ChangesLock(changes(self))
    }
}

pub(crate) struct ChangesLock(MutexGuard<'static, Changes>);

impl ChangesLock {
    pub(crate) fn unchanged(&self, row: i64, mark: Mark) -> bool {
        !self.0.renumbering
            && mark.0 >= self.0.from
            && !self.0.open.contains_key(&row)
            && self.0.finished.get(&row).is_none_or(|at| *at <= mark.0)
    }

    pub(crate) fn still_holds(
        &self,
        row: i64,
        mark: Mark,
        view: Option<View>,
        begun: Option<Mark>,
    ) -> bool {
        let since = match view {
            Some(View::Latest | View::Writing) => Some(mark),
            Some(View::Fixed) => begun.map(|begun| begun.min(mark)),
            None => None,
        };
        since.is_some_and(|since| self.unchanged(row, since))
    }
}

/// What a connection sees of the rows other connections commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    /// Every read sees the latest commit.
    Latest,
    /// Inside its own write transaction: nobody else can commit, and its own rows are `open`.
    Writing,
    /// The database as it was when a read began that is still going on: a read transaction, or a
    /// query whose rows are still being taken, which holds every other read on its connection to
    /// that same moment.
    Fixed,
}

/// `None` for a connection whose writes are not followed (no pooled one, or a database in memory).
pub(crate) fn view(db: &Connection) -> Option<View> {
    db.path().filter(|path| !path.is_empty())?;
    if !followed_connections()
        .as_ref()
        .is_some_and(|followed| followed.contains_key(&handle(db)))
    {
        return None;
    }
    Some(
        match (db.is_autocommit(), db.transaction_state(None::<&str>).ok()?) {
            (true, TransactionState::None) => View::Latest,
            (false, TransactionState::Write) => View::Writing,
            _ => View::Fixed,
        },
    )
}

/// The rows one pooled connection has written since its marks were last released.
pub(super) struct RowWrites {
    connection: usize,
    /// This connection's number in `FOLLOWED`.
    number: u64,
    rows: Mutex<HashSet<(FollowedTable, i64)>>,
}

/// The connections whose writes are followed, by their SQLite handle, each with a number of its own.
///
/// CDXC:ServerDaemon 2026-12-27 WHY:
/// SQLite gives a closed connection's memory to the next one, which can be on this list before the
/// closed one is taken off. Taken off by its handle alone, the closed one took the new one with it,
/// and that connection read everything from the database for as long as it lived.
static FOLLOWED: Mutex<Option<HashMap<usize, u64>>> = Mutex::new(None);
static NEXT_NUMBER: AtomicU64 = AtomicU64::new(0);

fn handle(db: &Connection) -> usize {
    // SAFETY: the pointer is only compared, never followed.
    unsafe { db.handle() as usize }
}

fn followed_connections() -> MutexGuard<'static, Option<HashMap<usize, u64>>> {
    FOLLOWED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl RowWrites {
    pub(super) fn of(db: &Connection) -> Arc<Self> {
        let connection = handle(db);
        let number = NEXT_NUMBER.fetch_add(1, Ordering::Relaxed);
        followed_connections()
            .get_or_insert_with(HashMap::new)
            .insert(connection, number);
        Arc::new(Self {
            connection,
            number,
            rows: Mutex::default(),
        })
    }

    /// Called by SQLite for each row this connection writes, before the write commits.
    pub(super) fn note(&self, table: &str, row: i64) {
        let Some((_, table)) = TABLES.iter().find(|(name, _)| *name == table) else {
            return;
        };
        let row = match table {
            FollowedTable::ChatQueues => 0,
            _ => row,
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
            if followed.get(&self.connection) == Some(&self.number) {
                followed.remove(&self.connection);
            }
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
    let writing = match view(db)? {
        View::Latest => false,
        View::Writing => true,
        View::Fixed => return None,
    };
    let database = db.path()?;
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::storage::{pool::borrow_gxserver_database, GxserverDatabase};

    /// Every coordinator row as (rowid, goal): the goal is a number that only goes up, and a
    /// transaction always writes the same number to a row and to its partner.
    struct Goals(BTreeMap<i64, i64>);

    impl KeptTable for Goals {
        type Row = i64;
        const TABLE: FollowedTable = FollowedTable::Coordinators;
        const NAME: &'static str = "coordinators";
        const COLUMNS: &'static str = "goal";

        fn store() -> &'static Store<Self> {
            static STORE: Store<Goals> = Store::new();
            &STORE
        }

        fn read(row: &Row<'_>) -> rusqlite::Result<i64> {
            row.get("goal")
        }

        fn shape(rows: &Rows<i64>, _before: Option<&Self>) -> Self {
            Self(rows.iter().map(|(row, goal)| (*row, **goal)).collect())
        }
    }

    fn stored(db: &Connection) -> BTreeMap<i64, i64> {
        db.prepare_cached("SELECT rowid, goal FROM coordinators")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn ask(db: &Connection) -> BTreeMap<i64, i64> {
        kept::<Goals>(db).expect("a pooled connection").0.clone()
    }

    /// Which of two connections SQLite gives the same memory is luck, so this puts both on the list
    /// by hand, in the order that took the living one off.
    #[test]
    fn a_closed_connection_takes_only_itself_off_the_list() {
        let folder = tempfile::tempdir().unwrap();
        let db = Connection::open(folder.path().join("state.db")).unwrap();
        let closed = RowWrites::of(&db);
        let living = RowWrites::of(&db);
        drop(closed);
        assert_eq!(view(&db), Some(View::Latest));
        drop(living);
        assert_eq!(view(&db), None);
    }

    /// A row kept too long would show an old state for minutes and nobody could tell why, so this
    /// writes, rolls back, deletes and reads from many connections at once and compares with what
    /// the database itself says.
    #[test]
    fn kept_rows_are_the_rows_the_database_holds() {
        const PAIRS: i64 = 12;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.db");
        let open = || -> GxserverDatabase { borrow_gxserver_database(&path, None).unwrap() };
        open()
            .execute_batch(
                "CREATE TABLE coordinators (name TEXT PRIMARY KEY, goal INTEGER NOT NULL);",
            )
            .unwrap();
        let write = |db: &Connection, pair: i64| {
            for side in 0..2 {
                db.execute(
                    "INSERT INTO coordinators VALUES (?1, 1) ON CONFLICT(name) DO UPDATE SET goal = goal + 1",
                    [format!("{pair}/{side}")],
                )
                .unwrap();
            }
        };
        for pair in 0..PAIRS {
            write(&open(), pair);
        }
        let over = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for writer in 0..3_i64 {
                let (write, open, over) = (&write, &open, &over);
                scope.spawn(move || {
                    for turn in 0..250_i64 {
                        let mut db = open();
                        let transaction = db
                            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                            .unwrap();
                        write(&transaction, (turn * 7 + writer) % PAIRS);
                        // Nobody else can commit now, so both must see exactly the same rows.
                        assert_eq!(ask(&transaction), stored(&transaction));
                        if turn % 5 == 0 {
                            transaction.rollback().unwrap();
                        } else {
                            transaction.commit().unwrap();
                        }
                        // Some connections are used again before their marks are released.
                        if turn % 3 == 0 {
                            ask(&db);
                        }
                    }
                    over.store(true, Ordering::Relaxed);
                });
            }
            for _ in 0..3 {
                let (open, over) = (&open, &over);
                scope.spawn(move || {
                    while !over.load(Ordering::Relaxed) {
                        let db = open();
                        let before = stored(&db);
                        let rows = ask(&db);
                        let after = stored(&db);
                        for (row, goal) in &rows {
                            assert!(before[row] <= *goal && *goal <= after[row], "an old row");
                        }
                        let goals: Vec<i64> = rows.into_values().collect();
                        assert!(
                            goals.chunks(2).all(|pair| pair[0] == pair[1]),
                            "half of a transaction"
                        );
                    }
                });
            }
        });
        // A query whose rows are still being taken holds its connection to an older moment: what
        // it reads then must not be kept as the latest.
        let reading = open();
        {
            let mut statement = reading.prepare("SELECT rowid FROM coordinators").unwrap();
            let mut rows = statement.query([]).unwrap();
            rows.next().unwrap();
            write(&open(), 0);
            assert!(kept::<Goals>(&reading).is_none());
        }
        assert_eq!(ask(&reading), stored(&reading));
        drop(reading);
        let db = open();
        db.execute("DELETE FROM coordinators WHERE name LIKE '3/%'", [])
            .unwrap();
        assert_eq!(ask(&db), stored(&db));
        assert_eq!(ask(&db).len() as i64, (PAIRS - 1) * 2);
        {
            let _renumbering = Renumbering::begin();
            assert!(kept::<Goals>(&db).is_none());
            db.execute_batch("VACUUM").unwrap();
        }
        assert_eq!(ask(&db), stored(&db));
        assert!(kept::<Goals>(&Connection::open(&path).unwrap()).is_none());
    }
}
