//! `remove`: remove paths under a scanned root by disktree's rules (removal.rs): never the root,
//! home, a mount point or a system tree, links unlinked and never followed, no shell anywhere.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use disktree_core::removal::{self, RemovalEvent, Target};
use disktree_core::scan::{self, ScanOptions};
use ghostex_gx_protocol::storage_component::{
    PathSize, RefusedPath, RemovalMode, RemoveRequest, RemoveResult,
};

use crate::seconds_to_ms;
use crate::sizes::{allocated, modified_ms};

const POLL_EVERY: Duration = Duration::from_millis(20);

pub fn run(request: &RemoveRequest) -> Result<RemoveResult, String> {
    let root = PathBuf::from(&request.root);
    if !root.is_absolute() {
        return Err(format!("{} is not a full path", request.root));
    }
    let mut result = RemoveResult::default();
    // disktree reports paths in its normal form; answer with the caller's own spelling.
    let mut asked: HashMap<PathBuf, String> = HashMap::new();
    let mut targets = Vec::new();
    for path in &request.paths {
        let candidate = PathBuf::from(path);
        if !candidate.is_absolute() {
            result.refused.push(refused(path, "it is not a full path"));
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&candidate) else {
            result.refused.push(refused(path, "it is no longer there"));
            continue;
        };
        asked.insert(removal::normalize(&candidate), path.clone());
        targets.push(Target {
            hidden: candidate
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.')),
            path: candidate,
            bytes: 0,
            is_dir: meta.is_dir(),
        });
    }

    let mut plan = removal::plan(&targets, &root);
    for blocked in &plan.blocked {
        result.refused.push(refused(
            &blocked.path.display().to_string(),
            &blocked.reason,
        ));
    }
    // Measured now, before anything goes: what each removed path took.
    let mut measured: HashMap<PathBuf, (u64, i64)> = HashMap::new();
    for target in plan.targets.iter_mut().chain(plan.covered.iter_mut()) {
        let size = measure(&target.path);
        target.bytes = size.0;
        measured.insert(target.path.clone(), size);
    }
    let covered: Vec<PathBuf> = plan
        .covered
        .iter()
        .map(|target| target.path.clone())
        .collect();
    let spelled = |path: &Path| {
        asked
            .get(path)
            .cloned()
            .unwrap_or_else(|| path.display().to_string())
    };

    if plan.targets.is_empty() {
        return Ok(result);
    }
    let mode = match request.mode {
        RemovalMode::Permanent => removal::RemovalMode::Permanent,
        RemovalMode::Trash => removal::RemovalMode::Trash,
    };
    let handle = removal::spawn(plan, mode);
    loop {
        let Some(event) = handle.poll() else {
            std::thread::sleep(POLL_EVERY);
            continue;
        };
        match event {
            RemovalEvent::Start { .. } => {}
            RemovalEvent::Item { path, outcome, .. } if path.as_os_str().is_empty() => {
                // The worker never started; nothing was touched.
                return Err(outcome
                    .err()
                    .unwrap_or_else(|| "the removal did not start".to_owned()));
            }
            RemovalEvent::Item { path, outcome, .. } => match outcome {
                Ok(()) => {
                    // Paths inside this one went with it.
                    let inside = covered.iter().filter(|inner| inner.starts_with(&path));
                    for gone in std::iter::once(&path).chain(inside) {
                        let (bytes, modified_ms) = measured.get(gone).copied().unwrap_or_default();
                        result.removed.push(PathSize {
                            path: spelled(gone),
                            bytes,
                            modified_ms,
                        });
                    }
                }
                Err(reason) => result.failed.push(refused(&spelled(&path), &reason)),
            },
            RemovalEvent::Done {
                measured_change, ..
            } => {
                result.freed_bytes = measured_change.map_or(0, |change| {
                    i64::try_from(change).unwrap_or(if change < 0 { i64::MIN } else { i64::MAX })
                });
                return Ok(result);
            }
        }
    }
}

fn refused(path: &str, reason: &str) -> RefusedPath {
    RefusedPath {
        path: path.to_owned(),
        reason: reason.to_owned(),
    }
}

/// Disk usage and newest write of `path`, not following a link and not leaving its volume.
fn measure(path: &Path) -> (u64, i64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if meta.is_dir() {
        if let Ok(tree) = scan::scan(path, ScanOptions::default()) {
            let root = tree.root();
            return (root.bytes(), seconds_to_ms(root.modified()));
        }
    }
    (allocated(&meta), modified_ms(&meta))
}
