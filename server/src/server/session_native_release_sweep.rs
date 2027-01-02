//! The Native idle release sweep: once a minute this daemon stops the agents of its idle Native
//! chats (the rules: `crate::session_native_release`), whatever the Auto Sleep setting says. The
//! stop is the ordinary sleep (`/api/sleepSession`), which keeps the conversation and its resume
//! id; the next message sent to the chat starts its agent again (session_chat_send_wake.rs).
//!
//! Each stop is marked `sleepTrigger: nativeIdle`, so the daemon's automatic-sleep declines (a
//! queued message, a question card, background work, a coordinator's active threads, a thread that
//! owes work, a chat about to be compacted) still apply; only the keep-awake lease of
//! a client that shows the chat is weighed here instead, as a longer idle time. Background work its
//! transcript shows (`session_details::session_has_running_background_work`: background commands,
//! subagents and jobs, or a tool call still waiting for its result) keeps it running for at most
//! 4 hours after its last activity (`session_native_release::busy_pin_expired`).
//!
//! SEE-ALSO: server/src/session_native_release.rs, server/src/server/session_auto_sleep_sweep.rs.

use super::*;

use crate::session_native_release::{
    busy_pin_expired, codex_writer_due, idle_since_ms, is_native_chat, release_due,
    row_allows_release,
};

/// How often the sweep runs.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// No sweep before clients have had one renewal (60 s) to report what they show again
/// (CDXC:SessionSleep 2026-09-25 in session_auto_sleep_sweep.rs).
const STARTUP_GRACE: Duration = Duration::from_secs(90);
/// The pacing between two stops (CDXC:SessionSleep 2026-06-27: gxserver and terminal teardown
/// are not hit concurrently).
const RELEASE_PACING: Duration = Duration::from_millis(350);

pub(crate) fn start_session_native_release_sweep(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        tokio::select! {
            _ = shutdown.recv() => return,
            _ = tokio::time::sleep(STARTUP_GRACE) => {}
        }
        let mut clock = crate::ticks::steady_interval(SWEEP_INTERVAL);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            run_sweep(&state).await;
        }
    });
}

async fn run_sweep(state: &Arc<AppState>) {
    let reader = state.clone();
    let targets = tokio::task::spawn_blocking(move || select_targets(&reader))
        .await
        .unwrap_or_default();
    for (index, (project_id, session_id, codex, seen)) in targets.into_iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(RELEASE_PACING).await;
        }
        let releaser = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            // Recheck after pacing, serialized with sends and host switches. If either
            // already has the lock, or the chat cannot be confirmed idle, defer this pass.
            //
            // CDXC:SessionSleep 2026-12-17 WHY:
            // GitHub #1747: only Codex took the send lock, so a Claude release raced a message's
            // wake: the wake started a new daemon and wrote the row running, then the release's
            // kill (which leaves a daemon that has its socket alone) wrote it asleep, and the
            // chat's whole tree ran for a day behind an asleep row that Sleep declined. Every
            // release now holds the lock and stops only a chat that has not moved since it was
            // picked.
            let lock = crate::acp::channel::session_switch_lock(&project_id, &session_id);
            let Ok(_guard) = lock.try_lock_owned() else {
                return;
            };
            if codex {
                if !codex_still_idle(&releaser, &project_id, &session_id) {
                    return;
                }
            } else if !still_as_picked(&releaser, &project_id, &session_id, &seen) {
                return;
            }
            let mut params = Map::new();
            params.insert("projectId".into(), Value::String(project_id));
            params.insert("reason".into(), json!("nativeIdleRelease"));
            params.insert("sessionId".into(), Value::String(session_id));
            params.insert(
                "sleepTrigger".into(),
                json!(crate::session_keep_awake::NATIVE_IDLE_SLEEP_TRIGGER),
            );
            dispatch_zmx_lifecycle_http_blocking(
                &releaser,
                "/api/sleepSession".to_string(),
                "native-idle-release".to_string(),
                params,
            );
        })
        .await;
    }
}

/// What the sweep saw of a chat when it picked it: whether it read running, and when its activity
/// last changed, its last turn started and its unsent text last changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PickedState {
    lifecycle: String,
    activity_changed_at: Option<String>,
    last_active_at: Option<String>,
    last_draft_edit_ms: Option<i64>,
}

fn picked_state(session: &Value) -> PickedState {
    let text = |pointer: &str| {
        session
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    PickedState {
        lifecycle: crate::presentation::effective_lifecycle_state(session),
        activity_changed_at: text("/runtimeSettings/agentActivity/lastChangedAt"),
        last_active_at: text("/lastActiveAt"),
        last_draft_edit_ms: text("/projectId")
            .zip(text("/sessionId"))
            .and_then(|(project, id)| crate::session_draft_start::last_edit_ms(&project, &id)),
    }
}

/// The chat still reads as it did when the sweep picked it: running, with no turn, wake or
/// activity change since.
pub(super) fn still_as_picked(
    state: &AppState,
    project: &str,
    id: &str,
    seen: &PickedState,
) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project, id) else {
        return false;
    };
    seen.lifecycle == "running" && picked_state(&session) == *seen && !sends_wait(&db, project, id)
}

/// A delayed send can be armed or firing before a queue row exists. Checks both under the send
/// lock, including a paused queue.
fn sends_wait(db: &rusqlite::Connection, project: &str, id: &str) -> bool {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM delayed_sends WHERE projectId = ?1 AND sessionId = ?2 AND state IN ('armed', 'firing'))
            OR EXISTS (SELECT 1 FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND state <> 'failed')",
        [project, id], |row| row.get::<_, bool>(0),
    ).unwrap_or(true)
}

fn codex_still_idle(state: &AppState, project: &str, id: &str) -> bool {
    let Some(host) = crate::acp::channel::channel_state(project, id) else {
        return false;
    };
    if host["family"] != "codex"
        || host["working"] != false
        || crate::acp::shared_codex_processes::agent_process(&host).is_none()
        || host["childExited"] != false
        || !host["pendingPermission"].is_null()
        || host["pendingPermissionCount"] != 0
        || !host["lastEventAtMs"]
            .as_i64()
            .map(|last| {
                last.max(crate::session_draft_start::last_edit_ms(project, id).unwrap_or(last))
            })
            .is_some_and(|last| codex_writer_due(last, chrono::Utc::now().timestamp_millis()))
    {
        return false;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project, id) else {
        return false;
    };
    let pending = sends_wait(&db, project, id);
    let now = crate::presentation::now_iso();
    let activity = crate::presentation::presentation_activity(&session, &now);
    !pending
        && crate::coordinators::task_wait::detail(project, id).is_none()
        && !crate::acp::channel::is_switching(project, id)
        && crate::acp::session_is_acp(&session)
        && session["agentId"] == "codex"
        && host["nativeSessionId"].is_string()
        && session.pointer("/runtimeSettings/agentSessionId") == Some(&host["nativeSessionId"])
        && (activity == "idle"
            || (activity == "attention"
                && crate::session_status::is_turn_complete_attention(
                    session.pointer("/runtimeSettings/agentActivity"),
                )))
        && !crate::session_approval::session_awaits_approval(&session, &now)
        && crate::connectors::waiting_connector_card(&session).is_none()
        && !crate::session_details::session_has_running_background_work(
            state, project, id, &session,
        )
}

/// The Native chats to release now, read from the same presentation snapshot every client reads.
pub(super) fn select_targets(state: &AppState) -> Vec<(String, String, bool, PickedState)> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    let Ok(snapshot) = read_cached_full_presentation_snapshot_in_sequence(state, &db, server_id)
        .map(|entry| entry.snapshot(false))
    else {
        return Vec::new();
    };
    let rows = snapshot
        .get("sessions")
        .and_then(|sessions| sessions.get("rows").or(Some(sessions)))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !rows.iter().any(is_native_chat) {
        return Vec::new();
    }
    let threads = crate::session_auto_sleep::coordinator_thread_activity(&rows);
    let memory_pressure = crate::memory_guard::read_pressure_level()
        .is_some_and(|level| level >= crate::memory_guard::PressureLevel::Warning);
    let now_ms = chrono::Utc::now().timestamp_millis();
    // A client without a recent visibility report could be showing any chat.
    // Only Codex has the same idle threshold whether visible or hidden.
    let visibility_known =
        crate::session_auto_sleep::sweep_allowed(state.event_hub.viewer_count(), now_ms);
    let mut targets = Vec::new();
    for row in rows.iter().filter(|row| row_allows_release(row)) {
        let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
        let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
            continue;
        };
        let key = (project_id.clone(), session_id.clone());
        let thread_activity = threads.get(&key);
        if thread_activity.is_some_and(|activity| activity.has_active_thread)
            || crate::coordinators::thread_owes_work(&project_id, &session_id)
            || crate::autopilot::nudge_due(&project_id, &session_id)
            || crate::acp::channel::is_switching(&project_id, &session_id)
        {
            continue;
        }
        let Ok(Some(session)) = repository.get_session(&project_id, &session_id) else {
            continue;
        };
        // A connector card waiting for the user: the agent is inside that tool call.
        if crate::connectors::waiting_connector_card(&session).is_some() {
            continue;
        }
        let activity_changed_at = session
            .pointer("/runtimeSettings/agentActivity/lastChangedAt")
            .and_then(Value::as_str);
        let Some(idle_since) = idle_since_ms(
            row,
            activity_changed_at,
            thread_activity.and_then(|activity| activity.last_thread_activity_ms),
            crate::session_draft_start::last_edit_ms(&project_id, &session_id),
        ) else {
            continue;
        };
        let codex = session["agentId"] == "codex";
        if codex {
            if crate::coordinators::task_wait::detail(&project_id, &session_id).is_some()
                || !codex_writer_due(idle_since, now_ms)
            {
                continue;
            }
        } else if !visibility_known
            || !release_due(
                idle_since,
                crate::session_keep_awake::is_held_awake(&project_id, &session_id),
                memory_pressure,
                now_ms,
            )
        {
            continue;
        }
        // Codex checks the transcript under the lock after pacing, with no stale busy timeout.
        if !codex
            && !busy_pin_expired(idle_since, now_ms)
            && crate::session_details::session_has_running_background_work(
                state,
                &project_id,
                &session_id,
                &session,
            )
        {
            continue;
        }
        targets.push((project_id, session_id, codex, picked_state(&session)));
    }
    targets
}
