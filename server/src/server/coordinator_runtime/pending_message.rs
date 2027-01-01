//! A message handed to a thread: whether it arrived, and what is settled after a report.

use super::*;

pub(super) fn parse_iso_ms_opt(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

pub(super) fn settle_report(
    state: &AppState,
    thread: &ThreadRecord,
    finished_text: Option<&str>,
    prompt_key: Option<&str>,
    closed: bool,
) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    // A thread reopened while its closed report was on the way is under its coordinator again.
    let still_closed = || {
        repository
            .get_session(&thread.project_id, &thread.session_id)
            .ok()
            .flatten()
            .is_none_or(|session| effective_lifecycle_state(&session) == "stopped")
    };
    if closed {
        if still_closed() {
            let _ = set_thread_resolved(&db, &thread.project_id, &thread.session_id, true);
        }
    } else {
        let reported_at =
            finished_text.and_then(|_| match take_opencode_settlement(&thread.key())? {
                OpenCodeSettlement::Unread => Some(
                    thread
                        .reported_at
                        .clone()
                        .unwrap_or(thread.created_at.clone()),
                ),
                OpenCodeSettlement::TurnEnd(at) => coordinators::iso_from_ms(at),
            });
        let _ = record_thread_report_at(
            &db,
            &thread.project_id,
            &thread.session_id,
            finished_text.map(|text| {
                if text.is_empty() {
                    "(no final message)"
                } else {
                    text
                }
            }),
            prompt_key,
            reported_at.as_deref(),
        );
    }
    let _ = schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        &thread.project_id,
        &thread.session_id,
    );
}

/// The thread's pending message, checked against its transcript: cleared once it shows up, and
/// reported to the coordinator when the thread sits idle without it. See the CDXC:Coordinators
/// 2026-10-04 note on `watch_pending_message` in server/src/coordinators/endpoint.rs.
pub(super) fn pending_delivery(
    db: &rusqlite::Connection,
    memory: &mut SupervisorMemory,
    thread: &ThreadRecord,
    session: &Value,
    state_now: ThreadState,
    now: i64,
) -> Option<ReportKind> {
    let key = thread.key();
    let (Some(excerpt), Some(sent_at)) = (
        thread.pending_message.as_deref(),
        thread.pending_message_at.as_deref(),
    ) else {
        memory.undelivered_idle_since.remove(&key);
        return None;
    };
    // A working thread is either on the message or takes it at its next input boundary, so it is
    // never reported; its transcript is still read, so a message it took clears while it works.
    let working = state_now == ThreadState::Working;
    if working {
        memory.undelivered_idle_since.remove(&key);
    }
    if memory
        .delivery_checked_at
        .get(&key)
        .is_some_and(|checked| now - checked < DELIVERY_CHECK_EVERY_MS)
    {
        return None;
    }
    memory.delivery_checked_at.insert(key.clone(), now);
    let sent_ms = parse_iso_ms_opt(sent_at).unwrap_or(now);
    let needles = coordinators::pending_message_needles(excerpt);
    let mut path = memory.transcript_paths.remove(&key).unwrap_or_default();
    // A message of only images is found by time, not text (delivery.rs `IMAGES_ONLY_PENDING_MESSAGE`).
    // Local disk-only read: `opencode_mirrors.rs` refreshes OpenCode mirrors off-tick.
    let recorded = if excerpt == coordinators::IMAGES_ONLY_PENDING_MESSAGE {
        coordinators::transcript_records_images_only_message_local(session, sent_ms, &mut path)
    } else {
        coordinators::transcript_records_message_local(session, &needles, sent_ms, &mut path)
    };
    memory.transcript_paths.insert(key.clone(), path);
    match recorded {
        Some(true) => {
            memory.undelivered_idle_since.remove(&key);
            let _ =
                clear_thread_pending_message(db, &thread.project_id, &thread.session_id, sent_at);
            // A turn too short for a tick to see it working still gets its report, unless that
            // turn was reported already.
            if !thread.observed_working {
                let _ = coordinators::mark_thread_working_for_message(
                    db,
                    &thread.project_id,
                    &thread.session_id,
                    sent_at,
                );
            }
            return None;
        }
        // No transcript to judge by yet: a missing message cannot be told from a slow agent.
        None => {
            memory.undelivered_idle_since.remove(&key);
            return None;
        }
        Some(false) => {}
    }
    // A question or a blocking screen is reported as waiting; the message follows its answer.
    if working || state_now == ThreadState::Waiting {
        memory.undelivered_idle_since.remove(&key);
        return None;
    }
    // Held in the thread's own queue: it goes out once the input box is ready, and a queued
    // message from another agent that fails already tells its sender.
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        db,
        &thread.project_id,
        &thread.session_id,
    );
    if let Some(row) = queue.queue.iter().find(|row| {
        coordinators::holds_message(&coordinators::normalize_delivery_text(&row.text), &needles)
    }) {
        memory.undelivered_idle_since.remove(&key);
        if row.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_FAILED {
            let _ =
                clear_thread_pending_message(db, &thread.project_id, &thread.session_id, sent_at);
        }
        return None;
    }
    let idle = memory
        .undelivered_idle_since
        .entry(key)
        .or_insert_with(|| (sent_at.to_string(), now));
    if idle.0 != sent_at {
        *idle = (sent_at.to_string(), now);
    }
    if now - sent_ms < UNDELIVERED_MIN_AGE_MS || now - idle.1 < UNDELIVERED_IDLE_MS {
        return None;
    }
    let evidence = crate::session_chat_notice::session_chat_watchdog_notice(
        &thread.project_id,
        &thread.session_id,
    )
    .map(|notice| notice.title);
    Some(ReportKind::Undelivered {
        sent_at: sent_at.to_string(),
        excerpt: excerpt.to_string(),
        evidence,
    })
}

pub(super) fn settle_undelivered(state: &AppState, thread: &ThreadRecord, sent_at: &str) {
    if let Ok(db) = open_gxserver_database(&state.paths) {
        let _ = clear_thread_pending_message(&db, &thread.project_id, &thread.session_id, sent_at);
    }
}
