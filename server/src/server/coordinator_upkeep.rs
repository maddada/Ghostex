//! What the coordinator supervisor looks after every few minutes: work that has waited a day on a
//! question (coordinators/question_waits.rs), and coordinators nobody writes to that have not read
//! what their finished workers left open (coordinators/left_over_points.rs).

use super::*;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

use super::coordinator_active_sends::{enqueue_active_send, PendingActiveSend};
use crate::coordinators::{self, CoordinatorKeyLifecycle, SessionKey};

const EVERY_MS: i64 = 5 * 60_000;

/// Runs once every five minutes, the first time five minutes after a start, when the chats have
/// been read. Whether a coordinator's work changed.
pub(super) fn run_when_due(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    keys: &[CoordinatorKeyLifecycle],
    now: i64,
) -> bool {
    static NEXT_MS: AtomicI64 = AtomicI64::new(0);
    match NEXT_MS.load(Ordering::Relaxed) {
        0 => {
            NEXT_MS.store(now + EVERY_MS, Ordering::Relaxed);
            return false;
        }
        next if now < next => return false,
        _ => NEXT_MS.store(now + EVERY_MS, Ordering::Relaxed),
    }
    wake_for_left_over_points(state, db, repository, now);
    let mut changed = false;
    for coordinator in keys {
        if !matches!(
            coordinator.lifecycle_state.as_deref(),
            None | Some("stopped")
        ) {
            changed |= look_at_question_waits(state, db, repository, &coordinator.key);
        }
    }
    changed
}

fn wake_for_left_over_points(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    now: i64,
) {
    for (key, oldest) in coordinators::coordinators_with_waiting_points(db, now) {
        let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
            continue;
        };
        if !coordinator_runtime::coordinator_is_open(state, &key)
            || super::coordinator_compaction::is_holding_reports(&key)
            || crate::accounts::reset_used::waits_at_usage_limit(state, &session)
        {
            continue;
        }
        enqueue_active_send(
            db,
            PendingActiveSend {
                request_id: format!("left-over-points:{}:{oldest}", key.1),
                target: key,
                remote_server_id: None,
                message: coordinators::LEFT_OVER_WAKE.to_string(),
                scope_sync: None,
            },
        );
    }
}

fn look_at_question_waits(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> bool {
    let waited_on = coordinators::questions_waited_a_day_on(db, key);
    if waited_on.is_empty() {
        return false;
    }
    let _ = crate::session_needs_you::remind_of(state, db, repository, key, &waited_on);
    // Marks a waited-on form or page as a reminder, and reads the chat's tags.
    crate::session_chat_open_questions::refresh(state, &key.0, &key.1, None);
    let Ok(tags) = crate::session_chat_open_questions::read_question_tags(
        state, db, repository, &key.0, &key.1, false,
    ) else {
        return false;
    };
    let chat: HashMap<String, bool> = tags["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["tag"].as_str()?.to_string(), row["settled"].as_bool()?)))
        .collect();
    let is_here = |server_id: &str| {
        server_id.is_empty() || server_id.eq_ignore_ascii_case(state.metadata.server_id.as_str())
    };
    coordinators::end_waits_on_past_questions(db, key, |item, tag| {
        chat.get(tag)
            .copied()
            .or_else(|| crate::session_needs_you::todo_tag_state(db, key, tag))
            .or_else(|| {
                // A worker's own page, whose answers go straight to the worker.
                item.threads
                    .iter()
                    .filter(|thread| is_here(&thread.server_id))
                    .find_map(|thread| {
                        crate::session_chat_open_questions::published_page_tags(
                            &state.paths.root_dir,
                            db,
                            &(thread.project_id.clone(), thread.session_id.clone()),
                        )
                        .get(tag)
                        .map(|(settled, _, _)| *settled)
                    })
            })
            // A worker on another computer may hold it, which can't be read from here: still open.
            .or_else(|| {
                item.threads
                    .iter()
                    .any(|thread| !is_here(&thread.server_id))
                    .then_some(false)
            })
    })
    .unwrap_or(false)
}
