//! On-disk integrity records and durable writes for unpacked components.
//!
//! CDXC:Components 2026-12-27 WHY:
//! A power cut or interrupted write can leave an unpacked component file (such as
//! `libghostex_code_grammars.so` or `libcef.so`) empty or half-written while
//! `.ghostex-component.json` still records the archive's download checksum. On Linux, `dlopen` on a
//! half-written shared library terminates the whole app with `SIGBUS` (exit 135), which Rust cannot
//! catch, so trying to load the library is not a safe check. Every install now flushes unpacked
//! files to disk and records each regular file's size and SHA-256 in
//! `.ghostex-component-files.json` before the atomic rename into place. Lookups compare sizes
//! (and SHA-256 for libraries loaded into the app) before anything opens them; a damaged download
//! is removed from Ghostex's component store and fetched again.
//!
//! Existing installs created before this record existed have no `.ghostex-component-files.json`:
//! callers choose `require_record = true` for `code-grammars` (small, and a broken 14.3.0 copy
//! would still crash) and `require_record = false` for `cef` and `code-server` so updating Ghostex
//! does not force users to re-download hundreds of megabytes.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::manifest::valid_sha256;

/// Per-file sizes and SHA-256 checksums for an installed component, written beside
/// `.ghostex-component.json` before the staging folder is renamed into place.
pub(crate) const INSTALLED_FILES_RECORD_NAME: &str = ".ghostex-component-files.json";

/// Components with at most this many regular files flush every file individually before rename
/// (`code-grammars` has 3 files, `cef` ~100). Larger trees (`code-server`, ~5,500 files) hash
/// every file and flush executables, native libraries, archives and manifests plus the records.
const FULL_SYNC_FILE_LIMIT: usize = 500;

/// Size of each window hashed by `sample_digest_file` (5 windows: start, 25%, 50%, 75%, end =
/// at most 320 KiB read, catching both truncation and right-size power-cut zeroed extents in ~1 ms
/// instead of reading 285 MB on every app run).
const SAMPLE_WINDOW_BYTES: u64 = 64 * 1024;
const SAMPLE_WINDOWS: u64 = 5;

/// Short backoff delays used when a file is momentarily held open or unreadable (e.g., antivirus
/// scanning `libcef.dll` on Windows). Zero delay when the first attempt succeeds.
const TRANSIENT_IO_RETRY_DELAYS_MS: &[u64] = &[50, 100, 200];

/// Longer backoff delays (1.5 s total) for folder renames during atomic component swaps: on
/// Windows, `fs::rename` on a directory fails with `ERROR_ACCESS_DENIED` (os error 5) while any
/// file inside it is held open, even read-only, by a virus scanner reading a large library.
const TRANSIENT_RENAME_RETRY_DELAYS_MS: &[u64] = &[50, 100, 150, 250, 400, 550];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct InstalledFileRecord {
    /// Relative path below the component's `<platform>` folder, using `/` on every platform.
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
    /// Sampled SHA-256 over five 64 KiB windows (start, 25%, 50%, 75%, end) plus the file size.
    /// Optional so installs recorded without it remain readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sample_sha256: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum IntegrityOutcome {
    /// The record exists and every checked file matched it.
    Intact,
    /// No `.ghostex-component-files.json` exists yet (an install from before this record).
    MissingRecord,
    /// Confirmed damage: a file is missing, is not a regular file, has a wrong size or checksum /
    /// sample digest, or the record is missing/malformed when required.
    Damaged(String),
    /// The file could not be inspected right now (e.g., held open by a virus scanner or transient
    /// permission/I/O error). Not proven damaged: callers must NOT delete the installed copy.
    Unreadable(String),
}

fn is_transient_io_error(error: &io::Error) -> bool {
    if matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::Interrupted
            | io::ErrorKind::ResourceBusy
    ) {
        return true;
    }
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(5 | 32 | 33)) {
        // ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
        return true;
    }
    false
}

fn retry_transient_io_with_delays<T>(
    delays_ms: &[u64],
    mut op: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(error) if is_transient_io_error(&error) => {
                let Some(&delay_ms) = delays_ms.get(attempt) else {
                    return Err(error);
                };
                attempt += 1;
                thread::sleep(Duration::from_millis(delay_ms));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Runs `op`, retrying briefly on transient open/read/lock errors (such as a virus scanner holding
/// a newly opened library on Windows) before returning the last error.
pub(crate) fn retry_transient_io<T>(op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    retry_transient_io_with_delays(TRANSIENT_IO_RETRY_DELAYS_MS, op)
}

/// Runs a folder rename `op`, retrying up to 1.5 s on transient lock/access-denied errors (such
/// as Windows refusing to rename a component folder while an antivirus scanner reads a file in it).
pub(crate) fn retry_transient_rename<T>(op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    retry_transient_io_with_delays(TRANSIENT_RENAME_RETRY_DELAYS_MS, op)
}

/// Computes a fast sampled SHA-256 over up to 5 fixed 64 KiB windows (start, 25%, 50%, 75%, end)
/// plus the byte length. Catches right-size files with missing/zeroed contents (header, middle, or
/// tail unwritten extents after a power cut) while reading at most 320 KiB.
pub(crate) fn sample_digest_file(file: &mut File, size: u64) -> io::Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(size.to_le_bytes());
    if size == 0 {
        return Ok(hex::encode(hasher.finalize()));
    }
    if size <= SAMPLE_WINDOW_BYTES * SAMPLE_WINDOWS {
        file.seek(SeekFrom::Start(0))?;
        let mut buf = vec![0_u8; size as usize];
        file.read_exact(&mut buf)?;
        hasher.update(0_u64.to_le_bytes());
        hasher.update(&buf);
        return Ok(hex::encode(hasher.finalize()));
    }
    let span = size - SAMPLE_WINDOW_BYTES;
    let offsets = [0_u64, span / 4, span / 2, (span * 3) / 4, span];
    let mut buf = vec![0_u8; SAMPLE_WINDOW_BYTES as usize];
    for offset in offsets {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buf)?;
        hasher.update(offset.to_le_bytes());
        hasher.update(&buf);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Computes `(size, lowercase hex SHA-256)` for `file`.
pub(crate) fn digest_file(file: &mut File) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 256 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok((size, hex::encode(hasher.finalize()))),
            read => {
                size = size.saturating_add(read as u64);
                hasher.update(&buffer[..read]);
            }
        }
    }
}

/// Best-effort fsync of a single file. On Windows `FlushFileBuffers` requires write access, so a
/// read-only file is opened read-only and skipped for sync instead of failing.
pub(crate) fn flush_file_best_effort(path: &Path) {
    let opened = if cfg!(windows) {
        OpenOptions::new().read(true).write(true).open(path)
    } else {
        File::open(path)
    };
    if let Ok(file) = opened {
        let _ = file.sync_all();
    }
}

/// Best-effort fsync of a directory entry update (rename / create). Some filesystems refuse to
/// sync directory descriptors.
#[cfg(unix)]
pub(crate) fn flush_folder(folder: &Path) {
    if let Ok(opened) = File::open(folder) {
        let _ = opened.sync_all();
    }
}

#[cfg(not(unix))]
pub(crate) fn flush_folder(_folder: &Path) {}

fn sync_file_ignoring_unsupported(file: &File) -> io::Result<()> {
    match file.sync_all() {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Writes `bytes` to `path` and flushes it to disk before returning.
pub(crate) fn write_and_sync(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    sync_file_ignoring_unsupported(&file)
}

fn should_sync_in_large_tree(relative: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    matches!(
        name,
        "node" | "node.exe" | "entry.js" | "server-main.js" | "package.json"
    ) || [
        ".so", ".dylib", ".dll", ".exe", ".node", ".gz", ".xz", ".sha256", ".json",
    ]
    .iter()
    .any(|ext| name.ends_with(ext))
}

fn safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    let mut count = 0usize;
    for component in Path::new(path).components() {
        match component {
            Component::Normal(_) => count += 1,
            _ => return false,
        }
    }
    count > 0
}

/// Walks `staging` without following symlinks, hashes every regular file, flushes files to disk,
/// writes `.ghostex-component-files.json` (flushed), and flushes visited folders.
pub(crate) fn record_and_flush_staging(staging: &Path) -> Result<(), String> {
    let mut folders = vec![staging.to_path_buf()];
    let mut regular_files: Vec<(PathBuf, String)> = Vec::new();
    let mut index = 0;
    while let Some(folder) = folders.get(index).cloned() {
        index += 1;
        let entries = fs::read_dir(&folder).map_err(|error| {
            format!(
                "Could not inspect unpacked component directory {}: {error}",
                folder.display()
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!(
                    "Could not read unpacked component entry in {}: {error}",
                    folder.display()
                )
            })?;
            let kind = entry.file_type().map_err(|error| {
                format!(
                    "Could not inspect unpacked component entry {}: {error}",
                    entry.path().display()
                )
            })?;
            let path = entry.path();
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                folders.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let relative = path
                .strip_prefix(staging)
                .unwrap_or(&path)
                .iter()
                .map(|part| part.to_str())
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    format!(
                        "Unpacked component path is not valid UTF-8: {}",
                        path.display()
                    )
                })?
                .join("/");
            if relative == ".ghostex-component.json" || relative == INSTALLED_FILES_RECORD_NAME {
                continue;
            }
            regular_files.push((path, relative));
        }
    }

    let sync_every_file = regular_files.len() <= FULL_SYNC_FILE_LIMIT;
    let mut records = Vec::with_capacity(regular_files.len());
    for (file_path, relative) in regular_files {
        let should_sync = sync_every_file || should_sync_in_large_tree(&relative);
        let (mut opened, can_sync) = if should_sync && cfg!(windows) {
            match retry_transient_io(|| OpenOptions::new().read(true).write(true).open(&file_path))
            {
                Ok(file) => (file, true),
                Err(write_err) => {
                    // On Windows a virus scanner commonly holds a newly unpacked file open with
                    // FILE_SHARE_READ only (ERROR_SHARING_VIOLATION = 32, which does not map to
                    // ErrorKind::PermissionDenied in std). Fall back to read-only (with retries)
                    // and skip the flush instead of failing a verified install.
                    let file = retry_transient_io(|| File::open(&file_path)).map_err(|open_err| {
                        format!(
                            "Could not open unpacked component file {}: {open_err} (write open failed: {write_err})",
                            file_path.display()
                        )
                    })?;
                    (file, false)
                }
            }
        } else {
            let file = retry_transient_io(|| File::open(&file_path)).map_err(|error| {
                format!(
                    "Could not open unpacked component file {}: {error}",
                    file_path.display()
                )
            })?;
            (file, should_sync)
        };
        let (size, sha256) = digest_file(&mut opened).map_err(|error| {
            format!(
                "Could not hash unpacked component file {}: {error}",
                file_path.display()
            )
        })?;
        let sample_sha256 = sample_digest_file(&mut opened, size).map_err(|error| {
            format!(
                "Could not sample-hash unpacked component file {}: {error}",
                file_path.display()
            )
        })?;
        if can_sync {
            sync_file_ignoring_unsupported(&opened).map_err(|error| {
                format!(
                    "Could not flush unpacked component file {}: {error}",
                    file_path.display()
                )
            })?;
        }
        records.push(InstalledFileRecord {
            path: relative,
            size,
            sha256,
            sample_sha256: Some(sample_sha256),
        });
    }
    records.sort_by(|left, right| left.path.cmp(&right.path));

    let encoded = serde_json::to_vec(&records)
        .map_err(|error| format!("Could not encode component file record: {error}"))?;
    write_and_sync(&staging.join(INSTALLED_FILES_RECORD_NAME), &encoded)
        .map_err(|error| format!("Could not write component file record: {error}"))?;
    for folder in &folders {
        flush_folder(folder);
    }
    Ok(())
}

enum RecordReadError {
    Damaged(String),
    Unreadable(String),
}

fn read_records(dir: &Path) -> Result<Option<Vec<InstalledFileRecord>>, RecordReadError> {
    let record_path = dir.join(INSTALLED_FILES_RECORD_NAME);
    let data = match retry_transient_io(|| fs::read(&record_path)) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(RecordReadError::Unreadable(format!(
                "could not read file record: {error}"
            )));
        }
    };
    let records: Vec<InstalledFileRecord> = serde_json::from_slice(&data)
        .map_err(|error| RecordReadError::Damaged(format!("file record is malformed: {error}")))?;
    if records.is_empty() {
        return Err(RecordReadError::Damaged(
            "file record lists no files".to_string(),
        ));
    }
    for record in &records {
        let sample_valid = record.sample_sha256.as_deref().is_none_or(valid_sha256);
        if !safe_relative_path(&record.path) || !valid_sha256(&record.sha256) || !sample_valid {
            return Err(RecordReadError::Damaged(
                "file record contains an invalid entry".to_string(),
            ));
        }
    }
    Ok(Some(records))
}

fn inspect_file_metadata(dir: &Path, record: &InstalledFileRecord) -> Result<(), IntegrityOutcome> {
    let target = dir.join(&record.path);
    let meta = match retry_transient_io(|| fs::symlink_metadata(&target)) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(IntegrityOutcome::Damaged(format!(
                "{} is missing ({error})",
                record.path
            )));
        }
        Err(error) => {
            return Err(IntegrityOutcome::Unreadable(format!(
                "{} could not be inspected ({error})",
                record.path
            )));
        }
    };
    if !meta.is_file() {
        return Err(IntegrityOutcome::Damaged(format!(
            "{} is not a regular file",
            record.path
        )));
    }
    if meta.len() != record.size {
        return Err(IntegrityOutcome::Damaged(format!(
            "{} has {} bytes, expected {}",
            record.path,
            meta.len(),
            record.size
        )));
    }
    Ok(())
}

/// Verifies an installed component folder against `.ghostex-component-files.json`.
///
/// - When `require_record` is `true` (`code-grammars`), a missing record counts as `Damaged`.
/// - When `verify_hashes` is `true`, every recorded file's SHA-256 is verified; otherwise only
///   file existence, regular-file type (no symlinks), and exact byte size are verified.
/// - Transient open/read/metadata failures retry briefly and return `Unreadable` rather than
///   `Damaged` so a locked file (e.g., virus scanner) never causes Ghostex to delete a good copy.
pub(crate) fn verify_recorded_files(
    dir: &Path,
    require_record: bool,
    verify_hashes: bool,
) -> IntegrityOutcome {
    let records = match read_records(dir) {
        Ok(Some(records)) => records,
        Ok(None) => {
            return if require_record {
                IntegrityOutcome::Damaged("installed file record is missing".to_string())
            } else {
                IntegrityOutcome::MissingRecord
            };
        }
        Err(RecordReadError::Damaged(reason)) => return IntegrityOutcome::Damaged(reason),
        Err(RecordReadError::Unreadable(reason)) => return IntegrityOutcome::Unreadable(reason),
    };
    for record in &records {
        if let Err(outcome) = inspect_file_metadata(dir, record) {
            return outcome;
        }
        if verify_hashes {
            let target = dir.join(&record.path);
            let result = retry_transient_io(|| {
                let mut opened = File::open(&target)?;
                digest_file(&mut opened)
            });
            match result {
                Ok((size, sha256)) if size == record.size && sha256 == record.sha256 => {}
                Ok((size, _)) if size != record.size => {
                    return IntegrityOutcome::Damaged(format!(
                        "{} size changed while checking ({size} != {})",
                        record.path, record.size
                    ));
                }
                Ok(_) => {
                    return IntegrityOutcome::Damaged(format!(
                        "{} checksum does not match what was installed",
                        record.path
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return IntegrityOutcome::Damaged(format!(
                        "{} is missing ({error})",
                        record.path
                    ));
                }
                Err(error) => {
                    return IntegrityOutcome::Unreadable(format!(
                        "{} could not be read ({error})",
                        record.path
                    ));
                }
            }
        }
    }
    IntegrityOutcome::Intact
}

/// Checks every recorded file's size and verifies the sampled digest (`sample_sha256`, at most
/// 320 KiB across start/25%/50%/75%/end) of the named relative paths. Used for `cef`, where a full
/// 285 MB SHA-256 on every launch would add 150-450+ ms, while size alone would miss a right-size
/// file with unwritten/zeroed power-cut extents.
pub(crate) fn verify_recorded_sizes_and_sample(
    dir: &Path,
    sampled_paths: &[&str],
) -> IntegrityOutcome {
    let records = match read_records(dir) {
        Ok(Some(records)) => records,
        Ok(None) => return IntegrityOutcome::MissingRecord,
        Err(RecordReadError::Damaged(reason)) => return IntegrityOutcome::Damaged(reason),
        Err(RecordReadError::Unreadable(reason)) => return IntegrityOutcome::Unreadable(reason),
    };
    let by_path: HashMap<&str, &InstalledFileRecord> = records
        .iter()
        .map(|record| (record.path.as_str(), record))
        .collect();
    for record in &records {
        if let Err(outcome) = inspect_file_metadata(dir, record) {
            return outcome;
        }
    }
    for rel in sampled_paths {
        let Some(record) = by_path.get(rel) else {
            continue;
        };
        let Some(expected_sample) = record.sample_sha256.as_deref() else {
            continue;
        };
        let target = dir.join(&record.path);
        let result = retry_transient_io(|| {
            let mut opened = File::open(&target)?;
            sample_digest_file(&mut opened, record.size)
        });
        match result {
            Ok(actual) if actual == expected_sample => {}
            Ok(_) => {
                return IntegrityOutcome::Damaged(format!(
                    "{} content sample does not match what was installed",
                    record.path
                ));
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::UnexpectedEof
                ) =>
            {
                return IntegrityOutcome::Damaged(format!(
                    "{} is missing or truncated ({error})",
                    record.path
                ));
            }
            Err(error) => {
                return IntegrityOutcome::Unreadable(format!(
                    "{} could not be read ({error})",
                    record.path
                ));
            }
        }
    }
    IntegrityOutcome::Intact
}

/// Removes ONLY a Ghostex-owned downloaded component install at
/// `<root>/<component>/<version_dir>/<platform>`, refusing symlinks at any parent segment so
/// nothing outside Ghostex's component store can ever be deleted.
pub(crate) fn remove_owned_component_install(
    root: &Path,
    component_name: &str,
    version_dir: &str,
    platform: &str,
) -> io::Result<()> {
    let plain = |segment: &str| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.contains(['/', '\\'])
    };
    if !plain(component_name) || !plain(version_dir) || !plain(platform) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "component path segment is not a plain identifier",
        ));
    }
    let component_root = root.join(component_name);
    if !component_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
    {
        return Ok(());
    }
    let version_root = component_root.join(version_dir);
    if !version_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
    {
        return Ok(());
    }
    let target = version_root.join(platform);
    match target.symlink_metadata() {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&target),
        Ok(_) => fs::remove_file(&target),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component_store::{
        ComponentDefinition, ComponentPlatformAsset, ComponentStore, OnDemandManifest,
    };
    use flate2::{Compression, write::GzEncoder};
    use std::net::TcpListener;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    use std::thread;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ghostex-component-integrity-{}-{label}-{}",
                std::process::id(),
                crate::component_store::unique_suffix()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn build_tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            for (name, body) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(body.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, *name, *body)
                    .expect("append tar entry");
            }
            builder.finish().expect("finish tar");
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&tar_bytes).expect("compress tar");
        gz.finish().expect("finish gzip")
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn test_manifest(
        component: &str,
        version: &str,
        platform: &str,
        asset_name: &str,
        archive_bytes: &[u8],
    ) -> OnDemandManifest {
        let mut platforms = HashMap::new();
        platforms.insert(
            platform.to_string(),
            ComponentPlatformAsset {
                asset_name: asset_name.to_string(),
                sha256_sidecar_name: None,
                sha256: sha256_hex(archive_bytes),
                size_bytes: archive_bytes.len() as u64,
                signature: None,
            },
        );
        let mut components = HashMap::new();
        components.insert(
            component.to_string(),
            ComponentDefinition {
                name: component.to_string(),
                component_version: version.to_string(),
                download_tag: format!("{component}-{version}"),
                github_repo: Some("maddada/ghostex-components".to_string()),
                platforms,
            },
        );
        OnDemandManifest {
            version: "14.3.0".to_string(),
            github_repo: "maddada/Ghostex".to_string(),
            assets: HashMap::new(),
            components,
        }
    }

    #[cfg(debug_assertions)]
    struct MockServer {
        url: String,
        hits: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    #[cfg(debug_assertions)]
    impl MockServer {
        fn start(body: Vec<u8>, cut_half: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
            let addr = listener.local_addr().expect("local addr");
            listener
                .set_nonblocking(true)
                .expect("nonblocking listener");
            let hits = Arc::new(AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let hits_bg = Arc::clone(&hits);
            let stop_bg = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                while !stop_bg.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            hits_bg.fetch_add(1, Ordering::AcqRel);
                            let mut req = [0u8; 1024];
                            let _ = stream.read(&mut req);
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            if cut_half {
                                let _ = stream.write_all(&body[..body.len() / 2]);
                            } else {
                                let _ = stream.write_all(&body);
                            }
                            let _ = stream.flush();
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                url: format!("http://{addr}"),
                hits,
                stop,
                handle: Some(handle),
            }
        }
    }

    #[cfg(debug_assertions)]
    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn code_grammars_detects_every_damage_kind_and_repairs_itself() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = TempDir::new("grammars-repair");
        let lib_bytes = vec![0x7f, b'E', b'L', b'F']
            .into_iter()
            .chain((0..65_536u32).map(|i| (i % 251) as u8))
            .collect::<Vec<u8>>();
        let json_bytes =
            br#"{"componentVersion":"1.0.0-test","platform":"linux-x64","library":"libghostex_code_grammars.so","packAbi":1}"#;
        let archive = build_tar_gz(&[
            ("code-grammars.json", json_bytes),
            ("libghostex_code_grammars.so", &lib_bytes),
        ]);
        let manifest = test_manifest(
            "code-grammars",
            "1.0.0-test",
            "linux-x64",
            "code-grammars-1.0.0-test-linux-x64.tar.gz",
            &archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let server = MockServer::start(archive, false);

        let previous_base = std::env::var_os("GHOSTEX_ON_DEMAND_BASE_URL");
        unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", &server.url) };

        let installed = store
            .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
            .expect("initial install");
        assert!(installed.installed);
        assert!(installed.path.join(INSTALLED_FILES_RECORD_NAME).is_file());
        let lib_path = installed.path.join("libghostex_code_grammars.so");
        let record_path = installed.path.join(INSTALLED_FILES_RECORD_NAME);
        let marker_path = installed.path.join(".ghostex-component.json");
        assert_eq!(fs::read(&lib_path).unwrap(), lib_bytes);

        let hits_before = server.hits.load(Ordering::Acquire);
        assert!(
            store
                .query_for_platform("code-grammars", "1.0.0-test", "linux-x64")
                .unwrap()
                .installed
        );
        assert_eq!(server.hits.load(Ordering::Acquire), hits_before);

        // Every damage case must be noticed BEFORE loading (`installed == false`) and repaired by
        // re-downloading when `install_for_platform` runs.
        for case in [
            "half",
            "empty",
            "missing",
            "same-size-corrupt",
            "record-missing",
            "record-half",
            "marker-half",
        ] {
            match case {
                "half" => {
                    let f = OpenOptions::new().write(true).open(&lib_path).unwrap();
                    f.set_len((lib_bytes.len() / 2) as u64).unwrap();
                }
                "empty" => {
                    fs::write(&lib_path, b"").unwrap();
                }
                "missing" => {
                    fs::remove_file(&lib_path).unwrap();
                }
                "same-size-corrupt" => {
                    let mut mutated = lib_bytes.clone();
                    let mid = mutated.len() / 2;
                    mutated[mid] ^= 0xff;
                    fs::write(&lib_path, &mutated).unwrap();
                }
                "record-missing" => {
                    fs::remove_file(&record_path).unwrap();
                }
                "record-half" => {
                    let data = fs::read(&record_path).unwrap();
                    fs::write(&record_path, &data[..data.len() / 2]).unwrap();
                }
                "marker-half" => {
                    fs::write(&marker_path, b"{\"name\":\"code-grammars").unwrap();
                }
                _ => unreachable!(),
            }

            let queried = store
                .query_for_platform("code-grammars", "1.0.0-test", "linux-x64")
                .expect("query must not fail on damaged install");
            assert!(
                !queried.installed,
                "case {case}: damaged component must not report installed"
            );

            let repaired = store
                .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
                .unwrap_or_else(|error| panic!("case {case}: repair install failed: {error}"));
            assert!(
                repaired.installed,
                "case {case}: repaired must be installed"
            );
            assert_eq!(
                fs::read(&lib_path).unwrap(),
                lib_bytes,
                "case {case}: repaired library bytes must match"
            );
        }

        match previous_base {
            Some(value) => unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", value) },
            None => unsafe { std::env::remove_var("GHOSTEX_ON_DEMAND_BASE_URL") },
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn cut_off_download_and_offline_damaged_file_leave_no_broken_file_behind() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = TempDir::new("grammars-cutoff-offline");
        let lib_bytes = vec![0x42u8; 64 * 1024];
        let json_bytes =
            br#"{"componentVersion":"1.0.0-test","platform":"linux-x64","library":"libghostex_code_grammars.so","packAbi":1}"#;
        let archive = build_tar_gz(&[
            ("code-grammars.json", json_bytes),
            ("libghostex_code_grammars.so", &lib_bytes),
        ]);
        let manifest = test_manifest(
            "code-grammars",
            "1.0.0-test",
            "linux-x64",
            "code-grammars-1.0.0-test-linux-x64.tar.gz",
            &archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());

        let previous_base = std::env::var_os("GHOSTEX_ON_DEMAND_BASE_URL");

        // 1. Cut-off download leaves nothing at destination and no leftover temp files.
        let cut_server = MockServer::start(archive.clone(), true);
        unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", &cut_server.url) };
        let err = store
            .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
            .expect_err("cut-off download must fail");
        assert!(!err.is_empty());
        let version_root = root.0.join("code-grammars").join("1.0.0-test");
        assert!(
            !version_root.join("linux-x64").exists(),
            "cut-off download must not populate destination"
        );
        let leftovers: Vec<_> = fs::read_dir(&version_root)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        assert!(
            leftovers.is_empty(),
            "cut-off download must clean up temp files, found: {leftovers:?}"
        );
        drop(cut_server);

        // 2. A broken file on disk with no internet is noticed and thrown away before failing.
        let good_server = MockServer::start(archive, false);
        unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", &good_server.url) };
        let installed = store
            .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
            .expect("good install");
        drop(good_server);

        let lib_path = installed.path.join("libghostex_code_grammars.so");
        let f = OpenOptions::new().write(true).open(&lib_path).unwrap();
        f.set_len((lib_bytes.len() / 2) as u64).unwrap();

        // Point to an unreachable loopback port (bound then immediately dropped).
        let closed_port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        unsafe {
            std::env::set_var(
                "GHOSTEX_ON_DEMAND_BASE_URL",
                format!("http://127.0.0.1:{closed_port}"),
            )
        };

        assert!(
            !store
                .query_for_platform("code-grammars", "1.0.0-test", "linux-x64")
                .unwrap()
                .installed
        );
        assert!(
            store
                .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
                .is_err()
        );
        assert!(
            !installed.path.exists(),
            "broken downloaded component must be deleted even when offline"
        );

        match previous_base {
            Some(value) => unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", value) },
            None => unsafe { std::env::remove_var("GHOSTEX_ON_DEMAND_BASE_URL") },
        }
    }

    #[test]
    fn existing_cef_without_record_stays_usable_while_recorded_damage_is_caught() {
        let root = TempDir::new("cef-compat");
        let archive = b"dummy-cef-archive";
        let manifest = test_manifest(
            "cef",
            "158.0.6-test",
            "linux-x64",
            "cef-158.0.6-test-linux-x64.tar.gz",
            archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let dir = root.0.join("cef").join("158.0.6-test").join("linux-x64");
        fs::create_dir_all(&dir).unwrap();
        let lib_bytes = vec![0x99u8; 4096];
        fs::write(dir.join("libcef.so"), &lib_bytes).unwrap();
        fs::write(dir.join("icudtl.dat"), b"icu-data").unwrap();
        crate::component_store::write_install_marker(
            &dir,
            "cef",
            "158.0.6-test",
            "linux-x64",
            &sha256_hex(archive),
        )
        .unwrap();

        // Pre-14.4 install without .ghostex-component-files.json stays installed (no forced 150 MB
        // re-download on update).
        assert!(
            store
                .installed_current_for_platform("cef", "linux-x64")
                .unwrap()
        );
        assert!(
            store
                .query_for_platform("cef", "158.0.6-test", "linux-x64")
                .unwrap()
                .installed
        );

        // Once the file record is written, both size truncation and right-size power-cut zeroing
        // (unwritten extents at header/middle/tail) of libcef.so are caught cheaply by sample_sha256.
        let lib_large: Vec<u8> = (0..(1024 * 1024)).map(|i| ((i * 31) % 251) as u8).collect();
        fs::write(dir.join("libcef.so"), &lib_large).unwrap();
        record_and_flush_staging(&dir).unwrap();
        assert!(
            store
                .installed_current_for_platform("cef", "linux-x64")
                .unwrap()
        );
        assert!(
            store
                .query_for_platform("cef", "158.0.6-test", "linux-x64")
                .unwrap()
                .installed
        );

        // Right-size file with zeroed tail (simulates ext4/NTFS power cut where size updated
        // before data blocks flushed): size alone would miss this, sample_sha256 catches it.
        let mut zeroed_tail = lib_large.clone();
        let tail_start = zeroed_tail.len() - 64 * 1024;
        zeroed_tail[tail_start..].fill(0);
        fs::write(dir.join("libcef.so"), &zeroed_tail).unwrap();
        assert!(
            !store
                .query_for_platform("cef", "158.0.6-test", "linux-x64")
                .unwrap()
                .installed,
            "right-size zeroed-tail libcef.so must be caught by sampled digest"
        );

        // Restoring good copy + attempting reinstall while offline must NEVER delete the working
        // browser before a checked replacement is ready.
        fs::write(dir.join("libcef.so"), &lib_large).unwrap();
        assert!(
            store
                .query_for_platform("cef", "158.0.6-test", "linux-x64")
                .unwrap()
                .installed
        );
        let _guard = ENV_LOCK.lock().unwrap();
        let previous_base = std::env::var_os("GHOSTEX_ON_DEMAND_BASE_URL");
        let closed_port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        unsafe {
            std::env::set_var(
                "GHOSTEX_ON_DEMAND_BASE_URL",
                format!("http://127.0.0.1:{closed_port}"),
            )
        };
        assert!(
            store
                .reinstall_for_platform("cef", "linux-x64", &mut |_| {})
                .is_err(),
            "offline reinstall must fail"
        );
        assert!(
            store
                .query_for_platform("cef", "158.0.6-test", "linux-x64")
                .unwrap()
                .installed,
            "working browser must stay intact on disk after an offline reinstall fails"
        );
        match previous_base {
            Some(value) => unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", value) },
            None => unsafe { std::env::remove_var("GHOSTEX_ON_DEMAND_BASE_URL") },
        }

        // Truncated libcef.so is caught by status checks too.
        fs::write(dir.join("libcef.so"), &lib_bytes[..100]).unwrap();
        assert!(
            !store
                .installed_current_for_platform("cef", "linux-x64")
                .unwrap(),
            "truncated libcef.so must be caught by status checks too"
        );
    }

    #[test]
    fn transient_unreadable_file_retries_and_never_deletes_install() {
        let root = TempDir::new("unreadable-retry");
        let archive = b"dummy-cef-archive";
        let manifest = test_manifest(
            "cef",
            "158.0.6-test",
            "linux-x64",
            "cef-158.0.6-test-linux-x64.tar.gz",
            archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let dir = root.0.join("cef").join("158.0.6-test").join("linux-x64");
        fs::create_dir_all(&dir).unwrap();
        let lib_path = dir.join("libcef.so");
        let lib_bytes = vec![0x42u8; 512 * 1024];
        fs::write(&lib_path, &lib_bytes).unwrap();
        crate::component_store::write_install_marker(
            &dir,
            "cef",
            "158.0.6-test",
            "linux-x64",
            &sha256_hex(archive),
        )
        .unwrap();
        record_and_flush_staging(&dir).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            // 1. Briefly unreadable (~100 ms): retry succeeds and returns Intact.
            fs::set_permissions(&lib_path, fs::Permissions::from_mode(0o000)).unwrap();
            let unlock_path = lib_path.clone();
            let unlocker = thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                let _ = fs::set_permissions(&unlock_path, fs::Permissions::from_mode(0o644));
            });
            let outcome = verify_recorded_sizes_and_sample(&dir, &["libcef.so"]);
            unlocker.join().unwrap();
            // Skip permission assertions only if running as root (where mode 000 is still readable).
            let still_readable_as_root = {
                fs::set_permissions(&lib_path, fs::Permissions::from_mode(0o000)).unwrap();
                let ok = File::open(&lib_path).is_ok();
                fs::set_permissions(&lib_path, fs::Permissions::from_mode(0o644)).unwrap();
                ok
            };
            assert_eq!(outcome, IntegrityOutcome::Intact);

            if !still_readable_as_root {
                // 2. Sustained unreadable: returns Unreadable (NOT Damaged), query returns Err,
                //    and install() fails without deleting the working browser on disk.
                fs::set_permissions(&lib_path, fs::Permissions::from_mode(0o000)).unwrap();
                let sustained = verify_recorded_sizes_and_sample(&dir, &["libcef.so"]);
                assert!(
                    matches!(sustained, IntegrityOutcome::Unreadable(_)),
                    "unreadable file must not count as Damaged: {sustained:?}"
                );
                assert!(
                    store
                        .query_for_platform("cef", "158.0.6-test", "linux-x64")
                        .is_err()
                );
                assert!(
                    store
                        .install_for_platform("cef", "linux-x64", &mut |_| {})
                        .is_err()
                );
                assert!(
                    lib_path.exists(),
                    "unreadable browser must NEVER be deleted from disk"
                );
                fs::set_permissions(&lib_path, fs::Permissions::from_mode(0o644)).unwrap();
                assert!(
                    store
                        .query_for_platform("cef", "158.0.6-test", "linux-x64")
                        .unwrap()
                        .installed,
                    "browser works again immediately once readable"
                );
            }
        }

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            // 1. Briefly held with FILE_SHARE_NONE (~100 ms): retry succeeds and returns Intact.
            let lock_file = OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(&lib_path)
                .unwrap();
            let unlocker = thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                drop(lock_file);
            });
            let outcome = verify_recorded_sizes_and_sample(&dir, &["libcef.so"]);
            unlocker.join().unwrap();
            assert_eq!(outcome, IntegrityOutcome::Intact);

            // 2. Held open continuously past retry window: Unreadable (NOT Damaged), never deleted.
            let _held = OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(&lib_path)
                .unwrap();
            let sustained = verify_recorded_sizes_and_sample(&dir, &["libcef.so"]);
            assert!(
                matches!(sustained, IntegrityOutcome::Unreadable(_)),
                "locked file must not count as Damaged: {sustained:?}"
            );
            assert!(
                store
                    .query_for_platform("cef", "158.0.6-test", "linux-x64")
                    .is_err()
            );
            assert!(
                store
                    .install_for_platform("cef", "linux-x64", &mut |_| {})
                    .is_err()
            );
            assert!(
                lib_path.exists(),
                "locked browser must NEVER be deleted from disk"
            );
            drop(_held);
            assert!(
                store
                    .query_for_platform("cef", "158.0.6-test", "linux-x64")
                    .unwrap()
                    .installed,
                "browser works again immediately once lock is released"
            );
        }
    }

    #[test]
    fn remove_owned_component_install_never_deletes_outside_store() {
        let root = TempDir::new("owned-only");
        let outside = TempDir::new("outside-user-files");
        let user_cpp = outside.0.join("important.cpp");
        fs::write(&user_cpp, b"int main() { return 0; }\n").unwrap();

        // Path traversal must be refused.
        assert!(remove_owned_component_install(&root.0, "..", "1.0.0", "linux-x64").is_err());
        assert!(
            remove_owned_component_install(&root.0, "code-grammars", "../outside", "linux-x64")
                .is_err()
        );

        #[cfg(unix)]
        {
            let version_root = root.0.join("code-grammars").join("1.0.0");
            fs::create_dir_all(&version_root).unwrap();
            std::os::unix::fs::symlink(&outside.0, version_root.join("linux-x64")).unwrap();
            remove_owned_component_install(&root.0, "code-grammars", "1.0.0", "linux-x64")
                .expect("removing symlink leaf succeeds without following it");
            assert!(
                user_cpp.is_file(),
                "user file outside component store must NEVER be deleted"
            );
            assert!(!version_root.join("linux-x64").exists());
        }
    }

    #[test]
    fn record_and_flush_staging_succeeds_when_file_held_read_shared() {
        let dir = TempDir::new("staging-held-read-shared");
        let lib_path = dir.0.join("libcef.dll");
        let lib_bytes: Vec<u8> = (0..(512 * 1024)).map(|i| ((i * 19) % 251) as u8).collect();
        fs::write(&lib_path, &lib_bytes).unwrap();
        fs::write(dir.0.join("icudtl.dat"), b"icu-payload").unwrap();

        #[cfg(windows)]
        let _held = {
            use std::os::windows::fs::OpenOptionsExt as _;
            // FILE_SHARE_READ (1) only: blocks write-open with ERROR_SHARING_VIOLATION (32) for
            // the entire call (longer than the retry window), as a Windows virus scanner does.
            OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&lib_path)
                .expect("open libcef.dll with FILE_SHARE_READ only")
        };

        record_and_flush_staging(&dir.0)
            .expect("record_and_flush_staging must fall back to read-only and finish");
        #[cfg(windows)]
        drop(_held);

        assert_eq!(
            verify_recorded_sizes_and_sample(&dir.0, &["libcef.dll"]),
            IntegrityOutcome::Intact
        );
    }

    #[test]
    fn post_swap_verification_keeps_install_when_file_is_held_open() {
        let platform = if cfg!(windows) {
            "windows-x64"
        } else {
            "linux-x64"
        };
        let lib_name = if cfg!(windows) {
            "libcef.dll"
        } else {
            "libcef.so"
        };
        let root = TempDir::new("post-swap-held");
        let archive = b"dummy-cef-archive";
        let manifest = test_manifest(
            "cef",
            "158.0.7-test",
            platform,
            "cef-158.0.7-test.tar.gz",
            archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let version_root = root.0.join("cef").join("158.0.7-test");
        fs::create_dir_all(&version_root).unwrap();
        let destination = version_root.join(platform);
        let lib_bytes: Vec<u8> = (0..(512 * 1024)).map(|i| ((i * 23) % 251) as u8).collect();

        let prepare_staging = |label: &str, payload: &[u8]| -> PathBuf {
            let staging = version_root.join(format!(".install-test-{label}"));
            let _ = fs::remove_dir_all(&staging);
            fs::create_dir_all(&staging).unwrap();
            fs::write(staging.join(lib_name), payload).unwrap();
            fs::write(staging.join("icudtl.dat"), b"icu").unwrap();
            record_and_flush_staging(&staging).unwrap();
            crate::component_store::write_install_marker(
                &staging,
                "cef",
                "158.0.7-test",
                platform,
                &sha256_hex(archive),
            )
            .unwrap();
            staging
        };

        // 1. FILE_SHARE_READ only held across post-swap verification (Windows antivirus case).
        let staging_read_shared = prepare_staging("read-shared", &lib_bytes);
        let backup1 = version_root.join(".previous-test-1");
        #[cfg(windows)]
        let held_read_shared: Mutex<Option<File>> = Mutex::new(None);
        let installed = store
            .swap_and_commit_staged_install(
                "cef",
                "158.0.7-test",
                platform,
                &sha256_hex(archive),
                &staging_read_shared,
                &destination,
                &backup1,
                |dest, _backup| {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::OpenOptionsExt as _;
                        let handle = OpenOptions::new()
                            .read(true)
                            .share_mode(1)
                            .open(dest.join(lib_name))
                            .expect("hold FILE_SHARE_READ");
                        *held_read_shared.lock().unwrap() = Some(handle);
                    }
                    #[cfg(not(windows))]
                    let _ = dest;
                },
            )
            .expect("install must finish while file is held FILE_SHARE_READ");
        assert!(installed.installed);
        #[cfg(windows)]
        drop(held_read_shared);

        // 2. Exclusive lock / unreadable past all retries right after swap: must count as
        //    installed and NOT roll back or delete the newly checked copy.
        let staging_unreadable = prepare_staging("unreadable", &lib_bytes);
        let backup2 = version_root.join(".previous-test-2");
        #[cfg(windows)]
        let held_exclusive: Mutex<Option<File>> = Mutex::new(None);
        let installed = store
            .swap_and_commit_staged_install(
                "cef",
                "158.0.7-test",
                platform,
                &sha256_hex(archive),
                &staging_unreadable,
                &destination,
                &backup2,
                |dest, _backup| {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::OpenOptionsExt as _;
                        let handle = OpenOptions::new()
                            .read(true)
                            .write(true)
                            .share_mode(0)
                            .open(dest.join(lib_name))
                            .expect("hold FILE_SHARE_NONE");
                        *held_exclusive.lock().unwrap() = Some(handle);
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt as _;
                        let _ = fs::set_permissions(
                            dest.join(lib_name),
                            fs::Permissions::from_mode(0o000),
                        );
                    }
                },
            )
            .expect("install must finish when newly swapped file is momentarily unreadable");
        assert!(installed.installed);
        #[cfg(windows)]
        drop(held_exclusive);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = fs::set_permissions(
                destination.join(lib_name),
                fs::Permissions::from_mode(0o644),
            );
        }
        assert!(
            store
                .query_for_platform("cef", "158.0.7-test", platform)
                .unwrap()
                .installed
        );

        // 3. Real damage (truncated file right after swap) MUST fail and roll back to previous.
        let staging_damaged = prepare_staging("damaged", &lib_bytes);
        let backup3 = version_root.join(".previous-test-3");
        let err = store.swap_and_commit_staged_install(
            "cef",
            "158.0.7-test",
            platform,
            &sha256_hex(archive),
            &staging_damaged,
            &destination,
            &backup3,
            |dest, _backup| {
                fs::write(dest.join(lib_name), &lib_bytes[..64]).unwrap();
            },
        );
        assert!(
            err.is_err(),
            "real post-swap damage must fail and roll back"
        );
        assert_eq!(
            fs::metadata(destination.join(lib_name)).unwrap().len(),
            lib_bytes.len() as u64,
            "previous good install must be restored on real damage"
        );
    }

    #[test]
    fn reinstall_commit_keeps_new_install_when_old_copy_cannot_be_deleted() {
        let platform = if cfg!(windows) {
            "windows-x64"
        } else {
            "linux-x64"
        };
        let lib_name = if cfg!(windows) {
            "libcef.dll"
        } else {
            "libcef.so"
        };
        let root = TempDir::new("commit-old-held");
        let archive = b"dummy-cef-archive";
        let manifest = test_manifest(
            "cef",
            "158.0.7-test",
            platform,
            "cef-158.0.7-test.tar.gz",
            archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let version_root = root.0.join("cef").join("158.0.7-test");
        let destination = version_root.join(platform);
        fs::create_dir_all(&destination).unwrap();
        let old_bytes = vec![0x11u8; 512 * 1024];
        let new_bytes = vec![0x22u8; 512 * 1024];
        fs::write(destination.join(lib_name), &old_bytes).unwrap();
        record_and_flush_staging(&destination).unwrap();
        crate::component_store::write_install_marker(
            &destination,
            "cef",
            "158.0.7-test",
            platform,
            &sha256_hex(archive),
        )
        .unwrap();

        let staging = version_root.join(".install-99999-new");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join(lib_name), &new_bytes).unwrap();
        record_and_flush_staging(&staging).unwrap();
        crate::component_store::write_install_marker(
            &staging,
            "cef",
            "158.0.7-test",
            platform,
            &sha256_hex(archive),
        )
        .unwrap();

        // Use a foreign PID prefix so prune_temporary_install_artifacts clears it below.
        let backup = version_root.join(".previous-99999-old");
        #[cfg(windows)]
        let held_old: Mutex<Option<File>> = Mutex::new(None);
        let installed = store
            .swap_and_commit_staged_install(
                "cef",
                "158.0.7-test",
                platform,
                &sha256_hex(archive),
                &staging,
                &destination,
                &backup,
                |_dest, backup_dir| {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::OpenOptionsExt as _;
                        // Hold a file inside the old backup with FILE_SHARE_READ only (no
                        // FILE_SHARE_DELETE) so deleting `backup_dir` during commit() fails.
                        let handle = OpenOptions::new()
                            .read(true)
                            .share_mode(1)
                            .open(backup_dir.join(lib_name))
                            .expect("hold old backup file open");
                        *held_old.lock().unwrap() = Some(handle);
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt as _;
                        let _ = fs::set_permissions(backup_dir, fs::Permissions::from_mode(0o555));
                    }
                },
            )
            .expect("commit must ignore a failed delete of the old copy and keep the new install");
        assert!(installed.installed);
        assert_eq!(
            fs::read(destination.join(lib_name)).unwrap(),
            new_bytes,
            "new install must stay in place even when deleting the old copy failed"
        );
        #[cfg(windows)]
        assert!(
            backup.exists(),
            "old backup must still be present while held open, proving commit ignored the failed delete"
        );

        // Release the lock / restore permissions, then confirm a later start cleans up the backup.
        #[cfg(windows)]
        drop(held_old);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if backup.exists() {
                let _ = fs::set_permissions(&backup, fs::Permissions::from_mode(0o755));
            }
        }
        crate::component_store::prune_temporary_install_artifacts(&version_root);
        assert!(
            !backup.exists(),
            "a later start must clear the leftover .previous-* directory"
        );
        assert_eq!(fs::read(destination.join(lib_name)).unwrap(), new_bytes);
    }

    #[test]
    fn atomic_swap_retries_folder_renames_when_file_held_read_only() {
        let platform = if cfg!(windows) {
            "windows-x64"
        } else {
            "linux-x64"
        };
        let lib_name = if cfg!(windows) {
            "libcef.dll"
        } else {
            "libcef.so"
        };
        let root = TempDir::new("rename-retry-held");
        let archive = b"dummy-cef-archive";
        let manifest = test_manifest(
            "cef",
            "158.0.7-test",
            platform,
            "cef-158.0.7-test.tar.gz",
            archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let version_root = root.0.join("cef").join("158.0.7-test");
        let destination = version_root.join(platform);
        fs::create_dir_all(&destination).unwrap();
        let old_bytes = vec![0x11u8; 64 * 1024];
        let new_bytes = vec![0x22u8; 64 * 1024];
        fs::write(destination.join(lib_name), &old_bytes).unwrap();
        record_and_flush_staging(&destination).unwrap();
        crate::component_store::write_install_marker(
            &destination,
            "cef",
            "158.0.7-test",
            platform,
            &sha256_hex(archive),
        )
        .unwrap();

        let staging = version_root.join(".install-rename-retry");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join(lib_name), &new_bytes).unwrap();
        record_and_flush_staging(&staging).unwrap();
        crate::component_store::write_install_marker(
            &staging,
            "cef",
            "158.0.7-test",
            platform,
            &sha256_hex(archive),
        )
        .unwrap();

        // Hold a file in the existing copy for 500 ms (testing `prepare`'s rename retry) and a
        // file in the staged copy for 1050 ms (testing `install`'s rename retry independently once
        // `prepare` finishes around 550 ms). Both waits exceed the 350 ms read retry and sit
        // inside the 1.5 s rename retry. On Windows, any open handle inside a folder makes
        // `fs::rename` fail with os error 5 until the handle closes.
        let held_dest = File::open(destination.join(lib_name)).expect("open destination file");
        let held_staging = File::open(staging.join(lib_name)).expect("open staging file");
        let started = std::time::Instant::now();
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            drop(held_dest);
            thread::sleep(Duration::from_millis(550));
            drop(held_staging);
        });

        let backup = version_root.join(".previous-rename-retry");
        let installed = store
            .swap_and_commit_staged_install(
                "cef",
                "158.0.7-test",
                platform,
                &sha256_hex(archive),
                &staging,
                &destination,
                &backup,
                |_, _| {},
            )
            .expect("atomic swap must retry both folder renames until transient handles close");
        let elapsed = started.elapsed();
        releaser.join().unwrap();

        #[cfg(windows)]
        assert!(
            elapsed >= Duration::from_millis(950),
            "expected both Windows folder renames to block and retry (elapsed={elapsed:?})"
        );
        #[cfg(not(windows))]
        let _ = elapsed;

        assert!(installed.installed);
        assert_eq!(fs::read(destination.join(lib_name)).unwrap(), new_bytes);
        assert!(!staging.exists());
    }
}
