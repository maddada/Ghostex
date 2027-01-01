//! A worker that has been busy on one task for a long time while parts of it are still left. The
//! quiet watch (stall.rs) sees only a worker with no output, so one that is overwhelmed looked fine.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! The user picked that the worker speaks up and Ghostex watches too (huge_prompt.rs has the whole request): Ghostex tells the coordinator after about 45 minutes on one task with parts still left, the worker keeps its part and new workers take the rest. The worker's half is a rule in its brief (brief.rs). It is told once per stretch of work and never interrupts the worker.
//!
//! CDXC:Coordinators 2026-12-30 WHY:
//! The clock is the stretch of work, not the turn: a worker that waits for a background build ends its turn and starts another when the build is done, so a turn's clock would start over all day. A long task alone is no reason to wake a coordinator (a release or a slow test run takes hours and is one job), so there must also be a sign of parts left.

use rusqlite::Connection;
use serde_json::Value;

use super::records::SessionKey;

/// How long a worker is busy on one task before its coordinator hears of it.
const LONG_TASK_MS: i64 = 45 * 60_000;
/// Out of work for longer than this, its next work is a new stretch.
const BREAK_MS: i64 = 10 * 60_000;
/// How often the signs are looked for once the time is up: steps are added along the way.
const LOOK_EVERY_MS: i64 = 5 * 60_000;
/// Open steps on its work item that count as parts left.
const OPEN_STEPS: usize = 2;
/// Files changed in its newest turn that count as a job spread wide.
const MANY_FILES: usize = 15;

/// How long is long, shortened on a debug test server as the quiet rounds are.
pub fn long_task_ms() -> i64 {
    super::stall::test_scaled(LONG_TASK_MS)
}

/// A report that is due.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LongTaskDue {
    /// When the stretch of work began (epoch ms).
    pub since: i64,
    /// Why it looks like more than one worker's job.
    pub why: String,
}

/// One worker's stretch of work.
#[derive(Clone, Debug)]
pub struct LongTaskWatch {
    since: i64,
    last_working: i64,
    looked_at: i64,
    /// Why it looks like more than one worker's job, once it does: kept, so a retried report is
    /// the same text.
    why: Option<String>,
    reported: bool,
}

impl LongTaskWatch {
    pub fn new(now: i64) -> Self {
        Self {
            since: now,
            last_working: now,
            looked_at: 0,
            why: None,
            reported: false,
        }
    }

    /// It works right now. Its report when one is due; `signs` is asked only when the
    /// time is up, and at most every `LOOK_EVERY_MS`.
    pub fn observe(
        &mut self,
        now: i64,
        signs: impl FnOnce() -> Option<String>,
    ) -> Option<LongTaskDue> {
        if now - self.last_working > super::stall::test_scaled(BREAK_MS) {
            *self = Self::new(now);
        }
        self.last_working = now;
        if self.reported || now - self.since < long_task_ms() {
            return None;
        }
        if self.why.is_none() && now - self.looked_at >= super::stall::test_scaled(LOOK_EVERY_MS) {
            self.looked_at = now;
            self.why = signs();
        }
        self.why.clone().map(|why| LongTaskDue {
            since: self.since,
            why,
        })
    }

    pub fn mark_reported(&mut self) {
        self.reported = true;
    }
}

/// BLOCKING (turn_work.rs). How many files the newest turn of a worker on this computer changed.
pub fn files_changed(key: &SessionKey, session: &Value) -> usize {
    super::turn_work::turn_work(key, session).map_or(0, |turn| turn.files)
}

/// The sign that a worker's task has parts left for others, in words. `server_id` is empty for a
/// worker on this computer; `files` is what its newest turn changed, when that is known.
pub fn parts_left(
    db: &Connection,
    coordinator: &SessionKey,
    server_id: &str,
    thread: &SessionKey,
    task: &str,
    files: usize,
) -> Option<String> {
    let items = super::work::list_work_items(db, coordinator).unwrap_or_default();
    let item = items.iter().rev().find(|item| {
        item.finished_at.is_none()
            && item.dropped_at.is_none()
            && item.threads.iter().any(|on| {
                on.server_id.eq_ignore_ascii_case(server_id)
                    && on.project_id == thread.0
                    && on.session_id == thread.1
            })
    });
    if let Some(item) = item {
        let open = item.steps.iter().filter(|step| !step.done).count();
        if open >= OPEN_STEPS {
            return Some(format!(
                "{open} steps of {} are still open",
                item.reference()
            ));
        }
    }
    if files >= MANY_FILES {
        return Some(format!("it has changed {files} files"));
    }
    // One part of a split already: its brief names what the others do, so its length says nothing.
    if item.is_some_and(|item| item.parent_number.is_some()) {
        return None;
    }
    super::huge_prompt_parts(task).map(|parts| format!("its brief has about {parts} parts"))
}

/// The report's words.
pub(super) fn long_task_text(why: &str, thread_ref: &str) -> String {
    format!(
        "Ghostex thread report: busy on one task for more than {}, and {why}, so it may be too much for one worker. It is working, not stuck: don't interrupt or reload it.\n\nLook at what is left (ghostex coordinator thread {thread_ref}, and its work item). When parts are left that don't touch the files it is in, tell it which part it keeps (ghostex agents send {thread_ref} \"...\") and start workers for the rest (guide chapter `wide`). Leave it alone when it is nearly done or the rest is tangled with its part. You hear this once for this stretch of work.",
        ghostex_gx_protocol::plural(super::stall::minutes_of(long_task_ms()), "minute", "minutes")
    )
}
