//! Whether a coordinator's workers run: the one answer to "may this chat say Finished?"
//! (`quiet_coordinator_turn_end` in quiet_turn_end.rs stores the turn end by it, and every client,
//! push, sound and dot follows what is stored).
//!
//! CDXC:Notifications 2026-12-31 DECISION:
//! User: "I just got a notification about "Finished" on my GhostX PM, even though it still has
//! workers under it. ... We should show the notification based on the actual pings and blockers that
//! come in, not on this." Only workers that really run, or are about to, hold Finished back. An item
//! that waits for a date, repeats or is on hold does not, and neither does a dev server a finished
//! worker left running: one of them would keep the coordinator quiet for good.

use rusqlite::Connection;
use serde_json::{json, Value};

use super::idle_wait::IdleWaitReason;
use super::live::{classify_thread_live, thread_live};
use super::playbook::{read_metadata, write_metadata};
use super::records::{list_threads_for, read_thread, SessionKey, ThreadRecord};
use super::remote_stall::remote_stuck_since;
use super::remote_threads::{
    list_remote_threads_for, read_remote_thread, RemoteThreadKey, RemoteThreadRecord,
};
use super::stall::session_stuck_since;
use super::state::{
    thread_needs_user_approval, thread_wait_info, ThreadProgress, ThreadState, ThreadWaitKind,
};
use super::work::{list_work_items, until_ahead, WorkItem, WorkThread};
use crate::domain::DomainRepository;

/// Whether any open thread of the coordinator, here or on another computer, runs.
pub(super) fn workers_run(repository: &DomainRepository<'_>, key: &SessionKey) -> bool {
    let db = repository.connection();
    let now = crate::presentation::now_iso();
    let local = list_threads_for(db, &key.0, &key.1).is_ok_and(|threads| {
        threads
            .iter()
            .filter(|thread| {
                !thread.is_resolved()
                    && thread.closed_with_coordinator_at.is_none()
                    && thread.key() != *key
            })
            .any(|thread| {
                let session = repository
                    .get_session(&thread.project_id, &thread.session_id)
                    .ok()
                    .flatten();
                thread_runs(thread, session.as_ref(), &now)
            })
    });
    local
        || list_remote_threads_for(db, key).is_ok_and(|threads| {
            threads.iter().any(|thread| {
                thread.resolved_at.is_none()
                    && thread.last_state.as_deref() == Some(ThreadState::Working.as_str())
                    && remote_stuck_since(&thread.key()).is_none()
            })
        })
}

/// A thread runs while it works, before its brief has run, while its cloud run goes on, and while
/// the job it said it waits for still runs. One that waits on somebody, is stuck or was cut off
/// does not.
fn thread_runs(thread: &ThreadRecord, session: Option<&Value>, now: &str) -> bool {
    let state = classify_thread_live(session, ThreadProgress::of(thread), now);
    match state {
        ThreadState::Working => {
            session_stuck_since(&thread.project_id, &thread.session_id).is_none()
        }
        ThreadState::Finished | ThreadState::Sleeping => {
            match thread_live(&thread.project_id, &thread.session_id) {
                Some(live) => {
                    live.on_cloud
                        || live
                            .unfinished
                            .is_some_and(|(reason, _)| reason == IdleWaitReason::JobRunning)
                }
                // Right after gxserver started, the hooks read idle and the supervisor has not
                // looked yet: a thread last seen working is taken to be working still.
                None => state == ThreadState::Finished && thread.observed_working,
            }
        }
        _ => false,
    }
}

/// Since when a worker on another computer is stuck. One that computer reads as waiting, or that
/// cannot be reached now, is not known to be.
pub(super) fn remote_thread_stuck_since(thread: &RemoteThreadRecord) -> Option<i64> {
    remote_stuck_since(&thread.key())
        .filter(|_| thread.last_state.as_deref() == Some(ThreadState::Working.as_str()))
}

pub(super) struct WorkerHold {
    pub(super) held_up: bool,
    pub(super) failed: bool,
}

/// A worker that still needs help holds back the all-done alert. A snoozed question only counts
/// once it comes back. Failed workers with board items hold it back while any of their items is
/// open. A failed worker without an item holds it back until it runs again or is resolved.
///
/// CDXC:Notifications 2027-01-01 WHY:
/// A worker that stopped on an error still owes its work even after the coordinator receives the error report.
pub(super) fn worker_hold(repository: &DomainRepository<'_>, key: &SessionKey) -> WorkerHold {
    let db = repository.connection();
    let open: Vec<ThreadRecord> = list_threads_for(db, &key.0, &key.1)
        .unwrap_or_default()
        .into_iter()
        .filter(|thread| {
            !thread.is_resolved()
                && thread.closed_with_coordinator_at.is_none()
                && thread.key() != *key
        })
        .collect();
    let remote: Vec<_> = list_remote_threads_for(db, key)
        .unwrap_or_default()
        .into_iter()
        .filter(|thread| thread.resolved_at.is_none())
        .collect();
    let items = list_work_items(db, key).unwrap_or_default();
    let now = super::records::now_iso();
    let mut held_up = false;
    let mut failed = false;
    for thread in &open {
        let stuck = session_stuck_since(&thread.project_id, &thread.session_id).is_some();
        let Ok(Some(session)) = repository.get_session(&thread.project_id, &thread.session_id)
        else {
            held_up |= stuck;
            continue;
        };
        let state = classify_thread_live(Some(&session), ThreadProgress::of(thread), &now);
        if worker_failed(&session, state) {
            failed |= worker_failure_is_open("", &thread.project_id, &thread.session_id, &items);
        } else {
            held_up |=
                stuck || (state == ThreadState::Waiting && thread_needs_user_approval(&session));
        }
    }
    for thread in &remote {
        let waiting = thread.last_state.as_deref() == Some(ThreadState::Waiting.as_str());
        // The peer read expires. An already delivered failure report still holds while the
        // peer is offline, even if we never saw the worker working between polls.
        let failed_remotely = matches!(
            thread.last_state.as_deref(),
            Some("waiting" | "unreachable" | "sleeping")
        ) && super::remote_thread_read(&thread.key()).map_or_else(
            || {
                thread
                    .reported_prompt_key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("failed:"))
            },
            |read| read["failedSince"].is_string(),
        );
        if failed_remotely {
            failed |= worker_failure_is_open(
                &thread.server_id,
                &thread.project_id,
                &thread.session_id,
                &items,
            );
        } else {
            held_up |= waiting
                || (thread.last_state.as_deref() == Some("unreachable") && thread.observed_working)
                || remote_thread_stuck_since(thread).is_some();
        }
    }
    let is_open = |asker: &WorkThread| {
        if asker.server_id.is_empty() {
            open.iter().any(|thread| {
                thread.project_id == asker.project_id && thread.session_id == asker.session_id
            })
        } else {
            remote.iter().any(|thread| {
                thread.server_id == asker.server_id
                    && thread.project_id == asker.project_id
                    && thread.session_id == asker.session_id
            })
        }
    };
    let now = chrono::Utc::now();
    held_up |= items
        .iter()
        .filter(|item| item.dropped_at.is_none())
        .flat_map(|item| &item.asks)
        .any(|ask| {
            ask.is_open() && !ask.is_snoozed(now) && ask.from_thread.as_ref().is_some_and(is_open)
        });
    WorkerHold { held_up, failed }
}

/// A run that failed, or an agent that exited without finishing its work.
pub(super) fn worker_failed(session: &Value, state: ThreadState) -> bool {
    (state == ThreadState::Waiting
        && thread_wait_info(session, state)
            .is_some_and(|wait| wait.kind == ThreadWaitKind::AgentExited))
        || (state != ThreadState::Working
            && crate::accounts::api_errors::failed_turn_since(session).is_some())
}

/// An unassigned worker can be settled by resolving the thread. Assigned workers can also be
/// settled by closing their items.
pub(super) fn worker_failure_is_open(
    server_id: &str,
    project_id: &str,
    session_id: &str,
    items: &[WorkItem],
) -> bool {
    let mut assigned = items
        .iter()
        .filter(|item| {
            item.threads.iter().any(|worker| {
                worker.server_id == server_id
                    && worker.project_id == project_id
                    && worker.session_id == session_id
            })
        })
        .peekable();
    let now = chrono::Utc::now();
    assigned.peek().is_none()
        || assigned.any(|item| {
            let deferred_to_date = item.status == "waiting"
                && item.waits.iter().any(|wait| {
                    wait.over.is_empty() && wait.on == "date" && until_ahead(&wait.until, now)
                });
            item.finished_at.is_none()
                && item.dropped_at.is_none()
                && !(item.status == "later" && item.reason == "held")
                && !deferred_to_date
        })
}

/// A failed worker's alert goes read when its run or its work is settled. While its computer
/// cannot be reached, the last known failure still counts.
pub(crate) fn worker_failure_still_open(
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
    worker: &RemoteThreadKey,
) -> bool {
    let db = repository.connection();
    let (server_id, project_id, session_id) = worker;
    let still_failed = if server_id.is_empty() {
        read_thread(db, project_id, session_id).and_then(|thread| {
            let Some(thread) = thread.filter(|thread| {
                !thread.is_resolved()
                    && thread.closed_with_coordinator_at.is_none()
                    && thread.coordinator_key() == *coordinator
            }) else {
                return Ok(false);
            };
            repository
                .get_session(project_id, session_id)
                .map(|session| {
                    session.is_some_and(|session| {
                        let state = classify_thread_live(
                            Some(&session),
                            ThreadProgress::of(&thread),
                            &super::records::now_iso(),
                        );
                        crate::accounts::api_errors::failed_turn_since(&session).is_some()
                            || worker_failed(&session, state)
                    })
                })
        })
    } else {
        read_remote_thread(db, worker).map(|thread| {
            thread.is_some_and(|thread| {
                thread.resolved_at.is_none()
                    && thread.coordinator_key() == *coordinator
                    && thread.last_state.as_deref() != Some("closed")
                    && super::remote_thread_read(worker).is_none_or(|read| {
                        read["state"] == "working" || read["failedSince"].is_string()
                    })
            })
        })
    };
    still_failed.unwrap_or(true)
        && list_work_items(db, coordinator)
            .map(|items| worker_failure_is_open(server_id, project_id, session_id, &items))
            .unwrap_or(true)
}

/// Whether a worker worked and its end has not reached the coordinator yet.
pub(super) fn a_report_is_due(db: &Connection, key: &SessionKey) -> bool {
    list_threads_for(db, &key.0, &key.1).is_ok_and(|threads| {
        threads
            .iter()
            .any(|thread| !thread.is_resolved() && thread.observed_working)
    }) || list_remote_threads_for(db, key).is_ok_and(|threads| {
        threads
            .iter()
            .any(|thread| thread.resolved_at.is_none() && thread.observed_working)
    })
}

fn all_done_key(key: &SessionKey) -> String {
    format!("coordinatorAllDoneOwed/{}/{}", key.0, key.1)
}

/// Whether workers ran since the coordinator last said Finished, so the turn after the last one
/// ends says so once. Noted where a worker is first seen working (records.rs, remote_threads.rs) and
/// where a coordinator's turn ends while one runs. Kept in the database, so a restart does not lose
/// it.
pub(super) fn all_done_is_owed(db: &Connection, key: &SessionKey) -> bool {
    read_metadata(db, &all_done_key(key)).is_ok_and(|owed| owed["owed"] == true)
}

pub(super) fn owe_all_done(db: &Connection, key: &SessionKey, owed: bool) {
    if all_done_is_owed(db, key) == owed {
        return;
    }
    if owed {
        let _ = write_metadata(db, &all_done_key(key), &json!({ "owed": true }));
    } else {
        let _ = db.execute("DELETE FROM metadata WHERE key = ?1", [all_done_key(key)]);
    }
}
