//! Pre-switch data backup and disk space helpers for downgrading (W1559).
//!
//! Backs up the user's SQLite databases (`state.db` and `client-storage.sqlite3`, consistently
//! snapshotted via SQLite `VACUUM INTO` whether `gxserver` is running or down) and settings/state
//! JSON files into `<data_dir>/downgrade-backups/<timestamp>-<from>-to-<to>/` BEFORE any swap
//! starts. Nothing in the user's data is ever deleted, and previous backups stay untouched.

#![allow(dead_code)] // Wired progressively across downgrade modules.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ghostex_paths::GhostexPaths;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::downgrade::DowngradeError;

/// Safety margin kept free beyond the backup, download, and staged copy.
pub(crate) const SPACE_MARGIN_BYTES: u64 = 128 * 1024 * 1024;
/// How long an auto-restarting downgrade pauses after `DataCopied { damaged: true }` so the user
/// can read the notice and still click Cancel before `PreparingInstall` begins.
pub(crate) const DAMAGED_NOTICE_PAUSE: Duration = Duration::from_secs(8);
/// Poll cadence while waiting during `DAMAGED_NOTICE_PAUSE`.
const DAMAGED_NOTICE_POLL: Duration = Duration::from_millis(100);
/// Subdirectory under `data_dir` where pre-downgrade backups are kept.
const BACKUPS_DIR: &str = "downgrade-backups";
/// Cap for individual config/state JSON files copied into the backup.
const MAX_SINGLE_CONFIG_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Result of a verified pre-downgrade data backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DataBackup {
    pub(crate) path: PathBuf,
    /// Relative paths of any SQLite databases whose SQLite open/check failed and that were
    /// therefore preserved as exact byte-for-byte raw copies (`.db`, `-wal`, `-shm`) with the
    /// server stopped. Empty on a healthy backup.
    pub(crate) damaged: Vec<String>,
}

/// Pauses for `duration`, checking `cancel` every 100 ms so the user can read the damaged-database
/// notice and still cancel before `PreparingInstall`. No-op when `duration` is zero.
pub(crate) fn wait_damaged_notice_cancellable(
    cancel: &AtomicBool,
    duration: Duration,
) -> Result<(), DowngradeError> {
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    if duration.is_zero() {
        return Ok(());
    }
    let deadline = Instant::now() + duration;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Ok(());
        };
        if remaining.is_zero() {
            return Ok(());
        }
        std::thread::sleep(remaining.min(DAMAGED_NOTICE_POLL));
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupManifest {
    from_version: String,
    to_version: String,
    created_at_ms: i64,
    files: Vec<BackupFileRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing_optional_files: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    damaged: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    damaged_details: Vec<DamagedDatabaseRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DamagedDatabaseRecord {
    relative_path: String,
    reason: String,
}

struct SqliteBackupEntry {
    source: PathBuf,
    rel: String,
    required: bool,
    stop_server_before_raw_copy: bool,
    count_tables: &'static [&'static str],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupFileRecord {
    relative_path: String,
    bytes: u64,
    sha256: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    damaged: bool,
}

/// Free bytes available to this user on the filesystem holding `path` (or its nearest existing
/// ancestor).
pub(crate) fn free_bytes_at(path: &Path) -> Option<u64> {
    let existing = nearest_existing_ancestor(path)?;
    free_bytes_existing(&existing)
}

fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut current = Some(path);
    while let Some(candidate) = current {
        if candidate.exists() {
            return Some(candidate.to_path_buf());
        }
        current = candidate.parent();
    }
    None
}

#[cfg(unix)]
fn free_bytes_existing(directory: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt as _;
    let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `stats` is a zeroed `statvfs` filled by the kernel.
    (unsafe { libc::statvfs(path.as_ptr(), &mut stats) } == 0)
        .then(|| (stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(windows)]
fn free_bytes_existing(directory: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt as _;
    let wide: Vec<u16> = directory
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available: u64 = 0;
    // SAFETY: `wide` is NUL-terminated UTF-16 and `available` is a valid out pointer.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(not(any(unix, windows)))]
fn free_bytes_existing(_directory: &Path) -> Option<u64> {
    None
}

/// Recursive regular-file size sum (does not follow symlinks).
pub(crate) fn directory_bytes(directory: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(directory) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => directory_bytes(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |meta| meta.len()),
            _ => 0,
        })
        .sum()
}

/// Estimates bytes needed to back up the user's databases and settings/state files for the current
/// Ghostex profile.
pub(crate) fn estimate_backup_bytes() -> u64 {
    let paths = crate::shared_settings::ghostex_storage_paths();
    estimate_backup_bytes_for_paths(paths)
}

pub(crate) fn estimate_backup_bytes_for_paths(paths: &GhostexPaths) -> u64 {
    let mut total = 0u64;
    for db in sqlite_databases(paths) {
        total = total.saturating_add(sqlite_size_with_wal(&db));
    }
    for (source, _) in config_and_state_files(paths) {
        total = total.saturating_add(file_len(&source));
    }
    // Small cushion for manifest + SQLite page alignment.
    total.saturating_add(4 * 1024 * 1024)
}

/// Creates a verified, non-destructive backup of the current profile's databases and settings/state
/// files before switching versions.
pub(crate) fn create_data_backup(
    from_version: &str,
    to_version: &str,
    cancel: &AtomicBool,
) -> Result<DataBackup, DowngradeError> {
    let paths = crate::shared_settings::ghostex_storage_paths();
    let target = to_version.to_string();
    create_data_backup_for_paths_with_server_stop(paths, from_version, to_version, cancel, || {
        stop_local_gxserver_for_backup(&target)
    })
}

pub(crate) fn create_data_backup_for_paths(
    paths: &GhostexPaths,
    from_version: &str,
    to_version: &str,
    cancel: &AtomicBool,
) -> Result<DataBackup, DowngradeError> {
    create_data_backup_for_paths_with_server_stop(
        paths,
        from_version,
        to_version,
        cancel,
        || Ok(()),
    )
}

pub(crate) fn create_data_backup_for_paths_with_server_stop<F>(
    paths: &GhostexPaths,
    from_version: &str,
    to_version: &str,
    cancel: &AtomicBool,
    mut stop_server: F,
) -> Result<DataBackup, DowngradeError>
where
    F: FnMut() -> Result<(), String>,
{
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    let backup_root = paths.data_dir.join(BACKUPS_DIR);
    let estimated = estimate_backup_bytes_for_paths(paths);
    let required = estimated.saturating_add(SPACE_MARGIN_BYTES);
    if let Some(available) = free_bytes_at(&backup_root)
        && available < required
    {
        return Err(DowngradeError::DiskFull {
            required_bytes: required,
            available_bytes: available,
            path: backup_root,
        });
    }
    if fs::symlink_metadata(&backup_root).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(DowngradeError::BackupFailed {
            detail:
                "Could not create backup directory because downgrade-backups is a symbolic link."
                    .to_string(),
        });
    }
    fs::create_dir_all(&backup_root).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not create backup directory: {error}"),
    })?;
    restrict_dir_owner_only(&backup_root);

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64);
    let stamp = format_backup_timestamp(now_ms);
    let folder_name = format!(
        "{stamp}-from-{}-to-{}",
        sanitize_version_segment(from_version),
        sanitize_version_segment(to_version),
    );
    let final_dir = unique_backup_dir(&backup_root, &folder_name);
    let partial_dir = final_dir.with_extension("partial");
    if partial_dir.exists() {
        let _ = fs::remove_dir_all(&partial_dir);
    }
    fs::create_dir_all(&partial_dir).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not create backup staging directory: {error}"),
    })?;
    restrict_dir_owner_only(&partial_dir);

    let result = populate_backup(
        &partial_dir,
        paths,
        from_version,
        to_version,
        now_ms,
        cancel,
        &mut stop_server,
    );
    match result {
        Ok(damaged) => {
            fs::rename(&partial_dir, &final_dir).map_err(|error| {
                let _ = fs::remove_dir_all(&partial_dir);
                DowngradeError::BackupFailed {
                    detail: format!("Could not finalize backup directory: {error}"),
                }
            })?;
            Ok(DataBackup {
                path: final_dir,
                damaged,
            })
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&partial_dir);
            Err(error)
        }
    }
}

fn populate_backup<F>(
    stage: &Path,
    paths: &GhostexPaths,
    from_version: &str,
    to_version: &str,
    now_ms: i64,
    cancel: &AtomicBool,
    stop_server: &mut F,
) -> Result<Vec<String>, DowngradeError>
where
    F: FnMut() -> Result<(), String>,
{
    let mut records = Vec::new();
    let mut missing_optional_files = Vec::new();
    let mut damaged = Vec::new();
    let mut damaged_details = Vec::new();

    for entry in sqlite_database_entries(paths) {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        if !is_regular_non_symlink_file(&entry.source) {
            if entry.required {
                return Err(DowngradeError::BackupFailed {
                    detail: format!(
                        "Could not back up Ghostex's main database because {} was not found. Downgrade stopped before changing anything.",
                        entry.rel
                    ),
                });
            }
            missing_optional_files.push(entry.rel);
            continue;
        }
        let dest = stage.join(&entry.rel);
        if let Some(parent) = dest.parent() {
            create_owner_only_dirs(stage, parent)?;
        }
        if let Some(reason) =
            snapshot_sqlite_or_raw_damaged(&entry, &dest, &mut records, stop_server)?
        {
            damaged.push(entry.rel.clone());
            damaged_details.push(DamagedDatabaseRecord {
                relative_path: entry.rel,
                reason,
            });
        }
    }

    for (source, rel) in config_and_state_files(paths) {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        if !is_regular_non_symlink_file(&source) {
            continue;
        }
        let dest = stage.join(&rel);
        if let Some(parent) = dest.parent() {
            create_owner_only_dirs(stage, parent)?;
        }
        copy_with_record(&source, &dest, &rel, false, &mut records)?;
    }

    let manifest = BackupManifest {
        from_version: from_version.to_string(),
        to_version: to_version.to_string(),
        created_at_ms: now_ms,
        files: records,
        missing_optional_files,
        damaged: damaged.clone(),
        damaged_details,
    };
    let manifest_bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|error| DowngradeError::BackupFailed {
            detail: format!("Could not encode backup manifest: {error}"),
        })?;
    let manifest_path = stage.join("backup-manifest.json");
    fs::write(&manifest_path, manifest_bytes).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not write backup manifest: {error}"),
    })?;
    restrict_file_owner_only(&manifest_path);
    Ok(damaged)
}

/// Backs up a SQLite database in two steps:
/// 1. Normal copy via SQLite `VACUUM INTO` (retried once on transient contention), verified by
///    opening the copy, running `PRAGMA quick_check`, and comparing schema tables and durable row
///    counts against the source.
/// 2. Only if the source database itself is actually damaged (`SQLITE_CORRUPT`, `SQLITE_NOTADB`,
///    0-byte file, or failing `PRAGMA quick_check` on the source): puts running Native chats to
///    sleep and stops local `gxserver` (for `state.db`), copies the raw `.db`, `-wal`, and `-shm`
///    files as they are, compares every copied file byte for byte with its original, marks the
///    copy as damaged, and returns `Ok(Some(reason))` so the downgrade can still proceed.
/// 3. Any other error that fails twice (busy, permission denied, I/O failure) or any raw-copy
///    failure / byte-for-byte mismatch stops before changing anything with `BackupFailed` (or
///    `DiskFull`).
fn snapshot_sqlite_or_raw_damaged<F>(
    entry: &SqliteBackupEntry,
    dest: &Path,
    records: &mut Vec<BackupFileRecord>,
    stop_server: &mut F,
) -> Result<Option<String>, DowngradeError>
where
    F: FnMut() -> Result<(), String>,
{
    let mut last_err = String::new();
    for attempt in 0..2 {
        let _ = fs::remove_file(dest);
        match vacuum_into_and_verify(&entry.source, dest, entry.count_tables) {
            Ok(()) => {
                restrict_file_owner_only(dest);
                let (bytes, sha256) =
                    hash_file(dest).map_err(|error| DowngradeError::BackupFailed {
                        detail: format!(
                            "Could not verify backed up database {}: {error}",
                            entry.rel
                        ),
                    })?;
                records.push(BackupFileRecord {
                    relative_path: entry.rel.clone(),
                    bytes,
                    sha256,
                    damaged: false,
                });
                return Ok(None);
            }
            Err(vacuum_err) if is_sqlite_disk_full(&vacuum_err) => {
                let _ = fs::remove_file(dest);
                return Err(DowngradeError::DiskFull {
                    required_bytes: sqlite_size_with_wal(&entry.source),
                    available_bytes: free_bytes_at(dest).unwrap_or(0),
                    path: dest.to_path_buf(),
                });
            }
            Err(vacuum_err) => {
                let _ = fs::remove_file(dest);
                last_err = vacuum_err;
                if is_source_database_damaged(&entry.source).is_some() {
                    break;
                }
                if attempt == 0 {
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }

    // Only classify as damaged when the SOURCE database itself fails SQLite open / quick_check
    // (SQLITE_CORRUPT, SQLITE_NOTADB, empty file, or quick_check != ok). Transient busy / I/O
    // errors on a healthy database must fail with BackupFailed, never falsely claim damage.
    let Some(damage_reason) = is_source_database_damaged(&entry.source) else {
        return Err(DowngradeError::BackupFailed {
            detail: format!("Could not back up database {}: {last_err}", entry.rel),
        });
    };

    // Damaged database fallback: never lock the user out of downgrading. Stop the local server
    // first (after sleeping running Native chats) so the raw files stay still while we copy and
    // verify them byte for byte.
    let _ = fs::remove_file(dest);
    if entry.stop_server_before_raw_copy {
        stop_server().map_err(|detail| DowngradeError::BackupFailed {
            detail: format!(
                "Could not stop Ghostex's background server before copying damaged database ({}): {detail}",
                entry.rel
            ),
        })?;
    }

    raw_copy_and_compare_exact(&entry.source, dest, &entry.rel, records)?;
    for suffix in ["-wal", "-shm"] {
        let sidecar = append_suffix(&entry.source, suffix);
        if is_regular_non_symlink_file(&sidecar) {
            let sidecar_dest = append_suffix(dest, suffix);
            let sidecar_rel = format!("{}{suffix}", entry.rel);
            raw_copy_and_compare_exact(&sidecar, &sidecar_dest, &sidecar_rel, records)?;
        }
    }
    Ok(Some(damage_reason))
}

/// Checks whether the source database itself is damaged (`SQLITE_CORRUPT`, `SQLITE_NOTADB`, empty
/// 0-byte file, or failing `PRAGMA quick_check`). Returns `Some(reason)` ONLY when the source is
/// genuinely damaged; returns `None` if the source is healthy or only temporarily busy/unreadable
/// for OS reasons.
fn is_source_database_damaged(source: &Path) -> Option<String> {
    let meta = fs::metadata(source).ok()?;
    if meta.len() == 0 {
        return Some("database file is empty (0 bytes)".to_string());
    }
    let probe = |flags: OpenFlags, query_only: bool| -> Result<(), rusqlite::Error> {
        let conn = Connection::open_with_flags(source, flags)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        if query_only {
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
        }
        let integrity: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if !integrity.eq_ignore_ascii_case("ok") {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::DatabaseCorrupt,
                    extended_code: rusqlite::ffi::SQLITE_CORRUPT,
                },
                Some(format!("PRAGMA quick_check: {integrity}")),
            ));
        }
        Ok(())
    };
    let result = probe(
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        false,
    )
    .or_else(|_| {
        probe(
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            true,
        )
    });
    match result {
        Ok(()) => None,
        Err(err) if is_sqlite_corruption_error(&err) => Some(err.to_string()),
        Err(_) => None,
    }
}

fn is_sqlite_corruption_error(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
    )
}

fn raw_copy_and_compare_exact(
    source: &Path,
    dest: &Path,
    rel: &str,
    records: &mut Vec<BackupFileRecord>,
) -> Result<(), DowngradeError> {
    copy_with_record(source, dest, rel, true, records)?;
    match files_equal_byte_for_byte(source, dest) {
        Ok(true) => Ok(()),
        Ok(false) => {
            let _ = fs::remove_file(dest);
            Err(DowngradeError::BackupFailed {
                detail: format!(
                    "The raw copy of {rel} did not match the original byte for byte; downgrade stopped before changing anything."
                ),
            })
        }
        Err(error) => {
            let _ = fs::remove_file(dest);
            Err(DowngradeError::BackupFailed {
                detail: format!(
                    "Could not compare the raw copy of {rel} with the original: {error}"
                ),
            })
        }
    }
}

fn files_equal_byte_for_byte(a: &Path, b: &Path) -> std::io::Result<bool> {
    let meta_a = fs::metadata(a)?;
    let meta_b = fs::metadata(b)?;
    if meta_a.len() != meta_b.len() {
        return Ok(false);
    }
    let mut fa = File::open(a)?;
    let mut fb = File::open(b)?;
    let mut buf_a = vec![0u8; 64 * 1024];
    let mut buf_b = vec![0u8; 64 * 1024];
    loop {
        let na = read_full_or_eof(&mut fa, &mut buf_a)?;
        let nb = read_full_or_eof(&mut fb, &mut buf_b)?;
        if na != nb || buf_a[..na] != buf_b[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_full_or_eof(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0usize;
    while filled < buf.len() {
        let read = file.read(&mut buf[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    Ok(filled)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SqliteCounts {
    tables: Vec<String>,
    rows: BTreeMap<String, i64>,
}

fn vacuum_into_and_verify(source: &Path, dest: &Path, count_tables: &[&str]) -> Result<(), String> {
    let before = read_sqlite_counts(source, count_tables)?;
    let dest_str = dest
        .to_str()
        .ok_or_else(|| "Backup path is not valid UTF-8.".to_string())?;
    let try_open = |flags: OpenFlags, query_only: bool| -> Result<(), String> {
        let conn = Connection::open_with_flags(source, flags).map_err(|e| e.to_string())?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        if query_only {
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
        }
        conn.execute("VACUUM INTO ?1", [dest_str])
            .map_err(|e| e.to_string())?;
        Ok(())
    };
    if let Err(ro_err) = try_open(
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        false,
    ) {
        let _ = fs::remove_file(dest);
        try_open(
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            true,
        )
        .map_err(|rw_err| format!("ro: {ro_err}; rw: {rw_err}"))?;
    }
    let copied = verify_sqlite_backup_and_counts(dest, count_tables)?;
    let after = read_sqlite_counts(source, count_tables).unwrap_or_else(|_| before.clone());

    if copied.tables != before.tables && copied.tables != after.tables {
        return Err(format!(
            "backup table list ({}) did not match source ({})",
            copied.tables.len(),
            before.tables.len()
        ));
    }
    for (table, &copied_count) in &copied.rows {
        let lo = before
            .rows
            .get(table)
            .copied()
            .unwrap_or(copied_count)
            .min(after.rows.get(table).copied().unwrap_or(copied_count));
        let hi = before
            .rows
            .get(table)
            .copied()
            .unwrap_or(copied_count)
            .max(after.rows.get(table).copied().unwrap_or(copied_count));
        if copied_count < lo || copied_count > hi {
            return Err(format!(
                "backup count for table '{table}' ({copied_count}) was outside live range [{lo}..={hi}]"
            ));
        }
    }
    Ok(())
}

fn read_sqlite_counts(path: &Path, count_tables: &[&str]) -> Result<SqliteCounts, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        return Err("database file is empty".to_string());
    }
    let read_with = |flags: OpenFlags, query_only: bool| -> Result<SqliteCounts, String> {
        let conn = Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        if query_only {
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
        }
        collect_sqlite_counts(&conn, count_tables)
    };
    if let Ok(counts) = read_with(
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        false,
    ) {
        return Ok(counts);
    }
    read_with(
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        true,
    )
}

fn verify_sqlite_backup_and_counts(
    dest: &Path,
    count_tables: &[&str],
) -> Result<SqliteCounts, String> {
    let meta = fs::metadata(dest).map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        return Err("backup database file is empty".to_string());
    }
    let check = Connection::open_with_flags(
        dest,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    let integrity: String = check
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(format!("backup quick_check failed: {integrity}"));
    }
    collect_sqlite_counts(&check, count_tables)
}

fn collect_sqlite_counts(conn: &Connection, count_tables: &[&str]) -> Result<SqliteCounts, String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .map_err(|e| e.to_string())?;
    let tables: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut rows = BTreeMap::new();
    for &table in count_tables {
        if tables.iter().any(|name| name == table) {
            let count: i64 = conn
                .query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })
                .map_err(|e| e.to_string())?;
            rows.insert(table.to_string(), count);
        }
    }
    Ok(SqliteCounts { tables, rows })
}

fn stop_local_gxserver_for_backup(to_version: &str) -> Result<(), String> {
    use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::{
        gpui_gxserver_rpc_result, gpui_local_gxserver_health_pid,
        gpui_terminate_local_gxserver_process, gpui_wait_for_local_gxserver_process_exit,
    };
    let Some(pid) = gpui_local_gxserver_health_pid() else {
        return Ok(());
    };
    // Put running Native chats to sleep BEFORE stopping gxserver so pre-15.1 targets do not
    // inherit live 15.1 acp-hosts once gxserver is down.
    super::downgrade::sleep_running_native_chats_best_effort(to_version);
    let _ = gpui_gxserver_rpc_result(
        "/api/control/stop",
        &serde_json::json!({}),
        Duration::from_secs(5),
    );
    if gpui_wait_for_local_gxserver_process_exit(Some(pid), Duration::from_secs(5)).is_ok() {
        return Ok(());
    }
    gpui_terminate_local_gxserver_process(pid)?;
    gpui_wait_for_local_gxserver_process_exit(Some(pid), Duration::from_secs(5))
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn is_sqlite_disk_full(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("disk is full") || lower.contains("no space left")
}

fn create_owner_only_dirs(stage_root: &Path, target_dir: &Path) -> Result<(), DowngradeError> {
    fs::create_dir_all(target_dir).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not create backup subfolder: {error}"),
    })?;
    let mut current = Some(target_dir);
    while let Some(dir) = current {
        restrict_dir_owner_only(dir);
        if dir == stage_root {
            break;
        }
        current = dir.parent();
    }
    Ok(())
}

fn copy_with_record(
    source: &Path,
    dest: &Path,
    rel: &str,
    damaged: bool,
    records: &mut Vec<BackupFileRecord>,
) -> Result<(), DowngradeError> {
    fs::copy(source, dest).map_err(|error| {
        if is_disk_full(&error) {
            DowngradeError::DiskFull {
                required_bytes: file_len(source),
                available_bytes: free_bytes_at(dest).unwrap_or(0),
                path: dest.to_path_buf(),
            }
        } else {
            DowngradeError::BackupFailed {
                detail: format!("Could not back up {rel}: {error}"),
            }
        }
    })?;
    restrict_file_owner_only(dest);
    let (bytes, sha256) = hash_file(dest).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not hash backed up {rel}: {error}"),
    })?;
    records.push(BackupFileRecord {
        relative_path: rel.to_string(),
        bytes,
        sha256,
        damaged,
    });
    Ok(())
}

fn sqlite_databases(paths: &GhostexPaths) -> Vec<PathBuf> {
    sqlite_database_entries(paths)
        .into_iter()
        .map(|entry| entry.source)
        .collect()
}

fn sqlite_database_entries(paths: &GhostexPaths) -> Vec<SqliteBackupEntry> {
    vec![
        SqliteBackupEntry {
            source: paths.gxserver_state_dir().join("state.db"),
            rel: "state/gxserver/state.db".to_string(),
            required: true,
            stop_server_before_raw_copy: true,
            // Compare durable entity tables (not transient queue rows that can appear and drain
            // between `before` and `after` on a live server).
            count_tables: &["projects", "sessions"],
        },
        SqliteBackupEntry {
            source: paths.state_dir.join("client-storage.sqlite3"),
            rel: "state/client-storage.sqlite3".to_string(),
            required: false,
            stop_server_before_raw_copy: false,
            count_tables: &["records"],
        },
    ]
}

fn config_and_state_files(paths: &GhostexPaths) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    collect_shallow_regular_files(&paths.config_dir, "config", None, &mut files);
    collect_shallow_regular_files(&paths.state_dir, "state", Some("json"), &mut files);

    let gxserver_config = paths.gxserver_config_dir().join("config.json");
    if gxserver_config.is_file() {
        files.push((gxserver_config, "config/gxserver/config.json".to_string()));
    }

    let gxserver_state = paths.gxserver_state_dir();
    let identity = gxserver_state.join("identity.json");
    if identity.is_file() {
        files.push((identity, "state/gxserver/identity.json".to_string()));
    }
    collect_shallow_regular_files(
        &gxserver_state.join("auth"),
        "state/gxserver/auth",
        None,
        &mut files,
    );
    collect_shallow_regular_files(
        &gxserver_state.join("pairing"),
        "state/gxserver/pairing",
        None,
        &mut files,
    );
    collect_shallow_regular_files(
        &gxserver_state.join("tailcat"),
        "state/gxserver/tailcat",
        None,
        &mut files,
    );
    files
}

fn collect_shallow_regular_files(
    dir: &Path,
    prefix: &str,
    required_ext: Option<&str>,
    out: &mut Vec<(PathBuf, String)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) == Some("lock") {
            continue;
        }
        if let Some(ext) = required_ext
            && path.extension().and_then(|value| value.to_str()) != Some(ext)
        {
            continue;
        }
        let len = entry.metadata().map_or(0, |meta| meta.len());
        if len > MAX_SINGLE_CONFIG_FILE_BYTES {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            out.push((path, format!("{prefix}/{name}")));
        }
    }
}

fn sqlite_size_with_wal(db: &Path) -> u64 {
    file_len(db)
        .saturating_add(file_len(&append_suffix(db, "-wal")))
        .saturating_add(file_len(&append_suffix(db, "-shm")))
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn hash_file(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((total, hex::encode(hasher.finalize())))
}

fn sanitize_version_segment(version: &str) -> String {
    let clean: String = version
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        .collect();
    if clean.is_empty() {
        "unknown".to_string()
    } else {
        clean
    }
}

fn format_backup_timestamp(now_ms: i64) -> String {
    let secs = (now_ms / 1000).max(0);
    format!("{secs}")
}

fn unique_backup_dir(root: &Path, base_name: &str) -> PathBuf {
    let first = root.join(base_name);
    if !first.exists() {
        return first;
    }
    for n in 2..=1000 {
        let candidate = root.join(format!("{base_name}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    root.join(format!("{base_name}-{}", std::process::id()))
}

fn is_disk_full(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ENOSPC)
    }
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(112 | 39))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = error;
        false
    }
}

#[cfg(unix)]
fn restrict_dir_owner_only(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn restrict_dir_owner_only(_path: &Path) {}

#[cfg(unix)]
fn restrict_file_owner_only(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_file_owner_only(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn explicit_test_paths(tag: &str) -> (PathBuf, GhostexPaths) {
        let root = std::env::temp_dir().join(format!(
            "ghostex-backup-test-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = fs::remove_dir_all(&root);
        let paths = GhostexPaths::for_explicit_home(root.clone());
        (root, paths)
    }

    #[test]
    fn backup_snapshots_live_wal_sqlite_and_preserves_private_permissions() {
        let (root, paths) = explicit_test_paths("live-wal");
        fs::create_dir_all(paths.gxserver_state_dir().join("auth")).unwrap();
        fs::create_dir_all(paths.gxserver_state_dir().join("pairing")).unwrap();
        fs::create_dir_all(paths.gxserver_state_dir().join("tailcat")).unwrap();
        fs::create_dir_all(paths.gxserver_config_dir()).unwrap();
        fs::create_dir_all(&paths.config_dir).unwrap();
        fs::create_dir_all(&paths.state_dir).unwrap();

        // Create open WAL-mode databases at the exact GhostexPaths locations (`state_dir`).
        let db_path = paths.gxserver_state_dir().join("state.db");
        let live_conn = Connection::open(&db_path).unwrap();
        live_conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE chats (id TEXT PRIMARY KEY, body TEXT NOT NULL);
                 INSERT INTO chats VALUES ('c1', 'hello from wal');",
            )
            .unwrap();
        let client_db_path = paths.state_dir.join("client-storage.sqlite3");
        let client_conn = Connection::open(&client_db_path).unwrap();
        client_conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE records (k TEXT PRIMARY KEY, v TEXT NOT NULL);
                 INSERT INTO records VALUES ('k1', 'v1');",
            )
            .unwrap();

        // Private auth/pairing/tailcat files + gxserver identity/config + app config/state.
        let sec_file = paths.gxserver_state_dir().join("auth/security.json");
        fs::write(&sec_file, r#"{"ownerKeys":[]}"#).unwrap();
        restrict_file_owner_only(&sec_file);
        let pair_file = paths.gxserver_state_dir().join("pairing/computer-ssh-key");
        fs::write(&pair_file, "PRIVATE-KEY").unwrap();
        restrict_file_owner_only(&pair_file);
        let tc_file = paths.gxserver_state_dir().join("tailcat/node.key");
        fs::write(&tc_file, "TAILCAT-KEY").unwrap();
        restrict_file_owner_only(&tc_file);
        fs::write(
            paths.gxserver_state_dir().join("identity.json"),
            r#"{"serverId":"S01"}"#,
        )
        .unwrap();
        fs::write(
            paths.gxserver_config_dir().join("config.json"),
            r#"{"port":58744}"#,
        )
        .unwrap();
        fs::write(
            paths.config_dir.join("native-sidebar-settings.json"),
            r#"{"theme":"dark"}"#,
        )
        .unwrap();
        fs::write(
            paths.config_dir.join("native-sidebar-settings.json.lock"),
            "",
        )
        .unwrap();
        fs::write(
            paths.state_dir.join("go-back.json"),
            r#"{"version":"15.1.0"}"#,
        )
        .unwrap();

        // Size estimate counts both real SQLite DBs + WALs.
        let expected_db_bytes =
            sqlite_size_with_wal(&db_path) + sqlite_size_with_wal(&client_db_path);
        assert!(expected_db_bytes > 0);
        assert!(estimate_backup_bytes_for_paths(&paths) >= expected_db_bytes);

        let cancel = AtomicBool::new(false);
        let mut stop_calls = 0usize;
        let backup = create_data_backup_for_paths_with_server_stop(
            &paths,
            "15.1.0",
            "15.0.2",
            &cancel,
            || {
                stop_calls += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(stop_calls, 0, "healthy backup must not stop gxserver");
        assert!(backup.damaged.is_empty());
        let backup_dir = backup.path;

        // Original files stay untouched.
        assert!(db_path.is_file());
        assert!(client_db_path.is_file());
        assert!(sec_file.is_file());

        // Both SQLite snapshots open and contain the WAL rows while live connections stay open.
        let snap_db = backup_dir.join("state/gxserver/state.db");
        let snap_conn = Connection::open(&snap_db).unwrap();
        let body: String = snap_conn
            .query_row("SELECT body FROM chats WHERE id = 'c1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(body, "hello from wal");

        let snap_client = backup_dir.join("state/client-storage.sqlite3");
        let snap_client_conn = Connection::open(&snap_client).unwrap();
        let val: String = snap_client_conn
            .query_row("SELECT v FROM records WHERE k = 'k1'", [], |row| row.get(0))
            .unwrap();
        assert_eq!(val, "v1");

        assert!(backup_dir.join("state/gxserver/identity.json").is_file());
        assert!(backup_dir.join("config/gxserver/config.json").is_file());
        assert!(
            backup_dir
                .join("state/gxserver/pairing/computer-ssh-key")
                .is_file()
        );
        assert!(backup_dir.join("state/gxserver/tailcat/node.key").is_file());
        assert!(
            !backup_dir
                .join("config/native-sidebar-settings.json.lock")
                .exists()
        );

        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(backup_dir.join("backup-manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["fromVersion"], "15.1.0");
        assert_eq!(manifest["toVersion"], "15.0.2");
        assert!(manifest.get("missingOptionalFiles").is_none());
        assert!(manifest.get("damaged").is_none());
        assert!(manifest["files"].as_array().unwrap().len() >= 9);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for dir in [
                backup_dir.as_path(),
                &backup_dir.join("state/gxserver"),
                &backup_dir.join("state/gxserver/auth"),
            ] {
                let mode = fs::metadata(dir).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "dir {dir:?} must be owner-only");
            }
            for file in [
                backup_dir.join("state/gxserver/state.db"),
                backup_dir.join("state/client-storage.sqlite3"),
                backup_dir.join("state/gxserver/auth/security.json"),
                backup_dir.join("state/gxserver/pairing/computer-ssh-key"),
                backup_dir.join("state/gxserver/tailcat/node.key"),
            ] {
                let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "file {file:?} must be owner-only");
            }
        }

        // Cancelled backup returns Cancelled and leaves no partial directory behind.
        cancel.store(true, Ordering::Release);
        assert_eq!(
            create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel),
            Err(DowngradeError::Cancelled)
        );
        let partials: Vec<_> = fs::read_dir(paths.data_dir.join(BACKUPS_DIR))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".partial"))
            .collect();
        assert!(partials.is_empty());

        drop(client_conn);
        drop(live_conn);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_fails_when_main_state_db_is_missing() {
        let (root, paths) = explicit_test_paths("missing-db");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        fs::create_dir_all(&paths.config_dir).unwrap();
        let cancel = AtomicBool::new(false);
        let err = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel).unwrap_err();
        match err {
            DowngradeError::BackupFailed { detail } => {
                assert!(detail.contains("state.db"), "unexpected detail: {detail}");
            }
            other => panic!("expected BackupFailed for missing state.db, got {other:?}"),
        }
        let entries: Vec<_> = fs::read_dir(paths.data_dir.join(BACKUPS_DIR))
            .unwrap()
            .flatten()
            .collect();
        assert!(entries.is_empty(), "failed backup must leave no folder");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_keeps_byte_exact_raw_copy_and_marks_damaged_when_sqlite_cannot_open() {
        let (root, paths) = explicit_test_paths("damaged-db");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        let state_db = paths.gxserver_state_dir().join("state.db");
        let state_wal = paths.gxserver_state_dir().join("state.db-wal");
        let state_shm = paths.gxserver_state_dir().join("state.db-shm");
        let client_db = paths.state_dir.join("client-storage.sqlite3");
        let raw_db = b"damaged main sqlite bytes\x00\x01\xff";
        let raw_wal = b"raw wal frame bytes";
        let raw_shm = b"raw shm bytes";
        let raw_client = b"damaged client storage bytes";
        fs::write(&state_db, raw_db).unwrap();
        fs::write(&state_wal, raw_wal).unwrap();
        fs::write(&state_shm, raw_shm).unwrap();
        fs::write(&client_db, raw_client).unwrap();

        let cancel = AtomicBool::new(false);
        let mut stop_calls = 0usize;
        let backup = create_data_backup_for_paths_with_server_stop(
            &paths,
            "15.1.0",
            "15.0.2",
            &cancel,
            || {
                stop_calls += 1;
                Ok(())
            },
        )
        .unwrap();

        // Server was stopped before raw-copying damaged state.db, and downgrade is allowed to proceed.
        assert_eq!(stop_calls, 1);
        assert_eq!(
            backup.damaged,
            vec![
                "state/gxserver/state.db".to_string(),
                "state/client-storage.sqlite3".to_string(),
            ]
        );
        // Raw copies match byte for byte (including -wal and -shm).
        assert_eq!(
            fs::read(backup.path.join("state/gxserver/state.db")).unwrap(),
            raw_db
        );
        assert_eq!(
            fs::read(backup.path.join("state/gxserver/state.db-wal")).unwrap(),
            raw_wal
        );
        assert_eq!(
            fs::read(backup.path.join("state/gxserver/state.db-shm")).unwrap(),
            raw_shm
        );
        assert_eq!(
            fs::read(backup.path.join("state/client-storage.sqlite3")).unwrap(),
            raw_client
        );

        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(backup.path.join("backup-manifest.json")).unwrap())
                .unwrap();
        assert_eq!(
            manifest["damaged"],
            serde_json::json!(["state/gxserver/state.db", "state/client-storage.sqlite3"])
        );
        assert_eq!(manifest["damagedDetails"].as_array().unwrap().len(), 2);

        // If stopping the server fails for a damaged state.db, backup stops before changing anything.
        let err = create_data_backup_for_paths_with_server_stop(
            &paths,
            "15.1.0",
            "15.0.2",
            &cancel,
            || Err("gxserver refused to stop".to_string()),
        )
        .unwrap_err();
        assert!(matches!(err, DowngradeError::BackupFailed { .. }));

        // Byte-for-byte comparison detects a 1-byte difference.
        let a = root.join("cmp-a");
        let b = root.join("cmp-b");
        fs::write(&a, b"abcdef").unwrap();
        fs::write(&b, b"abcdeg").unwrap();
        assert!(!files_equal_byte_for_byte(&a, &b).unwrap());
        fs::write(&b, b"abcdef").unwrap();
        assert!(files_equal_byte_for_byte(&a, &b).unwrap());

        // Healthy source DB is never classified as damaged; corrupt/empty source DBs are.
        let healthy = root.join("healthy.db");
        let conn = Connection::open(&healthy).unwrap();
        conn.execute_batch("CREATE TABLE t(id INTEGER PRIMARY KEY);")
            .unwrap();
        drop(conn);
        assert!(is_source_database_damaged(&healthy).is_none());
        assert!(is_source_database_damaged(&state_db).is_some());
        let empty = root.join("empty.db");
        fs::write(&empty, b"").unwrap();
        assert!(is_source_database_damaged(&empty).is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_records_missing_optional_client_storage_on_fresh_install() {
        let (root, paths) = explicit_test_paths("fresh-no-client-db");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        let conn = Connection::open(paths.gxserver_state_dir().join("state.db")).unwrap();
        conn.execute_batch("CREATE TABLE sessions (id TEXT PRIMARY KEY);")
            .unwrap();
        drop(conn);

        let cancel = AtomicBool::new(false);
        let backup = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel).unwrap();
        assert!(backup.damaged.is_empty());
        assert!(backup.path.join("state/gxserver/state.db").is_file());
        assert!(!backup.path.join("state/client-storage.sqlite3").exists());
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(backup.path.join("backup-manifest.json")).unwrap())
                .unwrap();
        assert_eq!(
            manifest["missingOptionalFiles"],
            serde_json::json!(["state/client-storage.sqlite3"])
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn damaged_notice_pause_honors_cancel_promptly() {
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        assert_eq!(
            wait_damaged_notice_cancellable(&cancel, Duration::from_millis(40)),
            Ok(())
        );

        let cancel_trigger = cancel.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            cancel_trigger.store(true, Ordering::Release);
        });
        let started = Instant::now();
        let result = wait_damaged_notice_cancellable(&cancel, Duration::from_secs(5));
        handle.join().unwrap();
        assert_eq!(result, Err(DowngradeError::Cancelled));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "cancel should stop pause promptly, took {:?}",
            started.elapsed()
        );
    }
}
