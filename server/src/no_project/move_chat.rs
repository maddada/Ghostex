//! Move to Project: `/api/moveSessionToProject { projectId, sessionId, targetProjectId, stopWorking?, undo? }`
//! takes a chat into another of the user's projects on this computer, as the same chat, and
//! `/api/checkProjectMove` with the same ids answers what the apps ask before it (`question`). With
//! `afterTurn: true`, and then `then?`, it goes once its agent is done (after_turn.rs).
//!
//! CDXC:Projects 2026-12-25 DECISION:
//! User (Q2817): "Make it harder to do by accident": every move asks once and offers Undo. The question is made here (gx-chat-core `MoveQuestion`), so every app and the phone ask the same one, about a working agent when there is one. `undo` takes the chat back where it came from, its folder too, also into No project, which takes no chat any other way.
//! CDXC:Projects 2026-12-23 DECISION:
//! User (Q2396 `replace all`, Q2397 `all at once`), of moving a chat to another project: "i want switching between agents or handing over to be in the same chat". The same chat moves, from any project of theirs and with any agent: its row, title, history, draft, queue, notes and side chats go along, with a line where it moved. Supersedes the new chat a drag started with its "Close source session" switch (2026-10-31), and the handover to a second chat for agents that can't resume from another folder (2026-11-27, Q5284). Kept from 2026-11-27 (Q5262): its files stay where they are.
//! CDXC:Projects 2026-11-27 WHY:
//! How the conversation follows depends on the agent. Claude Code resumes a conversation by its id from any folder and keeps writing the transcript it has (verified with Claude Code 2.1.296, project_folder_move/repair.rs), and Codex resumes by id and takes the new folder from `-C` (agents/resume_plan.rs `with_codex_moved_cwd`, which reads `movedFromNoProject`). No other agent is known to resume another folder's conversation, so its own starts new under the line and is given the conversation (joined_chat/place.rs). Every row Ghostex keeps about the chat is re-keyed to the project (upgrade.rs `rekey_sessions`), its folder becomes the project's, and a running one is put to sleep and started again there.

use std::sync::Arc;

use axum::http::StatusCode;
use ghostex_gx_chat_core::extras::chat_move::MoveQuestion;
use serde_json::{json, Map, Value};

use super::after_turn;
use super::upgrade::{rekey_rows, session_id_taken};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, internal_rpc, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

/// The runtime mark on a chat that went to another project: `{ projectId, sessionId, movedAt, cwd }` of
/// where it came from. Codex's resume reads it to start in the new folder. The key's name is from
/// when only chats in No project could move.
pub(crate) const MOVED_FROM_NO_PROJECT_KEY: &str = "movedFromNoProject";

pub(crate) async fn handle_move_session_to_project(
    state: Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    if let Some(message) = after_turn::refusal(caller, &params) {
        let error = DomainStateError {
            code: "forbidden",
            message: message.to_string(),
        };
        return domain_error_response(endpoint_path, request_id, error);
    }
    match move_session(&state, params, caller.is_users_own_caller()).await {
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
    /// Back to where it came from.
    undo: bool,
}

/// Where the chat's last move took it from, when that is where `undo` asks to take it back.
fn came_from<'a>(session: &'a Value, target_id: &str, undo: bool) -> Option<&'a Value> {
    session
        .get("runtimeSettings")?
        .get(MOVED_FROM_NO_PROJECT_KEY)
        .filter(|from| undo && text(from, "projectId") == target_id)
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
    let asks_undo = params.get("undo").and_then(Value::as_bool) == Some(true);
    let back = came_from(&session, &target_id, asks_undo);
    let undo = back.is_some();
    // It moved on since the notice was offered, so this would be a new move nobody was asked about.
    if asks_undo && !undo {
        return Err(DomainStateError::bad_request(
            "The chat has moved again since, so this can't be undone.",
        ));
    }
    let mut target = repository
        .get_project(&target_id)?
        .ok_or_else(|| DomainStateError::not_found(format!("No project {target_id}.")))?;
    let system = super::is_no_project_project(&target)
        || crate::chief::lists_under_main_hub(&target)
        || target
            .get("gbotsProject")
            .is_some_and(|value| !value.is_null());
    if system && !undo {
        return Err(DomainStateError::bad_request(
            "Pick one of your own projects to move the chat to.",
        ));
    }
    // Its own folder there may have been another than the project's (a worktree).
    let own_folder = back
        .map(|from| text(from, "cwd"))
        .filter(|folder| std::path::Path::new(folder).is_dir());
    if let (Some(folder), Some(target)) = (own_folder, target.as_object_mut()) {
        target.insert("path".into(), json!(folder));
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
        if !(from_no_project || undo) || !crate::joined_chat::place::follows(family.as_deref()) {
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
        undo,
    })
}

/// `/api/checkProjectMove`: refuses what the move would refuse, and changes nothing.
pub(crate) async fn handle_check_project_move(
    state: Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let checked = match read_domain_rpc_params(body) {
        Ok(params) => check_move(&state, params).await,
        Err(error) => Err(error),
    };
    match checked {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

async fn check_move(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let worker = state.clone();
    let plan = tokio::task::spawn_blocking(move || plan(&worker, &params))
        .await
        .map_err(internal)??;
    let ends = crate::joined_chat::switch::work_a_move_ends(state, &plan.session).await;
    let question = if let Some(message) = ends {
        let agent_id = text(&plan.session, "agentId");
        let agent = crate::joined_chat::switch::agent_name(&plan.project, &agent_id);
        MoveQuestion::working(&agent, &message)
    } else {
        let folder = Some(text(&plan.session, "cwd"))
            .filter(|folder| !folder.is_empty())
            .unwrap_or_else(|| text(&plan.project, "path"));
        // No project is the home folder, whose files are nobody's unfinished work.
        let counts = !super::is_no_project_project(&plan.project);
        let left_behind =
            tokio::task::spawn_blocking(move || if counts { changed_files(&folder) } else { 0 })
                .await
                .map_err(internal)?;
        let name = crate::joined_chat::place::name_of;
        MoveQuestion::idle(&name(&plan.project), &name(&plan.target), left_behind)
    };
    Ok(json!({ "question": question.to_value() }))
}

fn changed_files(folder: &str) -> usize {
    crate::worktree_sessions::run_worktree_git(
        folder,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=all",
        ],
        crate::worktree_sessions::WORKTREE_GIT_COMMAND_TIMEOUT,
    )
    .map_or(0, |status| {
        status
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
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
    users_own: bool,
) -> Result<Value, DomainStateError> {
    // A client that asks its person first says what they answered. One from before that sends
    // nothing, and the move stops the agent as it always did.
    let ask_first = params.get("stopWorking").and_then(Value::as_bool) == Some(false);
    if params.get("afterTurn").and_then(Value::as_bool) == Some(true) {
        let worker = state.clone();
        return tokio::task::spawn_blocking(move || {
            // Everything that could keep the chat here is said now, while its agent can still tell.
            let plan = plan(&worker, &params)?;
            let target = text(&plan.target, "projectId");
            let then = params.get("then").and_then(Value::as_str);
            if !users_own {
                after_turn::may_take_itself(&plan.project, &plan.session)?;
            }
            after_turn::goes_after_turn(&worker, &plan.session, &target, then)
        })
        .await
        .map_err(internal)?;
    }
    // Sends wait for the chat to be in its new place, and what the stopped agent still reports is
    // left out meanwhile, as for a chat that changes its agent (joined_chat/switch.rs).
    let (project_id, session_id) = (
        required(&params, "projectId")?,
        required(&params, "sessionId")?,
    );
    let _sends_wait = crate::acp::channel::session_switch_lock(&project_id, &session_id)
        .lock_owned()
        .await;
    crate::session_chat_send_wake::wake_is_over(&project_id, &session_id).await?;
    let worker = state.clone();
    let plan = tokio::task::spawn_blocking(move || plan(&worker, &params))
        .await
        .map_err(internal)??;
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
    let target_name = crate::joined_chat::place::name_of(&plan.target);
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
    after_turn::has_moved(&old_project, &old_session);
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
        // This gxserver knows `undo`, so the apps offer it.
        "canUndo": true,
        "projectName": target_name,
    }))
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
        "cwd": text(&plan.session, "cwd"),
    });
    // The row as the stopped agent left it.
    let session = repository
        .get_session(&plan.project_id, &plan.session_id)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    let placed = if plan.joins {
        crate::joined_chat::place::on_project(
            state,
            &db,
            &session,
            &plan.project,
            &plan.target,
            plan.undo,
        )?
    } else {
        None
    };
    let fresh = placed.as_ref().is_some_and(|placed| placed.fresh);
    let _threads_guard = crate::coordinators::CoordinatorThreadsWriteGuard::new();
    let _remote_threads_guard = crate::coordinators::RemoteThreadsWriteGuard::new();
    let (moved, moves) = crate::server::presentation_write(state, &db, |events| {
        let mut new_ids: Vec<String> = Vec::new();
        let last_id =
            came_from(&plan.session, &target_id, true).map(|from| text(from, "sessionId"));
        let mut fresh_id = |old: &str| -> Result<String, DomainStateError> {
            let chat = (plan.project_id.as_str(), old);
            let last = last_id.as_deref().filter(|_| old == plan.session_id);
            let earlier = super::moved_refs::earlier_id(&db, chat, &target_id, last);
            if let Some(id) = earlier.filter(|id| !new_ids.contains(id)) {
                new_ids.push(id.clone());
                return Ok(id);
            }
            let mut id = old.to_string();
            while session_id_taken(&db, &target_id, &id) || new_ids.contains(&id) {
                id = repository.create_unique_session_id(&target_id)?;
            }
            new_ids.push(id.clone());
            Ok(id)
        };
        let moves = std::iter::once(plan.session_id.clone())
            .chain(plan.side_chats.iter().cloned())
            .map(|old| {
                let new = fresh_id(&old)?;
                Ok((old, new))
            })
            .collect::<Result<Vec<(String, String)>, DomainStateError>>()?;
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
            // The project an "Ask an agent" chat was started to get, when the user moves it there.
            if crate::project_chat::is_project_chat(&row)
                && super::is_no_project_project(&plan.project)
            {
                if let Some(name) = plan.target["name"].as_str() {
                    let name = crate::project_chat::named_after(name);
                    runtime.insert(crate::agents::FIRST_PROMPT_TITLE_KEY.into(), json!(name));
                }
            }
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
    drop(_threads_guard);
    drop(_remote_threads_guard);
    super::moved_refs::load(&db);
    for (old, new) in moves {
        crate::coordinators::finish_coordinator_carry(
            &(plan.project_id.clone(), old.clone()),
            &(target_id.clone(), new.clone()),
        );
        crate::joined_chat::registry::forget_session(&plan.project_id, &old);
        crate::server::session_change_committed(state, &repository, &plan.project_id, &old);
        crate::server::session_change_committed(state, &repository, &target_id, &new);
    }
    crate::coordinators::note_work_items_written();
    crate::flow_lanes::tell_clients(state);
    Ok((moved, fresh))
}
