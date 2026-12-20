//! `/api/storageScan`: one scan per root at a time, started or joined, and the last result per root
//! kept in memory for the next caller. The caller polls the same call until `result` is there.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use ghostex_gx_protocol::storage_component::{ScanProgress, ScanResult, StorageScanReply};

use crate::server::AppState;

/// A `fresh` call right after a scan finished joins that scan's result instead of starting
/// another: a caller polls with the same params it started with.
const FRESH_JOINS_WITHIN: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Job {
    running: bool,
    progress: Option<ScanProgress>,
    result: Option<ScanResult>,
    error: Option<String>,
    finished: Option<Instant>,
}

fn jobs() -> &'static Mutex<HashMap<String, Job>> {
    static JOBS: OnceLock<Mutex<HashMap<String, Job>>> = OnceLock::new();
    JOBS.get_or_init(Mutex::default)
}

fn with_jobs<T>(change: impl FnOnce(&mut HashMap<String, Job>) -> T) -> T {
    change(&mut jobs().lock().unwrap_or_else(PoisonError::into_inner))
}

/// Whether any scan runs now.
pub(super) fn any_running() -> bool {
    with_jobs(|jobs| jobs.values().any(|job| job.running))
}

/// Drops every kept result (the scanner was uninstalled).
pub(super) fn forget_all() {
    with_jobs(|jobs| jobs.retain(|_, job| job.running));
}

fn reply(job: &Job) -> StorageScanReply {
    if job.running {
        return StorageScanReply {
            state: "scanning".to_string(),
            progress: Some(job.progress.clone().unwrap_or_default()),
            ..StorageScanReply::default()
        };
    }
    if let Some(result) = &job.result {
        return StorageScanReply {
            state: "done".to_string(),
            result: Some(result.clone()),
            ..StorageScanReply::default()
        };
    }
    StorageScanReply {
        state: "failed".to_string(),
        error: Some(
            job.error
                .clone()
                .unwrap_or_else(|| "The scan stopped.".to_string()),
        ),
        ..StorageScanReply::default()
    }
}

/// Set when files were removed since the last scan, so the next scan walks the disk instead of
/// reading the scanner's cache.
static FILES_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Files were removed: drop every finished result, so the map never shows a deleted folder and
/// the next scan (even one polled with the same params within a minute) walks the disk again.
pub(super) fn files_changed() {
    forget_all();
    FILES_CHANGED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Starts a scan of `root` or joins the one running; answers where it stands.
pub(super) fn start_or_join(state: &Arc<AppState>, root: String, fresh: bool) -> StorageScanReply {
    if super::install::installed().is_none() {
        return StorageScanReply {
            state: "notInstalled".to_string(),
            ..StorageScanReply::default()
        };
    }
    let start = with_jobs(|jobs| {
        let job = jobs.entry(root.clone()).or_default();
        if job.running {
            return None;
        }
        let recent = job
            .finished
            .is_some_and(|finished| finished.elapsed() < FRESH_JOINS_WITHIN);
        let reuse = job.result.is_some() && (!fresh || recent);
        let failed_recently = job.error.is_some() && recent;
        if reuse || failed_recently {
            return None;
        }
        job.running = true;
        job.progress = Some(ScanProgress::default());
        job.finished = None;
        job.error = None;
        Some(())
    });
    if start.is_some() {
        let fresh = fresh || FILES_CHANGED.swap(false, std::sync::atomic::Ordering::SeqCst);
        let scan_state = state.clone();
        let scan_root = root.clone();
        let _ = std::thread::Builder::new()
            .name("storage-scan".to_string())
            .spawn(move || {
                let progress_root = scan_root.clone();
                let outcome = super::helper::scan(&scan_state, &scan_root, fresh, &mut |update| {
                    with_jobs(|jobs| {
                        if let Some(job) = jobs.get_mut(&progress_root) {
                            job.progress = Some(update);
                        }
                    });
                });
                with_jobs(|jobs| {
                    let job = jobs.entry(scan_root).or_default();
                    job.running = false;
                    job.progress = None;
                    job.finished = Some(Instant::now());
                    match outcome {
                        Ok(result) => {
                            job.result = Some(result);
                            job.error = None;
                        }
                        Err(error) => {
                            job.result = None;
                            job.error = Some(error);
                        }
                    }
                });
            });
    }
    with_jobs(|jobs| jobs.get(&root).map(reply)).unwrap_or_default()
}
