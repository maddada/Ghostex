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

    for (source, rel) in sqlite_database_entries(paths) {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        if !source.is_file() {
            continue;
        }
        let dest = stage.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|error| DowngradeError::BackupFailed {
                detail: format!("Could not create backup subfolder: {error}"),
            })?;
        }
        snapshot_sqlite_or_copy(&source, &dest, &rel, &mut records)?;
    }

    for (source, rel) in config_and_state_files(paths) {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        if !source.is_file() {
            continue;
        }
        let dest = stage.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|error| DowngradeError::BackupFailed {
                detail: format!("Could not create backup subfolder: {error}"),
            })?;
        }
        copy_with_record(&source, &dest, &rel, &mut records)?;
    }

    let manifest = BackupManifest {
        from_version: from_version.to_string(),
        to_version: to_version.to_string(),
        created_at_ms: now_ms,
        files: records,
    };
    let manifest_bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|error| DowngradeError::BackupFailed {
            detail: format!("Could not encode backup manifest: {error}"),
        })?;
    fs::write(stage.join("backup-manifest.json"), manifest_bytes).map_err(|error| {
        DowngradeError::BackupFailed {
            detail: format!("Could not write backup manifest: {error}"),
        }
    })?;
    Ok(())
}

/// Uses SQLite `VACUUM INTO` for a transactionally consistent snapshot even while `gxserver` has
/// the database open in WAL mode (and works just as well when `gxserver` is stopped). Falls back
/// to raw copy of `.db` + `-wal` + `-shm` only if the source cannot be opened by SQLite.
fn snapshot_sqlite_or_copy(
    source: &Path,
    dest: &Path,
    rel: &str,
    records: &mut Vec<BackupFileRecord>,
) -> Result<(), DowngradeError> {
    if vacuum_into(source, dest).is_ok() {
        restrict_file_owner_only(dest);
        let (bytes, sha256) = hash_file(dest).map_err(|error| DowngradeError::BackupFailed {
            detail: format!("Could not verify backed up database {rel}: {error}"),
        })?;
        records.push(BackupFileRecord {
            relative_path: rel.to_string(),
            bytes,
            sha256,
        });
        return Ok(());
    }
    let _ = fs::remove_file(dest);
    copy_with_record(source, dest, rel, records)?;
    for suffix in ["-wal", "-shm"] {
        let sidecar = append_suffix(source, suffix);
        if sidecar.is_file() {
            let sidecar_dest = append_suffix(dest, suffix);
            let sidecar_rel = format!("{rel}{suffix}");
            copy_with_record(&sidecar, &sidecar_dest, &sidecar_rel, records)?;
        }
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
    // Verify the snapshot we just wrote is healthy.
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
    preserve_owner_only_if_private(source, dest);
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
        .map(|(path, _)| path)
        .collect()
}

fn sqlite_database_entries(paths: &GhostexPaths) -> Vec<(PathBuf, String)> {
    vec![
        (
            paths.data_dir.join("gxserver").join("state.db"),
            "data/gxserver/state.db".to_string(),
        ),
        (
            paths.data_dir.join("client-storage.sqlite3"),
            "data/client-storage.sqlite3".to_string(),
        ),
    ]
}

fn config_and_state_files(paths: &GhostexPaths) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    collect_shallow_regular_files(&paths.config_dir, "config", None, &mut files);
    collect_shallow_regular_files(&paths.state_dir, "state", Some("json"), &mut files);

    let gxserver_dir = paths.data_dir.join("gxserver");
    for name in ["config.json", "identity.json"] {
        let candidate = gxserver_dir.join(name);
        if candidate.is_file() {
            files.push((candidate, format!("data/gxserver/{name}")));
        }
    }
    collect_shallow_regular_files(
        &gxserver_dir.join("auth"),
        "data/gxserver/auth",
        None,
        &mut files,
    );
    collect_shallow_regular_files(
        &gxserver_dir.join("pairing"),
        "data/gxserver/pairing",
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

#[cfg(unix)]
fn preserve_owner_only_if_private(source: &Path, dest: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    if let Ok(meta) = fs::metadata(source) {
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 == 0 {
            let _ = fs::set_permissions(dest, fs::Permissions::from_mode(0o600));
        }
    }
}

#[cfg(not(unix))]
fn preserve_owner_only_if_private(_source: &Path, _dest: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_paths(root: &Path) -> GhostexPaths {
        GhostexPaths {
            home_dir: root.to_path_buf(),
            legacy_dir: root.join(".ghostex"),
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            state_dir: root.join("state"),
            cache_dir: root.join("cache"),
            logs_dir: root.join("logs"),
            runtime_dir: root.join("runtime"),
        }
    }

    #[test]
    fn backup_snapshots_live_wal_sqlite_and_preserves_private_permissions() {
        let root = std::env::temp_dir().join(format!("ghostex-backup-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let paths = test_paths(&root);
        fs::create_dir_all(paths.data_dir.join("gxserver/auth")).unwrap();
        fs::create_dir_all(&paths.config_dir).unwrap();
        fs::create_dir_all(&paths.state_dir).unwrap();

        // Create an open WAL-mode database with uncheckpointed writes (simulating live gxserver).
        let db_path = paths.data_dir.join("gxserver/state.db");
        let live_conn = Connection::open(&db_path).unwrap();
        live_conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE chats (id TEXT PRIMARY KEY, body TEXT NOT NULL);
                 INSERT INTO chats VALUES ('c1', 'hello from wal');",
            )
            .unwrap();

        // Private auth file + config file.
        let sec_file = paths.data_dir.join("gxserver/auth/security.json");
        fs::write(&sec_file, r#"{"ownerKeys":[]}"#).unwrap();
        restrict_file_owner_only(&sec_file);
        fs::write(
            paths.config_dir.join("native-sidebar-settings.json"),
            r#"{"theme":"dark"}"#,
        )
        .unwrap();
        fs::write(
            paths.state_dir.join("go-back.json"),
            r#"{"version":"15.1.0"}"#,
        )
        .unwrap();

        let cancel = AtomicBool::new(false);
        let backup_dir = create_data_backup_for_paths(&paths, "15.1.0", "15.0.2", &cancel).unwrap();

        // Original files still exist untouched.
        assert!(db_path.is_file());
        assert!(sec_file.is_file());

        // Snapshot DB is valid and contains the WAL row even while `live_conn` stayed open.
        let snap_db = backup_dir.join("data/gxserver/state.db");
        let snap_conn = Connection::open(&snap_db).unwrap();
        let body: String = snap_conn
            .query_row("SELECT body FROM chats WHERE id = 'c1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(body, "hello from wal");

        // Manifest lists every backed-up file.
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(backup_dir.join("backup-manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["fromVersion"], "15.1.0");
        assert_eq!(manifest["toVersion"], "15.0.2");
        assert!(manifest["files"].as_array().unwrap().len() >= 4);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(backup_dir.join("data/gxserver/auth/security.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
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

        drop(live_conn);
        let _ = fs::remove_dir_all(&root);
    }
}
