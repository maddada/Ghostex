//! Force stop on the "Agent not responding" card: ends the agent of a chat whose Stop it ignored.
//!
//! CDXC:SessionChat 2026-11-28 DECISION:
//! User (Q5393, design picked on the conversation page: "Card above the chat box"): when the agent
//! is still working 10 seconds after Stop, a card above the chat box says "Agent not responding"
//! with Keep waiting and Force stop; Force stop ends the agent and the next message starts it
//! again in the same chat. The chat core decides when the card shows; this ends the session the
//! way the sidebar's Sleep does (its terminal and every process in it), so the chat stays open and
//! its next message wakes the session on its own conversation. Answered as `restartAgent` with
//! this id, which every client already sends.
//! SEE-ALSO: packages/gx-chat-core/src/extras/composer_cards.rs (the card and its timing),
//! apps/desktop/src/app/native_chat/composer_cards.rs, apps/mobile/app/src/chat/native/cards/ComposerCards.tsx.

use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::domain::DomainStateError;
use crate::server::AppState;

/// The card's Force stop.
pub const ACTION_FORCE_STOP: &str = "forceStopAgent";

pub(crate) async fn answer(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, "forceStop")?;
    let body = json!({ "params": {
        "projectId": target.project_id,
        "sessionId": target.session_id,
    }});
    let routed = crate::server::handle_zmx_lifecycle_http(
        state,
        "/api/sleepSession".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        settle_idle(state, &target);
        Ok(())
    } else {
        Err(DomainStateError {
            code: "invalidState",
            message: "Could not stop the agent. Close this chat from the sidebar instead."
                .to_string(),
        })
    }
}

/// An agent ended this way sends no Stop hook, so its working state is settled idle here, the way
/// a Native host that died mid-turn is (`clear_dead_acp_working_activity`); otherwise every client
/// keeps showing it at work.
fn settle_idle(state: &AppState, target: &crate::session_chat_send::SessionChatSendTarget) {
    if !crate::agents::stored_activity_is_working(&target.session) {
        return;
    }
    let agent_name = target
        .session
        .pointer("/runtimeSettings/acpFamily")
        .or_else(|| target.session.get("agentId"))
        .and_then(Value::as_str)
        .unwrap_or("claude")
        .to_string();
    let state = state.clone();
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    tokio::task::spawn_blocking(move || {
        let mut params = Map::new();
        params.insert("projectId".to_string(), json!(project_id));
        params.insert("sessionId".to_string(), json!(session_id));
        params.insert("agentName".to_string(), json!(agent_name));
        params.insert("eventName".to_string(), json!("Interrupt"));
        params.insert("status".to_string(), json!("idle"));
        params.insert(
            "timestamp".to_string(),
            json!(chrono::Utc::now().timestamp_millis()),
        );
        let _ = crate::server::dispatch_agent_http_blocking(
            &state,
            "/api/ingestAgentHookEvent".to_string(),
            format!("force-stop-{project_id}-{session_id}"),
            params,
        );
    });
}
