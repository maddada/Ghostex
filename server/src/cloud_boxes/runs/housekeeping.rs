//! Once a minute: boxes nobody uses end, and everything stops at the daily limit. The services' own
//! timers (sleep after 5 minutes, delete after a day) hold when this computer is off.

use ghostex_gx_cloud::agentbox;

use super::hold::Hold;
use super::job;
use super::store::{self, now_ms, RunBox};
use super::{boxes, limits};
use crate::agentbox::run_boxes;
use crate::paths::GxserverPaths;

/// An unused box is deleted after this (45 minutes, SAF-2); the project's saved box stays.
const UNUSED_MS: i64 = 45 * 60 * 1000;
/// Outputs and files of old runs.
const KEEP_RUNS_MS: i64 = 3 * 24 * 3600 * 1000;
/// Deleted boxes, for what the last seven days cost (`costs.rs`).
const KEEP_BOXES_MS: i64 = 8 * 24 * 3600 * 1000;

pub(in crate::cloud_boxes) fn resume_after_start(paths: &GxserverPaths) {
    job::resume_open(paths);
}

pub(in crate::cloud_boxes) fn tick(paths: &GxserverPaths) {
    run_boxes::end_left_helper(paths);
    let Ok(rows) = store::live_boxes(paths) else {
        return;
    };
    let open = store::open_runs(paths).unwrap_or_default();
    if !open.is_empty() && limits::reached(paths) {
        // AgentBox's boxes cost nothing the limit counts.
        let paid = |run: &&store::Run| !run.provider.as_ref().is_some_and(agentbox::is);
        for run in open.iter().filter(paid) {
            let _ = job::stop(paths, &run.id, "limit");
        }
    }
    for row in rows {
        // Nothing here waits until AgentBox made a box; the next minute looks again.
        if agentbox::is(&row.provider) && run_boxes::busy() {
            continue;
        }
        // A run that starts there now has it; its box is looked at again in a minute.
        if let Some(_hold) = Hold::try_on(&row.worktree) {
            let _ = end_unused(paths, &row.id);
        }
    }
    let now = now_ms();
    for run_id in store::delete_runs_before(paths, now - KEEP_RUNS_MS, now - KEEP_BOXES_MS)
        .unwrap_or_default()
    {
        let _ = std::fs::remove_dir_all(store::run_dir(paths, &run_id));
    }
}

/// Lets a box sleep whose command ended, and deletes one nobody used for a while. Its worktree is held,
/// and everything is read again: a run may have come and gone since the list was made.
fn end_unused(paths: &GxserverPaths, box_id: &str) -> store::Answer<()> {
    let beside: Vec<RunBox> = store::live_boxes(paths)?;
    let Some(row) = beside.iter().find(|row| row.id == box_id) else {
        return Ok(());
    };
    let open = store::open_runs(paths)?;
    let mut here = open.iter().filter(|run| run.worktree == row.worktree);
    if here.clone().any(|run| run.box_name == row.name) {
        return Ok(());
    }
    if now_ms() - row.last_used_ms() > UNUSED_MS || !std::path::Path::new(&row.worktree).is_dir() {
        boxes::drop_box(paths, row)?;
        // The collected files are for every box of the worktree.
        let others = beside
            .iter()
            .any(|other| other.id != row.id && other.worktree == row.worktree);
        if !others && here.next().is_none() {
            let _ = std::fs::remove_dir_all(job::kept_files(paths, &row.worktree));
        }
    } else if row.awake_until_ms != 0 {
        // The service didn't hear that the command ended.
        boxes::keep_awake(paths, row, None);
    }
    Ok(())
}
