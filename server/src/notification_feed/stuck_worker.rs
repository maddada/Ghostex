//! The one alert for a worker its coordinator could not get going again
//! (coordinators/stuck_told.rs says when): the coordinator's own Needs input row, sound, banner and
//! phone push, as for a worker's question. It goes read by itself once the worker moves.

use std::time::Duration;

use rusqlite::Connection;
use serde_json::Value;

use super::producer::{session_row_heading, OBSERVER_BUSY_TIMEOUT};
use super::store::*;
use crate::coordinators::{RemoteThreadKey, SessionKey};
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database_with_busy_timeout;

/// A coordinator often pushes the worker in the very turn that ends: that has this long to help.
const TIME_TO_HELP: Duration = Duration::from_secs(60);
const FAILED_SUFFIX: &str = "/failed";

fn event_of(worker: &RemoteThreadKey) -> String {
    format!(
        "{STUCK_WORKER_NOTIFICATION_PREFIX}{}/{}/{}",
        worker.0, worker.1, worker.2
    )
}

/// A session's turn ended. Is it a coordinator that leaves a stuck worker behind, the user hears of
/// it unless the worker moves within a minute.
pub(super) fn look_after_turn_end(state: &AppState, session: &Value) {
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let coordinator: SessionKey = (text("projectId").to_string(), text("sessionId").to_string());
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let waits = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
        .is_ok_and(|db| {
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            !crate::coordinators::stuck_workers_to_tell(&repository, &coordinator).is_empty()
        });
    if !waits {
        return;
    }
    let state = state.clone();
    runtime.spawn(async move {
        tokio::time::sleep(TIME_TO_HELP).await;
        let _ =
            tokio::task::spawn_blocking(move || tell_of_stuck_workers(&state, &coordinator)).await;
    });
}

/// Alerts for each worker that is still stuck and that the user was not told of. A coordinator that
/// works again may still help or ask: the end of that turn looks again.
pub(crate) fn tell_of_stuck_workers(state: &AppState, coordinator: &SessionKey) {
    let Ok(db) = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
    else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(&coordinator.0, &coordinator.1) else {
        return;
    };
    let now = crate::presentation::now_iso();
    if crate::presentation::presentation_activity(&session, &now) == "working"
        || crate::session_approval::session_has_question(&session)
    {
        return;
    }
    // Two ends of turns close to each other look at the same time.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let workers = crate::coordinators::stuck_workers_to_tell(&repository, coordinator);
    if workers.is_empty() {
        return;
    }
    let Ok((title, subtitle)) = session_row_heading(&repository, &coordinator.0, &session) else {
        return;
    };
    for worker in workers {
        // The row and that the user was told of it are stored together, or neither is.
        let Ok(transaction) = db.unchecked_transaction() else {
            return;
        };
        let Ok(row) = insert_row_superseding_nothing(
            &transaction,
            NewNotificationFeedRow {
                project_id: coordinator.0.clone(),
                session_id: coordinator.1.clone(),
                kind: NOTIFICATION_FEED_KIND_NEEDS_INPUT,
                title: title.clone(),
                subtitle: subtitle.clone(),
                body: bounded_notification_body(&if worker.failed {
                    format!("Worker stopped: {}. Its work is still open.", worker.title)
                } else {
                    format!(
                        "Worker not moving: {}. The coordinator could not get it going again.",
                        worker.title
                    )
                }),
                agent_name: notification_agent_icon(&session),
                attention_event_id: Some(if worker.failed {
                    format!("{}{FAILED_SUFFIX}", event_of(&worker.key))
                } else {
                    event_of(&worker.key)
                }),
            },
        ) else {
            continue;
        };
        if !crate::coordinators::note_stuck_worker_told(&transaction, coordinator, &worker)
            || transaction.commit().is_err()
        {
            continue;
        }
        crate::push::announce_feed_row_as(
            state,
            &repository,
            &session,
            &row,
            crate::push::message::AlertKind::Question,
            crate::push::PushRoute::default(),
        );
    }
    super::broadcast_notification_feed_changed(state);
}

/// The worker moves again, or ended: its row goes read.
pub(crate) fn stuck_worker_moves(state: &AppState, db: &Connection, worker: &RemoteThreadKey) {
    if mark_event_notifications_read(db, &event_of(worker)).unwrap_or(0) > 0 {
        super::broadcast_notification_feed_changed(state);
    }
}

/// Called by the coordinator watch even when neither chat has another turn.
pub(crate) fn read_settled_worker_failures(state: &AppState, repository: &DomainRepository<'_>) {
    let db = repository.connection();
    let Ok(mut statement) = db.prepare_cached(
        "SELECT projectId, sessionId, attentionEventId, id FROM notification_feed
         WHERE readAt IS NULL AND kind = ?1 AND attentionEventId LIKE ?2",
    ) else {
        return;
    };
    let Ok(rows) = statement.query_map(
        rusqlite::params![
            NOTIFICATION_FEED_KIND_NEEDS_INPUT,
            format!("{STUCK_WORKER_NOTIFICATION_PREFIX}%{FAILED_SUFFIX}")
        ],
        |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?, row.get(3)?)),
    ) else {
        return;
    };
    let rows: Vec<(SessionKey, String, String)> = rows.flatten().collect();
    drop(statement);
    let mut changed = false;
    for (coordinator, event, id) in rows {
        let Some(address) = event
            .strip_prefix(STUCK_WORKER_NOTIFICATION_PREFIX)
            .and_then(|event| event.strip_suffix(FAILED_SUFFIX))
        else {
            continue;
        };
        let mut address = address.split('/');
        let (Some(server), Some(project), Some(session), None) = (
            address.next(),
            address.next(),
            address.next(),
            address.next(),
        ) else {
            continue;
        };
        let worker = (server.to_string(), project.to_string(), session.to_string());
        if !crate::coordinators::worker_failure_still_open(repository, &coordinator, &worker) {
            changed |= mark_notification_read(db, &id).unwrap_or(0) > 0;
        }
    }
    if changed {
        super::broadcast_notification_feed_changed(state);
    }
}
