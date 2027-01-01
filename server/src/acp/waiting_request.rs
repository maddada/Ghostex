//! The request a Native chat's host is waiting on, as the card gxserver would store for it.
//!
//! CDXC:Security 2026-11-30 WHY:
//! A Native chat's approval card in the session row (`agentActivity.sessionChatPrompt`) is a copy: the request itself waits in the chat's host, and an answer reaches it by `toolUseId`. The copy is written through routes other sessions can also reach, so a decision that read it could approve a request it never saw (Autopilot approved a `git push origin main` whose stored card said `ls`). Approval decisions read the request the agent is waiting on: Autopilot's rules judge the host's own request, and an answer that names the card it showed is checked against that request.
//! SEE-ALSO: server/src/acp/host/endpoint.rs (`report_activity_with_error`, which stores the copy), server/src/server/autopilot_answers.rs (`decide_prompt`), server/src/session_chat_send/answer_http.rs (`verify_answer_targets_shown_prompt`).

use serde_json::{json, Value};

use crate::session_chat::SessionChatInteractivePrompt;

/// What a Native chat's host says it waits on first.
pub(crate) enum HostRequest {
    Waiting(SessionChatInteractivePrompt),
    Nothing,
    /// The host is not running, did not answer in time, or holds a request this can't read.
    NoAnswer,
}

/// BLOCKING (up to the channel's pickup timeout). The request this chat's Native host answers
/// first, as a card built the way its activity report stores it.
pub(crate) fn host_front_request(project_id: &str, session_id: &str) -> HostRequest {
    host_front_request_and_plan(project_id, session_id).0
}

/// BLOCKING. [`host_front_request`], and whether that chat is in Plan, from the same answer.
pub(crate) fn host_front_request_and_plan(
    project_id: &str,
    session_id: &str,
) -> (HostRequest, bool) {
    let Some(state) = super::channel::channel_state_fresh(project_id, session_id) else {
        return (HostRequest::NoAnswer, false);
    };
    let in_plan = super::is_plan(state.get("nativeMode").and_then(Value::as_str));
    (front_request_of(&state), in_plan)
}

fn front_request_of(state: &Value) -> HostRequest {
    match state
        .get("pendingPermission")
        .filter(|request| !request.is_null())
    {
        None => HostRequest::Nothing,
        Some(request) => match prompt_from_host_request(request) {
            Some(prompt) => HostRequest::Waiting(prompt),
            None => HostRequest::NoAnswer,
        },
    }
}

/// BLOCKING. [`host_front_request`]'s card, `None` when there is none or the host gave no answer.
pub(crate) fn host_front_prompt(
    project_id: &str,
    session_id: &str,
) -> Option<SessionChatInteractivePrompt> {
    match host_front_request(project_id, session_id) {
        HostRequest::Waiting(prompt) => Some(prompt),
        HostRequest::Nothing | HostRequest::NoAnswer => None,
    }
}

/// The host of a Native chat whose row shows an approval gave no answer: nothing can be judged
/// about the chat until it does.
pub(crate) struct HostSilent;

/// BLOCKING. The stored card a decision about this session's waiting prompt reads, in the stored
/// text form: for a Native chat that shows an approval, the host's own front request (`None` when
/// it waits on none, [`HostSilent`] when it gave no answer); a question (which only a question
/// request takes, and which some agents ask at the end of their turn with nothing left waiting in
/// the host), a chat that shows no card (nothing to decide, so the host is not asked), and every
/// other chat's card as stored.
pub(crate) fn decision_prompt_setting(
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> Result<Option<String>, HostSilent> {
    let Some(stored) = crate::agents::session_chat_prompt_setting(session) else {
        return Ok(None);
    };
    if !super::session_is_acp(session)
        || !matches!(
            crate::session_chat::parse_stored_session_chat_prompt(&stored),
            Some(SessionChatInteractivePrompt::Approval { .. })
        )
    {
        return Ok(Some(stored));
    }
    match host_front_request(project_id, session_id) {
        HostRequest::Waiting(prompt) => Ok(serde_json::to_string(&prompt).ok()),
        HostRequest::Nothing => Ok(None),
        HostRequest::NoAnswer => Err(HostSilent),
    }
}

/// The host's `pendingPermission` (its `to_ghostex_prompt`) as a stored card: an approval is the
/// tool and summary it reports, derived as `/api/ingestAgentHookEvent` derives them; a question
/// is its questions.
pub(super) fn prompt_from_host_request(request: &Value) -> Option<SessionChatInteractivePrompt> {
    let text = |key: &str| {
        request
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|value| !value.trim().is_empty())
    };
    let tool_use_id = text("toolUseId");
    match request.get("kind").and_then(Value::as_str)? {
        "approval" => {
            let tool = text("tool")?;
            let summary = text("summary").unwrap_or_default();
            let mut prompt = crate::session_chat::derive_session_chat_prompt(
                Some(&tool),
                Some(&json!({ "command": summary, "description": text("note") })),
                Some("PermissionRequest"),
            )?
            .with_tool_use_id(tool_use_id)
            .with_approval_reason(text("reason"));
            // A host that cut the summary itself (Pi) says so; the card must say it too.
            if let (
                SessionChatInteractivePrompt::Approval {
                    summary_omitted_chars,
                    ..
                },
                Some(omitted),
            ) = (
                &mut prompt,
                request
                    .get("summaryOmittedChars")
                    .and_then(Value::as_u64)
                    .filter(|count| *count > 0),
            ) {
                *summary_omitted_chars =
                    Some(summary_omitted_chars.unwrap_or(0) + omitted as usize);
            }
            Some(prompt)
        }
        "question" => crate::session_chat::derive_session_chat_prompt(
            Some("AskUserQuestion"),
            Some(&json!({ "questions": request.get("questions").cloned().unwrap_or(json!([])) })),
            Some("PermissionRequest"),
        )
        .map(|prompt| prompt.with_tool_use_id(tool_use_id)),
        _ => None,
    }
}
