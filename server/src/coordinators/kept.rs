//! The coordinator tables as their readers want them, kept in memory by `storage::kept_rows`, which
//! reads from the database only the rows written since the last look.

use std::{collections::HashMap, sync::Arc};

use rusqlite::Row;

use super::{
    records::{coordinator_from_row, thread_from_row, COORDINATOR_COLUMNS, THREAD_COLUMNS},
    work::{item_from_row, WorkItem},
    CoordinatorRecord, SessionKey, ThreadRecord,
};
use crate::storage::kept_rows::{FollowedTable, KeptTable, Rows, Store};

/// A thread and its `rowid`: threads started in the same millisecond keep the table's order.
pub(super) type Placed = (i64, Arc<ThreadRecord>);

/// Every thread, each list oldest first.
#[derive(Default)]
pub(super) struct KeptThreads {
    pub(super) open: Arc<Vec<Placed>>,
    pub(super) resolved: Arc<Vec<Placed>>,
    pub(super) by_key: HashMap<SessionKey, Arc<ThreadRecord>>,
    pub(super) by_coordinator: HashMap<SessionKey, Vec<Placed>>,
}

impl KeptTable for KeptThreads {
    type Row = ThreadRecord;
    const TABLE: FollowedTable = FollowedTable::CoordinatorThreads;
    const NAME: &'static str = "coordinator_threads";
    const COLUMNS: &'static str = THREAD_COLUMNS;

    fn store() -> &'static Store<Self> {
        static STORE: Store<KeptThreads> = Store::new();
        &STORE
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<ThreadRecord> {
        thread_from_row(row)
    }

    fn shape(rows: &Rows<ThreadRecord>, _before: Option<&Self>) -> Self {
        let mut placed: Vec<Placed> = rows
            .iter()
            .map(|(row, thread)| (*row, Arc::clone(thread)))
            .collect();
        placed.sort_by(|left, right| {
            (&left.1.created_at, left.0).cmp(&(&right.1.created_at, right.0))
        });
        let mut by_key = HashMap::with_capacity(placed.len());
        let mut by_coordinator: HashMap<SessionKey, Vec<Placed>> = HashMap::new();
        for (row, thread) in &placed {
            by_key.insert(
                (thread.project_id.clone(), thread.session_id.clone()),
                Arc::clone(thread),
            );
            by_coordinator
                .entry(thread.coordinator_key())
                .or_default()
                .push((*row, Arc::clone(thread)));
        }
        let (resolved, open) = placed
            .into_iter()
            .partition(|(_, thread)| thread.resolved_at.is_some());
        Self {
            open: Arc::new(open),
            resolved: Arc::new(resolved),
            by_key,
            by_coordinator,
        }
    }
}

/// One work item and the coordinator it belongs to.
#[derive(PartialEq)]
pub(super) struct KeptItem {
    coordinator: SessionKey,
    item: WorkItem,
}

/// Each coordinator's work items by number. A coordinator whose items did not change keeps the very
/// same list, which the panels compare by address (panel.rs `CachedRow`).
#[derive(Default)]
pub(super) struct KeptItems {
    pub(super) by_coordinator: HashMap<SessionKey, Arc<Vec<WorkItem>>>,
    rows: HashMap<SessionKey, Vec<Arc<KeptItem>>>,
}

impl KeptTable for KeptItems {
    type Row = KeptItem;
    const TABLE: FollowedTable = FollowedTable::CoordinatorWorkItems;
    const NAME: &'static str = "coordinator_work_items";
    const COLUMNS: &'static str = "*";

    fn store() -> &'static Store<Self> {
        static STORE: Store<KeptItems> = Store::new();
        &STORE
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<KeptItem> {
        Ok(KeptItem {
            coordinator: (
                row.get("coordinatorProjectId")?,
                row.get("coordinatorSessionId")?,
            ),
            item: item_from_row(row)?,
        })
    }

    fn shape(all: &Rows<KeptItem>, before: Option<&Self>) -> Self {
        let mut rows: HashMap<SessionKey, Vec<Arc<KeptItem>>> = HashMap::new();
        for row in all.values() {
            match rows.get_mut(&row.coordinator) {
                Some(items) => items.push(Arc::clone(row)),
                None => {
                    rows.insert(row.coordinator.clone(), vec![Arc::clone(row)]);
                }
            }
        }
        let mut by_coordinator = HashMap::with_capacity(rows.len());
        for (coordinator, items) in &mut rows {
            items.sort_by_key(|row| row.item.number);
            let same = before.and_then(|before| {
                let kept = before.rows.get(coordinator)?;
                let same = kept.len() == items.len()
                    && kept.iter().zip(&*items).all(|(a, b)| Arc::ptr_eq(a, b));
                same.then(|| before.by_coordinator.get(coordinator).cloned())?
            });
            let list = same
                .unwrap_or_else(|| Arc::new(items.iter().map(|row| row.item.clone()).collect()));
            by_coordinator.insert(coordinator.clone(), list);
        }
        Self {
            by_coordinator,
            rows,
        }
    }
}

/// Every coordinator, oldest first. Its notes are kept as stored: which of them still count
/// depends on the time they are read (`CoordinatorRecord::memory`).
#[derive(Default)]
pub(super) struct KeptCoordinators {
    all: Vec<(i64, Arc<KeptCoordinator>)>,
}

#[derive(PartialEq)]
pub(super) struct KeptCoordinator {
    record: CoordinatorRecord,
    memory: String,
}

impl KeptCoordinators {
    pub(super) fn list(&self) -> Vec<CoordinatorRecord> {
        self.all.iter().map(|(_, row)| row.now()).collect()
    }

    pub(super) fn get(&self, project_id: &str, session_id: &str) -> Option<CoordinatorRecord> {
        self.all
            .iter()
            .find(|(_, row)| {
                row.record.project_id == project_id && row.record.session_id == session_id
            })
            .map(|(_, row)| row.now())
    }
}

impl KeptCoordinator {
    fn now(&self) -> CoordinatorRecord {
        CoordinatorRecord {
            memory: super::records::parse_memory(&self.memory),
            ..self.record.clone()
        }
    }
}

impl KeptTable for KeptCoordinators {
    type Row = KeptCoordinator;
    const TABLE: FollowedTable = FollowedTable::Coordinators;
    const NAME: &'static str = "coordinators";
    const COLUMNS: &'static str = COORDINATOR_COLUMNS;

    fn store() -> &'static Store<Self> {
        static STORE: Store<KeptCoordinators> = Store::new();
        &STORE
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<KeptCoordinator> {
        Ok(KeptCoordinator {
            record: CoordinatorRecord {
                memory: Vec::new(),
                ..coordinator_from_row(row)?
            },
            memory: row.get("memoryJson")?,
        })
    }

    fn shape(rows: &Rows<KeptCoordinator>, _before: Option<&Self>) -> Self {
        let mut all: Vec<_> = rows
            .iter()
            .map(|(row, coordinator)| (*row, Arc::clone(coordinator)))
            .collect();
        all.sort_by(|left, right| {
            (&left.1.record.created_at, left.0).cmp(&(&right.1.record.created_at, right.0))
        });
        Self { all }
    }
}
