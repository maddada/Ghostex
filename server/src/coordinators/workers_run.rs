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
use super::live::{classify_thread_live, thread_live, waits_for_users_approval};
use super::playbook::{read_metadata, write_metadata};
use super::records::{list_threads_for, SessionKey, ThreadRecord};
use super::remote_threads::list_remote_threads_for;
use super::state::{ThreadProgress, ThreadState};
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
            })
        })
}

/// A thread runs while it works, before its brief has run, while its cloud run goes on, and while
/// the job it said it waits for still runs. One that waits on somebody, is stuck or was cut off
/// does not.
fn thread_runs(thread: &ThreadRecord, session: Option<&Value>, now: &str) -> bool {
    let state = classify_thread_live(session, ThreadProgress::of(thread), now);
    match state {
        ThreadState::Working => true,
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

/// Whether a worker here waits for something only the user can grant. It has not ended, so all is
/// not done; its own alert has told the user.
pub(super) fn a_worker_waits_for_the_user(
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> bool {
    list_threads_for(repository.connection(), &key.0, &key.1).is_ok_and(|threads| {
        threads
            .iter()
            .filter(|thread| !thread.is_resolved() && thread.closed_with_coordinator_at.is_none())
            .any(|thread| {
                repository
                    .get_session(&thread.project_id, &thread.session_id)
                    .ok()
                    .flatten()
                    .is_some_and(|session| {
                        waits_for_users_approval(&session, ThreadProgress::of(thread))
                    })
            })
    })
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
/// ends says so once. Kept in the database, so a restart does not lose it.
pub(super) fn all_done_is_owed(db: &Connection, key: &SessionKey) -> bool {
    read_metadata(db, &all_done_key(key)).is_ok_and(|owed| owed == json!(true))
}

pub(super) fn owe_all_done(db: &Connection, key: &SessionKey, owed: bool) {
    if all_done_is_owed(db, key) == owed {
        return;
    }
    if owed {
        let _ = write_metadata(db, &all_done_key(key), &json!(true));
    } else {
        let _ = db.execute("DELETE FROM metadata WHERE key = ?1", [all_done_key(key)]);
    }
}
