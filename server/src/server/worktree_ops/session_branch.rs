use super::folder_branch::{
    changed_files, recent_branches, run_switch, working_now, FolderSwitch, Working,
};
use super::*;

/*
CDXC:Git 2026-11-30 DECISION:
User (issue #876, from a customer: "switch the git branch from the branch chip of an open chat ... I had to run `git switch` in a terminal or ask the agent to do it"; the design the user chose: "Clicking the branch chip in the chat opens the same branch picker as Option+B. Checkout is guarded, like the Branch changed card with Switch back"): `/api/sessionBranch` lists the branches of a started chat's own folder the way the new chat's bar lists them (Recent, Local, Remote) and checks one out there. Before it does:
- this chat's own agent working blocks the switch, and so does another chat working in the same checkout (any project's, `folder_branch::working_in_checkout`), because their files would change under them; it is looked at again right before git runs;
- uncommitted changes ask first (switch and take them along, or cancel); git carries them, or refuses on a clash with its own reason.
The switch is `git switch`, which only takes a branch, and it answers done only when the folder's HEAD is on that branch afterwards (`folder_branch::run_switch`). A switch the user made keeps the Branch changed card away from this chat: the move was their own (`session_branch_change::note_switched`). A switch an agent asked for with its own token still goes through, as its `git switch` in a shell would, but the card shows, so the user learns of it. The chip then follows the folder's branch on every chat frame (`branchChange.folderBranch`).
SEE-ALSO: server/src/session_branch_change.rs (the frames), packages/gx-chat-core/src/extras/branch_picker.rs (the rows and the card), apps/desktop/src/app/native_chat/where_pill.rs (the chip), server/src/server/worktree_ops/folder_branch.rs (the new chat's switch).
*/

/// Whether a started chat's folder can switch branches from its chip: not a session that runs in
/// a box, whose checkout is the box's own.
pub(crate) fn session_can_switch_branch(session: &Value) -> bool {
    crate::agentbox::pending_session_agentbox(session).is_none()
        && crate::agentbox::session_agentbox(session).is_none()
}

/// `switch`: `{state: "done", branch}`, `{state: "blocked", branch, own: true}` (this chat's agent
/// is working), `{state: "blocked", branch, session}` (another chat is), `{state: "confirm",
/// branch, changes}` or `{state: "failed", branch, message}`.
async fn switch(
    state: &AppState,
    context: &ProjectWorktreeOperationContext,
    project_id: &str,
    session_id: &str,
    folder: &str,
    request: &Value,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let switch = FolderSwitch::read(request)?;
    let blocked = |working: Working| match working {
        Working::Own => json!({ "state": "blocked", "branch": switch.name, "own": true }),
        Working::Other(title) => {
            json!({ "state": "blocked", "branch": switch.name, "session": title })
        }
    };
    if let Some(working) = working_now(state, project_id, session_id, folder).await {
        return Ok(blocked(working));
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
    // Looked at again right before git runs: a chat may have started its turn meanwhile.
    if let Some(working) = working_now(state, project_id, session_id, folder).await {
        return Ok(blocked(working));
    }
    run_switch(&context.projects, folder, &switch).await
}

/// The folder's branches, local and remote, by git's own naming rules (a branch such as
/// `feat/#123-hash` is listed), in the shape `listBranches` answers.
pub(super) fn list_branches(folder: &str) -> Value {
    crate::worktree_sessions::run_worktree_git(
        folder,
        &[
            "for-each-ref",
            "--format=%(refname:short)%09%(refname)%09%(HEAD)",
            "refs/heads",
            "refs/remotes",
        ],
        crate::worktree_sessions::WORKTREE_GIT_COMMAND_TIMEOUT,
    )
    .map(|stdout| {
        Value::Array(keep_one_of_look_alikes(
            crate::typed_operations::parse_git_branch_list_with(
                &stdout,
                crate::typed_operations::is_listed_git_branch_name,
            ),
        ))
    })
    .unwrap_or_else(|| Value::Array(Vec::new()))
}

/// Of the branches that read alike (`typed_operations::branch_name_skeleton`: an emoji with and
/// without a selector, two spellings of an accent, a letter and its compatibility form), the list
/// keeps one: the plain spelling when it is there, else the shortest, so the branch the user
/// already knows stays and its twin cannot be picked by mistake. A remote row whose local name
/// reads like a local branch without being it is left out too, since it would look like that
/// branch's remote copy.
pub(super) fn keep_one_of_look_alikes(rows: Vec<Value>) -> Vec<Value> {
    use crate::typed_operations::branch_name_skeleton;
    let name = |row: &Value| row["name"].as_str().unwrap_or_default().to_string();
    let is_remote = |row: &Value| row["remote"] == true;
    // The name each compare form keeps: the one that is that form itself (the plain spelling,
    // `main` before `ⅿain`), else fewest characters, else the list's own order.
    let mut kept: HashMap<String, String> = HashMap::new();
    for row in &rows {
        let candidate = name(row);
        let form = branch_name_skeleton(&candidate);
        let rank = |name: &str| (name != form, name.chars().count());
        match kept.get(&form) {
            Some(current) if rank(current) <= rank(&candidate) => {}
            _ => {
                kept.insert(form, candidate);
            }
        }
    }
    let locals: HashMap<String, String> = rows
        .iter()
        .filter(|row| !is_remote(row))
        .map(&name)
        .filter(|local| kept.get(&branch_name_skeleton(local)) == Some(local))
        .map(|local| (branch_name_skeleton(&local), local))
        .collect();
    rows.into_iter()
        .filter(|row| {
            let candidate = name(row);
            if kept.get(&branch_name_skeleton(&candidate)) != Some(&candidate) {
                return false;
            }
            if !is_remote(row) {
                return true;
            }
            let tail = candidate
                .split_once('/')
                .map_or(candidate.as_str(), |(_, tail)| tail);
            locals
                .get(&branch_name_skeleton(tail))
                .is_none_or(|local| local == tail)
        })
        .collect()
}

/// BLOCKING. The branch of `folder` that `name` reads like without being it (a local branch, or
/// a remote branch by its local name), for a Create that would make its twin.
pub(super) fn look_alike_branch(folder: &str, name: &str) -> Option<String> {
    use crate::typed_operations::branch_name_skeleton;
    let wanted = branch_name_skeleton(name);
    let stdout = crate::worktree_sessions::run_worktree_git(
        folder,
        &[
            "for-each-ref",
            "--format=%(refname:short)%09%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
        crate::worktree_sessions::WORKTREE_GIT_COMMAND_TIMEOUT,
    )?;
    stdout.lines().find_map(|line| {
        let (short, full) = line.split_once('\t')?;
        let local = if full.starts_with("refs/remotes/") {
            short.split_once('/').map_or(short, |(_, tail)| tail)
        } else {
            short
        };
        (local != name && branch_name_skeleton(local) == wanted).then(|| short.to_string())
    })
}

/// What a chat whose folder is gone reads on its card, instead of a path that does not exist.
const FOLDER_GONE: &str = "This chat's folder is not there any more. Put it back, then try again.";

/// `/api/sessionBranch {projectId, sessionId, switch?: {name, remote?, create?, force?}}`.
///
/// The answer is the folder's branches as the new chat's branch menu reads them (`{available,
/// currentBranch, defaultBranch, branches, recentBranches}`), read after the switch when one was
/// asked for, with how it went as `folderSwitch`.
///
/// `by_user`: the user asked (their own computer or phone), not an agent with its own token.
pub(crate) async fn session_branch(
    state: &AppState,
    params: &Map<String, Value>,
    by_user: bool,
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
    let here = |path: Option<&str>| path.is_some_and(|path| Path::new(path.trim()).is_dir());
    if !here(Some(&folder)) || !here(project.get("path").and_then(Value::as_str)) {
        return Err(DomainStateError::bad_request(FOLDER_GONE).into());
    }
    let mut context_params = Map::new();
    context_params.insert("projectId".to_string(), json!(project_id));
    let context = resolve_project_worktree_operation_context(state, &context_params)?;
    let outcome = match params.get("switch").filter(|value| value.is_object()) {
        Some(request) => {
            Some(switch(state, &context, &project_id, &session_id, &folder, request).await?)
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
            // Only the user's own switch is one the chat need not be told about.
            if by_user {
                crate::session_branch_change::note_switched(&state, &project_id, &session_id);
            }
            crate::server::republish_session_chat(&state, &project_id, &session_id);
        })
        .await;
    }
    let (branches, current_branch, default_branch, recent_branches) = {
        let folder = folder.clone();
        tokio::task::spawn_blocking(move || {
            let branches = list_branches(&folder);
            let current = crate::session_branch_change::head_branch(&folder);
            let default = crate::worktree_sessions::resolve_repository_default_branch(&folder)
                .map(|branch| branch.name);
            let recent = recent_branches(&folder, &branches, current.as_deref());
            (branches, current, default, recent)
        })
        .await
        .unwrap_or((
            Value::Array(Vec::new()),
            None,
            None,
            Value::Array(Vec::new()),
        ))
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

/// Whether the user asked: the desktop app's owner session, a paired phone, or the token file from
/// a terminal that names no Ghostex session. An agent's own session token, another computer's
/// agents, an extension or a Collab guest is not.
///
/// CDXC:Security 2026-11-30 WHY:
/// Review of PR #934: with one chat's session token an agent switched another chat's folder (allowed, as its `git switch` in a shell is) and the switch was recorded as the user's own, so the chat it moved never showed the Branch changed card. Who the user is follows the rule of the routes only the user may call (`is_user` in server/autopilot_http.rs).
fn asked_by_user(caller: &crate::security::Principal) -> bool {
    caller.is_owner_device()
        && !(matches!(caller, crate::security::Principal::LocalAgent)
            && crate::audit::token_file_names_session())
}

pub(crate) async fn handle_session_branch_http(
    state: &AppState,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let by_user = asked_by_user(caller);
    match session_branch(state, &params, by_user).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => project_worktree_operation_error_response(endpoint_path, request_id, error),
    }
}
