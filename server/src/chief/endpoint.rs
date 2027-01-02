//! `/api/chief`: `{ op: "status" | "guide" | "open" | "newChat" | "setAgent" | "prompt" | "designTheme" | "themeArtist", agentId?, prompt? }`.
//!
//! - `status` (any caller): whether Chief is on, its record, the agents it can run on, and the
//!   one its first open starts on (`defaultAgentId`, the user's default agent).
//! - `guide` (any caller): Chief's playbook.
//! - `open { agentId? }` (no agent: the default one), `newChat`,
//!   `setAgent { agentId, agentModel?, agentEffort?, stopWorking?, newChat? }` (the model picked with
//!   it, else its best; the same chat goes on, `set_agent_in_place`),
//!   `prompt { prompt, agentId? }` (opens Chief if needed and sends `prompt`): only the owner's
//!   devices and the user's own terminal (the token file). No session may create or move Chief,
//!   Chief included, and none of them while Chief is turned off.
//! - `designTheme { agentId? }`: `prompt` with the theme-design request (theme_design.rs), its
//!   artwork step written for the agent this computer has; the answer adds `artist`. The same
//!   callers as `prompt`.
//! - `themeArtist` (any caller): who would draw that artwork (`codex`, `gemini` or `code`) and the
//!   line Settings > Themes' AI card shows.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::record::read_record;
use super::session::{chief_agent_rows, handoff_chief, open_chief, replace_chief};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

pub(crate) const CHIEF_ENDPOINT: &str = "/api/chief";

/// Whether `caller` may create, renew or move Chief's session.
pub(crate) fn may_change_chief(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    )
}

/// Why `caller` was refused, for the caller and the log.
///
/// CDXC:Chief 2026-12-17 WHY (GitHub #1807): `ghostex chief handoff` typed in a Ghostex terminal
/// tab, or run through an agent, carries that session's token, so gxserver sees the session and
/// not the owner. The old refusal ("only you at your own device") told the owner sitting there
/// nothing they could act on.
fn change_refusal(caller: &Principal) -> &'static str {
    match caller {
        Principal::Session { .. } | Principal::LocalAgent => {
            "Only you can change Ghostex AI, and this command ran inside Ghostex, where it counts as an agent's. Run it in a terminal outside Ghostex, or right-click Ghostex AI in the sidebar and pick Change Agent or New Chat."
        }
        Principal::Peer { .. } => {
            "Another computer can't change Ghostex AI here. Do it on this computer, from Ghostex AI's row in the sidebar."
        }
        _ => {
            "Only you can open Ghostex AI, start a new chat with it or change its agent, from its row in the sidebar."
        }
    }
}

pub(crate) async fn handle_chief_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let op = params
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("status")
        .to_string();
    let changes = matches!(
        op.as_str(),
        "open" | "newChat" | "setAgent" | "prompt" | "designTheme" | "handoff"
    );
    if changes && (!may_change_chief(caller) || (op == "handoff" && !caller.is_users_own_caller()))
    {
        return error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "forbidden",
                message: change_refusal(caller).to_string(),
            },
        );
    }
    if op == "prompt" || op == "designTheme" {
        let mut params = params;
        let artist = if op == "designTheme" {
            let worker = state.clone();
            tokio::task::spawn_blocking(move || super::theme_design::theme_artist(&worker))
                .await
                .ok()
        } else {
            None
        };
        if let Some(artist) = artist {
            params.insert(
                "prompt".to_string(),
                json!(super::theme_design::design_prompt(artist)),
            );
        }
        return match prompt_chief(state, &params).await.map(|mut result| {
            if let Some(artist) = artist {
                result["artist"] = json!(artist.id());
            }
            result
        }) {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => error_response(endpoint_path, request_id, error),
        };
    }
    if op == "setAgent" {
        match set_agent_in_place(state, &params).await {
            Ok(Some(result)) => {
                return routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                )
            }
            Ok(None) => {}
            Err(error) => return error_response(endpoint_path, request_id, error),
        }
    }
    let worker = state.clone();
    let outcome = tokio::task::spawn_blocking(move || run(&worker, &op, &params)).await;
    match outcome {
        Ok(Ok(result)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Ok(Err(error)) => error_response(endpoint_path, request_id, error),
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("Ghostex AI could not answer: {error}"),
            },
        ),
    }
}

/// Change Agent on the open chat: the same chat goes on with the other agent
/// (joined_chat/switch.rs). `None` when that takes a new chat, which [`run`] starts: Ghostex AI has
/// no open chat, or the client said so (`newChat`) after `agentNeedsNewChat`, the answer for an
/// agent whose messages no chat can show.
///
/// CDXC:Chief 2026-12-24 WHY: clients from before this asked "Move Ghostex AI to another agent?"
/// already and send no `stopWorking`, so for them a working agent is stopped without asking again,
/// as it was when Change Agent started a new chat, and an agent that needs a new chat gets one.
async fn set_agent_in_place(
    state: &Arc<AppState>,
    params: &Map<String, Value>,
) -> Result<Option<Value>, DomainStateError> {
    let asks = params.contains_key("stopWorking");
    let worker = state.clone();
    let agent_id = params
        .get("agentId")
        .and_then(Value::as_str)
        .map(|id| id.trim().to_string())
        .unwrap_or_default();
    if agent_id.is_empty() || params.get("newChat").and_then(Value::as_bool) == Some(true) {
        return Ok(None);
    }
    let wanted = agent_id.clone();
    let open =
        tokio::task::spawn_blocking(move || super::session::open_chat_for_agent(&worker, &wanted))
            .await
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))??;
    let Some(open) = open else {
        return Ok(None);
    };
    if !open.shows {
        if !asks {
            return Ok(None);
        }
        return Err(DomainStateError {
            code: "agentNeedsNewChat",
            message: "This agent has no chat view, so it needs a new chat.".to_string(),
        });
    }
    let record = open.record;
    let mut model = Map::new();
    for key in ["agentModel", "agentEffort"] {
        if let Some(value) = params.get(key).filter(|value| !value.is_null()) {
            model.insert(key.to_string(), value.clone());
        }
    }
    let by_hand = !model.is_empty();
    if let Some(own) = open.model.filter(|_| !by_hand) {
        model.insert("agentModel".into(), json!(own.model));
        if let Some(effort) = own.effort {
            model.insert("agentEffort".into(), json!(effort));
        }
    }
    let mut change = Map::new();
    // OpenCode takes its model once it runs (coordinators/create.rs).
    let later = crate::coordinators::coordinator_model_selection(&open.family, &model);
    if later.is_none() {
        change.extend(model);
        change.insert(
            crate::joined_chat::role::MODEL_PICKED_BY_GHOSTEX.into(),
            json!(!by_hand),
        );
    }
    change.insert("projectId".into(), json!(record.project_id));
    change.insert("sessionId".into(), json!(record.session_id));
    change.insert("agentId".into(), json!(agent_id));
    let stop = params.get("stopWorking").and_then(Value::as_bool);
    change.insert("stopWorking".into(), json!(stop.unwrap_or(true)));
    crate::joined_chat::switch::change_agent(state, change).await?;
    let worker = state.clone();
    let record = tokio::task::spawn_blocking(move || {
        // Only a model the person named: OpenCode starts on its own otherwise
        // (`create_chief_session`).
        if let Some(Value::Object(mut selection)) = later.filter(|_| by_hand) {
            selection.insert("projectId".into(), json!(record.project_id));
            selection.insert("sessionId".into(), json!(record.session_id));
            let _ =
                crate::session_chat_model_selection::enqueue_for_caller(&worker, &selection, true);
        }
        open_gxserver_database(&worker.paths)
            .ok()
            .and_then(|db| read_record(&db))
            .unwrap_or(record)
    })
    .await
    .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    Ok(Some(json!({ "status": "switched", "chief": record })))
}

/// Chief's own refusals carry their HTTP status (403 for a caller that may not, 409 before its
/// agent is picked); everything else is a domain error as usual.
fn error_response(
    endpoint_path: String,
    request_id: String,
    error: DomainStateError,
) -> RoutedResponse {
    let needs_agent = error.code == "chiefNeedsAgent";
    // `domain_error_response` also keeps the reason for the request log.
    let mut routed = domain_error_response(endpoint_path, request_id, error);
    if needs_agent {
        *routed.response.status_mut() = StatusCode::CONFLICT;
    }
    routed
}

fn run(state: &AppState, op: &str, params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let agent_id = params.get("agentId").and_then(Value::as_str);
    match op {
        "status" => status(state),
        "guide" => Ok(json!({
            "guide": super::chief_playbook(crate::gbots::gbots_on(&state.paths))
        })),
        "open" => open_chief(state, agent_id),
        "themeArtist" => Ok(super::theme_design::artist_value(
            super::theme_design::theme_artist(state),
        )),
        "newChat" => replace_chief(state, None, Default::default()),
        "setAgent" => {
            if agent_id.is_none_or(|id| id.trim().is_empty()) {
                return Err(DomainStateError::bad_request(
                    "Pass the agentId Ghostex AI should run on.",
                ));
            }
            let text = |key: &str| {
                params
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            };
            let picked = super::session::PickedModel {
                model: text("agentModel"),
                effort: text("agentEffort"),
            };
            replace_chief(state, agent_id, picked)
        }
        "handoff" => {
            let dry_run = params.get("dryRun").and_then(Value::as_bool) == Some(true);
            handoff_chief(state, agent_id, dry_run)
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown Ghostex AI op {other}: use status, guide, open, newChat, setAgent, handoff, prompt, designTheme or themeArtist."
        ))),
    }
}

/// Opens Ask Ghostex AI (creating its session on the default agent when needed) and sends `prompt`.
///
/// When Chief still holds its unstarted first message (just created or never started), the held
/// greeting is replaced with a single startup prompt that keeps Chief's coordinator/guide intro
/// and hands it `prompt` directly, avoiding an extra Getting Started form turn. When Chief already
/// has an ongoing conversation, `prompt` is sent right away (waking it if asleep).
async fn prompt_chief(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let prompt = params
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| DomainStateError::bad_request("Pass the prompt to send to Ghostex AI."))?
        .to_string();
    let agent_id = params
        .get("agentId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let worker = state.clone();
    let mut result = tokio::task::spawn_blocking(move || open_chief(&worker, agent_id.as_deref()))
        .await
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("Ghostex AI could not answer: {error}"),
        })??;
    let (project_id, session_id) = result["chief"]["projectId"]
        .as_str()
        .zip(result["chief"]["sessionId"].as_str())
        .map(|(project, session)| (project.to_string(), session.to_string()))
        .ok_or_else(|| DomainStateError {
            code: "internalError",
            message: "Ghostex AI opened without a session.".to_string(),
        })?;
    if let Some(first_message) =
        crate::session_chat_first_message::edit(state, &project_id, &session_id).await?
    {
        const GREETING_TAIL: &str = "Then greet the user as its \"Your first reply\" section says.";
        let replacement = format!(
            "Skip the getting-started greeting and handle this request from the user right away:\n\n{prompt}"
        );
        let combined = if first_message.contains(GREETING_TAIL) {
            first_message.replacen(GREETING_TAIL, &replacement, 1)
        } else {
            format!("{first_message}\n\n{replacement}")
        };
        crate::server::queue_session_chat_prompt(state, &project_id, &session_id, &combined, true)?;
    } else {
        let body = json!({
            "params": {
                "projectId": project_id,
                "sessionId": session_id,
                "text": prompt,
                "sendRequestId": uuid::Uuid::new_v4().to_string(),
            }
        });
        let routed = crate::session_chat_send::handle_send_session_chat_message_http(
            state,
            "/api/sendSessionChatMessage".to_string(),
            uuid::Uuid::new_v4().to_string(),
            &body,
        )
        .await;
        if !routed.response.status().is_success() {
            return Err(DomainStateError {
                code: "internalError",
                message: "Ghostex AI opened, but the prompt could not be sent.".to_string(),
            });
        }
    }
    result["sent"] = json!(true);
    Ok(result)
}

fn status(state: &AppState) -> Result<Value, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let record =
        read_record(&db).filter(|record| super::session::session_open(&repository, record));
    let past_chats = super::session::past_chats(&repository, &db);
    let earlier_chats: Vec<&Value> = past_chats
        .iter()
        .filter(|chat| chat["closed"] != true)
        .collect();
    // Only agents whose CLI is installed are offered (CDXC:AgentLauncher 2026-11-21 in
    // agents/cli_missing.rs).
    let projects = repository.list_projects()?;
    let installed = |rows: Vec<Value>| -> Vec<Value> {
        rows.into_iter()
            .filter(|row| {
                !crate::agents::launcher_row_cli_missing(row, state.paths.agent_config_home_dir())
            })
            .collect()
    };
    let agents: Vec<Value> = installed(chief_agent_rows(&projects))
        .into_iter()
        .map(|row| {
            json!({
                "agentId": row.get("agentId").cloned().unwrap_or(Value::Null),
                "name": row.get("name").cloned().unwrap_or(Value::Null),
                "icon": row.get("icon").cloned().unwrap_or(Value::Null),
                "family": crate::coordinators::coordinator_launcher_family(&row),
            })
        })
        .collect();
    // The agents a GBot may run on: every agent turned on (gbots/session.rs `bot_agent_rows`,
    // CDXC:GBots 2026-11-30), with `installed: false` on one whose CLI is missing, so a picker
    // can still name a bot's own agent while it offers only installed ones, and `skipsAsking`
    // when Ghostex has a switch that stops that agent asking (Full permissions does something
    // there). A new field, so older clients keep reading `agents`.
    let gbot_rows = crate::gbots::bot_agent_rows_from_projects(&projects);
    let gbot_agents: Vec<Value> = gbot_rows
        .iter()
        .map(|row| {
            let agent_id = row
                .get("agentId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let family = crate::gbots::bot_agent_family(&gbot_rows, agent_id);
            json!({
                "agentId": agent_id,
                "name": row.get("name").cloned().unwrap_or(Value::Null),
                "icon": row.get("icon").cloned().unwrap_or(Value::Null),
                // Read as the launch reads it (agents/accept_all.rs `apply_accept_all_spec`).
                "skipsAsking": crate::agents::accept_all_spec(agent_id)
                    .or_else(|| {
                        row.get("icon")
                            .and_then(Value::as_str)
                            .and_then(crate::agents::default_agent_icon_to_id)
                            .and_then(crate::agents::accept_all_spec)
                    })
                    .is_some(),
                "family": family,
                "installed": !crate::agents::launcher_row_cli_missing(
                    row,
                    state.paths.agent_config_home_dir(),
                ),
            })
        })
        .collect();
    Ok(json!({
        "enabled": true,
        "title": super::CHIEF_TITLE,
        "serverId": state.metadata.server_id.as_str(),
        "chief": record,
        "globalRef": record.as_ref().map(|record| crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &record.project_id,
            &record.session_id,
        )),
        "needsAgent": record.is_none(),
        // The agent its first open starts on (model.rs); clients that see it skip the agent
        // question.
        "defaultAgentId": super::model::agent_for_next_chat(
            &state.paths,
            &db,
            &chief_agent_rows(&projects),
        ),
        "agents": agents,
        // Change Agent keeps the chat, so clients ask only while its agent works.
        "changesAgentInPlace": true,
        "gbotAgents": gbot_agents,
        // Its earlier chats still open (asleep), newest first: what clients from before `pastChats`
        // list, which can't restore a closed one.
        "earlierChats": earlier_chats,
        // Every past chat, for the row's Earlier Chats.
        "pastChats": past_chats,
    }))
}
