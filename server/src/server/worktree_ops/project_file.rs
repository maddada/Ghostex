//! A project file's place in the worktree flows: the refusal that lets a client ask "Trust
//! <project>'s project file?" before a new worktree, the cleanup command before a worktree is
//! deleted, and `/api/projectFile` (status, trust, forget).
//!
//! SEE-ALSO: server/src/project_file.rs (CDXC:Worktrees 2026-12-03 DECISION, the files, the trust
//! store and the order), apps/desktop/src/app/project_file_trust.rs (the dialog).

use super::*;

/// The fixed sentence a failed cleanup shows; the command's own output never reaches a client.
const CLEANUP_FAILED_WARNING: &str = "The project file's cleanup command failed.";

/// Refuses a worktree-creating request whose caller can ask (`askProjectFileTrust: true`) while
/// the source project's file still waits for the user's yes, before anything is created. A caller
/// that cannot ask is never refused: its new worktree simply does not run the file.
pub(crate) fn refuse_untrusted_project_file(
    context: &ProjectWorktreeOperationContext,
    params: &Map<String, Value>,
) -> std::result::Result<(), ProjectWorktreeOperationError> {
    if params
        .get(crate::project_file::ASK_PARAM)
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Ok(());
    }
    let source = context.projects.iter().find(|candidate| {
        candidate.get("projectId").and_then(Value::as_str)
            == Some(context.source_project_id.as_str())
    });
    let Some(file) = crate::project_file::file_waiting_for_trust(source) else {
        return Ok(());
    };
    let project_name = source
        .map(crate::project_file::project_display_name)
        .unwrap_or_else(|| "This project".to_string());
    Err(TypedOperationError {
        code: crate::project_file::TRUST_ERROR_CODE,
        details: Some(json!({
            "projectId": context.source_project_id,
            "projectName": project_name,
            "file": file.json(),
        })),
        message: format!(
            "Trust {project_name}'s project file before Ghostex runs the commands in {}.",
            file.name
        ),
        scope_rejection: false,
    }
    .into())
}

/// Runs a trusted project file's cleanup command in a worktree about to be deleted. `params` name
/// the worktree the way the setup command's do (`projectId` of a registered worktree, or the
/// source project and `worktreePath`). A failure is the warning it returns: cleanup never keeps a
/// worktree the user asked to delete.
pub(crate) async fn run_worktree_cleanup_command(
    projects: &[Value],
    mut params: Map<String, Value>,
) -> Option<String> {
    params.insert(
        "action".to_string(),
        Value::String("worktreeCleanupCommand".to_string()),
    );
    let result = if params.contains_key("worktreePath") {
        dispatch_worktree_path_operation("/api/runProjectSetupCommand", &params, projects.to_vec())
            .await
    } else {
        dispatch_typed_operation_endpoint("/api/runProjectSetupCommand", &params, projects.to_vec())
            .await
    };
    // Only a command that ran and failed is worth a warning; a worktree whose source project
    // cannot be resolved has no file to clean up after.
    match result {
        Ok(result) if exit_code(&result) != 0 => Some(CLEANUP_FAILED_WARNING.to_string()),
        _ => None,
    }
}

/// `/api/projectFile { projectId, action }`: `status` (the default) answers what
/// `project_file_status` reads, `trust` remembers the user's yes for the project's repository and
/// `forget` takes it back; both answer the new status. Only the user's own devices may trust.
pub(crate) async fn handle_project_file_http(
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
    match project_file_request(state, caller, &params) {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

fn project_file_request(
    state: &AppState,
    caller: &crate::security::Principal,
    params: &Map<String, Value>,
) -> std::result::Result<Value, DomainStateError> {
    let project_id = read_project_id(params)?;
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = repository.get_project(&project_id)?.ok_or_else(|| {
        DomainStateError::not_found(format!("Project {project_id} does not exist."))
    })?;
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("status");
    match action {
        "status" => {}
        "trust" | "forget" => {
            if !caller.is_user_device() {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Only your own devices can trust a project file.".to_string(),
                });
            }
            let root = crate::project_file::project_root(Some(&project))
                .ok_or_else(|| DomainStateError::bad_request("This project has no folder."))?;
            crate::project_file::set_trusted(&root, action == "trust").map_err(|error| {
                DomainStateError {
                    code: "internalError",
                    message: format!("Could not save the project file trust: {error}"),
                }
            })?;
        }
        other => {
            return Err(DomainStateError::bad_request(format!(
                "Unsupported project file action: {other}"
            )))
        }
    }
    Ok(crate::project_file::project_file_status(&project))
}
