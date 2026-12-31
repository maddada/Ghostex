//! Whether a coordinator's work goes on after its own turn: the one answer to "may this chat say
//! Finished?" (`quiet_coordinator_turn_end` in quiet_turn_end.rs stores the turn end by it, and
//! every client, push, sound and dot follows what is stored).
//!
//! CDXC:Notifications 2026-12-31 DECISION:
//! User: "I just got a notification about "Finished" on my GhostX PM, even though it still has
//! workers under it. ... we don't get notifications on "Blue Dot" or "Show Blue Dot" (or
//! "Finished") on a PM that has a bunch of workers still running under it. ... We should show the
//! notification based on the actual pings and blockers that come in, not on this." The 2026-11-14
//! rule was there, but one open question switched it off, and it looked at working threads only.
//! Now a coordinator's work goes on while a thread works or still owes work, or an item waits on
//! something; a question that waits on the user has alerted by itself and is no reason to say
//! Finished either.

use rusqlite::Connection;
use serde_json::Value;

use super::live::{classify_thread_live, thread_live};
use super::records::{list_threads_for, SessionKey, ThreadRecord};
use super::remote_threads::list_remote_threads_for;
use super::state::{ThreadProgress, ThreadState};
use super::work::{derive, list_work_items, WorkContext, WorkItem};
use crate::domain::DomainRepository;

/// Why a coordinator is not finished although its turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StillOpen {
    /// A thread works or owes work, or an item waits on something that is not the user.
    WorkGoesOn,
    /// Only the user can go on: a question or an ask that alerted when it was asked.
    WaitsOnUser,
}

/// What keeps `session`, the coordinator `key`, from being finished, if anything does.
pub(crate) fn still_open(
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    session: &Value,
) -> Option<StillOpen> {
    let db = repository.connection();
    if a_thread_goes_on(repository, key) {
        return Some(StillOpen::WorkGoesOn);
    }
    let items = items_still_open(db, key);
    if items == Some(StillOpen::WorkGoesOn) {
        return items;
    }
    if crate::session_approval::session_has_question(session) {
        return Some(StillOpen::WaitsOnUser);
    }
    items
}

/// Whether any open thread of the coordinator, here or on another computer, works or still owes
/// work. A thread that waits on somebody does not count: one that waits on the user alerts by
/// itself, and one stuck waiting must not keep its coordinator quiet for good.
fn a_thread_goes_on(repository: &DomainRepository<'_>, key: &SessionKey) -> bool {
    let db = repository.connection();
    let now = crate::presentation::now_iso();
    let local = list_threads_for(db, &key.0, &key.1).is_ok_and(|threads| {
        threads
            .iter()
            .filter(|thread| !thread.is_resolved() && thread.key() != *key)
            .any(|thread| {
                let session = repository
                    .get_session(&thread.project_id, &thread.session_id)
                    .ok()
                    .flatten();
                thread_goes_on(thread, session.as_ref(), &now)
            })
    });
    local
        || list_remote_threads_for(db, key).is_ok_and(|threads| {
            threads.iter().any(|thread| {
                thread.resolved_at.is_none()
                    && thread.last_state.as_deref() == Some(ThreadState::Working.as_str())
            })
        })
}

fn thread_goes_on(thread: &ThreadRecord, session: Option<&Value>, now: &str) -> bool {
    match classify_thread_live(session, ThreadProgress::of(thread), now) {
        ThreadState::Working => true,
        // Its turn is over by its hooks, not its work: a build it started still runs, or it was
        // cut off in the middle of a turn.
        ThreadState::Finished | ThreadState::Sleeping => {
            session.is_some_and(|session| {
                crate::presentation::session_background_work_detected_at(session).is_some()
            }) || match thread_live(&thread.project_id, &thread.session_id) {
                Some(live) => live.working || live.on_cloud || live.unfinished.is_some(),
                // Right after gxserver started, the hooks read idle and the supervisor has not
                // looked yet: a thread last seen working is taken to be working still.
                None => thread.observed_working,
            }
        }
        _ => false,
    }
}

/// What the coordinator's work items leave open: an item that waits on a date, an event, a pull
/// request, a cloud run or another item goes on without the user; an open ask waits on them. An
/// ask they put off counts as nothing, and neither does an item nobody works on.
fn items_still_open(db: &Connection, key: &SessionKey) -> Option<StillOpen> {
    let items = list_work_items(db, key).ok()?;
    if !items.iter().any(may_be_open) {
        return None;
    }
    open_among(
        &items,
        &WorkContext::new(&[], &items).with_coordinator(Some(key)),
    )
}

/// Whether the item could keep the coordinator from being finished, by its row alone.
fn may_be_open(item: &WorkItem) -> bool {
    item.dropped_at.is_none()
        && ((item.status == "waiting" && item.finished_at.is_none())
            || item.asks.iter().any(|ask| ask.is_open() && !ask.withdrawn))
}

fn open_among(items: &[WorkItem], context: &WorkContext<'_>) -> Option<StillOpen> {
    let now = chrono::Utc::now();
    let mut found = None;
    for item in items.iter().filter(|item| may_be_open(item)) {
        let (status, owner) = derive(item, context);
        if status == "waiting" && owner["kind"] != "user" {
            return Some(StillOpen::WorkGoesOn);
        }
        let asks = item
            .asks
            .iter()
            .any(|ask| ask.is_open() && !ask.withdrawn && !ask.is_snoozed(now));
        if asks || status == "waiting" {
            found = Some(StillOpen::WaitsOnUser);
        }
    }
    found
}
