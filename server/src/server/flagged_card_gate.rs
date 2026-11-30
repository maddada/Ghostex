//! Who may answer a card for a removal Claude flagged as dangerous (`crate::acp::is_claude_flagged_removal`).
//!
//! CDXC:Autopilot 2026-11-30 DECISION:
//! User, asked (Q262) whether only they and Autopilot's supervisor may approve these cards and whether only they may turn on "Approve dangerous commands after checking with supervisor model": "Yes, you and the supervisor only". So while such a card is open, only the user's own devices (the desktop app, the GPUI web build, their own terminal's token file, a paired phone, older phones included) approve it; Autopilot's supervisor approves it only through `ghostex autopilot decide --check` (autopilot_http.rs `decide_flagged`), which answers it from inside gxserver. Any other caller (an agent's session token, the token file sent from inside a session, another computer, an extension, a Collab guest) may still decline it or interrupt the session, but its approval, its answer of any other kind, a permission-mode change and typing or Enter into that session's terminal are refused and the card stays open. Every other card keeps the 2026-11-08 rule that agents may answer other sessions' cards (CDXC:Security at `SecurityState::skips_approval`). Turning the option on is the user's too (`refuses_limit_resets` in autopilot_http.rs); turning it off is open to everyone.
//! SEE-ALSO: server/src/server/security_gates.rs (`relayed_card_refusal`, the same shape for a thread's relayed card), server/src/server/autopilot_http.rs, server/src/autopilot/config.rs (`flagged_removals`).

use serde_json::{Map, Value};

use crate::security::Principal;

use super::AppState;

const FLAGGED_CARD_ONLY_YOU: &str = "Only the user can approve this card: Claude's safety check flagged the command as a dangerous removal, so it waits for the user (or for Autopilot's supervisor, when the user turned that on). You may decline it or interrupt the session. Tell the user it is there; never approve it for them.";

/// Why this caller may not send this to a session whose open card is a removal Claude flagged as
/// dangerous, or `None`.
pub(super) fn refusal(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<&'static str> {
    if super::autopilot_http::is_user(caller, crate::audit::token_file_names_session()) {
        return None;
    }
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let reaches_card = match endpoint_path {
        "/api/answerSessionChatPrompt" => {
            crate::coordinators::is_relayed_answer_kind(text("kind")) && !declines(params)
        }
        "/api/selectSessionChatModel" => super::security_gates::requests_mode_change(params),
        "/api/sendSessionChatMessage" => text("key").eq_ignore_ascii_case("shift-tab"),
        "/api/sendSessionText" => !super::security_gates::is_interrupt(text("text")),
        "/api/sendSessionEnter"
        | "/api/sendSessionMessage"
        | "/api/clearSessionConversation"
        | "/api/switchSessionAcpToCli"
        | "/api/switchSessionCliToAcp" => true,
        _ => false,
    };
    if !reaches_card || !flagged_card_open(state, text("projectId"), text("sessionId")) {
        return None;
    }
    crate::audit::record(
        crate::audit::Action::new(
            "autopilot.flaggedRemoval",
            "Approve a removal Claude flagged as dangerous",
        )
        .target(format!("{}:{}", text("projectId"), text("sessionId"))),
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::Refused(FLAGGED_CARD_ONLY_YOU.to_string()),
        None,
    );
    Some(FLAGGED_CARD_ONLY_YOU)
}

/// An approval answer that can only deny or interrupt, read the way the answer route reads it
/// (session_chat_send/answer_http.rs): an explicit `deny`, or no `decision` and no `optionId` with
/// an empty, missing or Escape `approvalSend`.
fn declines(params: &Map<String, Value>) -> bool {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    if params.get("kind").and_then(Value::as_str) != Some("approval") {
        return false;
    }
    match text("decision") {
        Some(decision) => decision == "deny",
        None => {
            text("optionId").is_none()
                && params
                    .get("approvalSend")
                    .and_then(Value::as_str)
                    .is_none_or(|send| {
                        send.is_empty() || send == crate::session_chat_send::SESSION_CHAT_INTERRUPT
                    })
        }
    }
}

/// Whether the session's open card is a removal Claude flagged as dangerous. An empty
/// `project_id` matches the session in any project (terminal input routes may name only it).
fn flagged_card_open(state: &AppState, project_id: &str, session_id: &str) -> bool {
    if session_id.is_empty() {
        return false;
    }
    let Ok(db) = super::open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let sessions = if project_id.is_empty() {
        repository
            .find_session_candidates(session_id, &[])
            .map(|found| found.sessions)
            .unwrap_or_default()
    } else {
        repository
            .get_session(project_id, session_id)
            .ok()
            .flatten()
            .into_iter()
            .collect()
    };
    sessions.iter().any(|session| {
        crate::agents::session_chat_prompt_setting(session)
            .as_deref()
            .and_then(crate::session_chat_interactive::parse_stored_session_chat_prompt)
            .is_some_and(|prompt| {
                matches!(
                    prompt,
                    crate::session_chat_interactive::SessionChatInteractivePrompt::Approval {
                        ref reason,
                        ..
                    } if crate::acp::is_claude_flagged_removal(reason.as_deref())
                )
            })
    })
}

/// CDXC:Autopilot 2026-11-30 WHY: Autopilot's supervisor is the one session whose word approves a flagged removal, so what reaches it is only gxserver's own wakes (they go as the owner, `autopilot_judge::internal_rpc`) and the user's own devices, the way a GBot API chat is closed (`api_chat_refused` in security_gates.rs). Any other caller (another agent's session token, the token file sent from inside a session, another computer, an extension, a Collab guest) may read it but not message it, queue for it, type into it, rename or change it. The supervisor's own calls about itself still go through.
const SUPERVISOR_ONLY_YOU: &str = "Autopilot's supervisor takes messages only from Ghostex and the user. Don't send it anything, change it or rename it; tell the user instead.";

/// Why this caller may not send this request to Autopilot's supervisor's session, or `None`.
pub(super) fn supervisor_refusal(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<&'static str> {
    // Reading it is open, as for every session.
    if [
        "/api/read",
        "/api/list",
        "/api/find",
        "/api/count",
        "/api/export",
    ]
    .iter()
    .any(|prefix| endpoint_path.starts_with(prefix))
    {
        return None;
    }
    let names = |value: Option<&Value>, session_id: &str| match value {
        Some(Value::String(named)) => named.trim() == session_id,
        Some(Value::Array(list)) => list.iter().any(|item| {
            item.as_str()
                .is_some_and(|named| named.trim() == session_id)
        }),
        _ => false,
    };
    let fields = [
        "sessionId",
        "sessionIds",
        "threadSessionId",
        "targetSessionId",
    ];
    if !fields.iter().any(|field| params.contains_key(*field)) {
        return None;
    }
    let (supervisor_project, supervisor_session) =
        super::autopilot_judge::supervisor_key(&state.paths)?;
    let project = params
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let named = (project.is_empty() || project == supervisor_project)
        && fields
            .iter()
            .any(|field| names(params.get(*field), &supervisor_session));
    if !named || super::autopilot_http::is_user(caller, crate::audit::token_file_names_session()) {
        return None;
    }
    if matches!(
        caller,
        Principal::Session { project_id, session_id, .. }
            if *project_id == supervisor_project && *session_id == supervisor_session
    ) {
        return None;
    }
    crate::audit::record(
        crate::audit::Action::new(
            "autopilot.supervisorInput",
            "Send to or change Autopilot's supervisor",
        )
        .target(format!("{supervisor_project}:{supervisor_session}")),
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::Refused(SUPERVISOR_ONLY_YOU.to_string()),
        None,
    );
    Some(SUPERVISOR_ONLY_YOU)
}
