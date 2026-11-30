use super::folder_branch::{changed_files, recent_branches, FolderSwitch};
use super::*;

/*
CDXC:Git 2026-11-30 DECISION:
User (issue #876, from a customer: "switch the git branch from the branch chip of an open chat ... I had to run `git switch` in a terminal or ask the agent to do it"; the design the user chose: "Clicking the branch chip in the chat opens the same branch picker as Option+B. Checkout is guarded, like the Branch changed card with Switch back"): `/api/sessionBranch` lists the branches of a started chat's own folder the way the new chat's bar lists them (Recent, Local, Remote) and checks one out there. Before it does:
- this chat's own agent working blocks the switch, and so does another chat working in the same folder, because their files would change under them;
- uncommitted changes ask first (switch and take them along, or cancel); git carries them, or refuses on a clash with its own reason.
A switch that goes through keeps the Branch changed card away from this chat: the move was the user's own (`session_branch_change::note_switched`). The chip then follows the folder's branch on every chat frame (`branchChange.folderBranch`).
SEE-ALSO: server/src/session_branch_change.rs (the frames), packages/gx-chat-core/src/extras/branch_picker.rs (the rows and the card), apps/desktop/src/app/native_chat/where_pill.rs (the chip), server/src/server/worktree_ops/folder_branch.rs (the new chat's switch).
*/

/// Whether a started chat's folder can switch branches from its chip: not a session that runs in
/// a box, whose checkout is the box's own.
pub(crate) fn session_can_switch_branch(session: &Value) -> bool {
    crate::agentbox::pending_session_agentbox(session).is_none()
        && crate::agentbox::session_agentbox(session).is_none()
}

fn same_folder(left: &str, right: &str) -> bool {
    left.trim_end_matches(['/', '\\']) == right.trim_end_matches(['/', '\\'])
}

/// Who is working in `folder` right now.
enum Working {
    /// This chat's own agent.
    Own,
    /// Another chat of the project in the same folder, by its title.
    Other(String),
}

fn working_in_folder(
    state: &AppState,
    project: &Value,
    session_id: &str,
    folder: &str,
) -> Option<Working> {
    let project_id = project.get("projectId").and_then(Value::as_str)?;
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let sessions = repository.list_sessions(Some(project_id)).ok()?;
    let now = now_iso();
    let working = sessions
        .iter()
        .filter(|session| crate::presentation::presentation_activity(session, &now) == "working")
        .filter(|session| {
            crate::session_git_status::effective_session_git_cwd(session, Some(project))
                .is_some_and(|cwd| same_folder(&cwd, folder))
        })
        .collect::<Vec<_>>();
    if working
        .iter()
        .any(|session| session.get("sessionId").and_then(Value::as_str) == Some(session_id))
    {
        return Some(Working::Own);
    }
    working.first().map(|session| {
        Working::Other(
            session
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or("Another chat")
                .to_string(),
        )
    })
}

/// `switch`: `{state: "done", branch}`, `{state: "blocked", branch, own: true}` (this chat's agent
/// is working), `{state: "blocked", branch, session}` (another chat is), `{state: "confirm",
/// branch, changes}` or `{state: "failed", branch, message}`.
async fn switch(
    state: &AppState,
    context: &ProjectWorktreeOperationContext,
    project: &Value,
    session_id: &str,
    folder: &str,
    request: &Value,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let switch = FolderSwitch::read(request)?;
    match working_in_folder(state, project, session_id, folder) {
        Some(Working::Own) => {
            return Ok(json!({ "state": "blocked", "branch": switch.name, "own": true }));
        }
        Some(Working::Other(title)) => {
            return Ok(json!({ "state": "blocked", "branch": switch.name, "session": title }));
        }
        None => {}
    }
    let changes = if switch.create || switch.force {
        0
    } else {
        let path = folder.to_string();
        tokio::task::spawn_blocking(move || changed_files(&path))
            .await
            .unwrap_or(0)
    };
    if changes > 0 {
        return Ok(json!({ "state": "confirm", "branch": switch.name, "changes": changes }));
    }
    let mut params = Map::new();
    params.insert("branch".to_string(), json!(switch.local_name()));
    let action = if switch.create {
        "checkoutNewBranch"
    } else {
        "checkout"
    };
    let result = run_project_git_action(&context.projects, action, folder, params).await?;
    Ok(if exit_code(&result) == 0 {
        json!({ "state": "done", "branch": switch.local_name() })
    } else {
        json!({
            "state": "failed",
            "branch": switch.name,
            "message": operation_failure_message(&result, "Could not switch the branch."),
        })
    })
}

/// `/api/sessionBranch {projectId, sessionId, switch?: {name, remote?, create?, force?}}`.
///
/// The answer is the folder's branches as the new chat's branch menu reads them (`{available,
/// currentBranch, defaultBranch, branches, recentBranches}`), read after the switch when one was
/// asked for, with how it went as `folderSwitch`.
pub(crate) async fn session_branch(
    state: &AppState,
    params: &Map<String, Value>,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let project_id = read_project_id(params)?;
    let session_id = read_session_id(params)?;
    let (project, session) = {
        let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository.get_project(&project_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!("Project {project_id} does not exist."))
        })?;
        let session = repository
            .get_session(&project_id, &session_id)?
            .ok_or_else(|| DomainStateError::not_found("This chat no longer exists."))?;
        (project, session)
    };
    let folder = crate::session_git_status::effective_session_git_cwd(&session, Some(&project))
        .filter(|_| session_can_switch_branch(&session))
        .ok_or_else(|| {
            DomainStateError::bad_request("This chat's folder can't switch branches from here.")
        })?;
    let mut context_params = Map::new();
    context_params.insert("projectId".to_string(), json!(project_id));
    let context = resolve_project_worktree_operation_context(state, &context_params)?;
    let outcome = match params.get("switch").filter(|value| value.is_object()) {
        Some(request) => {
            Some(switch(state, &context, &project, &session_id, &folder, request).await?)
        }
        None => None,
    };
    if outcome
        .as_ref()
        .is_some_and(|outcome| outcome["state"] == "done")
    {
        let (state, project_id, session_id) =
            (state.clone(), project_id.clone(), session_id.clone());
        let _ = tokio::task::spawn_blocking(move || {
            crate::session_branch_change::note_switched(&state, &project_id, &session_id);
            crate::server::republish_session_chat(&state, &project_id, &session_id);
        })
        .await;
    }
    let branches = project_worktree_base_branches(&context).await?;
    let (current_branch, default_branch, recent_branches) = {
        let folder = folder.clone();
        let branches = branches.clone();
        tokio::task::spawn_blocking(move || {
            let current = crate::session_branch_change::head_branch(&folder);
            let default = crate::worktree_sessions::resolve_repository_default_branch(&folder)
                .map(|branch| branch.name);
            let recent = recent_branches(&folder, &branches, current.as_deref());
            (current, default, recent)
        })
        .await
        .unwrap_or((None, None, Value::Array(Vec::new())))
    };
    let mut answer = json!({
        "available": true,
        "currentBranch": current_branch,
        "defaultBranch": default_branch,
        "branches": branches,
        "recentBranches": recent_branches,
    });
    if let Some(outcome) = outcome {
        answer["folderSwitch"] = outcome;
    }
    Ok(answer)
}

pub(crate) async fn handle_session_branch_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match session_branch(state, &params).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => project_worktree_operation_error_response(endpoint_path, request_id, error),
    }
}
