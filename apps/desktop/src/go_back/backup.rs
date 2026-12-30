//! Pre-switch data backup and disk space helpers for downgrading (W1559).
//!
//! Backs up the user's SQLite databases (`state.db` and `client-storage.sqlite3`, consistently
//! snapshotted via SQLite `VACUUM INTO` whether `gxserver` is running or down) and settings/state
//! JSON files into `<data_dir>/downgrade-backups/<timestamp>-<from>-to-<to>/` BEFORE any swap
//! starts. Nothing in the user's data is ever deleted, and previous backups stay untouched.

#![allow(dead_code)] // Wired progressively across downgrade modules.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghostex_paths::GhostexPaths;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::downgrade::DowngradeError;

/// Safety margin kept free beyond the backup, download, and staged copy.
pub(crate) const SPACE_MARGIN_BYTES: u64 = 128 * 1024 * 1024;
/// Subdirectory under `data_dir` where pre-downgrade backups are kept.
const BACKUPS_DIR: &str = "downgrade-backups";
/// Cap for individual config/state JSON files copied into the backup.
const MAX_SINGLE_CONFIG_FILE_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupManifest {
    from_version: String,
    to_version: String,
    created_at_ms: i64,
    files: Vec<BackupFileRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing_optional_files: Vec<String>,
}

struct SqliteBackupEntry {
    source: PathBuf,
    rel: String,
    required: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupFileRecord {
    relative_path: String,
    bytes: u64,
    sha256: String,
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
) -> Result<PathBuf, DowngradeError> {
    let paths = crate::shared_settings::ghostex_storage_paths();
    create_data_backup_for_paths(paths, from_version, to_version, cancel)
}

pub(crate) fn create_data_backup_for_paths(
    paths: &GhostexPaths,
    from_version: &str,
    to_version: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf, DowngradeError> {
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
    );
    match result {
        Ok(()) => {
            fs::rename(&partial_dir, &final_dir).map_err(|error| {
                let _ = fs::remove_dir_all(&partial_dir);
                DowngradeError::BackupFailed {
                    detail: format!("Could not finalize backup directory: {error}"),
                }
            })?;
            Ok(final_dir)
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&partial_dir);
            Err(error)
        }
    }
}

fn populate_backup(
    stage: &Path,
    paths: &GhostexPaths,
    from_version: &str,
    to_version: &str,
    now_ms: i64,
    cancel: &AtomicBool,
) -> Result<(), DowngradeError> {
    let mut records = Vec::new();
    let mut missing_optional_files = Vec::new();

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
        snapshot_sqlite_or_copy(&entry.source, &dest, &entry.rel, &mut records)?;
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
        copy_with_record(&source, &dest, &rel, &mut records)?;
    }

    let manifest = BackupManifest {
        from_version: from_version.to_string(),
        to_version: to_version.to_string(),
        created_at_ms: now_ms,
        files: records,
        missing_optional_files,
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
    Ok(())
}

/// Uses SQLite `VACUUM INTO` for a transactionally consistent snapshot even while `gxserver` has
/// the database open in WAL mode (and works just as well when `gxserver` is stopped). Falls back
/// to raw copy of `.db` + `-wal` + `-shm` only if `VACUUM INTO` cannot run, and ALWAYS verifies
/// that the resulting backup copy opens cleanly in SQLite and passes `PRAGMA quick_check`.
fn snapshot_sqlite_or_copy(
    source: &Path,
    dest: &Path,
    rel: &str,
    records: &mut Vec<BackupFileRecord>,
) -> Result<(), DowngradeError> {
    match vacuum_into(source, dest) {
        Ok(()) => {
            restrict_file_owner_only(dest);
            let (bytes, sha256) =
                hash_file(dest).map_err(|error| DowngradeError::BackupFailed {
                    detail: format!("Could not verify backed up database {rel}: {error}"),
                })?;
            records.push(BackupFileRecord {
                relative_path: rel.to_string(),
                bytes,
                sha256,
            });
            return Ok(());
        }
        Err(vacuum_err) if is_sqlite_disk_full(&vacuum_err) => {
            let _ = fs::remove_file(dest);
            return Err(DowngradeError::DiskFull {
                required_bytes: sqlite_size_with_wal(source),
                available_bytes: free_bytes_at(dest).unwrap_or(0),
                path: dest.to_path_buf(),
            });
        }
        Err(_) => {}
    }

    let _ = fs::remove_file(dest);
    copy_with_record(source, dest, rel, records)?;
    restrict_file_owner_only(dest);
    for suffix in ["-wal", "-shm"] {
        let sidecar = append_suffix(source, suffix);
        if sidecar.is_file() {
            let sidecar_dest = append_suffix(dest, suffix);
            let sidecar_rel = format!("{rel}{suffix}");
            copy_with_record(&sidecar, &sidecar_dest, &sidecar_rel, records)?;
            restrict_file_owner_only(&sidecar_dest);
        }
    }
    if let Err(verify_err) = verify_sqlite_backup(dest) {
        let _ = fs::remove_file(dest);
        for suffix in ["-wal", "-shm"] {
            let _ = fs::remove_file(append_suffix(dest, suffix));
        }
        return Err(DowngradeError::BackupFailed {
            detail: format!(
                "Could not open or verify the backed-up database ({rel}); downgrade stopped before changing anything: {verify_err}"
            ),
        });
    }
    Ok(())
}

fn vacuum_into(source: &Path, dest: &Path) -> Result<(), String> {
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
    verify_sqlite_backup(dest)
}

fn verify_sqlite_backup(dest: &Path) -> Result<(), String> {
    let meta = fs::metadata(dest).map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        return Err("backup database file is empty".to_string());
    }
    let check_with = |flags: OpenFlags| -> Result<(), String> {
        let check = Connection::open_with_flags(dest, flags).map_err(|e| e.to_string())?;
        let integrity: String = check
            .query_row("PRAGMA quick_check", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if !integrity.eq_ignore_ascii_case("ok") {
            return Err(format!("backup quick_check failed: {integrity}"));
        }
        let _table_count: i64 = check
            .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        Ok(())
    };
    if let Err(ro_err) =
        check_with(OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
    {
        check_with(OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(|rw_err| format!("ro: {ro_err}; rw: {rw_err}"))?;
    }
    Ok(())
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
        },
        SqliteBackupEntry {
            source: paths.state_dir.join("client-storage.sqlite3"),
            rel: "state/client-storage.sqlite3".to_string(),
            required: false,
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
        let backup_dir = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel).unwrap();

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
    fn backup_fails_when_main_state_db_is_corrupt_or_unreadable() {
        let (root, paths) = explicit_test_paths("corrupt-db");
        fs::create_dir_all(paths.gxserver_state_dir()).unwrap();
        fs::write(
            paths.gxserver_state_dir().join("state.db"),
            b"definitely not a valid sqlite database file",
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let err = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel).unwrap_err();
        match err {
            DowngradeError::BackupFailed { detail } => {
                assert!(detail.contains("state.db"), "unexpected detail: {detail}");
            }
            other => panic!("expected BackupFailed for corrupt state.db, got {other:?}"),
        }
        let entries: Vec<_> = fs::read_dir(paths.data_dir.join(BACKUPS_DIR))
            .unwrap()
            .flatten()
            .collect();
        assert!(entries.is_empty(), "failed backup must leave no folder");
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
        let backup_dir = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel).unwrap();
        assert!(backup_dir.join("state/gxserver/state.db").is_file());
        assert!(!backup_dir.join("state/client-storage.sqlite3").exists());
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(backup_dir.join("backup-manifest.json")).unwrap())
                .unwrap();
        assert_eq!(
            manifest["missingOptionalFiles"],
            serde_json::json!(["state/client-storage.sqlite3"])
        );
        let _ = fs::remove_dir_all(&root);
    }
}
