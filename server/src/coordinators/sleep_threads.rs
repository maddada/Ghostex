//! Which of an orchestrator's threads its Sleep Inactive Threads puts to sleep.

use serde_json::Value;

use super::records::SessionKey;

/// The project menu's Sleep Inactive test over one presentation session: awake, neither working
/// nor waiting on the user, no unanswered question card, no background shell or monitor running.
///
/// CDXC:Coordinators 2026-10-13 DECISION:
/// User: "right click on orchestrator and sleep", "Should just be sleep inactive not park"; asked whether the phone gets the item too: yes, with the same rule as the computer. `ghostex orchestrator sleep-inactive-threads` (which the phone's orchestrator menu runs) sleeps only the orchestrator's own threads that pass this test; the orchestrator, its threads' own threads and every other session are left alone, and nothing is parked.
/// SEE-ALSO: `is_inactive` and `coordinator_thread_keys` in packages/gx-core/src/sidebar_actions/bulk.rs (the desktop's twin over the same presentation fields; the two must keep the same test), apps/mobile/app/src/screens/sessions-screen/sidebar-menus.ts (the phone's row).
pub fn is_sleep_inactive_session(session: &Value) -> bool {
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    let pending_questions = session
        .get("pendingQuestionCount")
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_f64().map(|count| count as u64))
        })
        .unwrap_or(0);
    text("lifecycleState") == Some("running")
        && !matches!(text("activity"), Some("working" | "attention"))
        && !ghostex_gx_protocol::session_has_question(
            pending_questions,
            session.get("awaitingAnswer").and_then(Value::as_bool) == Some(true),
        )
        && session
            .get("backgroundWorkDetectedAt")
            .is_none_or(Value::is_null)
        // A thread gxserver reads as working by its transcript, though its hooks say it stopped
        // (live.rs).
        && text("coordinatorThreadState") != Some("working")
}

/// Whether a session is one of this orchestrator's own threads (not a thread of one of its
/// threads, never the orchestrator itself, and not one it only stands in for: left_workers.rs).
fn is_thread_of(session: &Value, coordinator: &SessionKey) -> bool {
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    session.get("coordinatorStandsIn").and_then(Value::as_bool) != Some(true)
        && text("coordinatorProjectId") == Some(coordinator.0.as_str())
        && text("coordinatorSessionId") == Some(coordinator.1.as_str())
        && !(text("projectId") == Some(coordinator.0.as_str())
            && text("sessionId") == Some(coordinator.1.as_str()))
}

/// Whether an agent in the session `opener` opened `session` (server/src/agents/subworker_links/).
fn is_subworker_of(session: &Value, opener: &SessionKey) -> bool {
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    session.get("isSubworker").and_then(Value::as_bool) == Some(true)
        && text("leadProjectId") == Some(opener.0.as_str())
        && text("leadSessionId") == Some(opener.1.as_str())
        && !(text("projectId") == Some(opener.0.as_str())
            && text("sessionId") == Some(opener.1.as_str()))
}

/// Whether `session` stands still with a red dot, or has work left under it: a thread of its or a
/// subworker it opened, or one under those, works, waits on the user, runs a background process or
/// stands still with a red dot.
///
/// SEE-ALSO: `has_busy_threads` in packages/gx-core/src/sidebar_actions/bulk.rs (the desktop's twin
/// and the user's decision; the two must keep the same test). It stays out of
/// `is_sleep_inactive_session`, which the cleanup of finished threads reads too
/// (server/src/server/work_cleanup_threads.rs).
fn has_busy_threads(sessions: &[Value], session: &Value) -> bool {
    fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
        row.get(key).and_then(Value::as_str)
    }
    let flag = |row: &Value, key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
    let present = |row: &Value, key: &str| row.get(key).is_some_and(|value| !value.is_null());
    let active = |state: Option<&str>| matches!(state, Some("working" | "waiting"));
    let mut rows = vec![session];
    let mut next = 0;
    while let Some(row) = rows.get(next).copied() {
        next += 1;
        if present(row, "blockedSince") && text(row, "lifecycleState") != Some("stopped") {
            return true;
        }
        let remote = row
            .get("coordinatorRemoteThreads")
            .and_then(Value::as_array);
        if remote
            .into_iter()
            .flatten()
            .filter(|thread| !flag(thread, "coordinatorStandsIn"))
            .any(|thread| flag(thread, "backgroundWork") || active(text(thread, "threadState")))
        {
            return true;
        }
        // Only these have rows under them, so the others never walk the list.
        if text(row, "coordinatorRole") != Some("coordinator") && !flag(row, "isLead") {
            continue;
        }
        let (Some(project_id), Some(session_id)) = (text(row, "projectId"), text(row, "sessionId"))
        else {
            continue;
        };
        let opener = (project_id.to_string(), session_id.to_string());
        for thread in sessions
            .iter()
            .filter(|thread| is_thread_of(thread, &opener) || is_subworker_of(thread, &opener))
        {
            let questions = thread.get("pendingQuestionCount").and_then(Value::as_u64);
            // Sleeping coordinators keep their open asks/questions/to-dos, sleeping Native chats
            // keep their open to-dos, and any sleeping row still shows what only the user may allow.
            if ghostex_gx_protocol::session_has_question(
                questions.unwrap_or(0),
                flag(thread, "awaitingAnswer"),
            ) || flag(thread, "awaitingApproval")
            {
                return true;
            }
            if text(thread, "lifecycleState") == Some("running")
                && (text(thread, "activity") == Some("working")
                    || present(thread, "backgroundWorkDetectedAt")
                    || active(text(thread, "coordinatorThreadState")))
            {
                return true;
            }
            if !rows.iter().any(|seen| std::ptr::eq(*seen, thread)) {
                rows.push(thread);
            }
        }
    }
    false
}

/// The orchestrator's threads Sleep Inactive Threads sleeps, in the snapshot's session order.
pub fn inactive_thread_sessions(sessions: &[Value], coordinator: &SessionKey) -> Vec<SessionKey> {
    sessions
        .iter()
        .filter(|session| {
            is_thread_of(session, coordinator)
                && is_sleep_inactive_session(session)
                && session.get("awaitingApproval").and_then(Value::as_bool) != Some(true)
                && !has_busy_threads(sessions, session)
        })
        .filter_map(|session| {
            Some((
                session.get("projectId")?.as_str()?.to_string(),
                session.get("sessionId")?.as_str()?.to_string(),
            ))
        })
        .collect()
}
