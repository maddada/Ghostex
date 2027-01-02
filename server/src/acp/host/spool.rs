//! The record of what the agent sent, kept on disk within limits.

use super::*;

const SPOOL_MAX_BYTES: u64 = 2 * 1024 * 1024;
const SPOOL_RETENTION: Duration = Duration::from_secs(24 * 60 * 60);
const SPOOL_MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const SPOOL_ACTIVE_GRACE: Duration = Duration::from_secs(60);
const SPOOL_MAX_LINE_BYTES: usize = 16 * 1024;

pub(in crate::acp) struct SpoolWriter {
    pub(super) path: PathBuf,
    file: Option<File>,
    bytes_written: u64,
    pub(super) seq: u64,
}

/// Deletes ACP spool files past [`SPOOL_RETENTION`], then trims the oldest inactive files so the
/// whole `acp-spool` folder stays within [`SPOOL_MAX_TOTAL_BYTES`].
pub(crate) fn prune_acp_spool(
    gxserver_state_dir: &Path,
    now: SystemTime,
) -> crate::storage_cleanup::Tally {
    prune_acp_spool_dir(&gxserver_state_dir.join("acp-spool"), now)
}

fn prune_acp_spool_dir(dir: &Path, now: SystemTime) -> crate::storage_cleanup::Tally {
    use crate::storage_cleanup::{remove_file, Tally};

    let mut tally = Tally::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return tally;
    };
    let mut kept: Vec<(PathBuf, fs::Metadata, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !(name.ends_with(".jsonl") || name.ends_with(".jsonl.1")) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        if now.duration_since(modified).unwrap_or_default() > SPOOL_RETENTION {
            remove_file(&path, &meta, &mut tally);
        } else {
            total_bytes = total_bytes.saturating_add(meta.len());
            kept.push((path, meta, modified));
        }
    }

    if total_bytes > SPOOL_MAX_TOTAL_BYTES {
        kept.sort_by_key(|(_, _, modified)| *modified);
        for (path, meta, modified) in kept {
            if total_bytes <= SPOOL_MAX_TOTAL_BYTES {
                break;
            }
            if now.duration_since(modified).unwrap_or_default() < SPOOL_ACTIVE_GRACE {
                continue;
            }
            let len = meta.len();
            let before = tally.files;
            remove_file(&path, &meta, &mut tally);
            if tally.files > before {
                total_bytes = total_bytes.saturating_sub(len);
            }
        }
    }

    tally
}

impl SpoolWriter {
    fn open_private_file(path: &PathBuf, truncate: bool) -> Option<File> {
        let mut options = OpenOptions::new();
        options.create(true).write(true);
        if truncate {
            options.truncate(true);
        } else {
            options.append(true);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        crate::platform::owner_only::restrict_file(path);
        Some(file)
    }

    fn sweep_stale_spools(dir: &Path) {
        let _ = prune_acp_spool_dir(dir, SystemTime::now());
    }

    /// One that keeps nothing.
    #[cfg(test)]
    pub(super) fn nowhere() -> Self {
        Self {
            path: PathBuf::new(),
            file: None,
            bytes_written: 0,
            seq: 0,
        }
    }

    pub(in crate::acp) fn open(session_id: &str) -> Self {
        let dir = crate::paths::get_gxserver_paths(None)
            .root_dir
            .join("acp-spool");
        let _ = fs::create_dir_all(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
        Self::sweep_stale_spools(&dir);
        let safe_id: String = session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .collect();
        let name = if safe_id.is_empty() {
            format!("pid-{}.jsonl", std::process::id())
        } else {
            format!("{safe_id}.jsonl")
        };
        let path = dir.join(name);
        let file = Self::open_private_file(&path, false);
        let bytes_written = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map(|m| m.len())
            .unwrap_or(0);
        Self {
            path,
            file,
            bytes_written,
            seq: 0,
        }
    }

    fn rotate(&mut self) {
        self.file = None;
        let rotated = PathBuf::from(format!("{}.1", self.path.display()));
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(&self.path, &rotated);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&rotated, fs::Permissions::from_mode(0o600));
        }
        self.file = Self::open_private_file(&self.path, true);
        self.bytes_written = 0;
    }

    pub(in crate::acp) fn append(&mut self, event: &Value) {
        self.seq += 1;
        let ts_ms = now_ms();
        let line = json!({
            "seq": self.seq,
            "tsMs": ts_ms,
            "event": event,
        });
        let Ok(mut encoded) = serde_json::to_string(&line) else {
            return;
        };
        if encoded.len() > SPOOL_MAX_LINE_BYTES {
            let preview_end = encoded.floor_char_boundary(512.min(encoded.len()));
            let summary = json!({
                "seq": self.seq,
                "tsMs": ts_ms,
                "truncatedBytes": encoded.len(),
                "preview": &encoded[..preview_end],
            });
            let Ok(compact) = serde_json::to_string(&summary) else {
                return;
            };
            encoded = compact;
        }
        encoded.push('\n');
        let write_len = encoded.len() as u64;
        if self.bytes_written.saturating_add(write_len) > SPOOL_MAX_BYTES {
            self.rotate();
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if file.write_all(encoded.as_bytes()).is_ok() {
            self.bytes_written = self.bytes_written.saturating_add(write_len);
        }
    }
}
