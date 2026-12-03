//! The card a read-only imported chat shows in Native chat, and its "Start new chat with summary".
//!
//! CDXC:ChatImport 2026-12-03 DECISION:
//! User (import page Q6005, the picked drawing's note): a chat whose agent history is gone is
//! imported as read-only; it opens in Native chat with a "Start new chat with summary" button. The
//! summary is Ghostex's own handover (the `prompts_and_answers` transcript export and gx-core's
//! `handoff_draft`, as a chat moved out of No project gets), left unsent in a new chat of the same
//! agent in the same project. The read-only chat stays as it is: it is the history.

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::{internal_rpc, AppState};
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SessionChatTerminalNoticeSource,
};
use crate::storage::open_gxserver_database;

/// The card's kind.
pub(crate) const NOTICE_KIND: &str = "importedReadOnly";
/// Its button: a new chat that starts from this one's summary.
pub(crate) const ACTION_START_NEW_CHAT: &str = "startNewChatFromImport";

/// The app's name for an `importedFrom` id.
fn source_name(session: &Value) -> &'static str {
    match session
        .pointer(&format!("/runtimeSettings/{}", super::IMPORTED_FROM_KEY))
        .and_then(Value::as_str)
    {
        Some("t3Code") => "T3 Code",
        Some("claudeDesktop") => "the Claude desktop app",
        _ => "Claude Code",
    }
}

/// The card for `session`, when it is a read-only imported chat.
pub(crate) fn card(session: &Value) -> Option<SessionChatTerminalNotice> {
    if !super::is_read_only_import(session) {
        return None;
    }
    let mut notice = SessionChatTerminalNotice::new(
        NOTICE_KIND,
        SessionChatTerminalNoticeSeverity::Info,
        SessionChatTerminalNoticeSource::Watchdog,
        "Read-only chat",
    )
    .with_detail(format!(
        "This chat came from {} after its agent's history was gone, so it can't continue. Start a new chat that begins from its summary.",
        source_name(session)
    ))
    .with_actions(vec![SessionChatTerminalNoticeAction {
        id: ACTION_START_NEW_CHAT.to_string(),
        label: "Start new chat with summary".to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    }])
    .with_input_blocking(false);
    // The same card on every read, so a client keeps it as one card.
    if let Some(at) = session["createdAt"].as_str().filter(|at| !at.is_empty()) {
        notice.detected_at = at.to_string();
    }
    Some(notice)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// "Start new chat with summary": a new chat of the same agent in the same project, with the
/// read-only chat's handover waiting in its message box.
pub(crate) async fn answer_start_new_chat(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let param = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (param("projectId"), param("sessionId")) else {
        return Err(DomainStateError::bad_request(
            "Name the imported chat to start from.",
        ));
    };
    let session = {
        let db = open_gxserver_database(&state.paths)
            .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
        DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(&project_id, &session_id)?
            .ok_or_else(|| DomainStateError::bad_request("This chat no longer exists."))?
    };
    if !super::is_read_only_import(&session) {
        return Err(DomainStateError::bad_request(
            "This chat isn't a read-only imported chat.",
        ));
    }
    let state = Arc::new(state.clone());
    let state = &state;
    let exported = internal_rpc(
        state,
        "/api/exportSessionTranscript",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "preset": "prompts_and_answers",
            "finalAnswerOnly": true,
            "includeCommands": false,
            "includePatches": false,
            "includeReasoning": false,
        }),
    )
    .await
    .map_err(|error| {
        DomainStateError::bad_request(format!(
            "Ghostex could not write this chat's summary: {error}"
        ))
    })?;
    let path = text(&exported, "path");
    if path.is_empty() {
        return Err(DomainStateError::bad_request(
            "Ghostex could not write this chat's summary.",
        ));
    }
    let title = text(&session, "title");
    let draft = ghostex_gx_core::session_handoff::handoff_draft(path, title, source_name(&session));
    internal_rpc(
        state,
        "/api/createAgentSession",
        json!({
            "projectId": project_id,
            "agentId": text(&session, "agentId"),
            "title": title,
            "runtimeSettings": { "firstUserInputDraft": draft },
        }),
    )
    .await
    .map_err(|error| {
        DomainStateError::bad_request(format!("The new chat could not start: {error}"))
    })?;
    Ok(())
}
