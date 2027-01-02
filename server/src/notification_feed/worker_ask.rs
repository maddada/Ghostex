//! Coordinator-owned alerts fired directly when a worker sends a question into its coordinator's
//! Inbox (Blocked `needs-you add --holds`, Ping `needs-you add`, worker `coordinator item ask`, or
//! a built-in question escalated at 60 seconds by `coordinators/worker_question_ping.rs`).
//!
//! CDXC:Notifications 2026-12-23 DECISION:
//! GitHub #2069, user picks Q1126 (`all-inbox-questions`) and Q1127 (`alert-from-ask`,
//! `sleeping-pink-dot`, `settings-help-copy`): every worker question that lands in the
//! coordinator's Inbox alerts the user once directly from the coordinator (bell row, Needs You
//! sound, system banner, and phone `Question` push opening the coordinator's Inbox), even while
//! Settings > Notifications > Workers is Off and whether the coordinator is idle, working,
//! sleeping, or already in attention. Multiple asks filed during one worker turn coalesce into a
//! single alert without waking the coordinator or depending on closing-message wording.
//! SEE-ALSO: server/src/worker_alerts.rs (Q3241-Q3247, Q2184-Q2185),
//! apps/desktop/src/notification_feed/coordinator_ask_banners.rs (sound and system banner),
//! server/src/push/events.rs (`announce_feed_row_as`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::Value;

use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;
use crate::server::AppState;

use super::api::broadcast_notification_feed_changed;
use super::blocks::{RESET_ASK_LAST_DAY_PREFIX, WORKER_ASK_HOLDS_PREFIX};
use super::producer::session_row_heading;
use super::store::{
    bounded_notification_body, insert_notification_feed_row, mark_event_notifications_read,
    mark_worker_ask_holds, mark_worker_ask_notifications_read, notification_agent_icon,
    update_unread_notification_feed_body, NewNotificationFeedRow,
    NOTIFICATION_FEED_KIND_NEEDS_INPUT, OWNER_ASK_NOTIFICATION_PREFIX,
    RESET_ASK_NOTIFICATION_PREFIX, WORKER_ASK_NOTIFICATION_PREFIX,
};

/// Burst window used to coalesce multiple asks from the same worker when its session has no
/// recorded `workingStartedAt` turn stamp.
const COALESCE_FALLBACK_WINDOW: Duration = Duration::from_secs(15);
const MAX_COALESCED_ENTRIES: usize = 256;

#[derive(Clone, Debug)]
struct CoalescedWorkerAsk {
    row_id: String,
    turn_stamp: Option<String>,
    recorded_at: Instant,
    first_title: String,
    count: usize,
    any_holds: bool,
}

fn coalesced_map() -> &'static Mutex<HashMap<(SessionKey, SessionKey), CoalescedWorkerAsk>> {
    static MAP: OnceLock<Mutex<HashMap<(SessionKey, SessionKey), CoalescedWorkerAsk>>> =
        OnceLock::new();
    MAP.get_or_init(Mutex::default)
}

fn worker_turn_stamp(repository: &DomainRepository<'_>, worker: &SessionKey) -> Option<String> {
    let session = repository
        .get_session(&worker.0, &worker.1)
        .ok()
        .flatten()?;
    session
        .pointer("/runtimeSettings/agentActivity/workingStartedAt")
        .or_else(|| session.pointer("/runtimeSettings/workingStartedAt"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn format_worker_ask_body(first_title: &str, count: usize, any_holds: bool) -> String {
    let clean = ghostex_gx_chat_core::transcript::reference_words::reference_words(first_title);
    let clean = clean.trim();
    let raw = if count <= 1 {
        let prefix = if any_holds { "Blocked" } else { "Question" };
        if clean.is_empty() {
            format!("{prefix} waiting in Inbox")
        } else {
            format!("{prefix}: {clean}")
        }
    } else if any_holds {
        if clean.is_empty() {
            format!("{count} questions waiting in Inbox (Blocked)")
        } else {
            format!("{count} questions in Inbox (Blocked): {clean}")
        }
    } else if clean.is_empty() {
        format!("{count} questions waiting in Inbox")
    } else {
        format!("{count} questions in Inbox: {clean}")
    };
    bounded_notification_body(&raw)
}

/// Fires one coordinator-owned `needsInput` alert (bell row + desktop Needs You sound & banner +
/// phone `Question` push opening the coordinator) when a worker files one or more questions into
/// its coordinator's Inbox. Coalesces multiple asks filed during the same worker turn into a
/// single alert. Never mutates the coordinator's activity or wakes the coordinator.
/// `holds` words the alert as Blocked; `stands_still` counts it in the bell's number (blocks.rs).
pub(crate) fn notify_coordinator_worker_ask(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
    worker: &SessionKey,
    tag: &str,
    titles: &[String],
    holds: bool,
    stands_still: bool,
) {
    let non_empty_titles: Vec<&str> = titles
        .iter()
        .map(|title| title.trim())
        .filter(|title| !title.is_empty())
        .collect();
    if non_empty_titles.is_empty() {
        return;
    }
    if crate::coordinators::is_v1_silenced(db, coordinator) {
        return;
    }
    let Ok(Some(coordinator_session)) = repository.get_session(&coordinator.0, &coordinator.1)
    else {
        return;
    };
    let turn_stamp = worker_turn_stamp(repository, worker);
    let now = Instant::now();
    let map_key = (coordinator.clone(), worker.clone());

    // Coalesce multiple asks filed by the same worker during the same turn into the existing
    // unread row so we update its text in-place without triggering a second sound, banner, or push.
    {
        let mut guard = coalesced_map()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(prev) = guard.get_mut(&map_key) {
            let same_turn = match (&prev.turn_stamp, &turn_stamp) {
                (Some(a), Some(b)) => a == b,
                (None, None) => now.duration_since(prev.recorded_at) <= COALESCE_FALLBACK_WINDOW,
                _ => false,
            };
            if same_turn {
                let next_count = prev.count.saturating_add(non_empty_titles.len());
                let next_holds = prev.any_holds || holds;
                let next_body = format_worker_ask_body(&prev.first_title, next_count, next_holds);
                if update_unread_notification_feed_body(db, &prev.row_id, &next_body)
                    .unwrap_or(false)
                {
                    if stands_still {
                        let _ = mark_worker_ask_holds(db, &prev.row_id);
                    }
                    prev.count = next_count;
                    prev.any_holds = next_holds;
                    prev.recorded_at = now;
                    drop(guard);
                    broadcast_notification_feed_changed(state);
                    return;
                }
            }
        }
    }

    let first_title = non_empty_titles[0].to_string();
    let count = non_empty_titles.len();
    let body = format_worker_ask_body(&first_title, count, holds);
    let Ok((title, subtitle)) =
        session_row_heading(repository, &coordinator.0, &coordinator_session)
    else {
        return;
    };
    let event_tag = if tag.trim().is_empty() {
        uuid::Uuid::new_v4().to_string()
    } else {
        tag.trim().to_string()
    };
    let Ok(row) = insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: coordinator.0.clone(),
            session_id: coordinator.1.clone(),
            kind: NOTIFICATION_FEED_KIND_NEEDS_INPUT,
            title,
            subtitle,
            body,
            agent_name: notification_agent_icon(&coordinator_session),
            attention_event_id: Some(if stands_still {
                format!("{WORKER_ASK_HOLDS_PREFIX}{event_tag}")
            } else {
                format!("{WORKER_ASK_NOTIFICATION_PREFIX}{event_tag}")
            }),
        },
    ) else {
        return;
    };
    if let Some(row_id) = row.get("id").and_then(Value::as_str) {
        let mut guard = coalesced_map()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= MAX_COALESCED_ENTRIES {
            guard.retain(|_, entry| {
                now.duration_since(entry.recorded_at) < Duration::from_secs(3600)
            });
        }
        guard.insert(
            map_key,
            CoalescedWorkerAsk {
                row_id: row_id.to_string(),
                turn_stamp,
                recorded_at: now,
                first_title,
                count,
                any_holds: holds,
            },
        );
    }
    broadcast_notification_feed_changed(state);
    // Coordinator-owned Question push (`worker: false`, opening the coordinator directly): reaches
    // both 11.2.1+ and current phones under the phone's Questions setting even while Workers is Off.
    crate::push::announce_feed_row_as(
        state,
        repository,
        &coordinator_session,
        &row,
        crate::push::message::AlertKind::Question,
        crate::push::PushRoute::default(),
    );
}

/// One alert for the questions Ghostex just asked for itself in a chat (accounts/reset_asks/): the
/// same bell row, sound, banner and phone push as a worker's. `last_day`: a reset is lost within a
/// day, so the row counts in the bell's number. Returns the row's id.
pub(crate) fn notify_ghostex_questions(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    chat: &SessionKey,
    first_tag: &str,
    first_title: &str,
    count: usize,
    last_day: bool,
) -> Option<String> {
    let session = repository.get_session(&chat.0, &chat.1).ok()??;
    let (title, subtitle) = session_row_heading(repository, &chat.0, &session).ok()?;
    let row = insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: chat.0.clone(),
            session_id: chat.1.clone(),
            kind: NOTIFICATION_FEED_KIND_NEEDS_INPUT,
            title,
            subtitle,
            body: format_worker_ask_body(first_title, count, false),
            agent_name: notification_agent_icon(&session),
            attention_event_id: Some(if last_day {
                format!("{RESET_ASK_LAST_DAY_PREFIX}{first_tag}")
            } else {
                format!("{RESET_ASK_NOTIFICATION_PREFIX}{first_tag}")
            }),
        },
    )
    .ok()?;
    broadcast_notification_feed_changed(state);
    crate::push::announce_feed_row_as(
        state,
        repository,
        &session,
        &row,
        crate::push::message::AlertKind::Question,
        crate::push::PushRoute::default(),
    );
    row["id"].as_str().map(str::to_string)
}

/// The alert of a question only the user may answer for gxserver (owner_asks/), on the chat whose
/// Inbox shows it: like a worker's Blocked question.
pub(crate) fn notify_owner_ask(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    chat: &SessionKey,
    request_id: &str,
    asked: &str,
) {
    let Ok(Some(session)) = repository.get_session(&chat.0, &chat.1) else {
        return;
    };
    let Ok((title, subtitle)) = session_row_heading(repository, &chat.0, &session) else {
        return;
    };
    let Ok(row) = insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: chat.0.clone(),
            session_id: chat.1.clone(),
            kind: NOTIFICATION_FEED_KIND_NEEDS_INPUT,
            title,
            subtitle,
            body: format_worker_ask_body(asked, 1, true),
            agent_name: notification_agent_icon(&session),
            attention_event_id: Some(owner_ask_event(request_id)),
        },
    ) else {
        return;
    };
    broadcast_notification_feed_changed(state);
    crate::push::announce_feed_row_as(
        state,
        repository,
        &session,
        &row,
        crate::push::message::AlertKind::Question,
        crate::push::PushRoute::default(),
    );
}

fn owner_ask_event(request_id: &str) -> String {
    format!("{OWNER_ASK_NOTIFICATION_PREFIX}{request_id}")
}

/// It was answered or ended: its row goes read.
pub(crate) fn read_owner_ask(state: &AppState, db: &Connection, request_id: &str) {
    if mark_event_notifications_read(db, &owner_ask_event(request_id)).unwrap_or(0) > 0 {
        broadcast_notification_feed_changed(state);
    }
}

/// Clears any unread worker-ask feed row on `coordinator` once it has no open unsnoozed work-item
/// asks left (e.g. after the user answers or dismisses the last ask, or a 60s Ping withdraws).
pub(crate) fn clear_coordinator_worker_ask_if_none_open(
    state: &AppState,
    db: &Connection,
    coordinator: &SessionKey,
) {
    if crate::coordinators::open_unsnoozed_ask_count(db, coordinator) > 0 {
        return;
    }
    if mark_worker_ask_notifications_read(db, &coordinator.1).unwrap_or(0) > 0 {
        broadcast_notification_feed_changed(state);
    }
}
