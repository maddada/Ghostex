//! A worker thread's mid-work update moves its work item's In progress line instead of becoming a
//! page or a status.
//!
//! CDXC:Coordinators 2026-12-10 DECISION:
//! User (W261 Q1219 "Progress goes on the In progress row"), after a thread's "Both waits are
//! running in the background" update was published as a one-line status page titled "Machine": a
//! mid-work update changes that item's line in In progress, never a page or a status.
//! SEE-ALSO: stop_guard.rs (calls it when a Coordinator v2 thread's turn ends),
//! report_page.rs (`reply_still_working`, `progress_line`).

use rusqlite::Connection;

use super::records::{now_iso, SessionKey};
use super::work::{list_work_items, write_work_item};

/// Puts `reply`'s opening line on the In progress line of `worker`'s open work item on
/// `coordinator`, when `reply` is a progress update (it has an In progress or Kicked off section).
/// Returns whether the line changed.
pub(crate) fn note_thread_progress(
    db: &Connection,
    coordinator: &SessionKey,
    worker: &SessionKey,
    reply: &str,
) -> bool {
    if !super::report_page::reply_still_working(reply) {
        return false;
    }
    let Some(line) = super::report_page::progress_line(reply) else {
        return false;
    };
    set_thread_progress_line(db, coordinator, worker, &line)
}

/// Updates the `In progress` (`now`) line of `worker`'s open work item on `coordinator` with a
/// plain status line (used when a mid-step `needs-you status` or progress turn is held out of
/// Inbox > Finished).
pub(crate) fn set_thread_progress_line(
    db: &Connection,
    coordinator: &SessionKey,
    worker: &SessionKey,
    line: &str,
) -> bool {
    set_progress_line_where(db, coordinator, line, |item| {
        item.has_thread(&worker.0, &worker.1)
    })
}

/// [`note_thread_progress`] for a thread on another computer, matched by its server too.
pub(crate) fn note_remote_thread_progress(
    db: &Connection,
    coordinator: &SessionKey,
    worker: &(String, String, String),
    reply: &str,
) -> bool {
    if !super::report_page::reply_still_working(reply) {
        return false;
    }
    let Some(line) = super::report_page::progress_line(reply) else {
        return false;
    };
    set_progress_line_where(db, coordinator, &line, |item| {
        item.threads.iter().any(|thread| {
            thread.server_id.eq_ignore_ascii_case(&worker.0)
                && thread.project_id == worker.1
                && thread.session_id == worker.2
        })
    })
}

fn set_progress_line_where(
    db: &Connection,
    coordinator: &SessionKey,
    line: &str,
    has_worker: impl Fn(&super::work::WorkItem) -> bool,
) -> bool {
    let line = line.trim();
    if line.is_empty() {
        return false;
    }
    let Ok(items) = list_work_items(db, coordinator) else {
        return false;
    };
    let Some(mut item) = items
        .into_iter()
        .filter(|item| {
            !item.for_thread
                && item.dropped_at.is_none()
                && item.finished_at.is_none()
                && item.status != "finished"
                && has_worker(item)
        })
        .max_by(|left, right| {
            (left.status == "moving")
                .cmp(&(right.status == "moving"))
                .then_with(|| left.updated_at.cmp(&right.updated_at))
                .then_with(|| left.number.cmp(&right.number))
        })
    else {
        return false;
    };
    if item.now == line
        || super::user_handoff::now_refusal(&item.reference(), line, false).is_some()
    {
        return false;
    }
    let now = now_iso();
    item.now = line.to_string();
    item.updated_at = now.clone();
    item.record("now", line.to_string(), &now);
    write_work_item(db, coordinator, &item).is_ok()
}
