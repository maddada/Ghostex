//! Workspace routes (crate::workspaces): read, create, update and delete workspaces, and move a
//! project into one.

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::{
    audit,
    constants::GXSERVER_PROTOCOL_VERSION,
    domain::{read_domain_rpc_params, DomainRepository, DomainStateError},
    presentation::increment_presentation_revision,
    protocol::rpc_error,
    security::Principal,
    sidebar_project_collections::{
        read_sidebar_project_collections, update_sidebar_project_collections,
    },
    sidebar_spaces::rehome_sidebar_spaces_for_workspaces,
    work_mode::{store_linear_api_key, LinearKeyScope},
    workspaces::{
        assign_machine_workspace_in, assign_remote_project_workspace_in, create_workspace_in,
        delete_workspace_in, delete_workspace_instructions_file, find_workspace_id,
        move_project_to_workspace, read_sidebar_workspaces, read_workspace_instructions_file,
        reapply_workspace_defaults, resolve_project_reference, update_workspace_in, workspace_name,
        write_sidebar_workspaces, write_workspace_instructions_file, DEFAULT_WORKSPACE_ID,
        MAX_WORKSPACE_INSTRUCTIONS_BYTES,
    },
};

use super::super::work_mode_sync::spawn_work_mode_refresh;
use super::*;

const WORKSPACE_WRITE_REFUSED: &str = "Only the user can change workspaces: in Settings > Workspaces, on your phone, or from a terminal outside Ghostex (agent sessions and Ghostex terminal panes can't modify workspaces).";

fn workspace_write_gate(
    endpoint_path: &str,
    request_id: &str,
    caller: &Principal,
    body_json: &Value,
) -> Option<RoutedResponse> {
    let allowed = caller.is_user_device()
        && !(matches!(caller, Principal::LocalAgent) && crate::audit::token_file_names_session());
    if allowed {
        return None;
    }
    let (kind, summary) = match endpoint_path {
        "/api/createWorkspace" => ("workspace.create", "Refused creating a workspace"),
        "/api/updateWorkspace" => ("workspace.update", "Refused updating a workspace"),
        "/api/deleteWorkspace" => ("workspace.delete", "Refused deleting a workspace"),
        "/api/writeWorkspaceInstructions" => (
            "workspace.instructions.write",
            "Refused changing workspace instructions",
        ),
        "/api/moveProjectToWorkspace" => (
            "workspace.moveProject",
            "Refused moving a project between workspaces",
        ),
        "/api/moveMachineToWorkspace" => (
            "workspace.moveMachine",
            "Refused moving a computer between workspaces",
        ),
        "/api/moveRemoteProjectToWorkspace" => (
            "workspace.moveRemoteProject",
            "Refused moving a remote project between workspaces",
        ),
        _ => ("workspace.write", "Refused changing a workspace"),
    };
    let target = read_domain_rpc_params(body_json).ok().and_then(|params| {
        params
            .get("workspaceId")
            .or_else(|| params.get("name"))
            .or_else(|| params.get("projectId"))
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let mut action = audit::Action::new(kind, summary);
    if let Some(target) = target {
        action = action.target(target);
    }
    audit::record(
        action,
        audit::Actor::current(),
        audit::Outcome::Refused(WORKSPACE_WRITE_REFUSED.to_string()),
        None,
    );
    Some(routed_json(
        Some(endpoint_path.to_string()),
        StatusCode::FORBIDDEN,
        rpc_error(
            "forbidden",
            WORKSPACE_WRITE_REFUSED,
            Some(request_id.to_string()),
        ),
    ))
}

fn workspace_instructions_read_gate(
    state: &AppState,
    endpoint_path: &str,
    request_id: &str,
    caller: &Principal,
) -> Option<RoutedResponse> {
    let refused_reason = match caller {
        caller if caller.is_user_device() => None,
        Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            let is_api_chat = crate::storage::open_gxserver_database(&state.paths)
                .ok()
                .and_then(|db| {
                    DomainRepository::new(&db, &state.metadata.server_id)
                        .get_session(project_id, session_id)
                        .ok()
                        .flatten()
                })
                .is_some_and(|session| {
                    crate::agents::is_gbot_api_chat(
                        session.get("runtimeSettings").and_then(Value::as_object),
                    )
                });
            is_api_chat.then_some("GBot API chats cannot read workspace instructions.")
        }
        _ => Some("Only your own devices or sessions can read workspace instructions."),
    }?;
    audit::record(
        audit::Action::new(
            "workspace.instructions.read",
            "Refused reading workspace instructions",
        ),
        audit::Actor::from(caller),
        audit::Outcome::Refused(refused_reason.to_string()),
        None,
    );
    Some(routed_json(
        Some(endpoint_path.to_string()),
        StatusCode::FORBIDDEN,
        rpc_error("forbidden", refused_reason, Some(request_id.to_string())),
    ))
}

pub(super) async fn route_workspaces_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    let RouteHttpRequest {
        state,
        endpoint,
        request_id,
        body_json,
        token_extension_id,
        caller,
    } = request;
    Ok(match endpoint.path.as_str() {
        "/api/readWorkspaces" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, _, _| {
                    read_sidebar_workspaces(db)
                        .map(|workspaces| json!({ "sidebarWorkspaces": workspaces }))
                },
            )
            .await
        }
        "/api/createWorkspace" => {
            if let Some(refused) =
                workspace_write_gate(&endpoint.path, &request_id, &caller, &body_json)
            {
                return Ok(refused);
            }
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    let _event_sequence = lock_presentation_event_sequence(&state)?;
                    let current = read_sidebar_workspaces(db)?;
                    refuse_other_trackers(params)?;
                    let (workspace_id, next) = create_workspace_in(&current, params)?;
                    let workspaces = write_sidebar_workspaces(db, &next)?;
                    broadcast_workspaces(&state, db, &workspaces)?;
                    Ok(json!({ "workspaceId": workspace_id, "sidebarWorkspaces": workspaces }))
                },
            )
            .await
        }
        "/api/updateWorkspace" => {
            if let Some(refused) =
                workspace_write_gate(&endpoint.path, &request_id, &caller, &body_json)
            {
                return Ok(refused);
            }
            let handler_state = state.clone();
            let response = handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    let _event_sequence = lock_presentation_event_sequence(&handler_state)?;
                    let current = read_sidebar_workspaces(db)?;
                    let workspace_id = required_workspace(&current, params)?;
                    refuse_other_trackers(params)?;
                    let next = update_workspace_in(&current, &workspace_id, params)?;
                    crate::accounts::membership::refuse_apart_in_personal(db, &current, &next)?;
                    let workspaces = write_sidebar_workspaces(db, &next)?;
                    if workspaces != current {
                        broadcast_workspaces(&handler_state, db, &workspaces)?;
                    }
                    Ok(json!({ "workspaceId": workspace_id, "sidebarWorkspaces": workspaces }))
                },
            )
            .await;
            spawn_work_mode_refresh(&state);
            response
        }
        "/api/deleteWorkspace" => {
            if let Some(refused) =
                workspace_write_gate(&endpoint.path, &request_id, &caller, &body_json)
            {
                return Ok(refused);
            }
            let handler_state = state.clone();
            let response = handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let (workspaces, workspace_id) =
                        presentation_write(&handler_state, db, |events| {
                            let current = read_sidebar_workspaces(db)?;
                            let workspace_id = required_workspace(&current, params)?;
                            let next = delete_workspace_in(&current, &workspace_id)?;
                            crate::accounts::membership::refuse_apart_in_personal(
                                db, &current, &next,
                            )?;
                            let workspaces = write_sidebar_workspaces(db, &next)?;
                            if crate::workspaces::workspaces_feature_enabled() {
                                events.push(json!({"type":"sidebarWorkspacesChanged","sidebarWorkspaces":workspaces}));
                            }
                            if let Some(spaces) =
                                rehome_sidebar_spaces_for_workspaces(db, Some(&workspace_id), &[])?
                            {
                                queue_spaces(&handler_state, events, spaces);
                            }
                            let changed = reapply_workspace_defaults(
                                repository,
                                &workspaces,
                                DEFAULT_WORKSPACE_ID,
                            )?;
                            queue_workspace_projects(events, repository, &changed)?;
                            Ok((workspaces, workspace_id))
                        })?;
                    crate::server::inbox_http::publish_mutes(&handler_state);
                    let _ = store_linear_api_key(
                        &handler_state.paths,
                        LinearKeyScope::Workspace(&workspace_id),
                        None,
                    );
                    // Its Jira sign-in goes with it: nothing would show or remove it afterwards.
                    let _ = crate::work_mode::store_jira_credential(
                        &handler_state.paths,
                        &workspace_id,
                        None,
                    );
                    delete_workspace_instructions_file(&handler_state.paths, &workspace_id);
                    Ok(json!({ "workspaceId": workspace_id, "sidebarWorkspaces": workspaces }))
                },
            )
            .await;
            spawn_work_mode_refresh(&state);
            response
        }
        "/api/readWorkspaceInstructions" => {
            if let Some(refused) =
                workspace_instructions_read_gate(&state, &endpoint.path, &request_id, &caller)
            {
                return Ok(refused);
            }
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    let workspaces = read_sidebar_workspaces(db)?;
                    if params.contains_key("workspaceId") {
                        let workspace_id = required_workspace(&workspaces, params)?;
                        let (content, path, exists, truncated) =
                            read_workspace_instructions_file(&state.paths, &workspace_id)?;
                        return Ok(json!({
                            "workspaceId": workspace_id,
                            "name": workspace_name(&workspaces, &workspace_id),
                            "content": content,
                            "path": path.to_string_lossy(),
                            "exists": exists,
                            "truncated": truncated,
                            "maxBytes": MAX_WORKSPACE_INSTRUCTIONS_BYTES,
                        }));
                    }
                    let mut entries = Map::new();
                    for workspace_id in workspaces
                        .get("order")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        let (content, path, exists, truncated) =
                            read_workspace_instructions_file(&state.paths, workspace_id)?;
                        entries.insert(
                            workspace_id.to_string(),
                            json!({
                                "workspaceId": workspace_id,
                                "name": workspace_name(&workspaces, workspace_id),
                                "content": content,
                                "path": path.to_string_lossy(),
                                "exists": exists,
                                "truncated": truncated,
                                "maxBytes": MAX_WORKSPACE_INSTRUCTIONS_BYTES,
                            }),
                        );
                    }
                    Ok(json!({
                        "workspaces": entries,
                        "maxBytes": MAX_WORKSPACE_INSTRUCTIONS_BYTES,
                    }))
                },
            )
            .await
        }
        "/api/writeWorkspaceInstructions" => {
            if let Some(refused) =
                workspace_write_gate(&endpoint.path, &request_id, &caller, &body_json)
            {
                return Ok(refused);
            }
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    let workspaces = read_sidebar_workspaces(db)?;
                    let workspace_id = required_workspace(&workspaces, params)?;
                    let content = params
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let (saved, path, exists) =
                        write_workspace_instructions_file(&state.paths, &workspace_id, content)?;
                    Ok(json!({
                        "workspaceId": workspace_id,
                        "name": workspace_name(&workspaces, &workspace_id),
                        "content": saved,
                        "path": path.to_string_lossy(),
                        "exists": exists,
                        "truncated": false,
                        "maxBytes": MAX_WORKSPACE_INSTRUCTIONS_BYTES,
                    }))
                },
            )
            .await
        }
        "/api/moveProjectToWorkspace" => {
            if let Some(refused) =
                workspace_write_gate(&endpoint.path, &request_id, &caller, &body_json)
            {
                return Ok(refused);
            }
            let handler_state = state.clone();
            let response = handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let moved = presentation_write(&handler_state, db, |events| {
                        let project_id = match required_text(params, "projectId") {
                            Ok(project_id) => project_id,
                            // `ghostex workspace move-project` names the project by id, name or folder.
                            Err(error) => match params.get("project").and_then(Value::as_str) {
                                Some(reference) => {
                                    resolve_project_reference(repository, reference)?
                                }
                                None => return Err(error),
                            },
                        };
                        let workspaces = read_sidebar_workspaces(db)?;
                        let workspace_id = required_workspace(&workspaces, params)?;
                        let changed = move_project_to_workspace(
                            repository,
                            &workspaces,
                            &project_id,
                            &workspace_id,
                        )?;
                        if !changed.is_empty() {
                            leave_old_workspace_groups(&handler_state, db, &changed, events)?;
                        }
                        queue_workspace_projects(events, repository, &changed)?;
                        Ok(json!({
                            "projectId": project_id,
                            "workspaceId": workspace_id,
                            "movedProjectIds": changed,
                        }))
                    })?;
                    // It left the Spaces of the workspace it was in, a muted one among them.
                    crate::server::inbox_http::publish_mutes(&handler_state);
                    Ok(moved)
                },
            )
            .await;
            spawn_work_mode_refresh(&state);
            response
        }
        "/api/moveMachineToWorkspace" => {
            if let Some(refused) =
                workspace_write_gate(&endpoint.path, &request_id, &caller, &body_json)
            {
                return Ok(refused);
            }
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    let machine_id = required_text(params, "machineId")?;
                    let _event_sequence = lock_presentation_event_sequence(&state)?;
                    let current = read_sidebar_workspaces(db)?;
                    let workspace_id = required_workspace(&current, params)?;
                    let next = assign_machine_workspace_in(&current, &machine_id, &workspace_id)?;
                    let workspaces = write_sidebar_workspaces(db, &next)?;
                    if workspaces != current {
                        broadcast_workspaces(&state, db, &workspaces)?;
                    }
                    Ok(json!({
                        "machineId": machine_id,
                        "workspaceId": workspace_id,
                        "sidebarWorkspaces": workspaces,
                    }))
                },
            )
            .await
        }
        "/api/moveRemoteProjectToWorkspace" => {
            if let Some(refused) =
                workspace_write_gate(&endpoint.path, &request_id, &caller, &body_json)
            {
                return Ok(refused);
            }
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    let machine_id = required_text(params, "machineId")?;
                    let project_id = required_text(params, "projectId")?;
                    let _event_sequence = lock_presentation_event_sequence(&state)?;
                    let current = read_sidebar_workspaces(db)?;
                    let workspace_id = required_workspace(&current, params)?;
                    let next = assign_remote_project_workspace_in(
                        &current,
                        &machine_id,
                        &project_id,
                        &workspace_id,
                    )?;
                    let workspaces = write_sidebar_workspaces(db, &next)?;
                    if workspaces != current {
                        broadcast_workspaces(&state, db, &workspaces)?;
                    }
                    Ok(json!({
                        "machineId": machine_id,
                        "projectId": project_id,
                        "workspaceId": workspace_id,
                        "sidebarWorkspaces": workspaces,
                    }))
                },
            )
            .await
        }
        _ => {
            return Err(RouteHttpRequest {
                state,
                endpoint,
                request_id,
                body_json,
                token_extension_id,
                caller,
            })
        }
    })
}

/// A `tracker` the generic workspace writes are given must name a source, so a typo is refused
/// instead of dropped. The check is these routes' own, not `update_workspace_in`'s, which
/// `/api/setWorkTracker` also writes through.
fn refuse_other_trackers(params: &Map<String, Value>) -> Result<(), DomainStateError> {
    match params.get("tracker") {
        None | Some(Value::Null) => Ok(()),
        Some(tracker) if crate::work_mode::WorkSourceId::from_wire(Some(tracker)).is_some() => {
            Ok(())
        }
        Some(_) => Err(DomainStateError::bad_request(
            "tracker must be \"linear\", \"github\" or \"jira\".",
        )),
    }
}

/// A moved project leaves its project group and the Spaces that list it, which belong to the
/// workspace it left, so it shows in the new workspace's Other view.
///
/// CDXC:Workspaces 2026-10-09 DECISION:
/// User (mockup 07): moving a project takes it out of this workspace's Spaces and puts it in the
/// other workspace's "Other" group, where you can add it to a Space; its sessions, worktrees and
/// links move with it.
fn leave_old_workspace_groups(
    state: &AppState,
    db: &rusqlite::Connection,
    moved_project_ids: &[String],
    events: &mut PresentationBatch,
) -> Result<(), DomainStateError> {
    let previous_collections = read_sidebar_project_collections(db)?;
    let mut next = previous_collections.clone();
    if let Some(collections) = next.get_mut("collections").and_then(Value::as_object_mut) {
        for collection in collections.values_mut() {
            if let Some(project_ids) = collection
                .get_mut("projectIds")
                .and_then(Value::as_array_mut)
            {
                project_ids.retain(|id| {
                    !id.as_str()
                        .is_some_and(|id| moved_project_ids.iter().any(|moved| moved == id))
                });
            }
        }
    }
    if next != previous_collections {
        let mut params = Map::new();
        params.insert("state".to_string(), next);
        let collections = update_sidebar_project_collections(db, &params)?;
        events.push(json!({"type":"sidebarProjectCollectionsChanged","sidebarProjectCollections":collections}));
        if let Some(spaces) = crate::sidebar_spaces::prune_sidebar_spaces_for_collections(
            db,
            &previous_collections,
            &collections,
        )? {
            queue_spaces(state, events, spaces);
        }
    }
    if let Some(spaces) = rehome_sidebar_spaces_for_workspaces(db, None, moved_project_ids)? {
        queue_spaces(state, events, spaces);
    }
    Ok(())
}

fn queue_spaces(state: &AppState, events: &mut PresentationBatch, spaces: Value) {
    events.push(json!({"type":"sidebarSpacesChanged","sidebarSpaces":spaces,"sidebarSpacesEnabled":crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths)}));
}

fn queue_workspace_projects(
    events: &mut PresentationBatch,
    repository: &DomainRepository<'_>,
    ids: &[String],
) -> Result<(), DomainStateError> {
    events.work_mode_changes.extend(ids.iter().cloned());
    let mut changed = std::collections::HashSet::new();
    for id in ids {
        let Some(project) = repository.get_project_without_session_history(id)? else {
            continue;
        };
        if !crate::presentation::should_include_presentation_project(&project) {
            continue;
        }
        changed.insert(id.as_str());
        queue_project_change(events, repository, id)?;
    }
    if !changed.is_empty() {
        for session in repository.list_presentation_sessions()? {
            if let (Some(id), Some(sid)) =
                (session["projectId"].as_str(), session["sessionId"].as_str())
            {
                if changed.contains(id) {
                    queue_session_change(events, repository, id, sid)?;
                }
            }
        }
    }
    Ok(())
}

/// Callers hold the presentation event sequencer. Nothing is sent while the Workspaces built-in
/// extension is off: clients then hold no workspaces document, and one frame would bring the tile
/// back.
pub(crate) fn broadcast_workspaces(
    state: &AppState,
    db: &rusqlite::Connection,
    workspaces: &Value,
) -> Result<(), DomainStateError> {
    if !crate::workspaces::workspaces_feature_enabled() {
        return Ok(());
    }
    let revision = increment_presentation_revision(db)?;
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "revision": revision,
        "serverId": state.metadata.server_id.clone(),
        "sidebarWorkspaces": workspaces.clone(),
        "type": "sidebarWorkspacesChanged",
    }));
    Ok(())
}

/// Callers hold the presentation event sequencer.
fn broadcast_spaces(
    state: &AppState,
    db: &rusqlite::Connection,
    spaces: Value,
) -> Result<(), DomainStateError> {
    let revision = increment_presentation_revision(db)?;
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "revision": revision,
        "serverId": state.metadata.server_id.clone(),
        "sidebarSpaces": spaces,
        "sidebarSpacesEnabled": crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths),
        "type": "sidebarSpacesChanged",
    }));
    Ok(())
}

/// `workspaceId` as a workspace id or name (the CLI passes names), resolved against `workspaces`.
fn required_workspace(
    workspaces: &Value,
    params: &Map<String, Value>,
) -> Result<String, DomainStateError> {
    let reference = required_text(params, "workspaceId")?;
    find_workspace_id(workspaces, &reference)
        .ok_or_else(|| DomainStateError::bad_request(crate::workspaces::NO_SUCH_WORKSPACE))
}

fn required_text(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request(format!("Pass {key}.")))
}
