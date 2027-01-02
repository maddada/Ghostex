//! Writes that are on the disk before anything is answered.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! state.db runs with `synchronous=NORMAL` (storage/setup.rs), where a power cut can take back the
//! last commits. For the writes that decide which computer has the coordinator that would make two
//! of it: the key is out, and the computer that gave it away no longer knows.

use std::fs::File;
use std::path::Path;

use rusqlite::{Connection, Transaction, TransactionBehavior};

use super::{internal, Result};

/// `synchronous` as SQLite answers it.
const FULL: i64 = 2;

/// The connection syncs every commit while this lives. Connections are pooled, so it is put back.
struct FullSync<'a>(&'a Connection);

impl<'a> FullSync<'a> {
    fn begin(db: &'a Connection) -> Result<Self> {
        // SQLite ignores the change inside a transaction, without a word.
        if !db.is_autocommit() {
            return Err(internal("a write is already under way"));
        }
        let sync = Self(db);
        db.pragma_update(None, "synchronous", "FULL")
            .map_err(internal)?;
        // A plain fsync on a Mac stops at the drive's own memory.
        if cfg!(target_os = "macos") {
            db.pragma_update(None, "fullfsync", true)
                .map_err(internal)?;
        }
        let took: i64 = db
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .map_err(internal)?;
        if took != FULL {
            return Err(internal("the disk can't be waited for"));
        }
        Ok(sync)
    }
}

impl Drop for FullSync<'_> {
    fn drop(&mut self) {
        let _ = self.0.pragma_update(None, "synchronous", "NORMAL");
        if cfg!(target_os = "macos") {
            let _ = self.0.pragma_update(None, "fullfsync", false);
        }
    }
}

/// The transaction of [`write`], which alone makes one: a step of the move that takes it can't be
/// written any other way.
pub(super) struct Step<'a>(&'a Connection);

impl std::ops::Deref for Step<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.0
    }
}

/// Gives the write turn on. SQLite tells nobody when a transaction changed no row, and the others
/// would wait for it (coordinators/playbook/guide_reads.rs `in_write_transaction`).
struct TurnOver;

impl Drop for TurnOver {
    fn drop(&mut self) {
        crate::storage::release_fair_busy_turn();
    }
}

/// Runs `work` as one transaction that is on the disk when this returns. Nothing else writes
/// between what it reads and what it writes, and an error writes nothing.
pub(super) fn write<T>(db: &Connection, work: impl FnOnce(&Step<'_>) -> Result<T>) -> Result<T> {
    let sync = FullSync::begin(db)?;
    // Dropped after the transaction.
    let _turn_over = TurnOver;
    let transaction =
        Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(internal)?;
    let done = work(&Step(&transaction))?;
    transaction.commit().map_err(internal)?;
    drop(sync);
    Ok(done)
}

/// Writes a file and waits until the disk has it. Its folder still has to be synced
/// ([`sync_folder`]), or a power cut can leave the file without its name.
pub(super) fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes).map_err(internal)?;
    sync_file(path)
}

pub(super) fn sync_file(path: &Path) -> Result<()> {
    // Windows syncs only a file that is open for writing.
    File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
        .map_err(internal)
}

/// Windows keeps the names in a folder safe by itself, and can't open a folder like a file.
pub(super) fn sync_folder(path: &Path) -> Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    File::open(path)
        .and_then(|folder| folder.sync_all())
        .map_err(internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synchronous(db: &Connection) -> i64 {
        db.pragma_query_value(None, "synchronous", |row| row.get(0))
            .expect("synchronous")
    }

    #[test]
    fn a_write_waits_for_the_disk_and_puts_the_connection_back() {
        let folder = tempfile::tempdir().expect("folder");
        let db = Connection::open(folder.path().join("state.db")).expect("db");
        db.pragma_update(None, "journal_mode", "WAL").expect("wal");
        db.pragma_update(None, "synchronous", "NORMAL")
            .expect("normal");
        let during = write(&db, |db| {
            db.execute_batch("CREATE TABLE t (a)").map_err(internal)?;
            Ok(synchronous(db))
        });
        assert_eq!(during.expect("written"), FULL);
        assert_eq!(synchronous(&db), 1);

        let failed: Result<()> = write(&db, |db| {
            db.execute_batch("INSERT INTO t VALUES (1)")
                .map_err(internal)?;
            Err(internal("no"))
        });
        assert!(failed.is_err());
        assert_eq!(synchronous(&db), 1);
        let rows: i64 = db
            .query_row("SELECT COUNT(*) FROM t", [], |row| row.get(0))
            .expect("count");
        assert_eq!(rows, 0);
    }

    #[test]
    fn a_write_inside_another_one_is_refused() {
        let db = Connection::open_in_memory().expect("db");
        db.execute_batch("BEGIN").expect("begin");
        assert!(write(&db, |_| Ok(())).is_err());
    }
}
