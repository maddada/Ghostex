//! Pre-switch data backup and disk space helpers for downgrading (W1559).
//!
//! Backs up the user's SQLite databases (`state.db` and `client-storage.sqlite3`, consistently
//! snapshotted via SQLite `VACUUM INTO` whether `gxserver` is running or down) and settings/state
//! JSON files into `<data_dir>/downgrade-backups/<timestamp>-<from>-to-<to>/` BEFORE any swap
//! starts. Nothing in the user's data is ever deleted, and previous backups stay untouched.

#![allow(dead_code)] // Wired progressively across downgrade modules.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ghostex_paths::GhostexPaths;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::backup_wsl::WslBackupResult;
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
    /// When Windows runs with the WSL backend, the verified backup folder inside the selected
    /// WSL2 distribution (e.g. `wsl://Ubuntu/home/alice/.local/share/ghostex/downgrade-backups/...`).
    pub(crate) wsl_backup_path: Option<String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    wsl_distribution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wsl_backup_path: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    wsl_files: Vec<BackupFileRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing_optional_files: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    skipped_large_files: Vec<String>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupFileRecord {
    pub(crate) relative_path: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) damaged: bool,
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
///
/// Sets `server_stopped` if local (or WSL) `gxserver` had to be stopped during backup so callers
/// can bring it back up on every exit other than `ReadyToQuit`.
pub(crate) fn create_data_backup(
    from_version: &str,
    to_version: &str,
    cancel: &AtomicBool,
    server_stopped: &AtomicBool,
) -> Result<DataBackup, DowngradeError> {
    let paths = crate::shared_settings::ghostex_storage_paths();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64);
    let stamp = format_backup_timestamp(now_ms);
    let folder_name = format!(
        "{stamp}-from-{}-to-{}",
        sanitize_version_segment(from_version),
        sanitize_version_segment(to_version),
    );

    #[cfg(target_os = "windows")]
    let (state_db_required, wsl_backup) = {
        if crate::windows_terminal_backend::current_preference()
            == crate::windows_terminal_backend::WindowsTerminalBackendPreference::Wsl
        {
            let wsl = super::backup_wsl::run_wsl_data_backup(
                from_version,
                to_version,
                &folder_name,
                now_ms,
                cancel,
                server_stopped,
            )?;
            // WSL is the active gxserver store: its state.db was required above, while any
            // Windows state.db left over from an earlier PowerShell setup is copied if present.
            (false, Some(wsl))
        } else {
            (true, None)
        }
    };
    #[cfg(not(target_os = "windows"))]
    let (state_db_required, wsl_backup): (bool, Option<WslBackupResult>) = (true, None);

    let target = to_version.to_string();
    create_data_backup_for_paths_inner(
        paths,
        from_version,
        to_version,
        now_ms,
        &folder_name,
        state_db_required,
        wsl_backup,
        cancel,
        || stop_local_gxserver_for_backup(&target, server_stopped),
    )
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
    stop_server: F,
) -> Result<DataBackup, DowngradeError>
where
    F: FnMut() -> Result<(), String>,
{
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64);
    let stamp = format_backup_timestamp(now_ms);
    let folder_name = format!(
        "{stamp}-from-{}-to-{}",
        sanitize_version_segment(from_version),
        sanitize_version_segment(to_version),
    );
    create_data_backup_for_paths_inner(
        paths,
        from_version,
        to_version,
        now_ms,
        &folder_name,
        true,
        None,
        cancel,
        stop_server,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_data_backup_for_paths_inner<F>(
    paths: &GhostexPaths,
    from_version: &str,
    to_version: &str,
    now_ms: i64,
    folder_name: &str,
    state_db_required: bool,
    wsl_backup: Option<WslBackupResult>,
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

    let final_dir = unique_backup_dir(&backup_root, folder_name);
    let partial_dir = final_dir.with_extension("partial");
    if partial_dir.exists() {
        let _ = fs::remove_dir_all(&partial_dir);
    }
    fs::create_dir_all(&partial_dir).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not create backup staging directory: {error}"),
    })?;
    restrict_dir_owner_only(&partial_dir);

    let wsl_display_path = wsl_backup
        .as_ref()
        .map(|wsl| format!("wsl://{}{}", wsl.distribution, wsl.backup_path));

    let result = populate_backup(
        &partial_dir,
        paths,
        from_version,
        to_version,
        now_ms,
        state_db_required,
        wsl_backup,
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
            log::info!(
                "Pre-downgrade backup created at {}{}",
                final_dir.display(),
                wsl_display_path
                    .as_deref()
                    .map(|p| format!(" (WSL data backup: {p})"))
                    .unwrap_or_default()
            );
            Ok(DataBackup {
                path: final_dir,
                wsl_backup_path: wsl_display_path,
                damaged,
            })
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&partial_dir);
            Err(error)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn populate_backup<F>(
    stage: &Path,
    paths: &GhostexPaths,
    from_version: &str,
    to_version: &str,
    now_ms: i64,
    state_db_required: bool,
    wsl_backup: Option<WslBackupResult>,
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

    for mut entry in sqlite_database_entries(paths, state_db_required) {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        // Follow symlinks for the two known SQLite database paths (matches Path::is_file before
        // this change), canonicalizing so `-wal` and `-shm` sidecars are found beside the real
        // database file.
        if !entry.source.is_file() {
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
        if let Ok(resolved) = fs::canonicalize(&entry.source) {
            entry.source = resolved;
        }
        let dest = stage.join(&entry.rel);
        if let Some(parent) = dest.parent() {
            create_owner_only_dirs(stage, parent)?;
        }
        if let Some(reason) =
            snapshot_sqlite_or_raw_damaged(&entry, &dest, cancel, &mut records, stop_server)?
        {
            damaged.push(entry.rel.clone());
            damaged_details.push(DamagedDatabaseRecord {
                relative_path: entry.rel,
                reason,
            });
        }
    }

    let (config_files, mut skipped_large_files) = collect_config_and_state_files(paths);
    for (source, rel) in config_files {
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
        copy_with_record(&source, &dest, &rel, false, cancel, &mut records)?;
    }

    let (wsl_distribution, wsl_backup_path, wsl_files) = match wsl_backup {
        Some(wsl) => {
            for rel in wsl.skipped_large_files {
                skipped_large_files.push(format!("wsl:{rel}"));
            }
            (Some(wsl.distribution), Some(wsl.backup_path), wsl.files)
        }
        None => (None, None, Vec::new()),
    };

    let manifest = BackupManifest {
        from_version: from_version.to_string(),
        to_version: to_version.to_string(),
        created_at_ms: now_ms,
        files: records,
        wsl_distribution,
        wsl_backup_path,
        wsl_files,
        missing_optional_files,
        skipped_large_files,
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

enum SqliteBackupError {
    Cancelled,
    DiskFull(String),
    /// `SQLITE_CONSTRAINT` during `VACUUM INTO` (for example a corrupt UNIQUE index or violated
    /// CHECK constraint that `PRAGMA quick_check` skips).
    Constraint(String),
    Failed(String),
}

impl SqliteBackupError {
    fn from_rusqlite(error: rusqlite::Error, cancel: &AtomicBool) -> Self {
        if cancel.load(Ordering::Acquire)
            || matches!(
                error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::OperationInterrupted)
            )
        {
            return Self::Cancelled;
        }
        let message = error.to_string();
        if matches!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DiskFull)
        ) || is_sqlite_disk_full(&message)
        {
            return Self::DiskFull(message);
        }
        if matches!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::ConstraintViolation)
        ) {
            return Self::Constraint(message);
        }
        Self::Failed(message)
    }
}

/// Backs up a SQLite database in two steps:
/// 1. Normal copy via SQLite `VACUUM INTO` (retried once on transient contention), verified by
///    opening the copy, running `PRAGMA quick_check`, and comparing schema tables and durable row
///    counts against the source. Long SQLite calls are interrupted promptly if `cancel` is set.
/// 2. Only if the source database itself is actually damaged (`SQLITE_CORRUPT`, `SQLITE_NOTADB`,
///    0-byte file, failing `PRAGMA quick_check` on the source, or repeated `SQLITE_CONSTRAINT`
///    during `VACUUM INTO` where `quick_check` skips unique/index contents): puts running Native
///    chats to sleep and stops local `gxserver` (for `state.db`), copies the raw `.db`, `-wal`,
///    and `-shm` files as they are, compares every copied file byte for byte with its original
///    (except transient `client-storage.sqlite3-shm` while the app is still open), marks the
///    copy as damaged, and returns `Ok(Some(reason))` so the downgrade can still proceed.
/// 3. Any other error that fails twice (busy, permission denied, I/O failure) or any raw-copy
///    failure / byte-for-byte mismatch stops before changing anything with `BackupFailed` (or
///    `DiskFull`).
fn snapshot_sqlite_or_raw_damaged<F>(
    entry: &SqliteBackupEntry,
    dest: &Path,
    cancel: &AtomicBool,
    records: &mut Vec<BackupFileRecord>,
    stop_server: &mut F,
) -> Result<Option<String>, DowngradeError>
where
    F: FnMut() -> Result<(), String>,
{
    snapshot_sqlite_with_vacuum(
        entry,
        dest,
        cancel,
        records,
        stop_server,
        vacuum_into_and_verify,
    )
}

fn snapshot_sqlite_with_vacuum<F, V>(
    entry: &SqliteBackupEntry,
    dest: &Path,
    cancel: &AtomicBool,
    records: &mut Vec<BackupFileRecord>,
    stop_server: &mut F,
    mut run_vacuum: V,
) -> Result<Option<String>, DowngradeError>
where
    F: FnMut() -> Result<(), String>,
    V: FnMut(&Path, &Path, &[&str], &AtomicBool) -> Result<(), SqliteBackupError>,
{
    let mut last_err = String::new();
    let mut constraint_failures = 0usize;
    for attempt in 0..2 {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        let _ = fs::remove_file(dest);
        match run_vacuum(&entry.source, dest, entry.count_tables, cancel) {
            Ok(()) => {
                restrict_file_owner_only(dest);
                let (bytes, sha256) = hash_file_cancellable(dest, &entry.rel, cancel)?;
                records.push(BackupFileRecord {
                    relative_path: entry.rel.clone(),
                    bytes,
                    sha256,
                    damaged: false,
                });
                return Ok(None);
            }
            Err(SqliteBackupError::Cancelled) => {
                let _ = fs::remove_file(dest);
                return Err(DowngradeError::Cancelled);
            }
            Err(SqliteBackupError::DiskFull(_)) => {
                let _ = fs::remove_file(dest);
                return Err(DowngradeError::DiskFull {
                    required_bytes: sqlite_size_with_wal(&entry.source),
                    available_bytes: free_bytes_at(dest).unwrap_or(0),
                    path: dest.to_path_buf(),
                });
            }
            Err(SqliteBackupError::Constraint(vacuum_err)) => {
                let _ = fs::remove_file(dest);
                constraint_failures += 1;
                last_err = vacuum_err;
                if attempt == 0 {
                    wait_damaged_notice_cancellable(cancel, Duration::from_millis(250))?;
                }
            }
            Err(SqliteBackupError::Failed(vacuum_err)) => {
                let _ = fs::remove_file(dest);
                last_err = vacuum_err;
                if is_source_database_damaged(&entry.source, cancel)?.is_some() {
                    break;
                }
                if attempt == 0 {
                    wait_damaged_notice_cancellable(cancel, Duration::from_millis(250))?;
                }
            }
        }
    }

    // Only classify as damaged when the SOURCE database itself fails SQLite open / quick_check
    // (SQLITE_CORRUPT, SQLITE_NOTADB, empty file, or quick_check != ok), OR when VACUUM INTO
    // failed with SQLITE_CONSTRAINT twice (quick_check skips UNIQUE/CHECK contents). Transient
    // busy / I/O errors on a healthy database must fail with BackupFailed, never claim damage.
    let damage_reason = match is_source_database_damaged(&entry.source, cancel)? {
        Some(reason) => reason,
        None if constraint_failures >= 2 => {
            format!("VACUUM INTO constraint error: {last_err}")
        }
        None => {
            return Err(DowngradeError::BackupFailed {
                detail: format!("Could not back up database {}: {last_err}", entry.rel),
            });
        }
    };

    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }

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

    raw_copy_and_compare_exact(&entry.source, dest, &entry.rel, cancel, records)?;
    for suffix in ["-wal", "-shm"] {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        let sidecar = append_suffix(&entry.source, suffix);
        if is_regular_non_symlink_file(&sidecar) {
            let sidecar_dest = append_suffix(dest, suffix);
            let sidecar_rel = format!("{}{suffix}", entry.rel);
            // For `client-storage.sqlite3`, the desktop app stays open while copying, so `-shm`
            // (a transient shared-memory index rebuilt by SQLite) can change mid-copy. Copy it
            // best-effort without byte-for-byte comparison.
            if suffix == "-shm" && !entry.stop_server_before_raw_copy {
                match copy_with_record(&sidecar, &sidecar_dest, &sidecar_rel, true, cancel, records)
                {
                    Ok(()) => {}
                    Err(DowngradeError::Cancelled) => return Err(DowngradeError::Cancelled),
                    Err(err @ DowngradeError::DiskFull { .. }) => return Err(err),
                    Err(_) => {
                        let _ = fs::remove_file(&sidecar_dest);
                    }
                }
            } else {
                raw_copy_and_compare_exact(&sidecar, &sidecar_dest, &sidecar_rel, cancel, records)?;
            }
        }
    }
    Ok(Some(damage_reason))
}

/// Runs a blocking SQLite operation on `conn` while polling `cancel` every 50 ms and calling
/// `sqlite3_interrupt` immediately if cancelled. Uses a condvar so fast queries exit without
/// sleeping.
fn with_sqlite_cancel<T, F>(
    conn: &Connection,
    cancel: &AtomicBool,
    op: F,
) -> Result<T, rusqlite::Error>
where
    F: FnOnce(&Connection) -> Result<T, rusqlite::Error>,
{
    if cancel.load(Ordering::Acquire) {
        return Err(sqlite_interrupted_error());
    }
    let handle = conn.get_interrupt_handle();
    let state = (Mutex::new(false), Condvar::new());
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            let (lock, cv) = &state;
            let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*finished {
                if cancel.load(Ordering::Acquire) {
                    handle.interrupt();
                    return;
                }
                let (guard, _) = cv
                    .wait_timeout(finished, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner());
                finished = guard;
            }
        });
        let output = op(conn);
        {
            let (lock, cv) = &state;
            let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
            *finished = true;
            cv.notify_one();
        }
        output
    });
    if cancel.load(Ordering::Acquire) {
        return Err(sqlite_interrupted_error());
    }
    result
}

fn sqlite_interrupted_error() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::OperationInterrupted,
            extended_code: rusqlite::ffi::SQLITE_INTERRUPT,
        },
        Some("backup cancelled".to_string()),
    )
}

/// Only fall back from `SQLITE_OPEN_READ_ONLY` to `SQLITE_OPEN_READ_WRITE` (+ `query_only`) for
/// the WAL-without-`-shm` case on a genuine SQLite file. Opening a non-SQLite or corrupt file
/// read-write can make SQLite unlink or mutate `-shm`/`-wal` sidecars before the raw copy runs.
fn should_retry_sqlite_read_write(source: &Path, ro_err: &rusqlite::Error) -> bool {
    has_sqlite_header(source)
        && matches!(
            ro_err.sqlite_error_code(),
            Some(rusqlite::ErrorCode::CannotOpen | rusqlite::ErrorCode::ReadOnly)
        )
}

fn has_sqlite_header(path: &Path) -> bool {
    const MAGIC: &[u8; 16] = b"SQLite format 3\0";
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 16];
    file.read_exact(&mut header).is_ok() && &header == MAGIC
}

/// Checks whether the source database itself is damaged (`SQLITE_CORRUPT`, `SQLITE_NOTADB`, empty
/// 0-byte file, or failing `PRAGMA quick_check`). Returns `Ok(Some(reason))` ONLY when the source
/// is genuinely damaged; returns `Ok(None)` if the source is healthy or only temporarily busy /
/// unreadable for OS reasons; returns `Err(Cancelled)` if `cancel` is set.
fn is_source_database_damaged(
    source: &Path,
    cancel: &AtomicBool,
) -> Result<Option<String>, DowngradeError> {
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    let Ok(meta) = fs::metadata(source) else {
        return Ok(None);
    };
    if meta.len() == 0 {
        return Ok(Some("database file is empty (0 bytes)".to_string()));
    }
    // Check the 16-byte SQLite header before invoking SQLite at all: even SQLITE_OPEN_READ_ONLY
    // can initialize/rewrite an adjacent `-shm` file before rejecting a non-SQLite database.
    if !has_sqlite_header(source) {
        return Ok(Some(
            "file is not a SQLite database (missing SQLite format 3 header)".to_string(),
        ));
    }
    let probe = |flags: OpenFlags, query_only: bool| -> Result<(), rusqlite::Error> {
        let conn = Connection::open_with_flags(source, flags)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        if query_only {
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
        }
        let integrity: String = with_sqlite_cancel(&conn, cancel, |conn| {
            conn.query_row("PRAGMA quick_check", [], |row| row.get(0))
        })?;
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
    let result = match probe(
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        false,
    ) {
        Ok(()) => Ok(()),
        Err(ro_err) if should_retry_sqlite_read_write(source, &ro_err) => probe(
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            true,
        ),
        Err(ro_err) => Err(ro_err),
    };
    match result {
        Ok(()) => Ok(None),
        Err(err)
            if cancel.load(Ordering::Acquire)
                || matches!(
                    err.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::OperationInterrupted)
                ) =>
        {
            Err(DowngradeError::Cancelled)
        }
        Err(err) if is_sqlite_corruption_error(&err) => Ok(Some(err.to_string())),
        Err(_) => Ok(None),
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
    cancel: &AtomicBool,
    records: &mut Vec<BackupFileRecord>,
) -> Result<(), DowngradeError> {
    copy_with_record(source, dest, rel, true, cancel, records)?;
    match files_equal_byte_for_byte_cancellable(source, dest, cancel) {
        Ok(true) => Ok(()),
        Ok(false) => {
            let _ = fs::remove_file(dest);
            Err(DowngradeError::BackupFailed {
                detail: format!(
                    "The raw copy of {rel} did not match the original byte for byte; downgrade stopped before changing anything."
                ),
            })
        }
        Err(DowngradeError::Cancelled) => {
            let _ = fs::remove_file(dest);
            Err(DowngradeError::Cancelled)
        }
        Err(DowngradeError::BackupFailed { detail }) => {
            let _ = fs::remove_file(dest);
            Err(DowngradeError::BackupFailed {
                detail: format!(
                    "Could not compare the raw copy of {rel} with the original: {detail}"
                ),
            })
        }
        Err(other) => {
            let _ = fs::remove_file(dest);
            Err(other)
        }
    }
}

fn files_equal_byte_for_byte_cancellable(
    a: &Path,
    b: &Path,
    cancel: &AtomicBool,
) -> Result<bool, DowngradeError> {
    let io_err = |error: std::io::Error| DowngradeError::BackupFailed {
        detail: error.to_string(),
    };
    let meta_a = fs::metadata(a).map_err(io_err)?;
    let meta_b = fs::metadata(b).map_err(io_err)?;
    if meta_a.len() != meta_b.len() {
        return Ok(false);
    }
    let mut fa = File::open(a).map_err(io_err)?;
    let mut fb = File::open(b).map_err(io_err)?;
    let mut buf_a = vec![0u8; 256 * 1024];
    let mut buf_b = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        let na = read_full_or_eof(&mut fa, &mut buf_a).map_err(io_err)?;
        let nb = read_full_or_eof(&mut fb, &mut buf_b).map_err(io_err)?;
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

fn vacuum_into_and_verify(
    source: &Path,
    dest: &Path,
    count_tables: &[&str],
    cancel: &AtomicBool,
) -> Result<(), SqliteBackupError> {
    let before = read_sqlite_counts(source, count_tables, cancel)?;
    let dest_str = dest
        .to_str()
        .ok_or_else(|| SqliteBackupError::Failed("Backup path is not valid UTF-8.".to_string()))?;
    let try_open = |flags: OpenFlags, query_only: bool| -> Result<(), rusqlite::Error> {
        let conn = Connection::open_with_flags(source, flags)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        if query_only {
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
        }
        with_sqlite_cancel(&conn, cancel, |conn| {
            conn.execute("VACUUM INTO ?1", [dest_str])
        })?;
        Ok(())
    };
    let vacuum_result = match try_open(
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        false,
    ) {
        Ok(()) => Ok(()),
        Err(ro_err) if should_retry_sqlite_read_write(source, &ro_err) => {
            let _ = fs::remove_file(dest);
            try_open(
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                true,
            )
        }
        Err(ro_err) => Err(ro_err),
    };
    vacuum_result.map_err(|err| SqliteBackupError::from_rusqlite(err, cancel))?;

    let copied = verify_sqlite_backup_and_counts(dest, count_tables, cancel)?;
    let after = match read_sqlite_counts(source, count_tables, cancel) {
        Ok(counts) => counts,
        Err(SqliteBackupError::Cancelled) => return Err(SqliteBackupError::Cancelled),
        Err(_) => before.clone(),
    };

    if copied.tables != before.tables && copied.tables != after.tables {
        return Err(SqliteBackupError::Failed(format!(
            "backup table list ({}) did not match source ({})",
            copied.tables.len(),
            before.tables.len()
        )));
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
            return Err(SqliteBackupError::Failed(format!(
                "backup count for table '{table}' ({copied_count}) was outside live range [{lo}..={hi}]"
            )));
        }
    }
    Ok(())
}

fn read_sqlite_counts(
    path: &Path,
    count_tables: &[&str],
    cancel: &AtomicBool,
) -> Result<SqliteCounts, SqliteBackupError> {
    if cancel.load(Ordering::Acquire) {
        return Err(SqliteBackupError::Cancelled);
    }
    let meta = fs::metadata(path).map_err(|e| SqliteBackupError::Failed(e.to_string()))?;
    if meta.len() == 0 {
        return Err(SqliteBackupError::Failed(
            "database file is empty".to_string(),
        ));
    }
    if !has_sqlite_header(path) {
        return Err(SqliteBackupError::Failed(
            "file is not a SQLite database".to_string(),
        ));
    }
    let read_with = |flags: OpenFlags, query_only: bool| -> Result<SqliteCounts, rusqlite::Error> {
        let conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        if query_only {
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
        }
        with_sqlite_cancel(&conn, cancel, |conn| {
            collect_sqlite_counts(conn, count_tables)
        })
    };
    let result = match read_with(
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        false,
    ) {
        Ok(counts) => Ok(counts),
        Err(ro_err) if should_retry_sqlite_read_write(path, &ro_err) => read_with(
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            true,
        ),
        Err(ro_err) => Err(ro_err),
    };
    result.map_err(|err| SqliteBackupError::from_rusqlite(err, cancel))
}

fn verify_sqlite_backup_and_counts(
    dest: &Path,
    count_tables: &[&str],
    cancel: &AtomicBool,
) -> Result<SqliteCounts, SqliteBackupError> {
    if cancel.load(Ordering::Acquire) {
        return Err(SqliteBackupError::Cancelled);
    }
    let meta = fs::metadata(dest).map_err(|e| SqliteBackupError::Failed(e.to_string()))?;
    if meta.len() == 0 {
        return Err(SqliteBackupError::Failed(
            "backup database file is empty".to_string(),
        ));
    }
    let check = Connection::open_with_flags(
        dest,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| SqliteBackupError::from_rusqlite(err, cancel))?;
    let integrity: String = with_sqlite_cancel(&check, cancel, |conn| {
        conn.query_row("PRAGMA quick_check", [], |row| row.get(0))
    })
    .map_err(|err| SqliteBackupError::from_rusqlite(err, cancel))?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(SqliteBackupError::Failed(format!(
            "backup quick_check failed: {integrity}"
        )));
    }
    with_sqlite_cancel(&check, cancel, |conn| {
        collect_sqlite_counts(conn, count_tables)
    })
    .map_err(|err| SqliteBackupError::from_rusqlite(err, cancel))
}

fn collect_sqlite_counts(
    conn: &Connection,
    count_tables: &[&str],
) -> Result<SqliteCounts, rusqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
    let tables: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut rows = BTreeMap::new();
    for &table in count_tables {
        if tables.iter().any(|name| name == table) {
            let count: i64 =
                conn.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })?;
            rows.insert(table.to_string(), count);
        }
    }
    Ok(SqliteCounts { tables, rows })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackupStopProbe {
    /// Confirmed unreachable (OS refused connection / port closed, not a timeout).
    Stopped,
    /// Server answered (healthy, starting, or mismatch — needs stop).
    Running,
    /// Timed out even after a 4 s retry (server may be hung/busy; refuse to copy raw files).
    TimedOut,
}

fn classify_backup_stop_probe<F>(
    initial_unreachable: bool,
    initial_diag: &str,
    retry_with_longer_timeout: F,
) -> BackupStopProbe
where
    F: FnOnce() -> Result<(u16, String), String>,
{
    if !initial_unreachable {
        return BackupStopProbe::Running;
    }
    if !is_health_timeout_diagnostic(initial_diag) {
        return BackupStopProbe::Stopped;
    }
    // On Windows, a 1000 ms `TcpStream::connect_timeout` to a closed `127.0.0.1` port hits
    // `TimedOut` before Winsock finishes its ~2 s loopback SYN retry and returns
    // `WSAECONNREFUSED (10061)`. Re-probe with a 4 s timeout so a genuinely stopped server
    // resolves to `ConnectionRefused` (`Stopped`), a slow/busy server answers (`Running`), and
    // only a genuinely hung server stays `TimedOut`.
    match retry_with_longer_timeout() {
        Ok(_) => BackupStopProbe::Running,
        Err(err) if !is_health_timeout_diagnostic(&err) => BackupStopProbe::Stopped,
        Err(_) => BackupStopProbe::TimedOut,
    }
}

fn probe_local_gxserver_stopped_state() -> BackupStopProbe {
    use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::{
        GpuiLocalGxserverHealthState, gpui_probe_local_gxserver_health_with_diagnostics,
    };
    use crate::app::helpers::board_gxserver::typed_operations::gxserver_get_typed_operation;

    let (health, diag) = gpui_probe_local_gxserver_health_with_diagnostics();
    classify_backup_stop_probe(
        matches!(health, GpuiLocalGxserverHealthState::Unreachable),
        &diag,
        || gxserver_get_typed_operation("/api/health/server", Duration::from_secs(4)),
    )
}

pub(crate) fn stop_local_gxserver_for_backup(
    to_version: &str,
    server_stopped: &AtomicBool,
) -> Result<(), String> {
    use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::{
        gpui_gxserver_rpc_result, gpui_gxserver_server_health, gpui_local_gxserver_health_pid,
        gpui_terminate_local_gxserver_process, gpui_wait_for_local_gxserver_process_exit,
    };
    match probe_local_gxserver_stopped_state() {
        BackupStopProbe::Stopped => return Ok(()),
        BackupStopProbe::TimedOut => {
            return Err(
                "Ghostex's background server did not answer in time; could not confirm it is stopped."
                    .to_string(),
            );
        }
        BackupStopProbe::Running => {}
    }

    // Put running Native chats to sleep BEFORE stopping gxserver so pre-15.1 targets do not
    // inherit live 15.1 acp-hosts once gxserver is down.
    super::downgrade::sleep_running_native_chats_best_effort(to_version);
    let pid = gpui_local_gxserver_health_pid().or_else(|| {
        gpui_gxserver_server_health(Duration::from_secs(4))
            .ok()
            .and_then(|v| v.get("pid").and_then(serde_json::Value::as_u64))
            .and_then(|pid| u32::try_from(pid).ok())
            .filter(|pid| *pid > 0)
    });
    server_stopped.store(true, Ordering::Release);
    let _ = gpui_gxserver_rpc_result(
        "/api/control/stop",
        &serde_json::json!({}),
        Duration::from_secs(5),
    );

    // Wait up to 6 s for the health port to become unreachable AND the process itself to exit.
    let mut unreachable = false;
    let poll_deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < poll_deadline {
        if matches!(
            probe_local_gxserver_stopped_state(),
            BackupStopProbe::Stopped
        ) {
            unreachable = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    if let Some(pid) = pid {
        let exited =
            gpui_wait_for_local_gxserver_process_exit(Some(pid), Duration::from_secs(5)).is_ok();
        if !exited {
            #[cfg(target_os = "windows")]
            let terminated = {
                if let Ok(crate::windows_terminal_backend::ResolvedWindowsTerminalBackend::Wsl {
                    distribution,
                }) = crate::windows_terminal_backend::resolve_current()
                {
                    crate::windows_terminal_backend::terminate_wsl_process(&distribution, pid)
                } else {
                    gpui_terminate_local_gxserver_process(pid)
                }
            };
            #[cfg(not(target_os = "windows"))]
            let terminated = gpui_terminate_local_gxserver_process(pid);
            terminated?;
            gpui_wait_for_local_gxserver_process_exit(Some(pid), Duration::from_secs(5))?;
        }
    }

    if !unreachable
        && !matches!(
            probe_local_gxserver_stopped_state(),
            BackupStopProbe::Stopped
        )
    {
        return Err(
            "Ghostex's background server is still running; could not copy database safely."
                .to_string(),
        );
    }
    Ok(())
}

/// Restarts local (or WSL) `gxserver` if this downgrade run stopped it for backup and did not
/// reach `ReadyToQuit`. Idempotent: clears `server_stopped` atomically so at most one restart
/// occurs per run.
pub(crate) fn restart_local_gxserver_if_stopped(server_stopped: &AtomicBool) {
    if !server_stopped.swap(false, Ordering::AcqRel) {
        return;
    }
    use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::{
        GpuiLocalGxserverHealthState, gpui_gxserver_already_answers_for_launch,
        gpui_probe_local_gxserver_health, gpui_resolve_local_gxserver_binary,
        gpui_spawn_local_gxserver_daemon,
    };

    #[cfg(target_os = "windows")]
    if crate::windows_terminal_backend::current_preference()
        == crate::windows_terminal_backend::WindowsTerminalBackendPreference::Wsl
    {
        if let Err(error) = crate::windows_terminal_backend::prepare_gxserver_for_current_settings()
        {
            log::warn!("Could not restart WSL gxserver after downgrade backup: {error}");
        }
        return;
    }

    if gpui_gxserver_already_answers_for_launch(&gpui_probe_local_gxserver_health()) {
        return;
    }
    let Some(binary) = gpui_resolve_local_gxserver_binary() else {
        log::warn!("Could not restart gxserver after downgrade backup: bundled binary missing.");
        return;
    };
    if let Err(error) = gpui_spawn_local_gxserver_daemon(&binary) {
        log::warn!("Could not restart gxserver after downgrade backup: {error}");
        return;
    }
    // Wait briefly for health so immediate callers (such as Linux `run_package_command`'s
    // `gxserver_reachable()` check for "Run in terminal") see the restarted server.
    for _ in 0..40 {
        if matches!(
            gpui_probe_local_gxserver_health(),
            GpuiLocalGxserverHealthState::Healthy { .. }
        ) {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn is_health_timeout_diagnostic(diagnostic: &str) -> bool {
    let lower = diagnostic.to_ascii_lowercase();
    lower.contains("timed out") || lower.contains("timeout")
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
    cancel: &AtomicBool,
    records: &mut Vec<BackupFileRecord>,
) -> Result<(), DowngradeError> {
    let (bytes, sha256) = copy_file_cancellable(source, dest, rel, cancel)?;
    records.push(BackupFileRecord {
        relative_path: rel.to_string(),
        bytes,
        sha256,
        damaged,
    });
    Ok(())
}

fn copy_file_cancellable(
    source: &Path,
    dest: &Path,
    rel: &str,
    cancel: &AtomicBool,
) -> Result<(u64, String), DowngradeError> {
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    let mut reader = File::open(source).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not open {rel} for backup: {error}"),
    })?;
    let mut writer =
        File::create(dest).map_err(|error| io_backup_error(source, dest, rel, error))?;
    restrict_file_owner_only(dest);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Acquire) {
            let _ = fs::remove_file(dest);
            return Err(DowngradeError::Cancelled);
        }
        let read = reader
            .read(&mut buffer)
            .map_err(|error| DowngradeError::BackupFailed {
                detail: format!("Could not read {rel} during backup: {error}"),
            })?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read]).map_err(|error| {
            let _ = fs::remove_file(dest);
            io_backup_error(source, dest, rel, error)
        })?;
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    writer.flush().map_err(|error| {
        let _ = fs::remove_file(dest);
        io_backup_error(source, dest, rel, error)
    })?;
    Ok((total, hex::encode(hasher.finalize())))
}

fn io_backup_error(source: &Path, dest: &Path, rel: &str, error: std::io::Error) -> DowngradeError {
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
}

fn sqlite_databases(paths: &GhostexPaths) -> Vec<PathBuf> {
    sqlite_database_entries(paths, true)
        .into_iter()
        .map(|entry| entry.source)
        .collect()
}

fn sqlite_database_entries(
    paths: &GhostexPaths,
    state_db_required: bool,
) -> Vec<SqliteBackupEntry> {
    vec![
        SqliteBackupEntry {
            source: paths.gxserver_state_dir().join("state.db"),
            rel: "state/gxserver/state.db".to_string(),
            required: state_db_required,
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
    collect_config_and_state_files(paths).0
}

fn collect_config_and_state_files(paths: &GhostexPaths) -> (Vec<(PathBuf, String)>, Vec<String>) {
    let mut files = Vec::new();
    let mut skipped_large = Vec::new();
    collect_shallow_regular_files(
        &paths.config_dir,
        "config",
        None,
        &mut files,
        &mut skipped_large,
    );
    collect_shallow_regular_files(
        &paths.state_dir,
        "state",
        Some("json"),
        &mut files,
        &mut skipped_large,
    );

    let gxserver_config = paths.gxserver_config_dir().join("config.json");
    if gxserver_config.is_file() {
        files.push((gxserver_config, "config/gxserver/config.json".to_string()));
    }

    let gxserver_state = paths.gxserver_state_dir();
    let identity = gxserver_state.join("identity.json");
    if identity.is_file() {
        files.push((identity, "state/gxserver/identity.json".to_string()));
    }
    collect_recursive_regular_files(
        &gxserver_state.join("auth"),
        "state/gxserver/auth",
        8,
        &mut files,
        &mut skipped_large,
    );
    collect_recursive_regular_files(
        &gxserver_state.join("pairing"),
        "state/gxserver/pairing",
        8,
        &mut files,
        &mut skipped_large,
    );
    collect_recursive_regular_files(
        &gxserver_state.join("tailcat"),
        "state/gxserver/tailcat",
        8,
        &mut files,
        &mut skipped_large,
    );
    (files, skipped_large)
}

fn collect_recursive_regular_files(
    dir: &Path,
    prefix: &str,
    max_depth: usize,
    out: &mut Vec<(PathBuf, String)>,
    skipped_large: &mut Vec<String>,
) {
    if fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let path = entry.path();
        let rel = format!("{prefix}/{name}");
        if kind.is_dir() {
            if max_depth > 0 {
                collect_recursive_regular_files(&path, &rel, max_depth - 1, out, skipped_large);
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        if path.extension().and_then(|value| value.to_str()) == Some("lock") {
            continue;
        }
        let len = entry.metadata().map_or(0, |meta| meta.len());
        if len > MAX_SINGLE_CONFIG_FILE_BYTES {
            skipped_large.push(rel);
            continue;
        }
        out.push((path, rel));
    }
}

fn collect_shallow_regular_files(
    dir: &Path,
    prefix: &str,
    required_ext: Option<&str>,
    out: &mut Vec<(PathBuf, String)>,
    skipped_large: &mut Vec<String>,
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
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let rel = format!("{prefix}/{name}");
        let len = entry.metadata().map_or(0, |meta| meta.len());
        if len > MAX_SINGLE_CONFIG_FILE_BYTES {
            skipped_large.push(rel);
            continue;
        }
        out.push((path, rel));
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

fn hash_file_cancellable(
    path: &Path,
    rel: &str,
    cancel: &AtomicBool,
) -> Result<(u64, String), DowngradeError> {
    let mut file = File::open(path).map_err(|error| DowngradeError::BackupFailed {
        detail: format!("Could not verify backed up database {rel}: {error}"),
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        let read = file
            .read(&mut buffer)
            .map_err(|error| DowngradeError::BackupFailed {
                detail: format!("Could not hash backed up {rel}: {error}"),
            })?;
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

        // Private auth/pairing/tailcat files (including nested subfolders like auth/voice-agent,
        // auth/connectors, tailcat/peers) + gxserver identity/config + app config/state.
        let sec_file = paths.gxserver_state_dir().join("auth/security.json");
        fs::write(&sec_file, r#"{"ownerKeys":[]}"#).unwrap();
        restrict_file_owner_only(&sec_file);
        let voice_dir = paths.gxserver_state_dir().join("auth/voice-agent");
        fs::create_dir_all(&voice_dir).unwrap();
        let voice_key = voice_dir.join("key.json");
        fs::write(&voice_key, r#"{"apiKey":"test"}"#).unwrap();
        restrict_file_owner_only(&voice_key);
        let conn_dir = paths.gxserver_state_dir().join("auth/connectors");
        fs::create_dir_all(&conn_dir).unwrap();
        let conn_key = conn_dir.join("saved.json");
        fs::write(&conn_key, r#"{"token":"tok"}"#).unwrap();
        restrict_file_owner_only(&conn_key);
        let tc_sub = paths.gxserver_state_dir().join("tailcat/nested");
        fs::create_dir_all(&tc_sub).unwrap();
        let tc_sub_file = tc_sub.join("state.json");
        fs::write(&tc_sub_file, r#"{"ok":true}"#).unwrap();
        restrict_file_owner_only(&tc_sub_file);
        #[cfg(unix)]
        {
            let outside_dir = root.join("outside-symlink-target");
            fs::create_dir_all(&outside_dir).unwrap();
            fs::write(outside_dir.join("secret.txt"), "do-not-follow").unwrap();
            std::os::unix::fs::symlink(
                &outside_dir,
                paths.gxserver_state_dir().join("auth/symlinked-subdir"),
            )
            .unwrap();
        }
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
        // A single config file over MAX_SINGLE_CONFIG_FILE_BYTES is skipped and named in manifest.
        let oversized = paths.config_dir.join("huge-blob.bin");
        File::create(&oversized)
            .unwrap()
            .set_len(MAX_SINGLE_CONFIG_FILE_BYTES + 1)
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
            backup_dir
                .join("state/gxserver/auth/voice-agent/key.json")
                .is_file()
        );
        assert!(
            backup_dir
                .join("state/gxserver/auth/connectors/saved.json")
                .is_file()
        );
        assert!(
            backup_dir
                .join("state/gxserver/tailcat/nested/state.json")
                .is_file()
        );
        assert!(
            !backup_dir
                .join("state/gxserver/auth/symlinked-subdir")
                .exists()
        );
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
        assert_eq!(
            manifest["skippedLargeFiles"],
            serde_json::json!(["config/huge-blob.bin"])
        );
        assert!(!backup_dir.join("config/huge-blob.bin").exists());
        assert!(manifest.get("damaged").is_none());
        assert!(manifest["files"].as_array().unwrap().len() >= 9);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for dir in [
                backup_dir.as_path(),
                &backup_dir.join("state/gxserver"),
                &backup_dir.join("state/gxserver/auth"),
                &backup_dir.join("state/gxserver/auth/voice-agent"),
                &backup_dir.join("state/gxserver/tailcat/nested"),
            ] {
                let mode = fs::metadata(dir).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "dir {dir:?} must be owner-only");
            }
            for file in [
                backup_dir.join("state/gxserver/state.db"),
                backup_dir.join("state/client-storage.sqlite3"),
                backup_dir.join("state/gxserver/auth/security.json"),
                backup_dir.join("state/gxserver/auth/voice-agent/key.json"),
                backup_dir.join("state/gxserver/auth/connectors/saved.json"),
                backup_dir.join("state/gxserver/tailcat/nested/state.json"),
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
        // Originals on disk must remain intact and byte-for-byte untouched (never modified or
        // unlinked by SQLite probes).
        assert_eq!(fs::read(&state_db).unwrap(), raw_db);
        assert_eq!(fs::read(&state_wal).unwrap(), raw_wal);
        assert_eq!(fs::read(&state_shm).unwrap(), raw_shm);
        assert_eq!(fs::read(&client_db).unwrap(), raw_client);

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
        assert!(!files_equal_byte_for_byte_cancellable(&a, &b, &cancel).unwrap());
        fs::write(&b, b"abcdef").unwrap();
        assert!(files_equal_byte_for_byte_cancellable(&a, &b, &cancel).unwrap());

        // Healthy source DB is never classified as damaged; corrupt/empty source DBs are.
        let healthy = root.join("healthy.db");
        let conn = Connection::open(&healthy).unwrap();
        conn.execute_batch("CREATE TABLE t(id INTEGER PRIMARY KEY);")
            .unwrap();
        drop(conn);
        assert!(
            is_source_database_damaged(&healthy, &cancel)
                .unwrap()
                .is_none()
        );
        assert!(
            is_source_database_damaged(&state_db, &cancel)
                .unwrap()
                .is_some()
        );
        let empty = root.join("empty.db");
        fs::write(&empty, b"").unwrap();
        assert!(
            is_source_database_damaged(&empty, &cancel)
                .unwrap()
                .is_some()
        );

        // Interior-page corruption on a DB with a valid SQLite header must ALSO preserve -wal and
        // -shm untouched and mark damaged.
        let (root2, paths2) = explicit_test_paths("corrupt-interior-db");
        fs::create_dir_all(paths2.gxserver_state_dir()).unwrap();
        let db2 = paths2.gxserver_state_dir().join("state.db");
        let conn2 = Connection::open(&db2).unwrap();
        conn2
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, body TEXT);
                 INSERT INTO sessions VALUES ('s1', zeroblob(8192)), ('s2', zeroblob(8192));",
            )
            .unwrap();
        drop(conn2);
        let mut bytes2 = fs::read(&db2).unwrap();
        // Corrupt page 2's B-tree page-type header byte (keeping page 1's SQLite format 3 header
        // intact) so SQLite rejects the database with SQLITE_CORRUPT while leaving -wal/-shm alone.
        assert!(bytes2.len() >= 8192);
        bytes2[4096] = 0xAA;
        bytes2[4097] = 0xFF;
        bytes2[4098] = 0xFF;
        fs::write(&db2, &bytes2).unwrap();
        let wal2 = paths2.gxserver_state_dir().join("state.db-wal");
        let shm2 = paths2.gxserver_state_dir().join("state.db-shm");
        fs::write(&wal2, b"interior-corrupt-wal").unwrap();
        fs::write(&shm2, b"interior-corrupt-shm").unwrap();
        let mut stop2 = 0usize;
        let b2 = create_data_backup_for_paths_with_server_stop(
            &paths2,
            "15.1.0",
            "15.0.2",
            &cancel,
            || {
                stop2 += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(stop2, 1);
        assert_eq!(b2.damaged, vec!["state/gxserver/state.db".to_string()]);
        // Persistent originals (`state.db` and `state.db-wal`) must stay byte-for-byte untouched.
        // Note: SQLite's read-only WAL probe initializes the ephemeral `-shm` shared-memory index
        // on disk when opening a file with a valid SQLite header; the backup still preserves `-shm`
        // byte-for-byte with its post-probe state.
        assert_eq!(fs::read(&db2).unwrap(), bytes2);
        assert_eq!(fs::read(&wal2).unwrap(), b"interior-corrupt-wal");
        assert_eq!(
            fs::read(b2.path.join("state/gxserver/state.db")).unwrap(),
            bytes2
        );
        assert_eq!(
            fs::read(b2.path.join("state/gxserver/state.db-wal")).unwrap(),
            b"interior-corrupt-wal"
        );
        assert_eq!(
            fs::read(b2.path.join("state/gxserver/state.db-shm")).unwrap(),
            fs::read(&shm2).unwrap()
        );
        let _ = fs::remove_dir_all(&root2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_cancels_mid_vacuum_and_cleans_partial_dir() {
        let (root, paths) = explicit_test_paths("cancel-mid-vacuum");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        let db = paths.gxserver_state_dir().join("state.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id INTEGER PRIMARY KEY, payload BLOB);
             WITH RECURSIVE cnt(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM cnt WHERE x < 300)
             INSERT INTO sessions SELECT x, randomblob(65536) FROM cnt;",
        )
        .unwrap();
        drop(conn);

        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let trigger = cancel.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            trigger.store(true, Ordering::Release);
        });
        let result = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel);
        handle.join().unwrap();
        assert!(
            matches!(result, Err(DowngradeError::Cancelled) | Ok(_)),
            "unexpected result: {result:?}"
        );
        let partials: Vec<_> = fs::read_dir(paths.data_dir.join(BACKUPS_DIR))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".partial"))
            .collect();
        assert!(partials.is_empty(), "partial dir must be removed on cancel");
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

    #[cfg(unix)]
    #[test]
    fn backup_follows_symlinked_state_db() {
        use std::os::unix::fs::symlink;

        let (root, paths) = explicit_test_paths("symlink-state-db");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        let real_dir = root.join("external-db");
        fs::create_dir_all(&real_dir).unwrap();
        let real_db = real_dir.join("state.db");
        let conn = Connection::open(&real_db).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE sessions (id TEXT PRIMARY KEY);
             INSERT INTO sessions VALUES ('from-symlink');",
        )
        .unwrap();
        symlink(&real_db, paths.gxserver_state_dir().join("state.db")).unwrap();

        let cancel = AtomicBool::new(false);
        let backup = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel).unwrap();
        assert!(backup.damaged.is_empty());
        let snap = Connection::open(backup.path.join("state/gxserver/state.db")).unwrap();
        let id: String = snap
            .query_row("SELECT id FROM sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(id, "from-symlink");
        drop(conn);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_falls_back_to_raw_copy_when_vacuum_fails_with_constraint() {
        let (root, paths) = explicit_test_paths("vacuum-constraint");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        let db = paths.gxserver_state_dir().join("state.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, slug TEXT);
             INSERT INTO sessions VALUES ('s1', 'ok');",
        )
        .unwrap();
        let qc: String = conn
            .query_row("PRAGMA quick_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(qc, "ok");
        drop(conn);

        let entry = SqliteBackupEntry {
            source: db.clone(),
            rel: "state/gxserver/state.db".to_string(),
            required: true,
            stop_server_before_raw_copy: true,
            count_tables: &["sessions"],
        };
        let cancel = AtomicBool::new(false);

        // 1. Repeated SQLITE_CONSTRAINT from VACUUM INTO on a DB that passes quick_check must
        //    retry once, stop the server, preserve a byte-exact raw copy, and mark damaged.
        let dest1 = root.join("dest-constraint/state.db");
        fs::create_dir_all(dest1.parent().unwrap()).unwrap();
        let mut records1 = Vec::new();
        let mut stop_calls = 0usize;
        let mut attempts = 0usize;
        let reason = snapshot_sqlite_with_vacuum(
            &entry,
            &dest1,
            &cancel,
            &mut records1,
            &mut || {
                stop_calls += 1;
                Ok(())
            },
            |_, _, _, _| {
                attempts += 1;
                Err(SqliteBackupError::Constraint(
                    "UNIQUE constraint failed: sessions.slug".to_string(),
                ))
            },
        )
        .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(stop_calls, 1);
        assert!(reason.as_deref().is_some_and(|r| r.contains("UNIQUE")));
        assert_eq!(fs::read(&dest1).unwrap(), fs::read(&db).unwrap());

        // 2. Transient busy/locked errors on the same healthy DB must fail with BackupFailed
        //    (never stop server and never falsely classify as damaged).
        let dest2 = root.join("dest-busy/state.db");
        fs::create_dir_all(dest2.parent().unwrap()).unwrap();
        let mut records2 = Vec::new();
        let mut stop_calls2 = 0usize;
        let mut attempts2 = 0usize;
        let err = snapshot_sqlite_with_vacuum(
            &entry,
            &dest2,
            &cancel,
            &mut records2,
            &mut || {
                stop_calls2 += 1;
                Ok(())
            },
            |_, _, _, _| {
                attempts2 += 1;
                Err(SqliteBackupError::Failed("database is locked".to_string()))
            },
        )
        .unwrap_err();
        assert_eq!(attempts2, 2);
        assert_eq!(stop_calls2, 0);
        assert!(matches!(err, DowngradeError::BackupFailed { .. }));

        // 3. ConstraintViolation rusqlite error code maps to SqliteBackupError::Constraint.
        let rusqlite_constraint = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: rusqlite::ffi::SQLITE_CONSTRAINT,
            },
            Some("UNIQUE constraint failed".to_string()),
        );
        assert!(matches!(
            SqliteBackupError::from_rusqlite(rusqlite_constraint, &cancel),
            SqliteBackupError::Constraint(_)
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_records_wsl_backup_path_and_treats_windows_state_db_as_optional_in_wsl_mode() {
        let (root, paths) = explicit_test_paths("wsl-manifest");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        fs::create_dir_all(&paths.state_dir).unwrap();
        // No Windows state.db, only client-storage.sqlite3 (typical WSL-only Windows user).
        let cs = Connection::open(paths.state_dir.join("client-storage.sqlite3")).unwrap();
        cs.execute_batch("CREATE TABLE records (k TEXT PRIMARY KEY, v TEXT);")
            .unwrap();
        drop(cs);

        let wsl = WslBackupResult {
            distribution: "Ubuntu".to_string(),
            backup_path:
                "/home/alice/.local/share/ghostex/downgrade-backups/123-from-15.1.0-to-15.0.2"
                    .to_string(),
            files: vec![BackupFileRecord {
                relative_path: "state/gxserver/state.db".to_string(),
                bytes: 4096,
                sha256: "abc".to_string(),
                damaged: false,
            }],
            skipped_large_files: vec!["config/huge.bin".to_string()],
        };
        let cancel = AtomicBool::new(false);
        let backup = create_data_backup_for_paths_inner(
            &paths,
            "15.1.0",
            "15.0.2",
            123_000,
            "123-from-15.1.0-to-15.0.2",
            false,
            Some(wsl),
            &cancel,
            || Ok(()),
        )
        .unwrap();
        assert!(backup.damaged.is_empty());
        assert_eq!(
            backup.wsl_backup_path.as_deref(),
            Some(
                "wsl://Ubuntu/home/alice/.local/share/ghostex/downgrade-backups/123-from-15.1.0-to-15.0.2"
            )
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(backup.path.join("backup-manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["wslDistribution"], "Ubuntu");
        assert_eq!(
            manifest["wslBackupPath"],
            "/home/alice/.local/share/ghostex/downgrade-backups/123-from-15.1.0-to-15.0.2"
        );
        assert_eq!(manifest["wslFiles"].as_array().unwrap().len(), 1);
        assert_eq!(
            manifest["missingOptionalFiles"],
            serde_json::json!(["state/gxserver/state.db"])
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn classify_backup_stop_probe_distinguishes_windows_closed_port_from_hung_server() {
        // 1. Reachable on initial 1 s probe -> Running (retry not called).
        let mut retry_called = false;
        assert_eq!(
            classify_backup_stop_probe(false, "Health OK", || {
                retry_called = true;
                Err("unreachable".to_string())
            }),
            BackupStopProbe::Running
        );
        assert!(!retry_called);

        // 2. Immediate ConnectionRefused on initial 1 s probe -> Stopped (retry not called).
        assert_eq!(
            classify_backup_stop_probe(true, "connection refused", || {
                retry_called = true;
                Err("unreachable".to_string())
            }),
            BackupStopProbe::Stopped
        );
        assert!(!retry_called);

        // 3. Windows closed-port 1 s connect timeout followed by 4 s WSAECONNREFUSED -> Stopped.
        assert_eq!(
            classify_backup_stop_probe(
                true,
                "gxserver connection to 127.0.0.1:58744 failed: connection timed out",
                || {
                    Err(
                    "gxserver connection to 127.0.0.1:58744 failed: No connection could be made because the target machine actively refused it. (os error 10061)"
                        .to_string()
                )
                },
            ),
            BackupStopProbe::Stopped
        );

        // 4. Slow/busy server that times out at 1 s but answers within 4 s -> Running.
        assert_eq!(
            classify_backup_stop_probe(true, "timed out", || Ok((200, "{}".to_string()))),
            BackupStopProbe::Running
        );

        // 5. Truly hung server that still times out at 4 s -> TimedOut.
        assert_eq!(
            classify_backup_stop_probe(true, "timed out", || Err(
                "Could not read gxserver health response: timed out".to_string()
            )),
            BackupStopProbe::TimedOut
        );
    }
}
