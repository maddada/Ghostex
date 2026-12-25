//! Move to project: `/api/moveSessionToProject { projectId, sessionId, targetProjectId, stopWorking? }`
//! takes a chat into another of the user's projects on this computer, as the same chat. With
//! `afterTurn: true`, and then `targetServerId?` and `then?`, it goes once its agent is done
//! (after_turn.rs).
//!
//! CDXC:Projects 2026-12-23 DECISION:
//! User (Q2396 `replace all`, Q2397 `all at once`), of moving a chat to another project: "i want switching between agents or handing over to be in the same chat". The same chat moves, from any project of theirs and with any agent: its row, title, history, draft, queue, notes and side chats go along, with a line where it moved. Supersedes the new chat a drag started with its "Close source session" switch (2026-10-31), and the handover to a second chat for agents that can't resume from another folder (2026-11-27, Q5284). Kept from 2026-11-27 (Q5262): its files stay where they are.
//! CDXC:Projects 2026-11-27 WHY:
//! How the conversation follows depends on the agent. Claude Code resumes a conversation by its id from any folder and keeps writing the transcript it has (verified with Claude Code 2.1.296, project_folder_move/repair.rs), and Codex resumes by id and takes the new folder from `-C` (agents/resume_plan.rs `with_codex_moved_cwd`, which reads `movedFromNoProject`). No other agent is known to resume another folder's conversation, so its own starts new under the line and is given the conversation (joined_chat/place.rs). Every row Ghostex keeps about the chat is re-keyed to the project (upgrade.rs `rekey_sessions`), its folder becomes the project's, and a running one is put to sleep and started again there.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::after_turn;
use super::upgrade::{rekey_rows, session_id_taken};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, internal_rpc, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

/// The runtime mark on a chat that went to another project: `{ projectId, sessionId, movedAt }` of
/// where it came from. Codex's resume reads it to start in the new folder. The key's name is from
/// when only chats in No project could move.
pub(crate) const MOVED_FROM_NO_PROJECT_KEY: &str = "movedFromNoProject";

pub(crate) async fn handle_move_session_to_project(
    state: Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match move_session(&state, params).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

fn text(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn required(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request(format!("moveSessionToProject needs {key}.")))
}

fn internal(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError::corrupt_state(error.to_string())
}

struct Plan {
    project_id: String,
    session_id: String,
    session: Value,
    target: Value,
    project: Value,
    /// The chat gets the line that says it moved.
    joins: bool,
    running: bool,
    side_chats: Vec<String>,
}

fn plan(state: &AppState, params: &Map<String, Value>) -> Result<Plan, DomainStateError> {
    let project_id = required(params, "projectId")?;
    let session_id = required(params, "sessionId")?;
    let target_reference = required(params, "targetProjectId")?;
    let db = open_gxserver_database(&state.paths).map_err(internal)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    // An id from the clients, or a name or folder from `ghostex move-session-to-project --to`.
    let target_id = crate::workspaces::resolve_project_reference(&repository, &target_reference)?;
    let project = repository
        .get_project(&project_id)?
        .ok_or_else(|| DomainStateError::not_found(format!("No project {project_id}.")))?;
    let session = repository
        .get_session(&project_id, &session_id)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    if text(&session, "kind") != "agent" {
        return Err(DomainStateError::bad_request(
            "Only a chat can move to a project; a terminal can't.",
        ));
    }
    if target_id == project_id {
        return Err(DomainStateError::bad_request(
            "The chat is already in this project.",
        ));
    }
    let from_no_project = super::is_no_project_project(&project);
    let kept_apart = crate::joined_chat::switch::kept_apart(&db, &session);
    let target = repository
        .get_project(&target_id)?
        .ok_or_else(|| DomainStateError::not_found(format!("No project {target_id}.")))?;
    let system = super::is_no_project_project(&target)
        || crate::chief::lists_under_main_hub(&target)
        || target
            .get("gbotsProject")
            .is_some_and(|value| !value.is_null());
    if system {
        return Err(DomainStateError::bad_request(
            "Pick one of your own projects to move the chat to.",
        ));
    }
    let folder = text(&target, "path");
    if folder.is_empty() || !std::path::Path::new(&folder).is_dir() {
        return Err(DomainStateError::bad_request(format!(
            "{}'s folder is missing, so the chat can't move there.",
            text(&target, "name")
        )));
    }
    let family = crate::agents::session_agent_family_id(&project, &session);
    // The kinds of chat that are more than a conversation leave No project as they always could,
    // when their agent takes its conversation along, and otherwise stay where they are.
    if let Some(reason) = kept_apart {
        if !from_no_project || !crate::joined_chat::place::follows(family.as_deref()) {
            return Err(DomainStateError::bad_request(reason));
        }
    }
    let side_chats = repository
        .list_sessions(Some(&project_id))?
        .iter()
        .filter(|chat| crate::side_chats::parent_of(chat).as_deref() == Some(session_id.as_str()))
        .map(|chat| text(chat, "sessionId"))
        .collect();
    Ok(Plan {
        running: text(&session, "lifecycleState") == "running",
        project_id,
        session_id,
        session,
        project,
        target,
        joins: kept_apart.is_none(),
        side_chats,
    })
}

async fn lifecycle(
    state: &Arc<AppState>,
    path: &str,
    project_id: &str,
    session_id: &str,
) -> Result<Value, DomainStateError> {
    internal_rpc(
        state,
        path,
        json!({"projectId": project_id, "sessionId": session_id, "reason": "moveToProject"}),
    )
    .await
    .map_err(|error| DomainStateError::bad_request(format!("The chat could not be moved: {error}")))
}

async fn move_session(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    // A client that asks its person first says what they answered. One from before that sends
    // nothing, and the move stops the agent as it always did.
    let ask_first = params.get("stopWorking").and_then(Value::as_bool) == Some(false);
    let is_set = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    let (after_turn, take_along) = (is_set("afterTurn"), is_set("takeAlong"));
    if after_turn || take_along {
        let worker = state.clone();
        return tokio::task::spawn_blocking(move || match take_along {
            true => after_turn::take_along(&worker, &session_of(&worker, &params)?),
            false => goes_after_turn(&worker, &params),
        })
        .await
        .map_err(internal)?;
    }
    let worker = state.clone();
    let plan = tokio::task::spawn_blocking(move || plan(&worker, &params))
        .await
        .map_err(internal)??;
    // Sends wait for the chat to be in its new place, and what the stopped agent still reports is
    // left out meanwhile, as for a chat that changes its agent (joined_chat/switch.rs).
    let _sends_wait = crate::acp::channel::session_switch_lock(&plan.project_id, &plan.session_id)
        .lock_owned()
        .await;
    let _guard = crate::agents::DraftAgentSwitch::begin(&plan.project_id, &plan.session_id)?;
    crate::joined_chat::switch::stop_for_move(state, &plan.session, !ask_first).await?;
    if plan.running {
        lifecycle(
            state,
            "/api/sleepSession",
            &plan.project_id,
            &plan.session_id,
        )
        .await?;
    }
    let running = plan.running;
    let (old_project, old_session) = (plan.project_id.clone(), plan.session_id.clone());
    let worker = state.clone();
    let moved = tokio::task::spawn_blocking(move || move_in_place(&worker, &plan))
        .await
        .map_err(internal)?;
    let (moved, fresh) = match moved {
        Ok(moved) => moved,
        Err(error) => {
            // Nothing was written, so the chat goes on where it was.
            if running {
                let _ = lifecycle(state, "/api/wakeSession", &old_project, &old_session).await;
            }
            return Err(error);
        }
    };
    let (project_id, session_id) = (text(&moved, "projectId"), text(&moved, "sessionId"));
    if running {
        // It was running when it moved: it carries on in the new folder.
        let start = if fresh {
            "/api/startSessionProvider"
        } else {
            "/api/wakeSession"
        };
        let _ = lifecycle(state, start, &project_id, &session_id).await;
    }
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok(json!({
        "moved": "resumed",
        "session": moved,
        "ref": format!("{}:{project_id}:{session_id}", state.metadata.server_id),
    }))
}

fn session_of(state: &AppState, params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(internal)?;
    DomainRepository::new(&db, &state.metadata.server_id)
        .get_session(
            &required(params, "projectId")?,
            &required(params, "sessionId")?,
        )?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))
}

fn goes_after_turn(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let then = params.get("then").and_then(Value::as_str);
    let own_id = &state.metadata.server_id;
    let elsewhere = params.get("targetServerId").and_then(Value::as_str);
    let Some(server_id) = elsewhere.filter(|server_id| server_id != own_id) else {
        // Everything that could keep the chat here is said now, while its agent can still tell.
        let plan = plan(state, params)?;
        let target = text(&plan.target, "projectId");
        return after_turn::goes_after_turn(state, &plan.session, own_id, &target, then);
    };
    let session = session_of(state, params)?;
    let db = open_gxserver_database(&state.paths).map_err(internal)?;
    if let Some(reason) = crate::joined_chat::switch::kept_apart(&db, &session) {
        return Err(DomainStateError::bad_request(reason));
    }
    let target = required(params, "targetProjectId")?;
    after_turn::goes_after_turn(state, &session, server_id, &target, then)
}

/// The chat goes to the project; whether its agent starts a new conversation there.
fn move_in_place(state: &AppState, plan: &Plan) -> Result<(Value, bool), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(internal)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let target_id = text(&plan.target, "projectId");
    let folder = text(&plan.target, "path");
    let moved_from = json!({
        "projectId": plan.project_id,
        "sessionId": plan.session_id,
        "movedAt": crate::coordinators::now_iso(),
    });
    // The row as the stopped agent left it.
    let session = repository
        .get_session(&plan.project_id, &plan.session_id)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    let placed = if plan.joins {
        crate::joined_chat::place::on_project(state, &db, &session, &plan.project, &plan.target)?
    } else {
        None
    };
    let fresh = placed.as_ref().is_some_and(|placed| placed.fresh);
    let (moved, moves) = crate::server::presentation_write(state, &db, |events| {
        let mut new_ids: Vec<String> = Vec::new();
        let mut fresh_id = |old: &str| -> String {
            let mut id = old.to_string();
            while session_id_taken(&db, &target_id, &id) || new_ids.contains(&id) {
                id = crate::ids::create_session_id();
            }
            new_ids.push(id.clone());
            id
        };
        let moves: Vec<(String, String)> = std::iter::once(plan.session_id.clone())
            .chain(plan.side_chats.iter().cloned())
            .map(|old| {
                let new = fresh_id(&old);
                (old, new)
            })
            .collect();
        rekey_rows(
            &db,
            &state.metadata.server_id,
            &plan.project_id,
            &target_id,
            &moves,
        )?;
        let new_session_id = moves[0].1.clone();
        crate::session_chat_draft_versions::moved_with_chat(&db, &target_id, &new_session_id)?;
        for (index, (_, id)) in moves.iter().enumerate() {
            let Some(row) = repository.get_session(&target_id, id)? else {
                continue;
            };
            let mut runtime = row
                .get("runtimeSettings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let placed = placed.as_ref().filter(|_| index == 0);
            if let Some(placed) = placed {
                runtime = crate::joined_chat::switch::with_runtime(runtime, placed.runtime.clone());
            }
            runtime.insert(MOVED_FROM_NO_PROJECT_KEY.to_string(), moved_from.clone());
            runtime.remove(after_turn::GOES_TO_KEY);
            if index > 0 {
                runtime.insert(
                    crate::side_chats::PARENT_KEY.to_string(),
                    json!(new_session_id),
                );
            }
            let mut update = Map::new();
            update.insert("projectId".into(), json!(target_id));
            update.insert("sessionId".into(), json!(id));
            update.insert("cwd".into(), json!(folder));
            update.insert("runtimeSettings".into(), Value::Object(runtime));
            if let Some(placed) = placed {
                update.insert(
                    "launchSettings".into(),
                    Value::Object(crate::joined_chat::switch::with_launch(
                        crate::agents::object_field(&row, "launchSettings"),
                        placed.launch.clone(),
                    )),
                );
            }
            repository.update_session(&update)?;
        }
        for id in [&plan.project_id, &target_id] {
            crate::server::queue_project_change(events, &repository, id)?;
        }
        // The new row first: an app that shows this chat looks for it as soon as the old row goes.
        for (_, new) in &moves {
            crate::server::queue_session_change(events, &repository, &target_id, new)?;
        }
        for (old, _) in &moves {
            crate::server::queue_session_change(events, &repository, &plan.project_id, old)?;
        }
        let moved = repository
            .get_session(&target_id, &new_session_id)?
            .ok_or_else(|| DomainStateError::corrupt_state("The moved chat is missing."))?;
        Ok((moved, moves))
    })?;
    super::moved_refs::load(&db);
    for (old, new) in moves {
        crate::joined_chat::registry::forget_session(&plan.project_id, &old);
        crate::server::session_change_committed(state, &repository, &plan.project_id, &old);
        crate::server::session_change_committed(state, &repository, &target_id, &new);
    }
    crate::flow_lanes::tell_clients(state);
    Ok((moved, fresh))
}
