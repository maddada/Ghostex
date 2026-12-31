//! Which stuck workers of a coordinator the user has yet to hear of.
//!
//! CDXC:Notifications 2026-12-31 DECISION (coordinator of the Ghostex work, on the user's R1011):
//! A stuck worker is its coordinator's to get going again. When it stays stuck after the coordinator
//! was told, and the coordinator ends its turn without asking the user, the user gets exactly one
//! alert that names the worker, never a second one for the same worker, here or on another computer.
//! SEE-ALSO: notification_feed/stuck_worker.rs (the alert).

use rusqlite::Connection;
use serde_json::{json, Value};

use super::live::classify_thread_live;
use super::playbook::{read_metadata, write_metadata};
use super::records::{list_threads_for, read_coordinator, SessionKey};
use super::remote_stall::any_remote_stuck;
use super::remote_threads::{list_remote_threads_for, RemoteThreadKey};
use super::stall::{any_session_stuck, quiet_round_ms, thread_stuck_since};
use super::state::{ThreadProgress, ThreadState};
use super::work::{list_work_items, WorkItem, WorkThread};
use super::workers_run::remote_thread_stuck_since;
use crate::domain::DomainRepository;

/// A stuck worker; the server is empty for this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StuckWorker {
    pub(crate) key: RemoteThreadKey,
    pub(crate) title: String,
}

/// Whether any thread, here or on another computer, is stuck: asked before a database is opened.
pub(crate) fn anything_is_stuck() -> bool {
    any_remote_stuck() || any_session_stuck()
}

fn told_key(coordinator: &SessionKey) -> String {
    format!("coordinatorStuckTold/{}/{}", coordinator.0, coordinator.1)
}

/// The coordinator's workers that are stuck, that the user was not told of, and that the coordinator
/// asked the user nothing about since it knew. With Workers on, a stuck worker here had its row the
/// moment it got stuck (server/session_stall_runtime.rs).
pub(crate) fn stuck_workers_to_tell(
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) -> Vec<StuckWorker> {
    let db = repository.connection();
    if !read_coordinator(db, &coordinator.0, &coordinator.1).is_ok_and(|record| record.is_some())
        || super::is_v1_silenced(db, coordinator)
    {
        return Vec::new();
    }
    let mut stuck: Vec<(StuckWorker, i64)> = Vec::new();
    if !crate::worker_alerts::worker_alerts().rows() {
        let now = super::records::now_iso();
        for thread in list_threads_for(db, &coordinator.0, &coordinator.1).unwrap_or_default() {
            if thread.is_resolved()
                || thread.closed_with_coordinator_at.is_some()
                || thread.key() == *coordinator
            {
                continue;
            }
            let Some(since) = thread_stuck_since(&thread.project_id, &thread.session_id) else {
                continue;
            };
            let Ok(Some(session)) = repository.get_session(&thread.project_id, &thread.session_id)
            else {
                continue;
            };
            let state = classify_thread_live(Some(&session), ThreadProgress::of(&thread), &now);
            if state == ThreadState::Waiting {
                continue;
            }
            let title = session["title"].as_str().unwrap_or_default().trim();
            let title = if title.is_empty() {
                thread.task.trim()
            } else {
                title
            };
            stuck.push((
                StuckWorker {
                    key: (
                        String::new(),
                        thread.project_id.clone(),
                        thread.session_id.clone(),
                    ),
                    title: title.to_string(),
                },
                since,
            ));
        }
    }
    for thread in list_remote_threads_for(db, coordinator).unwrap_or_default() {
        if thread.resolved_at.is_some() {
            continue;
        }
        if let Some(since) = remote_thread_stuck_since(&thread) {
            let title = if thread.title.trim().is_empty() {
                &thread.task
            } else {
                &thread.title
            };
            stuck.push((
                StuckWorker {
                    key: thread.key(),
                    title: title.trim().to_string(),
                },
                since,
            ));
        }
    }
    if stuck.is_empty() {
        return Vec::new();
    }
    let told = read_told(db, coordinator);
    let items = list_work_items(db, coordinator).unwrap_or_default();
    stuck
        .into_iter()
        .filter(|(worker, since)| {
            !told.contains(&json!(worker.key))
                // The coordinator first hears of it one round after the last output.
                && !asked_about(&items, &worker.key, since + quiet_round_ms())
        })
        .map(|(worker, _)| worker)
        .collect()
}

/// Whether the coordinator put a question of its own to the user since `since`, answered or not, on
/// an item `worker` works on.
fn asked_about(items: &[WorkItem], worker: &RemoteThreadKey, since: i64) -> bool {
    let is_the_worker = |thread: &WorkThread| {
        thread.server_id == worker.0
            && thread.project_id == worker.1
            && thread.session_id == worker.2
    };
    items
        .iter()
        .filter(|item| item.threads.iter().any(is_the_worker))
        .flat_map(|item| &item.asks)
        .filter(|ask| ask.from_thread.is_none())
        .filter_map(|ask| crate::session_status::parse_iso_ms(&ask.asked_at))
        .any(|asked| asked >= since)
}

fn read_told(db: &Connection, coordinator: &SessionKey) -> Vec<Value> {
    read_metadata(db, &told_key(coordinator))
        .ok()
        .and_then(|told| told["workers"].as_array().cloned())
        .unwrap_or_default()
}

/// Keeps that the user is told of `worker`. Returns whether that could be stored: an alert that
/// cannot be remembered would come again at every turn.
pub(crate) fn note_stuck_worker_told(
    db: &Connection,
    coordinator: &SessionKey,
    worker: &StuckWorker,
) -> bool {
    let mut told = read_told(db, coordinator);
    told.push(json!(worker.key));
    write_metadata(db, &told_key(coordinator), &json!({ "workers": told })).is_ok()
}
