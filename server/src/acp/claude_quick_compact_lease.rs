//! Cross-process per-chat prepare lock and overlapping disk-space budget for Claude Quick Compact.
//!
//! Ensures at most one host prepares a summary for a given Claude chat at a time, and verifies the
//! transcript volume has enough free space for this copy plus any sibling Quick Compacts still
//! being written plus a safety reserve before reading or copying a multi-GiB transcript.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Free space kept on the transcript volume beyond this copy and any sibling Quick Compacts
/// still being written, so speculative preparation never fills a tight disk.
pub(crate) const DISK_RESERVE_BYTES: u64 = 512 * 1024 * 1024;

const PREPARING_SUBDIR: &str = "preparing";
const BUDGET_LOCK_FILE: &str = "budget.lock";

/// Metadata recorded beside a per-chat Quick Compact lock so concurrent hosts on the same volume
/// account for each other's still-unwritten copy bytes before checking free disk space.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrepareMeta {
    pid: u32,
    volume: Option<String>,
    expected_bytes: u64,
    copy_path: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LeaseError {
    AlreadyPreparing,
    NotEnoughSpace { available: u64, required: u64 },
    Io(String),
}

/// Exclusive per-chat lock and disk-space reservation held while Quick Compact prepares a copy.
///
/// CDXC:AgentProviders 2026-12-29 WHY:
/// Separate `.lock` (empty, locked with `File::try_lock`) and `.json` (unlocked metadata) files
/// are serialized under `budget.lock`: on Windows `File::try_lock` takes a mandatory whole-file
/// lock that prevents sibling hosts from reading reservation bytes out of a locked file, and
/// serializing opens and unlinks under `budget.lock` avoids the Unix flock-unlink inode race.
pub(crate) struct PrepareLease {
    dir: PathBuf,
    key: String,
    lock_path: PathBuf,
    meta_path: PathBuf,
    lock_file: Option<File>,
}

impl Drop for PrepareLease {
    fn drop(&mut self) {
        let budget = open_lock_file(&self.dir.join(BUDGET_LOCK_FILE))
            .ok()
            .and_then(|file| file.lock().ok().map(|()| file));
        let _ = fs::remove_file(&self.meta_path);
        // Close the handle before unlinking so Windows allows immediate removal.
        drop(self.lock_file.take());
        let _ = fs::remove_file(&self.lock_path);
        drop(budget);
    }
}

/// Default folder under `runtime_dir` holding live Quick Compact prepare locks and reservations.
pub(crate) fn default_lock_dir() -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .runtime_dir
        .join("quick-compact")
        .join(PREPARING_SUBDIR)
}

/// Acquires the exclusive per-chat Quick Compact lock for `source` before scanning the transcript,
/// so two hosts never prepare the same chat concurrently. Call [`PrepareLease::reserve_disk_space`]
/// once the expected copy size is known, before writing the copy.
pub(crate) fn acquire_chat_lock(lock_dir: &Path, source: &str) -> Result<PrepareLease, LeaseError> {
    let budget = open_lock_file(&lock_dir.join(BUDGET_LOCK_FILE))
        .map_err(|err| LeaseError::Io(err.to_string()))?;
    budget
        .lock()
        .map_err(|err| LeaseError::Io(err.to_string()))?;

    let key = prepare_lock_key(source);
    let lock_path = lock_dir.join(format!("chat-{key}.lock"));
    let meta_path = lock_dir.join(format!("chat-{key}.json"));

    let chat_file = open_lock_file(&lock_path).map_err(|err| LeaseError::Io(err.to_string()))?;
    match chat_file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(LeaseError::AlreadyPreparing),
        Err(TryLockError::Error(err)) => return Err(LeaseError::Io(err.to_string())),
    }

    drop(budget);
    Ok(PrepareLease {
        dir: lock_dir.to_path_buf(),
        key,
        lock_path,
        meta_path,
        lock_file: Some(chat_file),
    })
}

impl PrepareLease {
    /// Verifies the volume holding `target_path` has enough free space for `expected_bytes`, any
    /// sibling in-flight Quick Compacts on the same volume, and `reserve_bytes`, then records this
    /// preparation's reservation metadata for peers.
    pub(crate) fn reserve_disk_space(
        &mut self,
        target_path: &Path,
        copy_path: &Path,
        expected_bytes: u64,
        reserve_bytes: u64,
        free_space_override: Option<u64>,
    ) -> Result<(), LeaseError> {
        let budget = open_lock_file(&self.dir.join(BUDGET_LOCK_FILE))
            .map_err(|err| LeaseError::Io(err.to_string()))?;
        budget
            .lock()
            .map_err(|err| LeaseError::Io(err.to_string()))?;

        let my_volume = crate::platform::disk_space::volume_key(target_path);
        let mut in_flight_bytes: u64 = 0;
        let mut active_keys: HashSet<String> = HashSet::new();
        active_keys.insert(self.key.clone());
        let mut json_files: Vec<(String, PathBuf)> = Vec::new();

        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if let Some(stem) = name
                    .strip_prefix("chat-")
                    .and_then(|s| s.strip_suffix(".json"))
                {
                    json_files.push((stem.to_string(), path));
                    continue;
                }
                let Some(stem) = name
                    .strip_prefix("chat-")
                    .and_then(|s| s.strip_suffix(".lock"))
                else {
                    continue;
                };
                if stem == self.key {
                    continue;
                }
                let peer_meta_path = self.dir.join(format!("chat-{stem}.json"));
                let Ok(peer_file) = OpenOptions::new().read(true).write(true).open(&path) else {
                    continue;
                };
                match peer_file.try_lock() {
                    Ok(()) => {
                        // Stale lock left by a crashed host: release before unlinking for Windows.
                        drop(peer_file);
                        let _ = fs::remove_file(&peer_meta_path);
                        let _ = fs::remove_file(&path);
                    }
                    Err(TryLockError::WouldBlock) => {
                        active_keys.insert(stem.to_string());
                        if let Ok(text) = fs::read_to_string(&peer_meta_path) {
                            if let Ok(meta) = serde_json::from_str::<PrepareMeta>(&text) {
                                if same_volume(my_volume.as_deref(), meta.volume.as_deref()) {
                                    let written =
                                        fs::metadata(&meta.copy_path).map(|m| m.len()).unwrap_or(0);
                                    in_flight_bytes = in_flight_bytes.saturating_add(
                                        meta.expected_bytes.saturating_sub(written),
                                    );
                                }
                            }
                        }
                    }
                    Err(TryLockError::Error(_)) => {}
                }
            }
        }
        for (stem, path) in json_files {
            if !active_keys.contains(&stem) {
                let _ = fs::remove_file(path);
            }
        }

        let available = free_space_override
            .or_else(|| crate::platform::disk_space::available_bytes(target_path));
        let required = expected_bytes
            .saturating_add(in_flight_bytes)
            .saturating_add(reserve_bytes);
        if let Some(free) = available {
            if free < required {
                return Err(LeaseError::NotEnoughSpace {
                    available: free,
                    required,
                });
            }
        }

        let meta = PrepareMeta {
            pid: std::process::id(),
            volume: my_volume,
            expected_bytes,
            copy_path: copy_path.to_path_buf(),
        };
        if let Ok(payload) = serde_json::to_vec(&meta) {
            let _ = write_private_file(&self.meta_path, &payload);
        }

        drop(budget);
        Ok(())
    }
}

/// Acquires the per-chat Quick Compact lock for `source` and immediately reserves disk space.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn acquire_prepare_lease(
    lock_dir: &Path,
    source: &str,
    target_path: &Path,
    copy_path: &Path,
    expected_bytes: u64,
    reserve_bytes: u64,
    free_space_override: Option<u64>,
) -> Result<PrepareLease, LeaseError> {
    let mut lease = acquire_chat_lock(lock_dir, source)?;
    lease.reserve_disk_space(
        target_path,
        copy_path,
        expected_bytes,
        reserve_bytes,
        free_space_override,
    )?;
    Ok(lease)
}

fn prepare_lock_key(source: &str) -> String {
    let clean = !source.is_empty()
        && source.len() <= 80
        && source
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if clean {
        return source.to_string();
    }
    let prefix: String = source
        .chars()
        .take(32)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let hash = Sha256::digest(source.as_bytes());
    let suffix = hex::encode(&hash[..8]);
    if prefix.is_empty() {
        suffix
    } else {
        format!("{prefix}-{suffix}")
    }
}

fn open_lock_file(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
    }
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    file.write_all(bytes)?;
    file.flush()
}

fn same_volume(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prevents_preparing_the_same_chat_twice_and_cleans_stale_locks() {
        let root = tempfile::tempdir().unwrap();
        let lock_dir = root.path().join("preparing");
        let source = root.path().join("chat-a.jsonl");
        fs::write(&source, "{}\n").unwrap();
        let copy_a = root.path().join("copy-a.jsonl");
        let copy_b = root.path().join("copy-b.jsonl");

        // Seed an unlocked stale lock + orphan metadata file to simulate a crashed host.
        fs::create_dir_all(&lock_dir).unwrap();
        let stale_lock = lock_dir.join("chat-crashed.lock");
        let stale_meta = lock_dir.join("chat-crashed.json");
        fs::write(&stale_lock, "").unwrap();
        fs::write(
            &stale_meta,
            r#"{"pid":999999,"volume":null,"expectedBytes":999999999,"copyPath":"/nonexistent"}"#,
        )
        .unwrap();

        let lease_a = acquire_prepare_lease(
            &lock_dir,
            "chat-a",
            &source,
            &copy_a,
            1_000,
            500,
            Some(2_000),
        )
        .expect("stale lock is cleaned and chat-a acquires");
        assert!(!stale_lock.exists() && !stale_meta.exists());

        // Preparing the exact same chat concurrently is rejected immediately.
        let dup = acquire_prepare_lease(
            &lock_dir,
            "chat-a",
            &source,
            &copy_a,
            1_000,
            500,
            Some(2_000),
        );
        assert_eq!(dup.err(), Some(LeaseError::AlreadyPreparing));

        // A different chat can prepare concurrently when space allows.
        let lease_b =
            acquire_prepare_lease(&lock_dir, "chat-b", &source, &copy_b, 400, 500, Some(2_000))
                .expect("chat-b acquires beside chat-a (1000 + 400 + 500 <= 2000)");
        drop(lease_b);
        drop(lease_a);

        // Once released, chat-a can be prepared again and its lock files were removed.
        assert!(!lock_dir.join("chat-chat-a.lock").exists());
        assert!(!lock_dir.join("chat-chat-a.json").exists());
        let again = acquire_prepare_lease(
            &lock_dir,
            "chat-a",
            &source,
            &copy_a,
            1_000,
            500,
            Some(2_000),
        );
        assert!(again.is_ok());
    }

    #[test]
    fn checks_disk_space_and_accounts_for_overlapping_reservations() {
        let root = tempfile::tempdir().unwrap();
        let lock_dir = root.path().join("preparing");
        let source = root.path().join("chat.jsonl");
        fs::write(&source, "{}\n").unwrap();
        let copy_a = root.path().join("copy-a.jsonl");
        let copy_b = root.path().join("copy-b.jsonl");

        // Below expected + reserve -> skipped without leaving a lock behind.
        let tight =
            acquire_prepare_lease(&lock_dir, "chat-a", &source, &copy_a, 500, 500, Some(999));
        assert_eq!(
            tight.err(),
            Some(LeaseError::NotEnoughSpace {
                available: 999,
                required: 1_000,
            })
        );
        assert!(!lock_dir.join("chat-chat-a.lock").exists());

        // Exact boundary succeeds.
        let lease_a =
            acquire_prepare_lease(&lock_dir, "chat-a", &source, &copy_a, 500, 500, Some(1_000))
                .expect("exact boundary fits");

        // Overlapping sibling: chat-a has written 0 of 500 bytes, so chat-b needs 300 + 500 + 500 = 1300.
        let overlap_tight =
            acquire_prepare_lease(&lock_dir, "chat-b", &source, &copy_b, 300, 500, Some(1_299));
        assert_eq!(
            overlap_tight.err(),
            Some(LeaseError::NotEnoughSpace {
                available: 1_299,
                required: 1_300,
            })
        );

        // Once chat-a has written 300 bytes to disk (already reflected in OS free space), only 200
        // unwritten bytes remain reserved, so chat-b needs 300 + 200 + 500 = 1000.
        fs::write(&copy_a, vec![b'x'; 300]).unwrap();
        let lease_b =
            acquire_prepare_lease(&lock_dir, "chat-b", &source, &copy_b, 300, 500, Some(1_000))
                .expect("written bytes are not double-counted");
        drop(lease_b);
        drop(lease_a);
    }

    #[test]
    fn sanitizes_unusual_session_ids_without_collisions() {
        let a = prepare_lock_key("../a/b");
        let b = prepare_lock_key(".._a_b");
        assert_ne!(a, b);
        assert!(!a.contains('/') && !a.contains('.'));
        assert_eq!(
            prepare_lock_key("550e8400-e29b-41d4-a716-446655440000"),
            "550e8400-e29b-41d4-a716-446655440000"
        );
    }
}
