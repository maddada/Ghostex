//! Who may approve the card an agent's own tool call waits on: a call of Ghostex's tools
//! (crate::ghostex_tools) or of the connector tools. Media Gen's cards about a price have the same
//! rule where they are answered (crate::media::cards).

use serde_json::{Map, Value};

use crate::security::Principal;

const NOT_YOUR_OWN: &str = "Only the user can approve this card: it asks whether your own call may run. You may decline it or wait. Tell the user it is there; never approve it yourself.";

/// The project and session the caller runs in: with its own token, or with the token file from
/// inside it. `None` for the user's own app, phone or terminal outside Ghostex.
pub(crate) fn callers_session(caller: &Principal) -> Option<(String, String)> {
    match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.clone(), session_id.clone())),
        // `server:project:session`, or the zmx name `server-project-session`.
        Principal::LocalAgent => {
            let claimed = crate::audit::claimed_session()?;
            let mut parts = claimed.split([':', '-']).skip(1).map(str::to_string);
            Some((parts.next()?, parts.next()?))
        }
        _ => None,
    }
}

/// Whether the caller is this session.
pub(crate) fn is_session_itself(caller: &Principal, project: &str, session: &str) -> bool {
    callers_session(caller).is_some_and(|own| own.0 == project && own.1 == session)
}

/// Why this caller may not send this answer, or `None`.
///
/// CDXC:AgentSandbox 2026-12-19 WHY:
/// The card asks the user, so the session whose call waits can decline it and never approve it, with its own token or with the token file from inside that session. Agents may still answer other sessions' cards (CDXC:Security at `SecurityState::skips_approval`).
pub(super) fn refusal(
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<&'static str> {
    if endpoint_path != "/api/answerSessionChatPrompt" {
        return None;
    }
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let (project, session) = (text("projectId"), text("sessionId"));
    let own = is_session_itself(caller, project, session);
    // Its buttons are answered by position, and only Deny is an agent's to press.
    let approves = params
        .get("selections")
        .and_then(|selections| selections.pointer("/0/indices/0"))
        .and_then(Value::as_u64)
        .is_some_and(|picked| crate::connectors::card_button_allows(project, session, picked));
    (own && approves && crate::connectors::has_waiting_card(project, session))
        .then_some(NOT_YOUR_OWN)
}
