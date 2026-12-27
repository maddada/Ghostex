//! On-disk integrity records and durable writes for gxserver's downloaded components
//! (`language-*`, `collab`, `storage`, Linux `tailcat`).
//!
//! CDXC:Components 2026-12-27 WHY:
//! Same root cause as the desktop's component store (`apps/desktop/src/component_store/integrity.rs`):
//! unpacked files were not flushed before moving the staging folder into place, and installed checks
//! only tested `file.is_file()`. A half-written or empty `strings.json` (or sidecar binary) then
//! counted as installed forever and never re-downloaded.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Per-file sizes and SHA-256 checksums for an installed gxserver component, written beside its
/// unpacked files before the staging folder is renamed into place.
pub(crate) const INSTALLED_FILES_RECORD_NAME: &str = ".ghostex-component-files.json";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct InstalledFileRecord {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

const TRANSIENT_IO_RETRY_DELAYS_MS: &[u64] = &[50, 100, 200];

/// Longer backoff delays (1.5 s total) for folder renames during atomic component swaps: on
/// Windows, `fs::rename` on a directory fails with `ERROR_ACCESS_DENIED` (os error 5) while any
/// file inside it is held open, even read-only, by a virus scanner.
const TRANSIENT_RENAME_RETRY_DELAYS_MS: &[u64] = &[50, 100, 150, 250, 400, 550];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum IntegrityOutcome {
    Intact,
    MissingRecord,
    /// Confirmed damage: missing file, non-regular file, wrong size, wrong checksum, or malformed
    /// record.
    Damaged(String),
    /// Transient open/read/metadata failure (e.g., virus scanner holding file): NOT proven
    /// damaged; callers must not delete the installed copy.
    Unreadable(String),
}

impl IntegrityOutcome {
    pub(crate) fn is_damaged(&self) -> bool {
        matches!(self, Self::Damaged(_))
    }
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

/// Runs `op`, retrying briefly on transient open/read/lock errors before returning the last error.
pub(crate) fn retry_transient_io<T>(op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    retry_transient_io_with_delays(TRANSIENT_IO_RETRY_DELAYS_MS, op)
}

/// Runs a folder rename `op`, retrying up to 1.5 s on transient lock/access-denied errors (such
/// as Windows refusing to rename a component folder while an antivirus scanner reads a file in it).
pub(crate) fn retry_transient_rename<T>(op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    retry_transient_io_with_delays(TRANSIENT_RENAME_RETRY_DELAYS_MS, op)
}

pub(crate) fn digest_file(file: &mut File) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 128 * 1024];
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

pub(crate) fn write_and_sync(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    sync_file_ignoring_unsupported(&file)
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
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

/// Walks `staging` without following symlinks, hashes and flushes every regular file, writes
/// `.ghostex-component-files.json` (flushed), and flushes visited folders.
pub(crate) fn record_and_flush_staging(staging: &Path) -> Result<(), String> {
    let mut folders = vec![staging.to_path_buf()];
    let mut records = Vec::new();
    let mut index = 0;
    while let Some(folder) = folders.get(index).cloned() {
        index += 1;
        let entries = fs::read_dir(&folder).map_err(|error| error.to_string())?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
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
                .ok_or_else(|| "a component file name is not UTF-8".to_string())?
                .join("/");
            if relative == INSTALLED_FILES_RECORD_NAME {
                continue;
            }
            let (mut opened, can_sync) = if cfg!(windows) {
                match retry_transient_io(|| OpenOptions::new().read(true).write(true).open(&path)) {
                    Ok(file) => (file, true),
                    Err(_) => (
                        retry_transient_io(|| File::open(&path))
                            .map_err(|open_err| open_err.to_string())?,
                        false,
                    ),
                }
            } else {
                (
                    retry_transient_io(|| File::open(&path)).map_err(|error| error.to_string())?,
                    true,
                )
            };
            let (size, sha256) = digest_file(&mut opened).map_err(|error| error.to_string())?;
            if can_sync {
                sync_file_ignoring_unsupported(&opened).map_err(|error| error.to_string())?;
            }
            records.push(InstalledFileRecord {
                path: relative,
                size,
                sha256,
            });
        }
    }
    records.sort_by(|left, right| left.path.cmp(&right.path));
    let encoded = serde_json::to_vec(&records).map_err(|error| error.to_string())?;
    write_and_sync(&staging.join(INSTALLED_FILES_RECORD_NAME), &encoded)
        .map_err(|error| error.to_string())?;
    for folder in &folders {
        flush_folder(folder);
    }
    Ok(())
}

/// Checks an installed gxserver component folder against `.ghostex-component-files.json`.
/// Transient open/read/metadata errors retry briefly and return `Unreadable` rather than `Damaged`.
pub(crate) fn verify_installed_dir(
    dir: &Path,
    require_record: bool,
    verify_hashes: bool,
) -> IntegrityOutcome {
    let record_path = dir.join(INSTALLED_FILES_RECORD_NAME);
    let data = match retry_transient_io(|| fs::read(&record_path)) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return if require_record {
                IntegrityOutcome::Damaged("installed file record is missing".to_string())
            } else {
                IntegrityOutcome::MissingRecord
            };
        }
        Err(error) => {
            return IntegrityOutcome::Unreadable(format!("could not read record: {error}"));
        }
    };
    let records: Vec<InstalledFileRecord> = match serde_json::from_slice(&data) {
        Ok(records) => records,
        Err(error) => {
            return IntegrityOutcome::Damaged(format!(
                "installed file record is malformed: {error}"
            ));
        }
    };
    if records.is_empty() {
        return IntegrityOutcome::Damaged("installed file record lists no files".to_string());
    }
    for record in &records {
        if !safe_relative_path(&record.path) || !valid_sha256(&record.sha256) {
            return IntegrityOutcome::Damaged("installed file record has an invalid entry".into());
        }
        let target = dir.join(&record.path);
        let meta = match retry_transient_io(|| fs::symlink_metadata(&target)) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return IntegrityOutcome::Damaged(format!("{} is missing ({error})", record.path));
            }
            Err(error) => {
                return IntegrityOutcome::Unreadable(format!(
                    "{} could not be inspected ({error})",
                    record.path
                ));
            }
        };
        if !meta.is_file() {
            return IntegrityOutcome::Damaged(format!("{} is not a regular file", record.path));
        }
        if meta.len() != record.size {
            return IntegrityOutcome::Damaged(format!(
                "{} has {} bytes, expected {}",
                record.path,
                meta.len(),
                record.size
            ));
        }
        if verify_hashes {
            let result = retry_transient_io(|| {
                let mut opened = File::open(&target)?;
                digest_file(&mut opened)
            });
            match result {
                Ok((size, sha256)) if size == record.size && sha256 == record.sha256 => {}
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

/// Removes ONLY a Ghostex-owned component install strictly under `component_root`, refusing
/// symlinks at any segment above it.
pub(crate) fn remove_owned_install(component_root: &Path, version: &str, platform: &str) {
    let plain = |segment: &str| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.contains(['/', '\\'])
    };
    if !plain(version) || !plain(platform) {
        return;
    }
    if !component_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
    {
        return;
    }
    let version_root = component_root.join(version);
    if !version_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
    {
        return;
    }
    let target = version_root.join(platform);
    match target.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {
            let _ = fs::remove_dir_all(&target);
        }
        Ok(_) => {
            let _ = fs::remove_file(&target);
        }
        Err(_) => {}
    }
}

/// Atomically moves `staging` onto `destination` with backup and rollback, flushing `parent`
/// afterward.
pub(crate) fn replace_directory_atomically(
    staging: &Path,
    destination: &Path,
    title: &str,
) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| format!("Could not install {title}: missing parent directory"))?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let backup: PathBuf = parent.join(format!(
        ".previous-{}-{}",
        std::process::id(),
        super::unique()
    ));
    let had_previous = match destination.symlink_metadata() {
        Ok(_) => {
            retry_transient_rename(|| fs::rename(destination, &backup))
                .map_err(|error| format!("Could not preserve previous {title}: {error}"))?;
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(format!("Could not inspect previous {title}: {error}")),
    };
    if let Err(error) = retry_transient_rename(|| fs::rename(staging, destination)) {
        if had_previous {
            let _ = retry_transient_rename(|| fs::rename(&backup, destination));
        }
        return Err(format!("Could not install {title}: {error}"));
    }
    if had_previous {
        let _ = match backup.symlink_metadata() {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&backup),
            Ok(_) => fs::remove_file(&backup),
            Err(_) => Ok(()),
        };
    }
    flush_folder(parent);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ghostex-server-component-integrity-{}-{label}-{}",
                std::process::id(),
                crate::components::unique()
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

    #[test]
    fn records_files_and_catches_truncation_empty_and_same_size_corruption() {
        let dir = TempDir::new("records");
        let strings = br#"{"hello":"Hallo"}"#;
        fs::write(dir.0.join("strings.json"), strings).unwrap();

        record_and_flush_staging(&dir.0).expect("record staging");
        assert_eq!(
            verify_installed_dir(&dir.0, true, true),
            IntegrityOutcome::Intact
        );

        // Half-written file
        fs::write(dir.0.join("strings.json"), &strings[..strings.len() / 2]).unwrap();
        assert!(verify_installed_dir(&dir.0, true, false).is_damaged());

        // Same-size byte corruption
        let mut mutated = strings.to_vec();
        mutated[2] = b'X';
        fs::write(dir.0.join("strings.json"), &mutated).unwrap();
        assert_eq!(
            verify_installed_dir(&dir.0, true, false),
            IntegrityOutcome::Intact
        );
        assert!(verify_installed_dir(&dir.0, true, true).is_damaged());

        // Empty file
        fs::write(dir.0.join("strings.json"), b"").unwrap();
        assert!(verify_installed_dir(&dir.0, true, false).is_damaged());
    }

    #[test]
    fn replace_directory_atomically_replaces_existing_and_removes_backup() {
        let root = TempDir::new("atomic-replace");
        let dest = root.0.join("any");
        fs::create_dir_all(&dest).unwrap();
        fs::write(dest.join("strings.json"), b"{\"v\":1}").unwrap();

        let staging = root.0.join(".install-new");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("strings.json"), b"{\"v\":2}").unwrap();

        replace_directory_atomically(&staging, &dest, "Deutsch").expect("replace");
        assert_eq!(fs::read(dest.join("strings.json")).unwrap(), b"{\"v\":2}");
        assert!(!staging.exists());
        let siblings: Vec<_> = fs::read_dir(&root.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(siblings, vec!["any"]);
    }

    #[test]
    fn remove_owned_install_never_follows_symlinks() {
        let root = TempDir::new("owned");
        let outside = TempDir::new("outside");
        let keep = outside.0.join("keep.txt");
        fs::write(&keep, b"important").unwrap();

        // Path traversal segments must always be refused on every OS.
        remove_owned_install(&root.0, "..", "any");
        remove_owned_install(&root.0, "1.0.0", "..");
        assert!(keep.is_file(), "external file must never be deleted");

        #[cfg(unix)]
        {
            let version_root = root.0.join("1.0.0");
            fs::create_dir_all(&version_root).unwrap();
            std::os::unix::fs::symlink(&outside.0, version_root.join("any")).unwrap();
            remove_owned_install(&root.0, "1.0.0", "any");
            assert!(keep.is_file(), "external file must never be deleted");
            assert!(!version_root.join("any").exists());
        }
    }

    #[test]
    fn record_and_flush_staging_succeeds_when_file_held_read_shared() {
        let dir = TempDir::new("staging-held-read-shared");
        let file_path = dir.0.join("strings.json");
        fs::write(&file_path, br#"{"hello":"Hallo"}"#).unwrap();

        #[cfg(windows)]
        let _held = {
            use std::os::windows::fs::OpenOptionsExt as _;
            OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&file_path)
                .expect("open strings.json with FILE_SHARE_READ only")
        };

        record_and_flush_staging(&dir.0)
            .expect("record_and_flush_staging must fall back to read-only and finish");
        #[cfg(windows)]
        drop(_held);

        assert_eq!(
            verify_installed_dir(&dir.0, true, true),
            IntegrityOutcome::Intact
        );
    }

    #[test]
    fn replace_directory_atomically_retries_renames_when_files_held_read_only() {
        let root = TempDir::new("atomic-replace-held");
        let dest = root.0.join("any");
        fs::create_dir_all(&dest).unwrap();
        fs::write(dest.join("strings.json"), b"{\"v\":1}").unwrap();

        let staging = root.0.join(".install-held");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("strings.json"), b"{\"v\":2}").unwrap();

        // Hold a file in `dest` for 500 ms and a file in `staging` for 1050 ms so both folder
        // renames independently retry past the 350 ms read backoff (within the 1.5 s rename
        // backoff). On Windows, open files inside a folder make `fs::rename` fail with os error 5.
        let held_dest = File::open(dest.join("strings.json")).expect("open dest file");
        let held_staging = File::open(staging.join("strings.json")).expect("open staging file");
        let started = std::time::Instant::now();
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            drop(held_dest);
            thread::sleep(Duration::from_millis(550));
            drop(held_staging);
        });

        replace_directory_atomically(&staging, &dest, "Deutsch")
            .expect("replace_directory_atomically must retry folder renames until handles close");
        let elapsed = started.elapsed();
        releaser.join().unwrap();

        #[cfg(windows)]
        assert!(
            elapsed >= Duration::from_millis(950),
            "expected both Windows folder renames to block and retry (elapsed={elapsed:?})"
        );
        #[cfg(not(windows))]
        let _ = elapsed;

        assert_eq!(fs::read(dest.join("strings.json")).unwrap(), b"{\"v\":2}");
        assert!(!staging.exists());
    }
}
