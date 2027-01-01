//! Project routes: create, update, park and restore projects, project worktrees, bot projects, the add-project folder browser, repository clones and source-control lookups, project docs and project views.

use axum::http::StatusCode;
use serde_json::json;

use crate::{
    domain::{read_project_id, DomainStateError},
    protocol::rpc_success,
};

use super::*;

/// CDXC:AgentLauncher 2026-10-23 DECISION: User: "we already agreed long time ago 'no more chats'". There are no projectless Chats: nothing creates `~/ghostex/chats` workspaces any more (Quick Terminal, `ghostex create-chat` and `/api/createQuickProject` were removed), and projects left in that folder are ordinary projects. A session that needs a folder of its own runs in the Ghostex config folder's project, as Help and Send Bug / Feedback do.
pub(super) async fn route_projects_http(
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
        "/api/createProject" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // Only gxserver and the user's own devices mark a project as a bot's.
                let kept;
                let params = if caller.is_user_device() {
                    params
                } else {
                    kept = crate::bot_projects::keep_bot_project_marks(None, params);
                    &kept
                };
                let project = repository.create_project(params)?;
                let project =
                    crate::workspaces::place_added_project(repository, db, project, params)?;
                if caller.is_user_device() {
                    crate::telemetry::project_added(&project);
                }
                invalidate_places_cache(&state.paths);
                let project_id = value_text(&project, "projectId")?;
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectAdded",
                )?;
                Ok(json!({ "project": project }))
            },
        ).await,
        "/api/updateProject" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // The guards read the stored project by this id as text, so it must be text
                // (session_own_limits.rs, re-check 2 of #762, R1).
                crate::session_own_limits::require_string_ids(params, &["projectId"])?;
                // A session's token may not move a project's folder (session_own_limits.rs).
                if params.contains_key("path") {
                    let current = params
                        .get("projectId")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|project_id| {
                            repository
                                .get_project_without_session_history(project_id)
                                .ok()
                                .flatten()
                        });
                    crate::session_own_limits::refuse_project_limit_changes(
                        &caller,
                        current.as_ref(),
                        params,
                    )?;
                }
                // Only gxserver and the user's own devices mark a project as a bot's.
                let kept;
                let params = if caller.is_user_device() || !params.contains_key("launchSettings") {
                    params
                } else {
                    let stored = params
                        .get("projectId")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|project_id| {
                            repository
                                .get_project_without_session_history(project_id)
                                .ok()
                                .flatten()
                        });
                    kept = crate::bot_projects::keep_bot_project_marks(stored.as_ref(), params);
                    &kept
                };
                if let Some(id) = params.get("projectId").and_then(Value::as_str) {
                    if let Some(row) = repository.get_project_without_session_history(id)? {
                        let candidate = crate::domain::merge_project_update(
                            row,
                            &crate::domain::now_iso(),
                            params,
                        )?;
                        warm_project_row(db, &candidate);
                    }
                }
                let project = presentation_write(&state, db, |events| {
                    let project = repository.update_project(params)?;
                    let id = value_text(&project, "projectId")?;
                    queue_project_change(events, repository, &id)?;
                    Ok(project)
                })?;
                Ok(json!({ "project": project }))
            },
        ).await,
        "/api/relocateProject" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // Only the owner's own app may re-root a project whose folder is still there
                // (`relocate_project_moving_sessions`).
                let owner_app = matches!(caller, crate::security::Principal::Owner { .. });
                let relocated = repository.relocate_project_moving_sessions(params, owner_app)?;
                invalidate_places_cache(&state.paths);
                let project_id = value_text(&relocated.project, "projectId")?;
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectUpdated",
                )?;
                // The sessions that moved with the folder: every client (phones too) sees their
                // new folder, and their observers restart on it.
                for session_id in &relocated.moved_session_ids {
                    schedule_presentation_session_delta(
                        &state,
                        db,
                        repository,
                        &project_id,
                        session_id,
                    )?;
                }
                Ok(json!({ "project": relocated.project }))
            },
        ).await,
        "/api/listProjects" => handle_domain_http_as(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, _, params, _| {
                use crate::domain::repository::ListProjectsResult;
                let mutes = slim_payloads::wants(params, "mutes");
                let named = |list| match mutes {
                    true => ListProjectsResult::WithMutes(Box::new(list)),
                    false => list,
                };
                let list = if slim_payloads::wants(params, "checkOnly") {
                    Ok(ListProjectsResult::Read(Vec::new()))
                } else if slim_payloads::wants(params, "slim") {
                    if let Some(only) = params
                        .get("onlyProjectId")
                        .and_then(serde_json::Value::as_str)
                    {
                        repository.project_slim_result(only)
                    } else if slim_payloads::wants(params, "chosenIconRefs") {
                        repository.list_projects_slim_chosen_icon_refs_result()
                    } else {
                        repository.list_projects_slim_result()
                    }
                } else if slim_payloads::wants(params, "omitHistory") {
                    let only = params
                        .get("onlyProjectId")
                        .and_then(serde_json::Value::as_str);
                    if only.is_none() && slim_payloads::wants(params, "includeProjectsRevision") {
                        let revision = repository.projects_revision()?;
                        if params
                            .get("knownProjectsRevision")
                            .and_then(serde_json::Value::as_str)
                            == Some(revision.as_str())
                        {
                            return Ok(ListProjectsResult::Current(revision));
                        }
                        let rows = repository.project_metadata_result(None)?;
                        return Ok(named(match rows {
                            ListProjectsResult::Cached(set)
                                if repository.projects_revision()? == revision =>
                            {
                                ListProjectsResult::Versioned(set, revision)
                            }
                            rows => rows,
                        }));
                    }
                    repository.project_metadata_result(only)
                } else {
                    repository.list_projects_result()
                }?;
                Ok(named(list))
            },
        ).await,
        "/api/listRecentProjects" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, _, _, _| {
                repository.list_recent_projects().map(|recent_projects| {
                    moved_result("recentProjects", Value::Array(recent_projects))
                })
            },
        ).await,
        "/api/closeProjectToRecent" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                /*
                CDXC:Projects 2026-06-24-12:38:
                GPUI's reused SidebarApp sends the same close-vs-remove command split as macOS. Close parks the canonical gxserver project with a server timestamp and broadcasts a presentation removal for active groups; remove remains the hard-delete endpoint.
                */
                let project_id = read_project_id(params)?;
                // Main Hub's project and Ghostex AI's never park (chief/home.rs
                // `stays_out_of_recent`, issue #1061).
                if repository
                    .get_project(&project_id)?
                    .is_some_and(|project| crate::chief::stays_out_of_recent(db, &project))
                {
                    return Err(DomainStateError::bad_request(
                        "The home folder's project stays open: Ghostex AI runs in it.",
                    ));
                }
                let project = repository.close_project_to_recent(&project_id)?;
                invalidate_places_cache(&state.paths);
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectUpdated",
                )?;
                let recent_projects = repository.list_recent_projects()?;
                Ok(json!({ "project": project, "recentProjects": recent_projects }))
            },
        ).await,
        "/api/restoreRecentProject" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                /*
                CDXC:Projects 2026-06-24-12:27:
                GPUI restores Recent Projects through gxserver project ids.
                The daemon clears explicit parked state and publishes the
                project presentation update; clients must not reconstruct rows
                from labels, stopped sessions, trusted client paths, or command
                output.
                */
                let project_id = read_project_id(params)?;
                let mut project = repository.restore_recent_project(&project_id)?;
                if caller.is_users_own_caller() {
                    project = crate::agents::worker_folders::keep_as_project(repository, project)?;
                }
                invalidate_places_cache(&state.paths);
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectUpdated",
                )?;
                let recent_projects = repository.list_recent_projects()?;
                Ok(json!({ "project": project, "recentProjects": recent_projects }))
            },
        ).await,
        "/api/removeRecentProject" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let project_id = read_project_id(params)?;
                let project = repository.remove_recent_project(&project_id)?;
                invalidate_places_cache(&state.paths);
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectRemoved",
                )?;
                let recent_projects = repository.list_recent_projects()?;
                Ok(json!({ "project": project, "recentProjects": recent_projects }))
            },
        ).await,
        "/api/addProjectPath" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // Only gxserver and the user's own devices mark a project as a bot's.
                let kept;
                let params = if caller.is_user_device() {
                    params
                } else {
                    kept = crate::bot_projects::keep_bot_project_marks(None, params);
                    &kept
                };
                let mut project = repository.add_project_path(params)?;
                if caller.is_users_own_caller() {
                    project = crate::agents::worker_folders::keep_as_project(repository, project)?;
                }
                let project =
                    crate::workspaces::place_added_project(repository, db, project, params)?;
                // CDXC:Telemetry 2026-12-06 WHY: the onboarding funnel's `project_added` counts a project the user added from a client (desktop, web, phone, their own CLI), not the ones gxserver registers on its own (imported sessions, bots, automations) or an agent adds.
                if caller.is_user_device() {
                    crate::telemetry::project_added(&project);
                }
                if let Some(path) = project.get("path").and_then(Value::as_str) {
                    note_recent_location(&state.paths, path);
                }
                let project_id = value_text(&project, "projectId")?;
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectAdded",
                )?;
                Ok(json!({ "project": project }))
            },
        ).await,
        // Off the async runtime like the startup pass: the sync reads the profiles folder and
        // writes the database.
        "/api/syncBotProjects" => {
            let worker_state = state.clone();
            let worker_endpoint = endpoint.path.clone();
            let worker_request_id = request_id.clone();
            match tokio::task::spawn_blocking(move || {
                handle_domain_http_blocking(
                    &worker_state,
                    worker_endpoint,
                    worker_request_id,
                    &body_json,
                    |repository, db, _, _| {
                        bot_sync::sync_and_publish_bot_projects(&worker_state, db, repository)
                    },
                )
            })
            .await
            {
                Ok(response) => response,
                Err(error) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::corrupt_state(format!("Bot project sync failed: {error}")),
                ),
            }
        }
        "/api/createBot" => {
            bot_create::create_bot_http(state.clone(), endpoint.path, request_id, body_json).await
        }
        "/api/listBotFeed" => {
            let feed_state = state.clone();
            match tokio::task::spawn_blocking(move || {
                crate::bot_feed::read_bot_feed(
                    &feed_state.paths,
                    &crate::session_chat_hermes::hermes_home(),
                )
            })
            .await
            {
                Ok(feed) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, feed),
                ),
                Err(error) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::corrupt_state(format!("Bot feed read failed: {error}")),
                ),
            }
        }
        "/api/listProjectWorktrees"
        | "/api/createProjectWorktree"
        | "/api/openProjectWorktree"
        | "/api/mergeWorktreeIntoMain"
        | "/api/checkoutProjectNewBranch" => {
            handle_project_worktree_operation_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        "/api/removeProject" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // The CLI's `remove-project` passes --project-id, --path or --name, like `group-project`.
                let project_id = resolve_sidebar_collection_project_id(repository, params)?;
                crate::project_folder_move::refuse_if_moving(&project_id, None)?;
                let project = repository.remove_project(&project_id)?;
                invalidate_places_cache(&state.paths);
                crate::session_chat_queue::forget_session_chat_queue(db, &project_id, None)?;
                crate::chat_message_numbers::forget(db, &project_id, None);
                crate::chat_compactions::forget(db, &project_id, None);
                crate::connectors::remove_project_connector_answers(&state.paths, &project_id);
                crate::session_chat_queue_attachments::sweep(&state.paths, db);
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectUpdated",
                )?;
                Ok(json!({ "project": project }))
            },
        ).await,
        /*
        CDXC:Projects 2026-11-19 WHY:
        `ghostex rename-project` and the sidebar's Rename row change the project's display name only: the id, folder, sessions, history, groups, board and settings stay, where remove-project + add-project lost every session record. The selector (`projectId`, `path` or `name`, as remove-project takes) and the new name (`newName`) are separate fields because `name` is a selector here. A worktree project is renamed with Rename Worktree (/api/renameWorktreeProject), which also moves its folder and branch, so this refuses one.
        */
        "/api/renameProject" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let new_name = params
                    .get("newName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| DomainStateError::bad_request("Give the project's new name."))?
                    .to_string();
                let project_id = resolve_sidebar_collection_project_id(repository, params)?;
                let current = repository.get_project(&project_id)?.ok_or_else(|| {
                    DomainStateError::not_found(format!("Project {project_id} does not exist."))
                })?;
                if current
                    .get("worktree")
                    .is_some_and(|worktree| !worktree.is_null())
                {
                    return Err(DomainStateError::bad_request(
                        "This project is a worktree. Rename it with Rename Worktree in the sidebar, which also renames its folder and branch.",
                    ));
                }
                let previous_name = current
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let mut update = serde_json::Map::new();
                update.insert("projectId".to_string(), json!(project_id));
                update.insert("name".to_string(), json!(new_name));
                if let Some(icon) = crate::project_icon::chosen::identity_icon_renamed(
                    current.get("identityIcon"),
                    &new_name,
                ) {
                    update.insert("identityIcon".to_string(), icon);
                }
                let project = repository.update_project(&update)?;
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectUpdated",
                )?;
                Ok(json!({ "project": project, "previousName": previous_name }))
            },
        ).await,
        // The icon a user gives a project (project_icon/chosen.rs), from Edit Project or
        // `ghostex project-icon`.
        "/api/setProjectIcon" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let project_id = resolve_sidebar_collection_project_id(repository, params)?;
                let current = repository.get_project(&project_id)?.ok_or_else(|| {
                    DomainStateError::not_found(format!("Project {project_id} does not exist."))
                })?;
                if let Some(owner) = crate::project_icon::chosen::worktree_project(repository, &current)? {
                    let name = |project: &Value| project["name"].as_str().unwrap_or_default().to_string();
                    return Err(DomainStateError::bad_request(format!(
                        "{} is a worktree and shows the icon of its project. Change the icon of {} instead.",
                        name(&current),
                        name(&owner),
                    )));
                }
                let icon = crate::project_icon::chosen::identity_icon_with(
                    current.get("identityIcon"),
                    params.get("icon").unwrap_or(&Value::Null),
                    current
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )?;
                let mut update = serde_json::Map::new();
                update.insert("projectId".to_string(), json!(project_id));
                update.insert("identityIcon".to_string(), icon);
                let project = repository.update_project(&update)?;
                schedule_presentation_project_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    "projectUpdated",
                )?;
                Ok(json!({ "project": project }))
            },
        ).await,
        // Edit Project's "Found:" line and its Look again: reads the project's folder for its logo
        // now, not at the next pass, and says which file it is.
        "/api/findProjectIcon" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let project_id = resolve_sidebar_collection_project_id(repository, params)?;
                let project = repository.get_project(&project_id)?.ok_or_else(|| {
                    DomainStateError::not_found(format!("Project {project_id} does not exist."))
                })?;
                let owner = crate::project_icon::chosen::worktree_project(repository, &project)?;
                let (source, changed) = crate::project_icon::look_again(&project);
                if changed {
                    // A project's worktrees show the same logo.
                    let key = crate::project_icon::project_icon_key(&project);
                    let sharing: Vec<String> = repository.with_project_metadata(|projects| {
                        projects
                            .iter()
                            .filter(|other| {
                                crate::presentation::should_include_presentation_project(other)
                                    && crate::project_icon::project_icon_key(other) == key
                            })
                            .filter_map(|other| other["projectId"].as_str().map(str::to_owned))
                            .collect()
                    })?;
                    for project_id in &sharing {
                        schedule_presentation_project_delta(
                            &state,
                            db,
                            repository,
                            project_id,
                            "projectUpdated",
                        )?;
                    }
                }
                Ok(json!({
                    "projectId": project_id,
                    "name": project.get("name"),
                    "icon": owner
                        .as_ref()
                        .unwrap_or(&project)
                        .get("identityIcon")
                        .and_then(|icon| icon.get("icon")),
                    "source": source,
                    "discoveredIconDataUrl": crate::project_icon::project_icon_key(&project)
                        .and_then(|path| crate::project_icon::published_project_icon_data_url(&path)),
                }))
            },
        ).await,
        // A project's extra folders (domain/project_folders.rs): add one, take one out, or swap
        // one with the main folder. Each is one update_project, so the presentation delta and
        // the projects revision follow like a rename.
        "/api/addProjectFolder" | "/api/removeProjectFolder" | "/api/setProjectMainFolder" => {
            let route = endpoint.path.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let project_id = resolve_sidebar_collection_project_id(repository, params)?;
                    crate::project_folder_move::refuse_if_moving(&project_id, None)?;
                    let current = repository.get_project(&project_id)?.ok_or_else(|| {
                        DomainStateError::not_found(format!(
                            "Project {project_id} does not exist."
                        ))
                    })?;
                    let folder = params.get("folder").or_else(|| params.get("folderPath"));
                    let update = match route.as_str() {
                        "/api/addProjectFolder" => {
                            crate::domain::project_folders::add_folder_update(
                                &project_id,
                                &current,
                                folder,
                            )?
                        }
                        "/api/removeProjectFolder" => {
                            crate::domain::project_folders::remove_folder_update(
                                &project_id,
                                &current,
                                folder,
                            )?
                        }
                        _ => crate::domain::project_folders::set_main_folder_update(
                            &project_id,
                            &current,
                            folder,
                        )?,
                    };
                    let project = repository.update_project(&update)?;
                    invalidate_places_cache(&state.paths);
                    schedule_presentation_project_delta(
                        &state,
                        db,
                        repository,
                        &project_id,
                        "projectUpdated",
                    )?;
                    Ok(json!({ "project": project }))
                },
            ).await
        }
        // `ghostex move-project-folder` (project_folder_move/): off the async runtime, since it
        // renames a folder, runs git and writes the database; then every project it touched is
        // published.
        "/api/moveProjectFolder" => {
            let worker_state = state.clone();
            let worker_endpoint = endpoint.path.clone();
            let worker_request_id = request_id.clone();
            match tokio::task::spawn_blocking(move || {
                handle_domain_http_blocking(
                    &worker_state,
                    worker_endpoint,
                    worker_request_id,
                    &body_json,
                    |repository, db, params, _| {
                        let project_id = resolve_sidebar_collection_project_id(repository, params)?;
                        let flag =
                            |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
                        let server_id = worker_state.metadata.server_id.as_str();
                        let (result, touched) = if flag("abandon") {
                            (
                                crate::project_folder_move::abandon(
                                    &worker_state.paths,
                                    &project_id,
                                )?,
                                Vec::new(),
                            )
                        } else if flag("resume") {
                            crate::project_folder_move::resume(
                                &worker_state.paths,
                                db,
                                &project_id,
                            )?
                        } else {
                            let new_path = params
                                .get("newPath")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            crate::project_folder_move::move_project_folder(
                                &worker_state.paths,
                                db,
                                server_id,
                                &crate::project_folder_move::MoveRequest {
                                    project_id: project_id.clone(),
                                    new_path,
                                    dry_run: flag("dryRun"),
                                    force_open_files: flag("forceOpenFiles"),
                                },
                            )?
                        };
                        if !flag("dryRun") {
                            invalidate_places_cache(&worker_state.paths);
                        }
                        for touched_id in &touched {
                            schedule_presentation_project_delta(
                                &worker_state,
                                db,
                                repository,
                                touched_id,
                                "projectUpdated",
                            )?;
                        }
                        Ok(result)
                    },
                )
            })
            .await
            {
                Ok(response) => response,
                Err(error) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::corrupt_state(format!("The folder move stopped: {error}")),
                ),
            }
        }
        "/api/deleteWorktreeProject" => {
            handle_delete_worktree_project_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/renameWorktreeProject" => {
            handle_rename_worktree_project_http(&state, endpoint.path, request_id, &body_json).await
        }
        /*
        CDXC:Worktrees 2026-07-29-00:00:
        Sidebar V2's worktree flow. Unlike `createProjectWorktree`, these
        endpoints never register the worktree as a project: the checkout is an
        attribute of one session (its cwd), and the branch shown on the card
        comes from the per-session git probe reading that cwd.
        */
        "/api/createWorktreeSession" | "/api/removeSessionWorktree" => {
            handle_worktree_session_http(&state, &caller, endpoint.path, request_id, &body_json)
                .await
        }
        // A repository's project file and the user's trust in it (worktree_ops/project_file.rs).
        "/api/projectFile" => {
            handle_project_file_http(&state, &caller, endpoint.path, request_id, &body_json).await
        }
        // A new chat's worktree tray (worktree_ops/draft_worktree.rs).
        "/api/draftWorktree" => {
            handle_draft_worktree_http(&state, &caller, endpoint.path, request_id, &body_json).await
        }
        // The branch picker on a started chat's branch chip (worktree_ops/session_branch.rs).
        "/api/sessionBranch" => {
            session_branch::handle_session_branch_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/runProjectDocsAction" => {
            project_docs_http::handle(state.clone(), &caller, endpoint.path, request_id, body_json)
                .await
        }
        "/api/searchProjectFiles" => {
            crate::project_file_search::handle_search_project_files_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/previewRepositoryClone"
        | "/api/startRepositoryClone"
        | "/api/readRepositoryCloneJob"
        | "/api/cancelRepositoryCloneJob" => {
            handle_repository_clone_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/browseProjectDirectories" => {
            handle_browse_project_directories_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        "/api/projectPickerPlaces" => {
            handle_project_picker_places_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/createProjectDirectory" => {
            handle_create_project_directory_http(&state, endpoint.path, request_id, &body_json)
        }
        "/api/discoverSourceControl"
        | "/api/lookupRepository"
        | "/api/listRepositories"
        | "/api/githubSignIn" => {
            handle_source_control_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/projectView" => {
            crate::project_views::handle(&state, endpoint.path, request_id, &body_json).await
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
