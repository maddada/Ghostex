//! Once a minute: boxes nobody uses end, and everything stops at the daily limit. The services' own
//! timers (sleep after 5 minutes, delete after a day) hold when this computer is off.

use super::job;
use super::store::{self, now_ms};
use super::{boxes, limits};
use crate::paths::GxserverPaths;
use ghostex_gx_protocol::cloud_box::CloudProviderId;

/// Boat has no pause of its own: Ghostex stops a box this long after its last command.
const BOAT_IDLE_MS: i64 = 5 * 60 * 1000;
/// An unused box is deleted after this; the project's saved box stays.
const UNUSED_MS: i64 = 3 * 3600 * 1000;
/// Outputs and files of old runs.
const KEEP_RUNS_MS: i64 = 3 * 24 * 3600 * 1000;

pub(in crate::cloud_boxes) fn resume_after_start(paths: &GxserverPaths) {
    job::resume_open(paths);
}

pub(in crate::cloud_boxes) fn tick(paths: &GxserverPaths) {
    let Ok(rows) = store::live_boxes(paths) else {
        return;
    };
    let open = store::open_runs(paths).unwrap_or_default();
    if !open.is_empty() && limits::reached(paths) {
        for run in &open {
            let _ = job::stop(paths, &run.id, "limit");
        }
    }
    let now = now_ms();
    for row in rows {
        let busy = open
            .iter()
            .any(|run| run.worktree == row.worktree && run.box_name == row.name);
        if busy {
            continue;
        }
        if row.awake_until_ms != 0 {
            // The service didn't hear that the command ended.
            boxes::keep_awake(paths, &row, None);
        }
        let unused = now - row.last_used_ms();
        if unused > UNUSED_MS || !std::path::Path::new(&row.worktree).is_dir() {
            if boxes::drop_box(paths, &row).is_ok() {
                let _ = std::fs::remove_dir_all(job::kept_files(paths, &row.worktree));
            }
        } else if row.provider == CloudProviderId::Boat && !row.stopped && unused > BOAT_IDLE_MS {
            if let Ok(remote) = boxes::remote(paths, &row) {
                if remote.ops.stop(&remote.target).is_ok() {
                    let _ = store::change_box(paths, &row.id, |row| row.stopped = true);
                }
            }
        }
    }
    for run_id in store::delete_runs_before(paths, now - KEEP_RUNS_MS).unwrap_or_default() {
        let _ = std::fs::remove_dir_all(store::run_dir(paths, &run_id));
    }
}
