//! `/api/stopAskingInChat`: the button on an approval card.

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::everywhere;
use crate::acp::approval::{stored_session_approval_level, AcpApprovalLevel};
use crate::acp::waiting_request::{host_front_request_and_plan, HostRequest};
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
const IN_PLAN: &str = "This chat is in Plan, which Skip permissions would end. Allow or deny this request, or leave Plan first.";
const SAVED: &str = "Allowed. This chat stops asking as soon as its agent is ready.";
/// The app calls this only after it raised the computer itself; nothing here raises it.
const COMPUTER_ASKS: &str = "This computer still asks. Turn on Skip permissions for it in Settings > Agent Permissions first. Nothing was allowed.";
const CHANGED_MEANWHILE: &str =
    "Allowed once. A permission level was changed meanwhile, so this chat keeps its own.";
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

/// How a raise to Skip permissions went.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Raised {
    Now,
    /// The level is saved and the agent takes it once it is ready: the chat stops asking then.
    Saved,
    /// The user picked a level while this one waited for its turn.
    NotWanted,
    Failed(String),
}

/// [`Raised`] from what the change of the level answered and the level stored afterwards. An error
/// alone does not say that the chat still asks: a busy agent gets the saved level later.
pub(super) fn raised_of(error: Option<String>, stored: Option<AcpApprovalLevel>) -> Raised {
    match error {
        None => Raised::Now,
        Some(_) if stored == Some(AcpApprovalLevel::FullAccess) => Raised::Saved,
        Some(why) => Raised::Failed(why),
    }
}

/// Turns on Skip permissions for this chat, unless `still_wanted` says no by then. `follows`: the
/// chat follows the computer, which skips already, and goes on following it.
pub(super) async fn raise<Wanted: std::future::Future<Output = bool>>(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    follows: bool,
    still_wanted: impl Fn() -> Wanted,
) -> Raised {
    let change = crate::acp::channel::skip_permissions_from_card(
        state,
        project_id,
        session_id,
        follows,
        still_wanted,
    );
    let error = match change.await {
        None => return Raised::NotWanted,
        Some(changed) => changed.err().map(|error| error.message),
    };
    if error.is_none() {
        return Raised::Now;
    }
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let stored = tokio::task::spawn_blocking(move || {
        read_session(&state, &project_id, &session_id)
            .and_then(|session| stored_session_approval_level(&session))
    })
    .await
    .ok()
    .flatten();
    raised_of(error, stored)
}

/// Whether the request the host waits on first is the one this card showed, and one the level
/// asked for: its id, and when the switch counts.
fn check_front(
    state: &AppState,
    session: &Value,
    (front, in_plan): (HostRequest, bool),
    named: &str,
) -> Result<(SessionChatInteractivePrompt, &'static str), DomainStateError> {
    let HostRequest::Waiting(prompt) = front else {
        return Err(refused("invalidState", CARD_CHANGED));
    };
    if prompt.tool_use_id() != Some(named) {
        return Err(refused("invalidState", CARD_CHANGED));
    }
    if in_plan {
        return Err(refused("conflict", IN_PLAN));
    }
    match super::why::why_from_disk(&state.paths, session, &prompt) {
        Some(why) if why.can_stop => Ok((prompt, why.counts)),
        _ => Err(refused("invalidParams", NOT_OFFERED)),
    }
}

/// `{projectId, sessionId, toolUseId, confirmed: true, everyChat?, thread?: {projectId, sessionId}}`: allows that one request, then turns on
/// Skip permissions for that one chat. Answers `{allowed: true, stopped, counts, message?}`;
/// `stopped: false` says the request was allowed and the chat still asks; `stopped: true` with a
/// `message` that it stops once its agent is ready.
///
/// `everyChat: true` is "In all chats": this computer must count as Skip permissions already, by the
/// app's own raise. The running chats that follow it are brought along (everywhere.rs), also when
/// the request itself could not be allowed, since the computer did change; the error says both.
/// `requestOver: true` with it: the app shows no such request anymore, or has another answer to it on
/// its way. Then no request is allowed, whatever the host waits on; only the chats come along.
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
    if let Err((code, message)) = may_press(caller, &params) {
        log_raise(&actor, &project_id, &session_id, Some(message));
        return Err(refused(code, message));
    }
    let press = Press {
        project_id,
        session_id,
        named,
    };
    let says = |key: &str| params.get(key) == Some(&Value::Bool(true));
    let request_over = says("requestOver");
    if !says("everyChat") {
        if request_over {
            return Err(DomainStateError::bad_request(
                "Only In all chats goes on without its request.",
            ));
        }
        return allow_and_raise(state, &actor, &press, false).await;
    }
    let skips = {
        let state = state.clone();
        tokio::task::spawn_blocking(move || everywhere::computer_skips(&state))
            .await
            .unwrap_or(false)
    };
    if !skips {
        log_everywhere(&actor, Some(COMPUTER_ASKS));
        return Err(refused("conflict", COMPUTER_ASKS));
    }
    let chat = (press.project_id.clone(), press.session_id.clone());
    let mut others = match everywhere::start(state, &chat).await {
        Ok(others) => others,
        Err(error) => {
            let why = format!("The requests that wait could not be kept for you: {error}");
            log_everywhere(&actor, Some(&why));
            return Err(refused("internalError", &still_waits(&why)));
        }
    };
    log_everywhere(&actor, None);
    // The host may still wait on that request, with the user's own Deny on its way: never allowed.
    if request_over {
        others.also(state, chat);
        let message = everywhere::words(others.reached().await);
        return Ok(
            json!({ "allowed": false, "stopped": true, "counts": "now", "message": message }),
        );
    }
    match allow_and_raise(state, &actor, &press, true).await {
        Ok(answer) if answer["message"] == CHANGED_MEANWHILE => Ok(answer),
        Ok(mut answer) => {
            let mut message = everywhere::words(others.reached().await);
            if let Some(own) = answer.get("message").and_then(Value::as_str) {
                message = format!("{own} {message}");
            }
            answer["message"] = json!(message);
            Ok(answer)
        }
        Err(error) => {
            others.also(state, chat);
            Err(refused(error.code, &still_waits(&error.message)))
        }
    }
}

/// An error after the computer went to Skip permissions: what is true then.
fn still_waits(why: &str) -> String {
    format!("Skip permissions is on for this computer now, but this request was not allowed: {why}")
}

/// The security log's line for a press of "In all chats".
fn log_everywhere(actor: &Actor, failed: Option<&str>) {
    crate::audit::record(
        Action::new(
            "permissions.stopAskingEverywhere",
            "Bring the running chats along to this computer's Skip permissions, from an approval card",
        ),
        actor.clone(),
        match failed {
            Some(why) => Outcome::Refused(why.to_string()),
            None => Outcome::Done,
        },
        None,
    );
}

/// Allows the named request, then turns on Skip permissions for its chat. `every_chat`: the
/// computer skips already, so a chat that follows it goes on following.
async fn allow_and_raise(
    state: &AppState,
    actor: &Actor,
    press: &Press,
    every_chat: bool,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id, named) = (
        press.project_id.clone(),
        press.session_id.clone(),
        press.named.clone(),
    );
    let refuse = |code, message: &str| {
        log_raise(actor, &project_id, &session_id, Some(message));
        refused(code, message)
    };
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
            let front = host_front_request_and_plan(&project_id, &session_id);
            let level = stored_session_approval_level(&session).unwrap_or_default();
            let follows = every_chat && everywhere::follows(&state, &session);
            check_front(&state, &session, front, &named).map(|(prompt, counts)| {
                let agent =
                    crate::session_chat_follower::session_chat_display_agent_for_session(&session);
                (prompt, counts, agent, level, follows)
            })
        })
        .await
        .map_err(|_| refused("internalError", "The card could not be checked."))?
    };
    let (prompt, counts, agent, level, follows) = match checked {
        Ok(checked) => checked,
        Err(error) => return Err(refuse(error.code, &error.message)),
    };
    // Begun before the answer, so a pick of the user's own right after it ends the wait.
    let after_reply = counts == "afterReply";
    let follower = !follows && super::after_reply::follower_waits(&project_id, &session_id);
    let wait = after_reply
        .then(|| super::after_reply::begin(&project_id, &session_id, follows))
        .flatten();
    // One allow, for this request only.
    if let Err(error) = crate::acp::channel::answer_permission(
        &project_id,
        &session_id,
        "allow",
        None,
        Some(&named),
        None,
        None,
    )
    .await
    {
        if let Some(wait) = wait {
            super::after_reply::end(&project_id, &session_id, wait);
            // This press took the place of a wait that follows the computer: that one goes on.
            if follower {
                everywhere::again(state, (project_id.clone(), session_id.clone()));
            }
        }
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
    if after_reply {
        if let Some(wait) = wait {
            super::after_reply::raise_after_reply(
                state,
                &project_id,
                &session_id,
                wait,
                level,
                follows,
            );
        }
    } else {
        let raised = raise(state, &project_id, &session_id, follows, || async {
            !follows || everywhere::follows_skipping(state, &project_id, &session_id).await
        })
        .await;
        match raised {
            Raised::Now => log_raise(actor, &project_id, &session_id, None),
            Raised::Saved => {
                log_raise(actor, &project_id, &session_id, None);
                answer["message"] = json!(SAVED);
            }
            Raised::NotWanted => {
                answer["stopped"] = json!(false);
                answer["message"] = json!(CHANGED_MEANWHILE);
            }
            Raised::Failed(why) => {
                log_raise(actor, &project_id, &session_id, Some(&why));
                answer["stopped"] = json!(false);
                answer["message"] = json!(format!("Allowed once. This chat still asks: {why}"));
            }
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
