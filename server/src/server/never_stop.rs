//! Never stop for approvals: a Native chat in Full permissions gets each approval card answered
//! with Allow as soon as its host stores it, while the switch is on and confirmed
//! (packages/settings-catalog/src/never_stop.rs, where the user's decision is).
//!
//! CDXC:NativeApprovals 2026-12-05 WHY: the answer goes through the chat's own answer route as gxserver itself (`caller` `None`, as Autopilot's answers do), so it is checked against the request the host waits on first and reaches every Native agent's host the same way. It answers only an approval the host holds while its level is Full permissions: a question, a plan's "Ready to code?" (ExitPlanMode) and a removal Claude's safety check flagged as dangerous stay with the user. At Full permissions the host refuses removing a whole home, system or project folder before any card exists (acp/claude_flagged.rs), so that refusal stays, and the chat goes on without it. Codex's network asks are approved.
//! SEE-ALSO: server/src/server/agent_http.rs (calls [`card_stored`]), server/src/session_chat_send/answer_http.rs (the answer route), server/src/settings_agent_writable.rs (who may turn it on).

use serde_json::{json, Value};

use super::AppState;

/// Whether the switch is on and confirmed in this computer's settings.
fn enabled(state: &AppState) -> bool {
    crate::session_lifecycle::read_sidebar_settings(&state.paths)
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(ghostex_settings_catalog::never_stop::never_stop_on)
}

/// The approval to answer from a Native host's `state` snapshot: its `toolUseId` (`Some(None)`
/// when the host gave none), or `None` when nothing here is answered for the user.
fn approval_to_answer(host: &Value) -> Option<Option<String>> {
    if host.get("approvalLevel").and_then(Value::as_str) != Some("full-access") {
        return None;
    }
    let request = host
        .get("pendingPermission")
        .filter(|request| !request.is_null())?;
    if request.get("kind").and_then(Value::as_str) != Some("approval") {
        return None;
    }
    let tool = request
        .get("tool")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if tool.eq_ignore_ascii_case("ExitPlanMode") || tool.eq_ignore_ascii_case("exit_plan_mode") {
        return None;
    }
    if crate::acp::is_claude_flagged_removal(request.get("reason").and_then(Value::as_str)) {
        return None;
    }
    Some(
        request
            .get("toolUseId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
    )
}

/// A card was just stored for this session: when it is a Native chat's approval in Full
/// permissions and the switch is on, Allow it.
pub(crate) fn card_stored(state: &AppState, project_id: &str, session_id: &str) {
    if !enabled(state) {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    runtime.spawn(async move {
        let (project, session) = (project_id.clone(), session_id.clone());
        let host = tokio::task::spawn_blocking(move || {
            crate::acp::channel::channel_state(&project, &session)
        })
        .await
        .ok()
        .flatten();
        let Some(tool_use_id) = host.as_ref().and_then(approval_to_answer) else {
            return;
        };
        let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
            &state,
            None,
            "/api/answerSessionChatPrompt".to_string(),
            uuid::Uuid::new_v4().to_string(),
            &json!({ "params": {
                "projectId": project_id,
                "sessionId": session_id,
                "kind": "approval",
                "decision": "allow",
                "toolUseId": tool_use_id,
            } }),
        )
        .await;
        let result = if routed.response.status().is_success() {
            Ok(())
        } else {
            Err("The chat's request changed before it was answered.".to_string())
        };
        crate::audit::record(
            crate::audit::Action::new(
                "nativeApprovals.neverStop",
                "Never stop for approvals answered an approval for an agent",
            )
            .target(format!("{project_id}:{session_id}")),
            crate::audit::Actor::Ghostex,
            crate::audit::Outcome::of(&result),
            None,
        );
    });
}
