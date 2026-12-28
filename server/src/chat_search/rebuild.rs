//! Building the index again from the words it already holds, without reading a transcript: when an
//! update changed its form, and when many old messages were added after newer ones, so the rows
//! are numbered by time again (store.rs `create`).
//!
//! The new index is built in a file beside the old one, which keeps answering searches meanwhile,
//! and then takes its place. A stop on the way (gxserver quits, the disk is full) leaves the old
//! one as it was.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, types::ToSqlOutput, Connection};

use super::store::{self, IndexedWords};

/// Messages written per transaction, and the pause after it that leaves the disk to others.
const COMMIT_EVERY: usize = 1_000;
const PAUSE: Duration = Duration::from_millis(20);
/// Minimum headroom required beyond the existing DB size before starting a background rebuild.
const REBUILD_DISK_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;

fn new_file(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(format!(".{}.new", std::process::id()));
    PathBuf::from(name)
}

fn legacy_new_file(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".new");
    PathBuf::from(name)
}

#[cfg(unix)]
fn has_enough_disk_space(file: &Path, required_bytes: u64) -> bool {
    let Some(dir) = file.parent() else {
        return true;
    };
    let Ok(stat) = rustix::fs::statvfs(dir) else {
        return true;
    };
    stat.f_bavail.saturating_mul(stat.f_frsize) >= required_bytes
}

#[cfg(windows)]
fn has_enough_disk_space(file: &Path, required_bytes: u64) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let Some(dir) = file.parent() else {
        return true;
    };
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return true;
    }
    free >= required_bytes
}

#[cfg(not(any(unix, windows)))]
fn has_enough_disk_space(_file: &Path, _required_bytes: u64) -> bool {
    true
}

/// Deletes what a rebuild that was cut short left behind.
pub(super) fn remove_unfinished(file: &Path) {
    store::remove(&new_file(file));
    store::remove(&legacy_new_file(file));
}

/// Builds the new index from `old`, and syncs it to disk before returning so `swap` never holds
/// the reader lock across a throttled full-file fsync. Answers `false` when `stopping` ended it
/// or when free disk space is too low to safely write a second copy.
pub(super) fn build(
    file: &Path,
    old: &Connection,
    stopping: &mut dyn FnMut() -> bool,
) -> rusqlite::Result<bool> {
    remove_unfinished(file);
    let current_bytes = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    if !has_enough_disk_space(
        file,
        current_bytes.saturating_add(REBUILD_DISK_HEADROOM_BYTES),
    ) {
        return Ok(false);
    }
    let built = copy(&new_file(file), old, stopping);
    if !matches!(built, Ok(true)) {
        remove_unfinished(file);
    }
    built
}

/// Puts the built index in the place of the old one. No connection to either may be open: Windows
/// replaces no file that is. Leftover `-wal`/`-shm` files are removed only *after* `rename`
/// succeeds so a crash or failed rename never damages the existing database.
pub(super) fn swap(file: &Path) -> std::io::Result<()> {
    let new = new_file(file);
    std::fs::rename(&new, file)?;
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
    Ok(())
}

fn copy(
    new: &Path,
    old: &Connection,
    stopping: &mut dyn FnMut() -> bool,
) -> rusqlite::Result<bool> {
    let db = store::open_raw(new)?;
    // Nothing is lost if the computer stops now: the file only counts once it is finished, and
    // `swap` writes it out first.
    db.execute_batch(&format!(
        "PRAGMA synchronous = OFF; BEGIN; {}",
        store::TABLES
    ))?;
    copy_rows(
        old,
        &db,
        "SELECT id, path, agent, identity, readTo, boundary, size, mtimeMs, lastMessageAtMs FROM transcripts",
        "INSERT INTO transcripts (id, path, agent, identity, readTo, boundary, size, mtimeMs, lastMessageAtMs)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    copy_rows(
        old,
        &db,
        "SELECT projectId, sessionId, updatedAt, transcriptId FROM sessions",
        "INSERT INTO sessions (projectId, sessionId, updatedAt, transcriptId) VALUES (?1, ?2, ?3, ?4)",
    )?;
    let mut order: Vec<(i64, i64)> = old
        .prepare(
            // An agent that writes no times: its messages count as old as their file.
            "SELECT CASE WHEN m.atMs > 0 THEN m.atMs ELSE t.mtimeMs END, m.rowid
             FROM messages m JOIN transcripts t ON t.id = m.transcriptId",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    order.sort_unstable();
    let mut read = old.prepare(
        "SELECT transcriptId, messageId, role, atMs, text FROM messages WHERE rowid = ?1",
    )?;
    let mut words = IndexedWords::default();
    for (position, (_, old_rowid)) in order.iter().enumerate() {
        if position > 0 && position % COMMIT_EVERY == 0 {
            db.execute_batch("COMMIT")?;
            if stopping() {
                return Ok(false);
            }
            std::thread::sleep(PAUSE);
            db.execute_batch("BEGIN")?;
        }
        let rowid = position as i64 + 1;
        let mut rows = read.query([old_rowid])?;
        let Some(row) = rows.next()? else { continue };
        let text = row.get_ref(4)?.as_str().unwrap_or_default();
        db.prepare_cached(
            "INSERT INTO messages (rowid, transcriptId, messageId, role, atMs, text)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            rowid,
            ToSqlOutput::Borrowed(row.get_ref(0)?),
            ToSqlOutput::Borrowed(row.get_ref(1)?),
            ToSqlOutput::Borrowed(row.get_ref(2)?),
            ToSqlOutput::Borrowed(row.get_ref(3)?),
            text
        ])?;
        words.insert(&db, rowid, text)?;
    }
    db.execute_batch(store::INDEXES)?;
    db.execute_batch("COMMIT")?;
    store::set_ready(&db)?;
    let _ = db.execute_batch("PRAGMA optimize;");
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    db.close().map_err(|(_, error)| error)?;
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", new.display()));
    }
    // Sync outside `while_no_search_reads` so foreground searches never block on a background
    // `PRIO_DARWIN_BG` fsync of a 100+ MiB file.
    if let Ok(file) = std::fs::File::options().read(true).write(true).open(new) {
        let _ = file.sync_all();
    }
    Ok(true)
}

fn copy_rows(
    from: &Connection,
    to: &Connection,
    select: &str,
    insert: &str,
) -> rusqlite::Result<()> {
    let mut select = from.prepare(select)?;
    let mut insert = to.prepare(insert)?;
    let columns = select.column_count();
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        for column in 0..columns {
            insert.raw_bind_parameter(column + 1, ToSqlOutput::Borrowed(row.get_ref(column)?))?;
        }
        insert.raw_execute()?;
    }
    Ok(())
}
