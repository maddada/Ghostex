//! Sends one message to a coordinator, and re-sends an open chat its state.

use super::*;

/// Sends a final handover note to a running retired source coordinator without triggering
/// retired-owner redirection (`allowWakeRetired: true`, only called when `source_running`).
pub(crate) async fn send_handover_notice_to_running_source(
    state: &AppState,
    coordinator: &SessionKey,
    message: &str,
    send_request_id: &str,
) -> std::result::Result<(), String> {
    let body = json!({
        "params": {
            "projectId": coordinator.0,
            "sessionId": coordinator.1,
            "text": message,
            "sendRequestId": send_request_id,
            "allowWakeRetired": true,
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        return Ok(());
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Err(String::from_utf8_lossy(&bytes).to_string())
}

/// The same default delivery `ghostex agents send` uses: typed now, picked up by a busy agent at
/// its next input boundary, and a sleeping coordinator is woken for it. A report retried after a
/// failure keeps its `sendRequestId`, so one that did arrive is never typed again.
pub(crate) async fn send_to_coordinator(
    state: &AppState,
    coordinator: &SessionKey,
    message: &str,
    send_request_id: &str,
) -> std::result::Result<(), String> {
    let body = json!({
        "params": {
            "projectId": coordinator.0,
            "sessionId": coordinator.1,
            "text": message,
            "sendRequestId": send_request_id,
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        return Ok(());
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Err(String::from_utf8_lossy(&bytes).to_string())
}

/// Re-sends an open chat its current state, now carrying a refreshed Threads panel (or, for the
/// delivery watch, its settled agent messages); the same frame a queue change sends, without its
/// presentation delta.
pub(crate) fn republish_session_chat(state: &AppState, project_id: &str, session_id: &str) {
    crate::session_chat_queue::bump_inbox_version(project_id, session_id);
    let key = session_observer_key(project_id, session_id);
    let options = state
        .session_chat_option_cache
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).map(|entry| entry.value.options.clone()))
        .unwrap_or_default();
    let screen = crate::session_chat_options::cached_session_chat_screen_state(
        state, project_id, session_id,
    );
    crate::session_chat_options::emit_session_chat_options_state_frame(
        &state.session_chat_followers,
        &state.event_hub,
        &state.paths,
        &state.metadata.server_id,
        project_id,
        session_id,
        options.as_ref(),
        screen.borrow(),
    );
}
