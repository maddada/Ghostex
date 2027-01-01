//! Every coordinator thread for the panels, the open ones apart from the resolved ones.
//!
//! CDXC:Coordinators 2026-12-27 WHY: the panels show resolved threads too (the board's done list),
//! thousands of rows with the whole text of their reports. They come from memory now, with only the
//! written rows read again (`storage::kept_rows`). This replaces the 2026-11-10 cache that compared
//! the short columns of every resolved thread: any write to any thread made it read them all, 6 MB
//! each time on a long-used computer.
//! The threads are `Arc`s that the panel's row cache shares (panel.rs `CachedRow`), so their text is
//! in memory once.

use std::sync::Arc;

use rusqlite::Connection;

use super::kept::{KeptThreads, Placed};
use super::records::{sql_error, thread_from_row, THREAD_COLUMNS};
use super::ThreadRecord;
use crate::domain::DomainStateError;
use crate::storage::kept_rows::kept;

/// Every thread, oldest first, as `list_threads` returns them.
pub(crate) struct AllThreads {
    open: Arc<Vec<Placed>>,
    resolved: Arc<Vec<Placed>>,
}

impl AllThreads {
    pub(crate) fn is_empty(&self) -> bool {
        self.open.is_empty() && self.resolved.is_empty()
    }

    /// The resolved ones, oldest first.
    pub(crate) fn resolved(&self) -> impl Iterator<Item = &ThreadRecord> {
        self.resolved.iter().map(|(_, thread)| &**thread)
    }

    /// Open and resolved threads merged back into `createdAt` order.
    pub(crate) fn ordered(&self) -> Vec<&ThreadRecord> {
        self.ordered_shared()
            .into_iter()
            .map(|thread| &**thread)
            .collect()
    }

    /// `ordered`, as the shared records, for a cache that keeps them (panel.rs).
    pub(crate) fn ordered_shared(&self) -> Vec<&Arc<ThreadRecord>> {
        let mut merged = Vec::with_capacity(self.open.len() + self.resolved.len());
        let (mut open, mut resolved) =
            (self.open.iter().peekable(), self.resolved.iter().peekable());
        loop {
            let next = match (open.peek(), resolved.peek()) {
                (Some(left), Some(right))
                    if (&right.1.created_at, right.0) < (&left.1.created_at, left.0) =>
                {
                    resolved.next()
                }
                (Some(_), _) => open.next(),
                (None, Some(_)) => resolved.next(),
                (None, None) => break,
            };
            merged.extend(next.map(|(_, thread)| thread));
        }
        merged
    }
}

/// Every thread, as the database holds them now.
pub(crate) fn read_all_threads(db: &Connection) -> Result<AllThreads, DomainStateError> {
    if let Some(kept) = kept::<KeptThreads>(db) {
        return Ok(AllThreads {
            open: Arc::clone(&kept.open),
            resolved: Arc::clone(&kept.resolved),
        });
    }
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT rowid, {THREAD_COLUMNS} FROM coordinator_threads ORDER BY createdAt, rowid"
        ))
        .map_err(sql_error)?;
    let (resolved, open) = statement
        .query_map([], |row| Ok((row.get(0)?, Arc::new(thread_from_row(row)?))))
        .map_err(sql_error)?
        .collect::<Result<Vec<Placed>, _>>()
        .map_err(sql_error)?
        .into_iter()
        .partition(|(_, thread)| thread.is_resolved());
    Ok(AllThreads {
        open: Arc::new(open),
        resolved: Arc::new(resolved),
    })
}
