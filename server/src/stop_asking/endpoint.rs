//! `/api/stopAskingInChat`: the button on an approval card.

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::acp::waiting_request::{host_front_request, HostRequest};
use crate::audit::{Action, Actor, Outcome};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::session_chat::SessionChatInteractivePrompt;

const ONLY_YOU: &str = "Only the user can stop the asking, from their own app or phone. Tell them the card is there; never answer it for them.";
const CARD_CHANGED: &str =
    "That card changed before your answer arrived. Nothing was allowed. Look at it again.";
const NOT_OFFERED: &str =
    "This request asks at every level, so there is no switch for it. Allow or deny it.";
const NOT_CONFIRMED: &str = "Confirm Skip permissions for this chat first.";

fn refused(code: &'static str, message: &str) -> DomainStateError {
    DomainStateError {
        code,
        message: message.to_string(),
    }
}

/// BLOCKING.
pub(super) fn read_session(state: &AppState, project_id: &str, session_id: &str) -> Option<Value> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project_id, session_id)
        .ok()
        .flatten()
}

/// The security log's line for a raise, or for why it did not happen. Never the command.
pub(super) fn log_raise(actor: &Actor, project_id: &str, session_id: &str, failed: Option<&str>) {
    crate::audit::record(
        Action::new(
            "permissions.stopAsking",
            "Turn on Skip permissions for one chat from its approval card",
        )
        .target(format!("{project_id}:{session_id}")),
        actor.clone(),
        match failed {
            Some(why) => Outcome::Refused(why.to_string()),
            None => Outcome::Done,
        },
        None,
    );
}

/// Whether the request the host waits on first is the one this card showed, and one the level
/// asked for: its id, and when the switch counts.
fn check_front(
    state: &AppState,
    session: &Value,
    front: HostRequest,
    named: &str,
) -> Result<(SessionChatInteractivePrompt, &'static str), DomainStateError> {
    let HostRequest::Waiting(prompt) = front else {
        return Err(refused("invalidState", CARD_CHANGED));
    };
    if prompt.tool_use_id() != Some(named) {
        return Err(refused("invalidState", CARD_CHANGED));
    }
    match super::why::why_from_disk(&state.paths, session, &prompt) {
        Some(why) if why.can_stop => Ok((prompt, why.counts)),
        _ => Err(refused("invalidParams", NOT_OFFERED)),
    }
}

/// `{projectId, sessionId, toolUseId, confirmed: true, thread?: {projectId, sessionId}}`: allows that one request, then turns on
/// Skip permissions for that one chat. Answers `{allowed: true, stopped, counts, message?}`;
/// `stopped: false` says the request was allowed and the chat still asks.
///
/// CDXC:Permissions 2026-12-30 WHY: a call of its own instead of a field on answerSessionChatPrompt: only the user's own devices may make it (`is_users_own_caller`). The request is read from the agent's host, never from the stored card, and the level is raised only after the host took the answer, so nothing else is let through by a card that changed. `agentPermissionLevelConfirmedAt` stays as it is: the notice confirms one chat, not the computer.
pub(crate) async fn handle_stop_asking_in_chat_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let outcome = stop_asking(state, caller, body).await;
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// The chat and the request a press names.
pub(super) struct Press {
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) named: String,
}

impl Press {
    /// A worker's card in its coordinator's chat names the worker in `thread`: the apps write
    /// their own chat's ids onto every call.
    pub(super) fn read(params: &Map<String, Value>) -> Result<Self, DomainStateError> {
        let chat = params
            .get("thread")
            .and_then(Value::as_object)
            .unwrap_or(params);
        let text = |from: &Map<String, Value>, key: &str| {
            from.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        match (
            text(chat, "projectId"),
            text(chat, "sessionId"),
            text(params, "toolUseId"),
        ) {
            (Some(project_id), Some(session_id), Some(named)) => Ok(Self {
                project_id,
                session_id,
                named,
            }),
            _ => Err(DomainStateError::bad_request(
                "stopAskingInChat requires projectId, sessionId and toolUseId.",
            )),
        }
    }
}

/// Only the user's own devices, and only after the notice was read.
pub(super) fn may_press(
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<(), (&'static str, &'static str)> {
    if !caller.is_users_own_caller() {
        return Err(("forbidden", ONLY_YOU));
    }
    if params.get("confirmed") != Some(&Value::Bool(true)) {
        return Err(("invalidParams", NOT_CONFIRMED));
    }
    Ok(())
}

async fn stop_asking(
    state: &AppState,
    caller: &Principal,
    body: &Value,
) -> Result<Value, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    let Press {
        project_id,
        session_id,
        named,
    } = Press::read(&params)?;
    let actor = Actor::from(caller);
    let refuse = |code, message: &str| {
        log_raise(&actor, &project_id, &session_id, Some(message));
        refused(code, message)
    };
    if let Err((code, message)) = may_press(caller, &params) {
        return Err(refuse(code, message));
    }
    let checked = {
        let (state, project_id, session_id, named) = (
            state.clone(),
            project_id.clone(),
            session_id.clone(),
            named.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let session = read_session(&state, &project_id, &session_id)
                .ok_or_else(|| DomainStateError::not_found("Session not found."))?;
            let front = host_front_request(&project_id, &session_id);
            check_front(&state, &session, front, &named).map(|(prompt, counts)| {
                let agent =
                    crate::session_chat_follower::session_chat_display_agent_for_session(&session);
                (prompt, counts, agent)
            })
        })
        .await
        .map_err(|_| refused("internalError", "The card could not be checked."))?
    };
    let (prompt, counts, agent) = match checked {
        Ok(checked) => checked,
        Err(error) => return Err(refuse(error.code, &error.message)),
    };
    // One allow, for this request only.
    if let Err(error) = crate::acp::channel::answer_permission(
        &project_id,
        &session_id,
        "allow",
        None,
        Some(&named),
        None,
    )
    .await
    {
        return Err(refuse(error.code, &error.message));
    }
    crate::session_chat_send::over_approvals::note_answered_approval(
        &project_id,
        &session_id,
        Some(&prompt),
        None,
        true,
    );
    let mut answer = json!({ "allowed": true, "stopped": true, "counts": counts });
    if counts == "afterReply" {
        super::after_reply::raise_after_reply(state, &project_id, &session_id);
    } else {
        let raised =
            crate::acp::channel::skip_permissions_from_card(state, &project_id, &session_id).await;
        let failed = raised.err().map(|error| error.message);
        log_raise(&actor, &project_id, &session_id, failed.as_deref());
        if let Some(why) = failed {
            answer["stopped"] = json!(false);
            answer["message"] = json!(format!("Allowed once. This chat still asks: {why}"));
        }
    }
    crate::acp::card_check::check_after_answer(state, &project_id, &session_id);
    if let Ok(mut cache) = state.session_chat_option_cache.lock() {
        cache.remove(&crate::server::session_observer_key(
            &project_id,
            &session_id,
        ));
    }
    crate::session_chat_options::schedule_session_chat_option_redetect(
        state,
        &project_id,
        &session_id,
        agent.as_deref(),
    );
    Ok(answer)
}
