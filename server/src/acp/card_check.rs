//! Keeps a Native chat's stored approval card true to what its host waits on.
//!
//! CDXC:SessionStatus 2026-12-24 WHY:
//! User: "dude i can't fro the life of me approve this". The stored card is a copy the host reports, and one lost report (gxserver restarting while Autopilot answered) left a card up for an approval that was over: every place showed Allow and Deny, and every press was refused because the host waited on nothing. The host retries its report now (activity_report.rs), but a host keeps running its old build across updates, so gxserver compares the two itself: after each answer, before it refuses one, and when a host connects again.
//! SEE-ALSO: server/src/acp/waiting_request.rs (what the host waits on), server/src/session_chat_send/answer_http.rs (the answers).

use std::time::Duration;

use serde_json::{json, Map, Value};

use super::waiting_request::prompt_from_host_request;
use crate::session_chat::SessionChatInteractivePrompt;

/// After an answer the host reports by itself within a moment; the second look covers a report
/// that was slow or lost.
const AFTER_ANSWER: [Duration; 2] = [Duration::from_millis(400), Duration::from_secs(3)];

/// Checks this chat's card now, and stores what its host really waits on.
pub(crate) async fn check(state: &crate::server::AppState, project_id: &str, session_id: &str) {
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let _ =
        tokio::task::spawn_blocking(move || check_blocking(&state, &project_id, &session_id)).await;
}

/// Checks this chat's card shortly after its approval was answered.
pub(crate) fn check_after_answer(
    state: &crate::server::AppState,
    project_id: &str,
    session_id: &str,
) {
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    tokio::spawn(async move {
        for delay in AFTER_ANSWER {
            tokio::time::sleep(delay).await;
            check(&state, &project_id, &session_id).await;
        }
    });
}

fn check_blocking(state: &crate::server::AppState, project_id: &str, session_id: &str) {
    let stored = || {
        let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
        let session = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(project_id, session_id)
            .ok()
            .flatten()?;
        super::session_is_acp(&session)
            .then(|| crate::agents::session_chat_prompt_setting(&session))
    };
    let Some(before) = stored() else {
        return;
    };
    let asked_at = crate::presentation::now_iso();
    let Some(host) = super::channel::channel_state_fresh(project_id, session_id) else {
        return;
    };
    let shown = before
        .as_deref()
        .and_then(crate::session_chat::parse_stored_session_chat_prompt);
    // A card nobody can read is not judged.
    if before.is_some() && shown.is_none() {
        return;
    }
    let Some(mut event) = correction(shown.as_ref(), &host) else {
        return;
    };
    // The host reported something newer while it was asked: that report is the truth.
    if stored() != Some(before) {
        return;
    }
    let text = |key: &str| {
        host.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    event.insert("projectId".into(), json!(project_id));
    event.insert("sessionId".into(), json!(session_id));
    // As old as the question put to the host, so a later report of its own still wins.
    event.insert("statusUpdatedAt".into(), json!(asked_at));
    for (from, to) in [
        ("family", "agentName"),
        ("nativeSessionId", "agentSessionId"),
        ("transcriptPath", "agentSessionPath"),
    ] {
        if let Some(value) = text(from) {
            event.insert(to.into(), json!(value));
        }
    }
    let _ = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/ingestAgentHookEvent".to_string(),
        format!("card-check-{}", uuid::Uuid::new_v4()),
        event,
    );
}

/// The report the host owes for the card `shown`, or `None` while the two agree. Only approvals
/// are judged: some agents end their turn with a question still open for the user.
fn correction(
    shown: Option<&SessionChatInteractivePrompt>,
    host: &Value,
) -> Option<Map<String, Value>> {
    if matches!(shown, Some(SessionChatInteractivePrompt::Question { .. })) {
        return None;
    }
    let event = match host
        .get("pendingPermission")
        .filter(|request| !request.is_null())
    {
        None => {
            shown?;
            if host.get("working").and_then(Value::as_bool)? {
                json!({ "eventName": "UserPromptSubmit", "status": "working" })
            } else {
                json!({ "eventName": "SessionStart", "status": "idle" })
            }
        }
        Some(request) => {
            let waiting = prompt_from_host_request(request)?;
            // A question's card is stored by its own report only: storing a coordinator's again
            // would file its questions twice (coordinators/question_ping.rs).
            if shown.is_none() && matches!(waiting, SessionChatInteractivePrompt::Question { .. }) {
                return None;
            }
            if shown.is_some_and(|shown| same_request(shown, &waiting)) {
                return None;
            }
            // As the host reports it (host/endpoint.rs `report_activity_with_error`).
            let (tool, input) = match &waiting {
                SessionChatInteractivePrompt::Approval { tool, .. } => (
                    tool.clone(),
                    json!({ "command": request.get("summary").cloned().unwrap_or(json!("")) }),
                ),
                SessionChatInteractivePrompt::Question { .. } => (
                    "AskUserQuestion".to_string(),
                    json!({ "questions": request.get("questions").cloned().unwrap_or(json!([])) }),
                ),
            };
            let mut event = json!({
                "eventName": "PermissionRequest",
                "status": "attention",
                "toolName": tool,
                "toolInput": input,
            });
            if let Some(id) = waiting.tool_use_id() {
                event["toolUseId"] = json!(id);
            }
            if let Some(reason) = request.get("reason").filter(|reason| reason.is_string()) {
                event["approvalReason"] = reason.clone();
            }
            event
        }
    };
    event.as_object().cloned()
}

fn same_request(
    shown: &SessionChatInteractivePrompt,
    waiting: &SessionChatInteractivePrompt,
) -> bool {
    use SessionChatInteractivePrompt::Approval;
    match (shown, waiting) {
        (
            Approval {
                tool,
                summary,
                tool_use_id,
                ..
            },
            Approval {
                tool: waiting_tool,
                summary: waiting_summary,
                tool_use_id: waiting_id,
                ..
            },
        ) => match (tool_use_id, waiting_id) {
            (Some(shown), Some(waiting)) => shown == waiting,
            _ => tool == waiting_tool && summary == waiting_summary,
        },
        _ => shown == waiting,
    }
}
