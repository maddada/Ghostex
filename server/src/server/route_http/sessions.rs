//! Session routes: create, list, update, order, settle/snooze and remove sessions, the presentation snapshot, coordinators, close-after-done, keep-awake leases, previous sessions and fork branches, and session title generation.

use anyhow::Result;
use serde_json::{json, Value};

use crate::{
    agents::{apply_created_session_identity, create_agent_session_params_for_project},
    domain::{read_optional_project_id, read_project_id, read_session_id, DomainStateError},
    presentation::{list_previous_sessions_with_chat_matches, list_session_fork_branches},
    security::Principal,
    session_lifecycle,
};

use super::*;

fn poll_revision_boot_nonce() -> u64 {
    static NONCE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *NONCE.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or(0);
        let pid = u64::from(std::process::id());
        nanos ^ pid.rotate_left(21) ^ 0x9e37_79b9_7f4a_7c15
    })
}

fn parse_only_sessions_param(
    params: &serde_json::Map<String, Value>,
) -> Option<Vec<(String, String)>> {
    params
        .get("onlySessions")
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(|key| {
                    Some((
                        key.get("projectId")?.as_str()?.to_string(),
                        key.get("sessionId")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
}

/// Whether any SQLite table reflected by `sessions_only_poll_revision` currently has an active or
/// uncommitted WAL writer. While true, `ifRevision` fast paths and `pollRevision` emission are
/// bypassed so another WAL connection can never cache pre-commit rows under a post-write token.
fn poll_writers_active() -> bool {
    crate::domain::sessions_active_writers() != 0
        || crate::coordinators::coordinator_threads_active_writers() != 0
        || crate::coordinators::work_items_active_writers() != 0
        || crate::notification_feed::store::notification_feed_active_writers() != 0
}

/// Whether any requested session is currently inside the 8-second wall-clock optimistic rename
/// window (`pending_session_rename_title`), whose projected title can change without a DB write.
fn sessions_have_pending_rename(sessions: &[Value]) -> bool {
    let now = chrono::Utc::now().timestamp_millis();
    sessions
        .iter()
        .any(|session| crate::presentation::pending_session_rename_title(session, now).is_some())
}

/// Opaque per-process revision token for `onlySessions` + `sessionsOnly` peer polls.
/// Changes whenever any SQLite session row, presentation revision, presentation delta broadcast,
/// coordinator thread/work/live/rollout/screen-wait/stall state, pending host-mode switch,
/// self-heal give-up state, notification feed write, sidebar setting, or requested session
/// key/flag tuple changes, and resets across daemon restarts via `poll_revision_boot_nonce()`.
fn sessions_only_poll_revision(
    state: &AppState,
    keys: &[(String, String)],
    slim: bool,
    icon_refs: bool,
    sidebar_v2_selected: bool,
) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut sorted: Vec<(&str, &str)> = keys
        .iter()
        .map(|(project_id, session_id)| (project_id.as_str(), session_id.as_str()))
        .collect();
    sorted.sort_unstable();
    sorted.dedup();

    let mut hasher = DefaultHasher::new();
    poll_revision_boot_nonce().hash(&mut hasher);
    state.metadata.server_id.hash(&mut hasher);
    state.paths.state_db_file.hash(&mut hasher);
    crate::domain::sessions_write_generation().hash(&mut hasher);
    crate::presentation::presentation_revision_write_generation().hash(&mut hasher);
    state
        .event_hub
        .presentation_change_count()
        .hash(&mut hasher);
    crate::coordinators::coordinator_threads_write_generation().hash(&mut hasher);
    crate::coordinators::work_items_write_generation().hash(&mut hasher);
    crate::coordinators::live_generation().hash(&mut hasher);
    crate::coordinators::rollout_write_generation().hash(&mut hasher);
    crate::coordinators::thread_screen_waits_generation().hash(&mut hasher);
    crate::coordinators::stuck_sessions_generation().hash(&mut hasher);
    crate::acp::pending_switch::generation().hash(&mut hasher);
    crate::acp::host_mode_switching::changes().hash(&mut hasher);
    crate::session_self_heal::gave_up_generation().hash(&mut hasher);
    crate::notification_feed::store::notification_feed_write_generation().hash(&mut hasher);
    slim.hash(&mut hasher);
    icon_refs.hash(&mut hasher);
    sidebar_v2_selected.hash(&mut hasher);
    sorted.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

pub(super) async fn route_sessions_http(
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
        "/api/createSession" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // Only gxserver makes a box session (a box create, or reopening one from history).
                let mut params = crate::agentbox::without_client_agentbox_record(params);
                // Guard client-supplied `acpApprovalLevel` / `acceptAllMode` / raw launch plans.
                params = crate::acp::approval::guard_create_from(&caller, &params, true)?;
                // `noProject: true` or `projectId: "no-project"` names No project (no_project/project.rs).
                crate::no_project::place_create_alias(
                    &state,
                    db,
                    repository,
                    &mut params,
                    caller_session(&caller),
                )?;
                // A session whose folder is missing never starts (the provider refuses it, and it does
                // not expand `~`), so a new session's own `cwd` is stored as the folder it checked on
                // this computer; a restore keeps its source's.
                let restoring = ["restoredFromSessionId", "restoredFromHistoryId"]
                    .iter()
                    .any(|key| params.get(*key).is_some_and(|value| !value.is_null()));
                if let Some(cwd) = params
                    .get("cwd")
                    .filter(|cwd| cwd.as_str().is_some_and(|cwd| !cwd.trim().is_empty()))
                    .filter(|_| !restoring)
                {
                    let folder =
                        crate::domain::normalize_existing_directory_path(Some(cwd), "cwd")?;
                    params.insert("cwd".to_string(), Value::String(folder));
                }
                let target = repository.resolve_create_session_project(&params)?;
                crate::no_project::place_home_cwd(&target, &mut params);
                let params = &params;
                crate::gbots::refuse_bot_project_create(&target, params)?;
                let created_session = repository.create_session(params, false)?;
                crate::agents::worker_folders::note_create(
                    &state, db, repository, &caller, params, &target,
                )?;
                let session = apply_created_session_identity(repository, &created_session, params)?;
                let session = crate::agents::own_terminal::note_opener(repository, &caller, session)?;
                let project_id = value_text(&session, "projectId")?;
                let session_id = value_text(&session, "sessionId")?;
                if let Some(closed) = params.get("restoredFromSessionId").and_then(Value::as_str) {
                    // The chat is back either way; without its place it is in its project's lane.
                    let _ = crate::flow_lanes::follow_restored_chat(
                        &state,
                        db,
                        &project_id,
                        closed,
                        &session_id,
                    );
                }
                restore_parked_project_for_new_session(&state, db, repository, &project_id)?;
                schedule_presentation_session_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    &session_id,
                )?;
                crate::server::note_made_there(&caller, &session);
                Ok(json!({ "session": session }))
            },
        ).await,
        "/api/createAgentSession" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // `--path <folder>` is added as a project first (gbots/project.rs).
                let mut placed = crate::acp::approval::guard_create_from(&caller, params, false)?;
                crate::gbots::add_create_project_path(
                    &state,
                    db,
                    repository,
                    &caller,
                    &mut placed,
                )?;
                // `noProject: true` or `projectId: "no-project"` names No project (no_project/project.rs).
                crate::no_project::place_create_alias(
                    &state,
                    db,
                    repository,
                    &mut placed,
                    caller_session(&caller),
                )?;
                // Who the first request is from: the user's message `agents send --as-user`
                // starts it with, labelled, or an agent's, signed (session_chat_send/sender_mark.rs).
                let as_user_log =
                    crate::session_chat_send::sender_mark::label_coordinator_first_request(
                        &state.paths,
                        state.metadata.server_id.as_str(),
                        state.metadata.server_id.as_str(),
                        &caller,
                        &mut placed,
                    );
                let params = &placed;
                // A Claude cloud create goes to the repo's main checkout project (claude_cloud/create.rs).
                let cloud_params = crate::claude_cloud::cloud_create_params(repository, params)?;
                if cloud_params.is_some() {
                    crate::claude_cloud::refuse_one_more_subworker(
                        db, repository, &caller, params,
                    )?;
                }
                let params = cloud_params.as_ref().unwrap_or(params);
                // `create-agent --group-id` needs the session in the group's own project, and a
                // cloud session moves to the main checkout's, so that create is refused up front.
                if let (Some(_), Some(group_project), Some(project)) = (
                    &cloud_params,
                    params.get("sessionGroupProjectId").and_then(Value::as_str),
                    params.get("projectId").and_then(Value::as_str),
                ) {
                    if group_project != project {
                        return Err(DomainStateError::bad_request(format!(
                            "A Claude cloud session for project {group_project} is created in project {project}, the repository's main checkout, so it cannot join a session group of {group_project}."
                        )));
                    }
                }
                let project = repository.resolve_create_session_project(params)?;
                crate::gbots::refuse_bot_project_create(&project, params)?;
                // Chief of Staff, a GBot or Ghostex Help starts at most a few sessions per turn.
                let turn_create = crate::agents::turn_create_cap::check_turn_create_cap(
                    &state.paths,
                    repository,
                    &caller,
                )?;
                // A named account is checked against a current usage reading (launch.rs `requested_account`).
                if crate::accounts::named_by::names_account(params) {
                    state.accounts.refresh(&state.paths.home_dir, false);
                }
                if params
                    .get("coordinator")
                    .and_then(|v| v.get("control"))
                    .is_some()
                    && !caller.is_users_own_caller()
                {
                    return Err(DomainStateError::bad_request(
                        "Only the user can set initial coordinator controls.",
                    ));
                }
                let mut params = coordinator_runtime::prepare_coordinator_create_params(params)?;
                // A chat in No project starts in the home folder (no_project/project.rs).
                crate::no_project::place_home_cwd(&project, &mut params);
                // A new coordinator starts on the model and effort its agent's last coordinator
                // was switched to (CDXC:Coordinators 2026-11-18 in agent_model_pins.rs).
                let family = crate::agents::requested_agent_family_id(db, &project, &params);
                // Cursor CLI starts no new session, and a closed one is not reopened (a reopen
                // comes back through here); open ones keep running (agents/retired.rs).
                crate::agents::retired::refuse_new_session(family.as_deref())?;
                crate::agent_model_pins::apply_coordinator_choice(&mut params, family.as_deref());
                let params = &params;
                // Validate optional standingRole upfront so bad values fail before creating a row.
                let standing_role = match params.get("standingRole") {
                    Some(Value::Null) | None => None,
                    Some(Value::String(raw)) => {
                        Some(crate::agents::standing_role::normalize_standing_role(raw)?)
                    }
                    Some(_) => {
                        return Err(DomainStateError::bad_request(
                            "standingRole must be a string.",
                        ));
                    }
                };
                // Prevent external `/api/createAgentSession` handoffs from cloning Chief outside
                // its pinned chat (GitHub #1604).
                crate::coordinators::refuse_duplicate_chief_create(db, params)?;
                let create_params = create_agent_session_params_for_project(db, &project, params)?;
                let created_session = repository.create_session(&create_params, false)?;
                crate::agents::worker_folders::note_create(
                    &state, db, repository, &caller, params, &project,
                )?;
                crate::agents::turn_create_cap::record_turn_create(turn_create);
                let session =
                    apply_created_session_identity(repository, &created_session, &create_params)?;
                let is_coordinator =
                    crate::coordinators::register_created_coordinator(db, params, &session)?;
                if is_coordinator {
                    crate::telemetry::feature_used(
                        "coordinator",
                        "created",
                        crate::telemetry::feature_client_for(&caller),
                    );
                    let key = (
                        value_text(&session, "projectId")?,
                        value_text(&session, "sessionId")?,
                    );
                    crate::coordinators::report_started(
                        &session,
                        crate::coordinators::coordinator_release(db, &key),
                    );
                }
                // Another computer's GBot chat gets the playbook its first message names.
                crate::gbots::install_gbots_skill_for_visiting_chat(
                    &state.paths,
                    params,
                    &project,
                    &session,
                );
                let project_id = value_text(&session, "projectId")?;
                let session_id = value_text(&session, "sessionId")?;
                if crate::session_chat_opencode::queue_start_model(db, &project, &session) {
                    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                        &state,
                        &project_id,
                        &session_id,
                    );
                }
                let saved_standing_role = if let Some(role) = standing_role.as_deref() {
                    Some(
                        crate::agents::standing_role::write_standing_role(
                            db,
                            &(project_id.clone(), session_id.clone()),
                            role,
                            Some(&session),
                        )?
                        .role,
                    )
                } else {
                    None
                };
                // Queued before the response, so the skill line goes ahead of anything a client
                // queues next. The session and its coordinator record are committed, so a failure
                // from here on is reported, not raised.
                // Any agent may run a coordinator (Q2980): one Ghostex cannot name gets the
                // guide line instead of a skill (`coordinator_skill_line`).
                let role_error = is_coordinator
                    .then(|| {
                        crate::agents::session_agent_family_id(&project, &session)
                            .unwrap_or_default()
                    })
                    .and_then(|family| {
                        coordinator_runtime::start_orchestrator_role(
                            &state,
                            &project_id,
                            &session_id,
                            &family,
                            params,
                        )
                        .err()
                    })
                    .map(|error| {
                        let _ = state.logger.log(crate::logging::GxserverLogInput {
                            level: crate::logging::LogLevel::Error,
                            event: "coordinatorRoleQueueFailed".into(),
                            server_id: Some(state.metadata.server_id.clone()),
                            request_id: None,
                            client: None,
                            duration_ms: None,
                            error: Some(error.message.clone()),
                            details: Some(
                                json!({ "projectId": project_id, "sessionId": session_id }),
                            ),
                        });
                        error.message
                    });
                crate::session_chat_empryo_tabs::select_empryo_own_tab_after_start(
                    &session,
                    Some((*state).clone()),
                );
                if !is_coordinator && crate::agents::subworker_links::create_makes_subworker(params) {
                    crate::server::worktree_ops::note_subworker(
                        &state,
                        db,
                        repository,
                        &caller,
                        &project_id,
                        &session_id,
                    );
                }
                restore_parked_project_for_new_session(&state, db, repository, &project_id)?;
                schedule_presentation_session_delta(
                    &state,
                    db,
                    repository,
                    &project_id,
                    &session_id,
                )?;
                if crate::empty_session_cleanup::requests_empty_session_cleanup(params)
                    && crate::empty_session_cleanup::cleanup_applies(&state.paths, &session)
                {
                    empty_session_cleanup_runtime::schedule_empty_session_cleanup(
                        state.clone(),
                        project_id.clone(),
                        session_id.clone(),
                    );
                }
                // Logged once the coordinator exists and its first message is queued (failed
                // when it isn't; an error before here logs it failed as it is dropped).
                if let Some(log) = as_user_log {
                    log.record(role_error.clone().map_or(Ok(()), Err));
                }
                // Web and phone open after create. Seed from this exact launch plan,
                // even if the launcher list predates a pick or project override.
                let family = crate::agents::session_agent_family_id(&project, &session);
                let agent = crate::session_chat_options::session_chat_option_agent(family.as_deref());
                let options = crate::session_chat_options::read_session_chat_launch_selection(
                    repository, &project_id, &session_id, agent,
                );
                let mut launch = json!({
                    "agent": family,
                    "sessionAgentId": session.get("agentId"),
                    "nonCliMode": crate::acp::session_is_non_cli(&session),
                    "selectedOptions": null,
                });
                if let Some(options) = options {
                    for (key, choice) in [("model", options.model), ("effort", options.effort)] {
                        if let Some(choice) = choice {
                            launch["selectedOptions"][key] = json!({
                                "value": choice.value, "label": choice.label, "source": "launch"
                            });
                        }
                    }
                }
                let mut response = json!({ "session": session, "launchPresentation": launch });
                response[crate::coordinators::KNOWS_WORKER_WORDS] = json!(true);
                if let Some(role) = saved_standing_role {
                    response["standingRole"] = json!(role);
                }
                if let Some(role_error) = role_error {
                    response["coordinatorRoleError"] = json!(role_error);
                }
                Ok(response)
            },
        ).await,
        "/api/readResourceSessionOwners" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, _, params, _| {
                let names = params
                    .get("zmxNames")
                    .and_then(Value::as_array)
                    .filter(|names| names.len() <= 4096)
                    .ok_or_else(|| {
                        DomainStateError::bad_request("zmxNames must be a bounded array.")
                    })?;
                let names = names
                    .iter()
                    .map(|name| {
                        name.as_str()
                            .filter(|name| !name.is_empty() && name.len() <= 256)
                            .map(str::to_string)
                            .ok_or_else(|| {
                                DomainStateError::bad_request("Invalid zmx session name.")
                            })
                    })
                    .collect::<Result<std::collections::HashSet<_>, _>>()?;
                Ok(json!({ "sessions": repository.resource_session_owners(&names)? }))
            },
        ).await,
        // Ask an agent in Add Project: a chat that gets the project the user describes.
        crate::project_chat::START_PROJECT_CHAT_ENDPOINT => {
            let own_state = state.clone();
            let users_own = caller.is_users_own_caller();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    if !users_own {
                        return Err(crate::project_chat::owner_only());
                    }
                    crate::project_chat::start(&own_state, db, repository, params)
                },
            )
            .await
        }
        // What the apps ask before a chat goes to another project.
        "/api/checkProjectMove" => {
            crate::no_project::handle_check_project_move(
                state.clone(),
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        // Move to Project: a chat goes to another of the user's projects.
        "/api/moveSessionToProject" => {
            crate::no_project::handle_move_session_to_project(
                state.clone(),
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        // The same chat goes to another computer (joined_chat/computer.rs).
        path if crate::joined_chat::computer::is_endpoint(path) => {
            crate::joined_chat::computer::handle(
                state.clone(),
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        // Move Coordinator…: a coordinator goes to another computer (coordinator_move/http.rs).
        crate::coordinator_move::ENDPOINT => {
            crate::coordinator_move::handle(
                state.clone(),
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        // Another agent takes over a chat that already has a conversation, in the same chat.
        "/api/switchChatAgent" => {
            crate::joined_chat::switch::handle_switch_chat_agent(
                state.clone(),
                endpoint.path,
                request_id,
                &body_json,
                &caller,
            )
            .await
        }
        "/api/listSessions" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let project_id = read_optional_project_id(params)?;
                /*
                CDXC:StateSync 2026-09-01:
                A registry accumulates stopped agent history forever — thousands
                of rows on a working machine — and every one of them was
                hydrated, serialized, and shipped on each poll even though the
                CLI, the mobile inventory, and the desktop close check all
                discard stopped rows on arrival. `includeStopped` lets those
                callers say so up front; it defaults to true, so the endpoint's
                published contract is unchanged for anyone who does not send it.

                The filter is the durable `lifecycleState <> 'stopped'`, which
                is exactly the predicate those callers apply client-side, so an
                opted-in caller sees the same rows it would have kept anyway.

                The three sync passes below only ever act on rows whose stored
                `lifecycleState` is `running` (see `session_state_sync.rs`), and
                every such row survives the filter, so they operate on the same
                candidate set either way. The one pass that also touches other
                rows is the working-directory title repair inside
                `sync_session_state_sidecars`; it stays exhaustive whenever a
                caller omits `includeStopped` and is idempotent, so a narrower
                list simply defers it. Since
                2026-09-11 the snapshot poll and the presentation subscribe use
                `list_presentation_sessions`, which also covers every row the
                repair could change while it is still visible.
                */
                let include_stopped = params
                    .get("includeStopped")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                // CDXC:StateSync 2026-12-29 WHY:
                // Every `ghostex` command an agent runs first reads its own row, and asking for one
                // row listed them all: 1.4 MB and about 0.3 s of processor time with 400 open
                // sessions, about once a second with 40 agents (an estimated third of its steady use).
                // `onlySessions` names the rows wanted, as on `/api/readPresentationSnapshot`; a
                // gxserver from before it ignores it and lists every row, which the caller filters.
                let only_sessions = parse_only_sessions_param(params);
                let list_sessions = |project_id: Option<&str>| {
                    if let Some(keys) = only_sessions.as_deref() {
                        let mut sessions = Vec::with_capacity(keys.len());
                        for (key_project_id, key_session_id) in keys {
                            if project_id.is_some_and(|wanted| wanted != key_project_id) {
                                continue;
                            }
                            sessions.extend(
                                repository
                                    .get_session(key_project_id, key_session_id)?
                                    .filter(|session| {
                                        include_stopped
                                            || session["lifecycleState"].as_str() != Some("stopped")
                                    }),
                            );
                        }
                        Ok(sessions)
                    } else if include_stopped {
                        repository.list_sessions(project_id)
                    } else {
                        repository.list_sessions_excluding_stopped(project_id)
                    }
                };
                /*
                CDXC:StateSync 2026-09-01:
                One `list_sessions` feeds all three sync passes and the
                response. The passes can mutate rows, so re-read only when one
                of them reports an actual change.
                */
                if only_sessions.is_some() {
                    repair_all_sometimes(&state, db, repository, "list-named-sessions");
                }
                let sessions = list_sessions(project_id.as_deref())?;
                // The three repair passes run on this list's rows that are due, at most every 5
                // seconds per session (server/session_repair_gate.rs). Every write gxserver makes
                // itself (a CLI action, a rename, a new session) is in the rows already, so a
                // caller that changes a session and then lists sees its change at once.
                // A repair that can't write (a full disk, a held lock) leaves the rows as they
                // are; it never fails the list.
                let sessions_changed =
                    run_due_repair_passes(&state, db, repository, &sessions, "list-sessions")
                        .unwrap_or(false);
                let mut sessions = if sessions_changed {
                    list_sessions(project_id.as_deref())?
                } else {
                    sessions
                };
                // A chat the user deleted is in no list. One asked for by its id is still answered,
                // and a coordinator on another computer takes a thread that is missing here for
                // closed, so it is told once the chat is gone: until then an Undo brings it back.
                if only_sessions.is_none()
                    && !matches!(caller, crate::security::Principal::Peer { .. })
                {
                    sessions.retain(|session| !crate::session_delete::is_deleted_session(session));
                }
                // Opt-in: rows without the bulky texts no list caller reads (slim_payloads.rs).
                if slim_payloads::wants(params, "slim") {
                    slim_payloads::slim_listed_sessions(&mut sessions);
                }
                let mut result = moved_result("sessions", Value::Array(sessions));
                // CDXC:SessionIdentity 2026-12-07 WHY (GitHub #1356):
                // When a request authenticates with a session's own `gxs_` token, report the
                // token-proven `(projectId, sessionId)` alongside `sessions` so the `ghostex` CLI
                // resolves its own sender identity from proof rather than trusting an inherited
                // `ZMX_SESSION` or `GHOSTEX_*` environment variable. Omitted for non-session
                // callers (phones, desktop, token file) so their response shape is unchanged.
                if let Some((caller_project_id, caller_session_id)) = caller_session(&caller) {
                    if let Some(map) = result.as_object_mut() {
                        map.insert(
                            "callerSession".to_string(),
                            json!({
                                "projectId": caller_project_id,
                                "sessionId": caller_session_id,
                            }),
                        );
                    }
                }
                Ok(result)
            },
        ).await,
        crate::server::sessions_list_stream::READ_MOBILE_SUMMARY_ENDPOINT => {
            let params = body_json.get("params").cloned().unwrap_or(Value::Null);
            match crate::server::sessions_list_stream::read_mobile_summary(&state, &params).await {
                Some(summary) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, json!({ "summary": *summary })),
                ),
                None => routed_json(
                    Some(endpoint.path),
                    StatusCode::INTERNAL_SERVER_ERROR,
                    rpc_error(
                        "summaryNotReady",
                        "The sessions list could not be read.",
                        Some(request_id),
                    ),
                ),
            }
        }
        // The sessions a CLI selector can name by an id (domain/repository/session_find.rs).
        "/api/findSessions" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let selector = params
                    .get("selector")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                /*
                CDXC:Cli 2026-11-10 WHY:
                A hook reports a new agent session id straight to gxserver, which writes it into
                the row, so a just-started session resolves at once. A Codex fork or in-TUI resume
                changes the id later, and only the live identity repair copies it from
                `codex-hook-sessions.json` into the row. The surfaces that file maps to this
                selector are found too and repaired now, so such a session resolves by its new
                id without waiting for its repair window. The found rows get their due repairs
                like any list's (server/session_repair_gate.rs).
                */
                let wanted = selector.trim();
                let wanted_bare = wanted.strip_prefix("combined-session:").unwrap_or(wanted);
                let hooked: Vec<String> =
                    crate::agent_hooks::read_codex_hook_session_identities(&state.paths)
                        .iter()
                        .filter(|(_, identity)| {
                            let id = identity.agent_session_id.trim();
                            !id.is_empty() && (id == wanted || id == wanted_bare)
                        })
                        .map(|(surface, _)| surface.clone())
                        .collect();
                let mut found = repository.find_session_candidates(selector, &hooked)?;
                let mut changed = run_due_repair_passes(
                    &state,
                    db,
                    repository,
                    &found.sessions,
                    "find-sessions",
                )?;
                let hooked_rows: Vec<Value> = found
                    .sessions
                    .iter()
                    .filter(|session| {
                        session
                            .get("zmxName")
                            .and_then(Value::as_str)
                            .is_some_and(|name| hooked.iter().any(|hooked| hooked == name))
                    })
                    .cloned()
                    .collect();
                if !hooked_rows.is_empty() {
                    changed |= sync_live_zmx_process_identities(
                        &state,
                        db,
                        repository,
                        &hooked_rows,
                        None,
                        "find-sessions",
                    )?;
                }
                if changed {
                    found = repository.find_session_candidates(selector, &hooked)?;
                }
                found
                    .sessions
                    .retain(|session| !crate::session_delete::is_deleted_session(session));
                let mut result = moved_result("sessions", Value::Array(found.sessions));
                result["complete"] = Value::Bool(found.complete);
                Ok(result)
            },
        ).await,
        "/api/updateSession" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                // Every guard below reads the stored session by these ids as text, so they must be
                // text (session_own_limits.rs, re-check 2 of #762, R1).
                crate::session_own_limits::require_string_ids(params, &["projectId", "sessionId"])?;
                // gxserver's own GBot marks stay as they are (gbots/markers.rs).
                let params = crate::gbots::keep_gbot_marks(db, repository, params);
                crate::coordinators::refuse_shelving_thread(db, &params)?;
                // Single source of truth for ACP approval levels: `/api/updateSession` preserves
                // stored `acpApprovalLevel` for all callers and refuses non-owner raises.
                let current_session = match (
                    params.get("projectId").and_then(Value::as_str),
                    params.get("sessionId").and_then(Value::as_str),
                ) {
                    (Some(pid), Some(sid)) => repository.get_session(pid, sid).ok().flatten(),
                    _ => None,
                };
                // A session's token may not move its own folder or drop its agent mark
                // (session_own_limits.rs).
                crate::session_own_limits::refuse_session_limit_changes(
                    &caller,
                    current_session.as_ref(),
                    &params,
                )?;
                let params = with_direct_title_as_users(current_session.as_ref(), params);
                let global_accept_all_enabled =
                    crate::acp::approval::global_accept_all_enabled_in_shared_settings(
                        &state.paths,
                    );
                let mut params = crate::acp::approval::guard_update_session_params(
                    current_session.as_ref(),
                    &params,
                    caller.is_user_device(),
                    global_accept_all_enabled,
                )?;
                crate::accounts::named_by::keep_stored(current_session.as_ref(), &mut params);
                let (session, project_id, session_id) = presentation_write(&state, db, |events| {
                    let session = repository.update_session(&params)?;
                    let project_id = value_text(&session, "projectId")?;
                    let session_id = value_text(&session, "sessionId")?;
                    queue_session_change(events, repository, &project_id, &session_id)?;
                    Ok((session, project_id, session_id))
                })?;
                session_change_committed(&state, repository, &project_id, &session_id);
                Ok(json!({ "session": session }))
            },
        ).await,
        "/api/updateSessionOrder" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let sessions = presentation_write(&state, db, |events| {
                    repository.update_session_order_in_transaction(params, |pid, sid| {
                        queue_session_change(events, repository, pid, sid)
                    })
                })?;
                Ok(moved_result("sessions", Value::Array(sessions)))
            },
        ).await,
        /*
        CDXC:StateSync 2026-07-29-00:00:
        Sidebar V2's settle/snooze commands. Guards live in
        `session_lifecycle` so a stale or raced client cannot park working or
        blocked-on-you work behind a settle, and every real change emits a
        presentation delta so all clients reclassify live. A no-op (double
        click, bulk settle over an already-settled row) intentionally skips the
        delta instead of churning the presentation revision.
        */
        "/api/settleSession"
        | "/api/unsettleSession"
        | "/api/snoozeSession"
        | "/api/unsnoozeSession" => {
            let lifecycle_path = endpoint.path.clone();
            let lifecycle_state = state.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let project_id = read_project_id(params)?;
                    let session_id = read_session_id(params)?;
                    let now = now_iso();
                    let outcome = match lifecycle_path.as_str() {
                        "/api/settleSession" => session_lifecycle::settle_session(
                            repository,
                            &project_id,
                            &session_id,
                            &now,
                        )?,
                        "/api/unsettleSession" => session_lifecycle::unsettle_session(
                            repository,
                            &project_id,
                            &session_id,
                            &now,
                        )?,
                        "/api/snoozeSession" => {
                            crate::coordinators::refuse_snoozing_thread(db, params)?;
                            let snoozed_until = params
                                .get("snoozedUntil")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .ok_or_else(|| {
                                    DomainStateError::bad_request(
                                        "snoozedUntil must be an ISO timestamp in the future.",
                                    )
                                })?;
                            session_lifecycle::snooze_session(
                                repository,
                                &project_id,
                                &session_id,
                                snoozed_until,
                                &now,
                            )?
                        }
                        _ => session_lifecycle::unsnooze_session(
                            repository,
                            &project_id,
                            &session_id,
                            &now,
                        )?,
                    };
                    if outcome.changed {
                        schedule_presentation_session_delta(
                            &lifecycle_state,
                            db,
                            repository,
                            &project_id,
                            &session_id,
                        )?;
                    }
                    Ok(json!({
                        "changed": outcome.changed,
                        "session": outcome.session,
                    }))
                },
            ).await
        }
        "/api/removeSession" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let session = remove_session_row(&state, db, repository, params)?;
                Ok(json!({ "session": session }))
            },
        ).await,
        crate::session_delete::DELETE_ENDPOINT | crate::session_delete::UNDO_ENDPOINT => {
            super::super::session_delete_http::handle_session_delete_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readPresentationSnapshot" => {
            // Fast path for peer `onlySessions` + `sessionsOnly` polls carrying `ifRevision`:
            // when no writer is active, every requested session was repaired within `REPAIR_EVERY`,
            // and none of the write/broadcast/in-memory generations moved, answer
            // `{ unchanged: true }` without borrowing SQLite or serializing a snapshot payload.
            // Older peers and callers that omit `ifRevision` bypass this completely.
            if let Ok(pre_params) = crate::domain::read_domain_rpc_params(&body_json) {
                if let (Some(keys), Some(if_revision)) = (
                    parse_only_sessions_param(&pre_params)
                        .filter(|_| slim_payloads::wants(&pre_params, "sessionsOnly")),
                    pre_params
                        .get("ifRevision")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty()),
                ) {
                    if !poll_writers_active()
                        && crate::server::session_repair_gate::all_session_keys_fresh(
                            &state.paths.state_db_file,
                            &keys,
                        )
                    {
                        let slim = slim_payloads::wants(&pre_params, "slim");
                        let icon_refs = slim_payloads::wants(&pre_params, "iconRefs");
                        // Avoid blocking `std::fs::metadata`/file read on the Tokio async worker:
                        // read the watcher's in-memory value when active, else use `blocking_section`.
                        let sidebar_v2 = match super::shared_settings_watch::cached_watched_sidebar_v2_selected(&state.paths) {
                            Some(selected) => selected,
                            None => {
                                let paths = state.paths.clone();
                                blocking_section(move || {
                                    session_lifecycle::read_sidebar_v2_selected(&paths)
                                })
                                .await
                            }
                        };
                        if !poll_writers_active() {
                            let current_rev = sessions_only_poll_revision(
                                &state, &keys, slim, icon_refs, sidebar_v2,
                            );
                            if if_revision == current_rev && !poll_writers_active() {
                                return Ok(routed_json(
                                    Some(endpoint.path),
                                    StatusCode::OK,
                                    rpc_success(
                                        request_id,
                                        json!({ "unchanged": true, "pollRevision": current_rev }),
                                    ),
                                ));
                            }
                        }
                    }
                }
            }
            handle_domain_http_as(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, server_id| {
                #[derive(serde::Serialize)]
                #[serde(untagged)]
                enum SnapshotHttpResponse {
                    Shared { snapshot: Arc<Value> },
                    SlimShared { snapshot: slim_payloads::SlimSnapshotView },
                    FilteredShared { snapshot: slim_payloads::FilteredSnapshotView },
                    Owned(Value),
                }
                if slim_payloads::wants(params,"projectsOnly"){
                    return Ok(SnapshotHttpResponse::Owned(json!({"snapshot":crate::presentation::open_project_inventory(repository)?})));
                }

                /*
                CDXC:StateSync 2026-09-01:
                One session list feeds all three sync passes and the snapshot
                projection. The passes can mutate rows, so re-read only when
                one of them reports an actual change.

                CDXC:StateSync 2026-09-11 WHY:
                The list is presentation-scoped: the sync passes only act on
                `running` rows, and the projection discards every stopped row
                that is not pinned, parked, favorite, or tagged, so hydrating
                the thousands of other stopped rows on every two-second poll
                was pure cost. Fork families are derived inside the snapshot
                from the narrow fork-row read over the whole registry.
                */
                /*
                CDXC:Coordinators 2026-11-05 WHY:
                A coordinator with threads on another computer asks that computer every three
                seconds how they stand (coordinator_remote_runtime.rs), and the whole snapshot it
                got back (every project and session, built for it alone) was most of the snapshot
                reads a Mac served while a Windows coordinator had a thread on it (measured
                2026-11-05, issues-1027/macos-perf). `onlySessions` names the sessions wanted: the
                rows are read by key with the same scope as the full list, and the snapshot holds
                only them. A gxserver from before this ignores it and sends the whole snapshot,
                which the asker searches the same way.
                */
                let only_sessions = parse_only_sessions_param(params);
                let slim = slim_payloads::wants(params, "slim");
                let icon_refs = slim_payloads::wants(params, "iconRefs");
                let sessions_only = slim_payloads::wants(params, "sessionsOnly");
                if only_sessions.is_none() {
                    // A linked computer's app asks every three seconds and names the revision it
                    // shows, the same rule as a socket's `lastRevision` (ws.rs).
                    // CDXC:StateSync 2026-12-26 WHY:
                    // Previously `unlessRevision` was checked only AFTER rebuilding the entire
                    // presentation snapshot on every snapshot cache miss (which happened on every
                    // unrelated WAL write or 5s repair window), paying ~42 MB of SQLite reads and
                    // ~110 ms of CPU just to throw the snapshot away and answer `{ unchanged: true }`.
                    // Checking `presentationRevision` before building skips the snapshot build
                    // whenever the revision still matches (while still running due repair passes
                    // once per 5s repair window so an external zmx/sidecar change can bump it).
                    let holds = params.get("unlessRevision").and_then(Value::as_i64);
                    let fresh_repair = has_fresh_full_repair(db);
                    if let Some(holds) = holds {
                        if has_fresh_full_repair_at_revision(db, holds)
                            && crate::presentation::read_presentation_revision(db)? == holds
                        {
                            return Ok(SnapshotHttpResponse::Owned(
                                json!({ "unchanged": true, "revision": holds }),
                            ));
                        }
                    }
                    // When all presentation sessions in the cached snapshot were already repaired
                    // within REPAIR_EVERY and the in-memory revision cache hits, serve the
                    // Arc<Value> directly without re-reading SQLite or cloning the full tree.
                    // Verifying every session row in the cached snapshot against `repaired_at()`
                    // ensures a marker from an earlier inventory cannot validate a WS-cached
                    // snapshot containing newly included sessions that still need repair.
                    let cached = if fresh_repair {
                        try_get_cached_full_presentation_snapshot_in_sequence(
                            &state, db, server_id,
                        )?
                        .filter(|cached| all_snapshot_sessions_fresh(db, &cached.snapshot(false)))
                    } else {
                        None
                    };
                    let cached = match cached {
                        Some(cached) => cached,
                        None => {
                            let revision_before =
                                crate::presentation::read_presentation_revision(db)?;
                            let clean_before = (db.is_autocommit()
                                && crate::domain::sessions_active_writers() == 0)
                                .then_some((
                                    crate::domain::sessions_write_generation(),
                                    revision_before,
                                ));
                            let data_version_before = read_db_data_version(db);
                            let total_changes_before = db.total_changes();
                            let sessions = repository.list_presentation_sessions()?;
                            let sessions_changed = run_due_full_repair_passes(
                                &state,
                                db,
                                repository,
                                &sessions,
                                "read-presentation-snapshot",
                                clean_before,
                            )
                            .unwrap_or(false);
                            if let Some(holds) = holds {
                                if !sessions_changed
                                    && crate::presentation::read_presentation_revision(db)? == holds
                                {
                                    return Ok(SnapshotHttpResponse::Owned(
                                        json!({ "unchanged": true, "revision": holds }),
                                    ));
                                }
                            }
                            let prefetched = (!sessions_changed
                                && db.total_changes() == total_changes_before)
                                .then_some((
                                    revision_before,
                                    data_version_before,
                                    total_changes_before,
                                    sessions,
                                ));
                            read_cached_full_presentation_snapshot_in_sequence_with_prefetched(
                                &state, db, server_id, prefetched,
                            )?
                        }
                    };
                    if holds.is_some() && cached.snapshot(false)["revision"].as_i64() == holds {
                        return Ok(SnapshotHttpResponse::Owned(
                            json!({ "unchanged": true, "revision": holds }),
                        ));
                    }
                    if !slim {
                        return Ok(SnapshotHttpResponse::Shared {
                            // `iconsByRef`: each icon once, in a map beside the projects, as on
                            // the socket. Its own name, so a gxserver from before it sends the
                            // icons inline instead of refs without their pictures.
                            snapshot: if slim_payloads::wants(params, "iconsByRef") {
                                cached.snapshot(true)
                            } else if icon_refs {
                                cached.http_icon_refs_snapshot()
                            } else {
                                cached.snapshot(false)
                            },
                        });
                    }
                    // For `slim: true` (CLI inventory style), stream directly from the cached
                    // `Arc<Value>` (`http_icon_refs_snapshot()` when `iconRefs: true`) via a
                    // zero-clone Serialize view that drops `groups`/`tooltip`/`subtitle`.
                    return Ok(SnapshotHttpResponse::SlimShared {
                        snapshot: slim_payloads::SlimSnapshotView::new(if icon_refs {
                            cached.http_icon_refs_snapshot()
                        } else {
                            cached.snapshot(false)
                        }),
                    });
                }
                let keys = only_sessions.as_deref().unwrap_or(&[]);
                if !sessions_only {
                    // CDXC:StateSync 2026-12-26 WHY:
                    // `sessionsList` stream and `ghostex sessions --mobile-summary` request
                    // `onlySessions: [...all open sessions...]` with `sessionsOnly: false`. On a
                    // cache miss or stale `has_fresh_full_repair`, falling through ran N individual
                    // SQLite queries (`list_presentation_sessions_for`), rebuilt all projects and
                    // icons uncached, and never refreshed the shared full snapshot cache. Populate
                    // and filter the shared cached full snapshot instead, falling back to the
                    // keyed read only when a requested session isn't in the full presentation set.
                    let cached = if has_fresh_full_repair(db) {
                        try_get_cached_full_presentation_snapshot_in_sequence(
                            &state, db, server_id,
                        )?
                        .filter(|cached| all_snapshot_sessions_fresh(db, &cached.snapshot(false)))
                    } else {
                        None
                    };
                    let cached = match cached {
                        Some(cached) => cached,
                        None => {
                            let revision_before =
                                crate::presentation::read_presentation_revision(db)?;
                            let clean_before = (db.is_autocommit()
                                && crate::domain::sessions_active_writers() == 0)
                                .then_some((
                                    crate::domain::sessions_write_generation(),
                                    revision_before,
                                ));
                            let data_version_before = read_db_data_version(db);
                            let total_changes_before = db.total_changes();
                            let sessions = repository.list_presentation_sessions()?;
                            let sessions_changed = run_due_full_repair_passes(
                                &state,
                                db,
                                repository,
                                &sessions,
                                "read-presentation-snapshot",
                                clean_before,
                            )
                            .unwrap_or(false);
                            let prefetched = (!sessions_changed
                                && db.total_changes() == total_changes_before)
                                .then_some((
                                    revision_before,
                                    data_version_before,
                                    total_changes_before,
                                    sessions,
                                ));
                            read_cached_full_presentation_snapshot_in_sequence_with_prefetched(
                                &state, db, server_id, prefetched,
                            )?
                        }
                    };
                    let base = if icon_refs {
                        cached.http_icon_refs_snapshot()
                    } else {
                        cached.snapshot(false)
                    };
                    if let Some(filtered) =
                        slim_payloads::FilteredSnapshotView::try_new(base, keys, slim)
                    {
                        return Ok(SnapshotHttpResponse::FilteredShared { snapshot: filtered });
                    }
                }
                let if_revision = params
                    .get("ifRevision")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty());
                let sidebar_v2_selected = sessions_only
                    .then(|| session_lifecycle::read_sidebar_v2_selected(&state.paths));
                // Capture active-writer state and revision BEFORE reading sessions from SQLite so
                // any uncommitted WAL write or concurrent mutation prevents caching pre-commit rows.
                let writers_active_before = sessions_only && poll_writers_active();
                let pre_rev = sidebar_v2_selected.map(|sidebar_v2| {
                    sessions_only_poll_revision(&state, keys, slim, icon_refs, sidebar_v2)
                });
                let mut revision = crate::presentation::read_presentation_revision(db)?;
                let sessions = repository.list_presentation_sessions_for(keys)?;
                let sessions_changed = run_due_repair_passes(
                    &state,
                    db,
                    repository,
                    &sessions,
                    "read-presentation-snapshot",
                )
                .unwrap_or(false);
                let has_pending_rename =
                    sessions_only && sessions_have_pending_rename(&sessions);
                if sessions_only
                    && !sessions_changed
                    && !writers_active_before
                    && !poll_writers_active()
                    && !has_pending_rename
                {
                    if let (Some(requested), Some(pre_rev), Some(sidebar_v2)) = (
                        if_revision,
                        pre_rev.as_deref(),
                        sidebar_v2_selected,
                    ) {
                        let post_rev = sessions_only_poll_revision(
                            &state, keys, slim, icon_refs, sidebar_v2,
                        );
                        if requested == pre_rev && post_rev == pre_rev {
                            return Ok(SnapshotHttpResponse::Owned(json!({
                                "unchanged": true,
                                "pollRevision": pre_rev,
                            })));
                        }
                    }
                }
                let sessions = if sessions_changed {
                    revision = crate::presentation::read_presentation_revision(db)?;
                    repository.list_presentation_sessions_for(keys)?
                } else {
                    sessions
                };
                let snapshot = if sessions_only {
                    read_sessions_only_presentation_snapshot_in_sequence(
                        &state, db, server_id, sessions,
                    )?
                } else {
                    read_presentation_snapshot_in_sequence(
                        &state, db, server_id, revision, sessions,
                    )?
                };
                let mut result = json!({ "snapshot": snapshot });
                // Opt-in trims for the CLI inventory (slim_payloads.rs).
                slim_payloads::slim_presentation_snapshot(&mut result, slim, icon_refs);
                // Only emit `pollRevision` when no writer was active before, during, or after the
                // read, no repair mutated `sessions`, no requested session is inside a wall-clock
                // pending rename window, and the revision token stayed stable across the build.
                if sessions_only
                    && !sessions_changed
                    && !writers_active_before
                    && !poll_writers_active()
                    && !has_pending_rename
                {
                    if let (Some(pre_rev), Some(sidebar_v2)) = (pre_rev, sidebar_v2_selected) {
                        let post_rev = sessions_only_poll_revision(
                            &state, keys, slim, icon_refs, sidebar_v2,
                        );
                        if post_rev == pre_rev {
                            if let Some(object) = result.as_object_mut() {
                                object.insert("pollRevision".to_string(), Value::String(pre_rev));
                            }
                        }
                    }
                }
                Ok(SnapshotHttpResponse::Owned(result))
            },
        ).await
        },
        // A board card's Mark done on a thread here resolves it as Mark Thread Done does (the chat's
        // own calls carry the coordinator's ids, so the thread's ride as `thread*`).
        "/api/coordinatorBoard" if board_card_resolves_thread(&body_json).is_some() => {
            let (project_id, session_id) =
                board_card_resolves_thread(&body_json).unwrap_or_default();
            coordinator_resolve::handle_resolve_coordinator_thread_http(
                &state,
                &caller,
                "/api/resolveCoordinatorThread".to_string(),
                request_id,
                &json!({ "params": { "projectId": project_id, "sessionId": session_id, "resolved": true } }),
            )
            .await
        }
        // Owner-initiated one-click command runs on Needs you cards and coordinator asks.
        "/api/coordinatorBoard"
            if matches!(
                body_json
                    .get("params")
                    .and_then(|params| params.get("op"))
                    .and_then(Value::as_str),
                Some("runCommand" | "stopCommand" | "connectOpened")
            ) =>
        {
            let caller = caller.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    crate::session_needs_you::handle_board_command_op(
                        &state, &caller, db, repository, params,
                    )
                },
            ).await
        }
        // The one search and `ghostex sessions search`: every chat's messages, a preview of one
        // chat (chat_search/), the Live pages by their words (page_search/) and the names to look
        // through (search_names.rs). Off the async
        // workers: a search reads the disk for some milliseconds at every key press.
        crate::chat_search::SEARCH_ENDPOINT
        | crate::chat_search::PREVIEW_ENDPOINT
        | crate::page_search::SEARCH_ENDPOINT
        | crate::search_names::SEARCH_NAMES_ENDPOINT => {
            let (path, id) = (endpoint.path.clone(), request_id.clone());
            tokio::task::spawn_blocking(move || {
                handle_domain_http_blocking(&state, path, id, &body_json, |_, db, params, _| {
                    match endpoint.path.as_str() {
                        crate::chat_search::SEARCH_ENDPOINT => {
                            Ok(crate::chat_search::search(&state, db, params))
                        }
                        crate::chat_search::PREVIEW_ENDPOINT => {
                            Ok(crate::chat_search::preview(&state, db, params))
                        }
                        crate::page_search::SEARCH_ENDPOINT => {
                            crate::page_search::search(&state, db, params)
                        }
                        _ => crate::search_names::read(&state, db, params),
                    }
                })
            })
            .await
            .unwrap_or_else(|error| {
                domain_error_response(
                    crate::chat_search::SEARCH_ENDPOINT.to_string(),
                    request_id,
                    DomainStateError::corrupt_state(format!("Search failed: {error}")),
                )
            })
        }
        // `ghostex message show` and `list`: the user's numbered messages (chat_message_numbers.rs).
        crate::chat_message_numbers::CHAT_MESSAGES_ENDPOINT => {
            crate::chat_message_numbers::handle_chat_messages_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json.clone(),
            )
            .await
        }
        // `ghostex question show` / `withdraw`: read or withdraw questions by tag (chat_item_quotes/).
        crate::chat_item_quotes::CHAT_QUESTIONS_ENDPOINT => {
            crate::chat_item_quotes::handle_chat_questions_http(
                state.clone(),
                caller.clone(),
                endpoint.path,
                request_id,
                body_json.clone(),
            )
            .await
        }
        // `ghostex clear-command`: who may clear is decided from `caller` (session_clear_http.rs).
        super::super::session_clear_http::CLEAR_SESSION_ENDPOINT
        | super::super::session_clear_http::COMPACT_SESSION_ENDPOINT => {
            super::super::session_clear_http::handle_clear_session_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        super::super::session_clear_http::COMPACTION_PROGRESS_ENDPOINT => {
            super::super::session_clear_http::handle_compaction_progress_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        // `ghostex needs-you`: a session's to-dos for the user (session_needs_you/).
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT => {
            let caller = caller.clone();
            let resolved_window = match crate::session_needs_you::resolve_http_window_for_request(
                &state, &caller, &body_json,
            )
            .await
            {
                Ok(target) => target,
                Err((status, code, message)) => {
                    return Ok(routed_json(
                        Some(endpoint.path),
                        status,
                        rpc_error(code, message, Some(request_id)),
                    ));
                }
            };
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    crate::session_needs_you::handle_needs_you_request_with_window(
                        &state,
                        &caller,
                        db,
                        repository,
                        params,
                        resolved_window.clone(),
                    )
                },
            )
            .await
        }
        // Per-session standing role line (agents/standing_role): set, show, clear.
        crate::agents::standing_role::SESSION_STANDING_ROLE_ENDPOINT => {
            let caller = caller.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let project_id = params
                        .get("projectId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default();
                    let session_id = params
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default();
                    let is_api_chat =
                        crate::gbots::is_api_chat_session(&state, project_id, session_id);
                    let is_chief = crate::chief::chief_key(&state.paths).is_some_and(
                        |(chief_project, chief_session)| {
                            chief_project == project_id && chief_session == session_id
                        },
                    );
                    crate::agents::standing_role::handle_standing_role_endpoint(
                        &caller,
                        db,
                        repository,
                        state.metadata.server_id.as_str(),
                        params,
                        is_api_chat,
                        is_chief,
                    )
                },
            ).await
        }
        // What a coordinator hands its own thread to read (coordinators/read_grants.rs): the
        // caller decides, so it goes in.
        crate::coordinators::SESSION_READ_GRANTS_ENDPOINT => {
            let caller = caller.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    crate::coordinators::handle_read_grants_endpoint(
                        &caller, repository, db, params,
                    )
                },
            ).await
        }
        // Lead links (agents/lead_links): a session may only make itself a lead, so the caller
        // goes in.
        crate::agents::lead_links::LEAD_LINKS_ENDPOINT => {
            let caller = caller.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let output = crate::agents::lead_links::handle_lead_links_endpoint(
                        &caller,
                        db,
                        repository,
                        state.metadata.server_id.as_str(),
                        params,
                    )?;
                    for (project_id, session_id) in &output.changed_sessions {
                        schedule_presentation_session_delta(
                            &state, db, repository, project_id, session_id,
                        )?;
                    }
                    if !output.changed_sessions.is_empty() {
                        for (project_id, session_id) in
                            crate::coordinators::refresh_coordinator_panels(db, repository)
                        {
                            schedule_presentation_session_delta(&state,db,repository,&project_id,&session_id)?;
                            republish_session_chat(&state, &project_id, &session_id);
                        }
                    }
                    Ok(output.result)
                },
            ).await
        }
        crate::agents::lead_links::PROJECT_LEADS_ENDPOINT => {
            let caller = caller.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    crate::agents::lead_links::handle_project_leads_endpoint(&caller, db, params)
                },
            ).await
        }
        crate::coordinators::FINISHED_WORKERS_ENDPOINT => {
            let (worker_state, caller) = (state.clone(), caller.clone());
            match tokio::task::spawn_blocking(move || {
                super::super::finished_worker_runtime::answer_computer(
                    &worker_state,
                    &caller,
                    &body_json,
                )
            })
            .await
            {
                Ok(Ok(result)) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Ok(Err(error)) => domain_error_response(endpoint.path, request_id, error),
                Err(error) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::corrupt_state(format!("Reading the worker failed: {error}")),
                ),
            }
        }
        crate::agents::subworker_links::SUBWORKER_SESSIONS_ENDPOINT => {
            let caller = caller.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| {
                    crate::agents::subworker_links::handle_subworker_sessions(
                        &caller, repository, params,
                    )
                },
            ).await
        }
        "/api/readCoordinator"
        | "/api/readCoordinatorThreads"
        | "/api/readCoordinatorRunningThreads"
        | "/api/listCoordinators"
        | "/api/updateCoordinator"
        | "/api/linkCoordinatorThread"
        | "/api/unlinkCoordinatorThread"
        | "/api/setCoordinatorThreadResolved"
        | "/api/sessionTaskWait"
        | "/api/renameCoordinatorThread"
        | crate::coordinators::stays_here::ENDPOINT
        | "/api/coordinatorThreadTitleReminder"
        | "/api/coordinatorBoard"
        | "/api/coordinatorWork"
        | "/api/setMainCoordinator"
        | "/api/checkAgentSessionWrite"
        | crate::coordinators::READ_REMOTE_THREAD_WAIT_ENDPOINT
        | crate::coordinators::REPOINT_REMOTE_THREAD_ENDPOINT => {
            let path = endpoint.path.clone();
            // Which computer a check came from, said by gxserver, never by the caller: a thread on
            // another computer is found by it (coordinators/thread_messages.rs, GitHub #554), and a
            // rename from another computer is judged by it (coordinators/rename.rs, GitHub #965).
            let mut body_json = body_json;
            if path == "/api/checkAgentSessionWrite"
                || path == crate::coordinators::RENAME_THREAD_ENDPOINT
                || path == crate::coordinators::READ_REMOTE_THREAD_WAIT_ENDPOINT
                || path == crate::coordinators::REPOINT_REMOTE_THREAD_ENDPOINT
            {
                if let Some(params) = body_json.get_mut("params").and_then(Value::as_object_mut) {
                    params.remove(crate::coordinators::SENDER_SERVER_ID_PARAM);
                    if let crate::security::Principal::Peer { server_id, .. } = &caller {
                        params.insert(
                            crate::coordinators::SENDER_SERVER_ID_PARAM.to_string(),
                            Value::String(server_id.clone()),
                        );
                    }
                }
            }
            let resolved_target = (path == "/api/setCoordinatorThreadResolved")
                .then(|| body_json.get("params").and_then(Value::as_object))
                .flatten()
                .filter(|params| params.get("resolved").and_then(Value::as_bool) == Some(true))
                .and_then(|params| {
                    let project_id = params
                        .get("projectId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|v| !v.is_empty())?
                        .to_string();
                    let session_id = params
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|v| !v.is_empty())?
                        .to_string();
                    Some((project_id, session_id))
                });
            let handler_state = state.clone();
            let response = handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    coordinator_runtime::handle_coordinator_http_with_caller(
                        &handler_state,
                        &path,
                        db,
                        repository,
                        params,
                        // Dispatch admits a peer here only for a verified user card action.
                        caller.is_users_own_caller()
                            || (path == crate::connected_computers::BOARD_ENDPOINT
                                && matches!(caller, Principal::Peer { .. })),
                    )
                },
            ).await;
            if response.response.status().is_success() {
                if let Some((project_id, session_id)) = resolved_target {
                    crate::session_chat_send_failure::clear_send_failure(
                        &state,
                        &project_id,
                        &session_id,
                    );
                }
            }
            response
        }
        path if crate::coordinators::REMOTE_THREAD_ENDPOINTS.contains(&path) => {
            let path = endpoint.path.clone();
            let moved_slot = Arc::new(std::sync::Mutex::new((None, None)));
            let moved_for_handler = Arc::clone(&moved_slot);
            let handler_state = state.clone();
            let response = handle_domain_http(
                state.clone(),
                endpoint.path.clone(),
                request_id.clone(),
                body_json,
                move |repository, db, params, _| {
                    let output = crate::coordinators::handle_remote_thread_endpoint(
                        &path,
                        db,
                        handler_state.metadata.server_id.as_str(),
                        &caller,
                        params,
                    )?;
                    let mut delta_targets = Vec::new();
                    if let Some(prev) = &output.previous_coordinator {
                        delta_targets.push(prev.clone());
                    }
                    if let Some(next) = &output.changed_coordinator {
                        if !delta_targets.contains(next) {
                            delta_targets.push(next.clone());
                        }
                    }
                    if !delta_targets.is_empty() {
                        for (project_id, session_id) in
                            crate::coordinators::refresh_coordinator_panels(db, repository)
                        {
                            republish_session_chat(&handler_state, &project_id, &session_id);
                            if !delta_targets
                                .iter()
                                .any(|(p, s)| p == &project_id && s == &session_id)
                            {
                                delta_targets.push((project_id, session_id));
                            }
                        }
                        for (project_id, session_id) in &delta_targets {
                            schedule_presentation_session_delta(
                                &handler_state,
                                db,
                                repository,
                                project_id,
                                session_id,
                            )?;
                        }
                    }
                    if let Ok(mut slot) = moved_for_handler.lock() {
                        *slot = (output.moved_remote, Some(output.result.clone()));
                    }
                    Ok(output.result)
                },
            ).await;
            let (moved_remote, result_value) = moved_slot
                .lock()
                .ok()
                .map(|mut slot| std::mem::take(&mut *slot))
                .unwrap_or((None, None));
            if response.response.status().is_success() {
                if let (Some(moved), Some(mut result)) = (moved_remote, result_value) {
                    let synced =
                        coordinator_remote_runtime::sync_moved_remote_thread_peer(moved).await;
                    if let Some(obj) = result.as_object_mut() {
                        obj.insert("peerSynced".to_string(), json!(synced));
                    }
                    return Ok(routed_json(
                        Some(endpoint.path),
                        StatusCode::OK,
                        rpc_success(request_id, result),
                    ));
                }
            }
            response
        }
        "/api/readCoordinatorSetup" | "/api/setCoordinatorSetup" => {
            let path = endpoint.path.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, params, _| {
                    let own = caller.is_users_own_caller();
                    crate::coordinators::handle_coordinator_setup_endpoint(&path, db, params, own)
                },
            ).await
        }
        "/api/coordinatorControlPanel" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                let mut answer = crate::coordinators::control::handle(
                    &state,
                    db,
                    repository,
                    params,
                    caller.is_users_own_caller(),
                    caller_session(&caller),
                )?;
                if params.get("room").and_then(Value::as_bool) == Some(true) {
                    super::add_models_without_room(&state, &mut answer);
                }
                Ok(answer)
            },
        ).await,
        "/api/readCoordinatorSettings"
        | "/api/readCoordinatorShape"
        | "/api/setCoordinatorSettings" => {
            let path = endpoint.path.clone();
            let room_state = state.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let own = caller.is_users_own_caller();
                    let mut view = crate::coordinators::handle_coordinator_settings_endpoint(
                        &path, db, repository, params, own,
                    )?;
                    if params.get("room").and_then(Value::as_bool) == Some(true) {
                        super::add_models_without_room(&room_state, &mut view);
                    }
                    Ok(view)
                },
            ).await
        }
        // Settings > Coordinators' Copy from <main> (coordinators/copy_from.rs).
        // Settings > Permissions with this computer picked on another (server/machine_settings.rs).
        super::machine_settings::MACHINE_SETTINGS_ENDPOINT => {
            super::machine_settings::handle_machine_settings_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::coordinators::COPY_COORDINATOR_SETTINGS_ENDPOINT => {
            super::coordinator_copy::handle_copy_coordinator_settings_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        // Settings > Coordinators' Thread models pickers (server/coordinator_work_menu.rs).
        super::COORDINATOR_WORK_MENU_ENDPOINT => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| super::handle_coordinator_work_menu(db, repository, params),
        ).await,
        // Settings > Coordinators' Tell it to re-read: the note goes in the coordinator's chat
        // queue, so a busy coordinator reads it after its turn instead of being interrupted.
        "/api/tellCoordinatorReread" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |_, db, params, _| {
                let (project_id, session_id) =
                    crate::coordinators::tell_coordinator_reread(db, params)?;
                coordinator_runtime::queue_session_chat_prompt(
                    &state,
                    &project_id,
                    &session_id,
                    crate::coordinators::TELL_REREAD_MESSAGE,
                    false,
                )?;
                Ok(json!({ "ok": true }))
            },
        ).await,
        "/api/readCoordinatorsV2Notice" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, _, _| crate::coordinators::read_v2_notice_state(db, repository),
        ).await,
        "/api/dismissCoordinatorsV2Notice" => {
            let caller_session: Option<(String, String)> = match &caller {
                crate::security::Principal::Session {
                    project_id,
                    session_id,
                    ..
                } => Some((project_id.clone(), session_id.clone())),
                _ => None,
            };
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, _, _| {
                    if let Some((ref pid, ref sid)) = caller_session {
                        if crate::coordinators::read_thread(db, pid, sid)?.is_some() {
                            return Err(crate::domain::DomainStateError {
                                code: "forbidden",
                                message:
                                    "Worker threads cannot dismiss the Coordinators v2 notice."
                                        .to_string(),
                            });
                        }
                    }
                    crate::coordinators::dismiss_v2_notice(db)
                },
            ).await
        }
        // The "How Ghostex works" Live page the desktop opens once onboarding closes.
        "/api/openGhostexWayPage" => {
            let state_clone = state.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, _, _| crate::ghostex_way_page::open_ghostex_way_page(&state_clone, db),
            ).await
        }
        "/api/ghostexWayAsset" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, _, params, _| {
                    let name = params
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    crate::ghostex_way_page::ghostex_way_asset(name)
                },
            ).await
        }
        "/api/openCoordinatorsV2NumbersPage" => {
            let state_clone = state.clone();
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |_, db, _, _| crate::coordinators::open_numbers_page(&state_clone, db),
            ).await
        }
        "/api/convertCoordinatorToV2" => {
            coordinator_runtime::handle_convert_coordinator_to_v2_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readCoordinatorPlaybook"
        | "/api/setCoordinatorPlaybook"
        | "/api/readCoordinatorGuide" => {
            let path = endpoint.path.clone();
            let caller_session: Option<(String, String)> = match &caller {
                crate::security::Principal::Session {
                    project_id,
                    session_id,
                    ..
                } => Some((project_id.clone(), session_id.clone())),
                _ => None,
            };
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    if path == "/api/setCoordinatorPlaybook" {
                        if let Some((ref pid, ref sid)) = caller_session {
                            if crate::coordinators::read_thread(db, pid, sid)?.is_some() {
                                return Err(crate::domain::DomainStateError {
                                    code: "forbidden",
                                    message:
                                        "Worker threads cannot change the coordinator playbook."
                                            .to_string(),
                                });
                            }
                        }
                    }
                    crate::coordinators::handle_coordinator_playbook_endpoint(
                        &path, db, repository, params,
                    )
                },
            ).await
        }
        "/api/resolveCoordinatorThread" => {
            coordinator_resolve::handle_resolve_coordinator_thread_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/importCoordinatorWork" => {
            coordinator_runtime::handle_import_coordinator_work_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::coordinators::ROLE_ADDRESSES_ENDPOINT => {
            crate::coordinators::handle_role_addresses_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::coordinators::ROLE_HANDOFF_ENDPOINT => {
            crate::coordinators::handle_role_handoff_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::coordinators::RENAME_REMOTE_SESSION_ENDPOINT => {
            let mut params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            params.remove(crate::coordinators::SENDER_SERVER_ID_PARAM);
            let mut allow_user_override = caller.is_users_own_caller();
            let mut authorized_as_head_or_owner = caller.is_users_own_caller()
                || matches!(
                    caller,
                    Principal::Session {
                        role: crate::security::SessionRole::Head,
                        ..
                    }
                );
            if let Principal::Peer { server_id, .. } = &caller {
                params.insert(
                    crate::coordinators::SENDER_SERVER_ID_PARAM.to_string(),
                    json!(server_id),
                );
                if params
                    .get(crate::coordinators::RELAYED_RENAME_OWNER_PARAM)
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    allow_user_override = true;
                    authorized_as_head_or_owner = true;
                } else if params
                    .get(crate::coordinators::RELAYED_RENAME_CHIEF_PARAM)
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    authorized_as_head_or_owner = true;
                }
            }
            let blocking_state = state.clone();
            let res = tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&blocking_state.paths)
                    .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
                let repository =
                    DomainRepository::new(&db, blocking_state.metadata.server_id.as_str());
                let (result, changed_key) = crate::coordinators::rename_remote_session(
                    &repository,
                    &db,
                    &params,
                    allow_user_override,
                    authorized_as_head_or_owner,
                )?;
                let _ = schedule_presentation_session_delta(
                    &blocking_state,
                    &db,
                    &repository,
                    &changed_key.0,
                    &changed_key.1,
                );
                Ok::<_, DomainStateError>(result)
            })
            .await;
            match res {
                Ok(Ok(result)) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Ok(Err(error)) => domain_error_response(endpoint.path, request_id, error),
                Err(error) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: format!("Remote rename failed: {error}"),
                    },
                ),
            }
        }
        crate::cleanup::CLEANUP_ENDPOINT => {
            crate::cleanup::handle_cleanup_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::cleanup::CLEANUP_GRANTS_ENDPOINT => {
            crate::cleanup::handle_cleanup_grants_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/sendCoordinatorThreadNote" => {
            coordinator_runtime::handle_send_coordinator_thread_note_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/acknowledgeCoordinatorThreads" => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let blocking_state = state.clone();
            match tokio::task::spawn_blocking(move || {
                crate::coordinators::acknowledge_coordinator_threads(&blocking_state, &params)
            })
            .await
            {
                Ok(Ok(result)) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Ok(Err(error)) => domain_error_response(endpoint.path, request_id, error),
                Err(error) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: format!("Coordinator threads task failed: {error}"),
                    },
                ),
            }
        }
        "/api/promoteCoordinator" => {
            if endpoint.path == "/api/promoteCoordinator"
                && !caller.is_users_own_caller()
                && read_domain_rpc_params(&body_json).ok().is_some_and(|p| {
                    Value::Object(p)
                        .pointer("/control")
                        .is_some_and(|v| !v.is_null())
                })
            {
                return Ok(domain_error_response(
                    endpoint.path,
                    request_id,
                    crate::domain::DomainStateError::bad_request(
                        "Only the user can apply coordinator controls.",
                    ),
                ));
            }
            coordinator_runtime::handle_promote_coordinator_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/sessionReplyDrafts" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |_, db, params, _| crate::session_reply_drafts::handle(db, params),
        ).await,
        "/api/toggleCloseAfterDone" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| {
                close_after_done_runtime::toggle_close_after_done(&state, db, repository, params)
            },
        ).await,
        /*
        CDXC:KeepAwake 2026-08-19:
        A client that is ATTACHED to a session (Ghostex mobile, over its SSH CLI
        bridge) renews a keep-awake lease here so this machine's Auto Sleep sweep
        cannot retire a terminal somebody is actually looking at. The lease lives
        in memory with a TTL — see `session_keep_awake` — and is honored by
        `/api/sleepSession` only for automatic sweeps.
        */
        "/api/holdSessionsAwake" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, db, params, _| hold_sessions_awake(db, repository, params),
        ).await,
        "/api/holdSessionChatGrid" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |repository, _db, params, _| {
                crate::session_chat_grid_claim::hold_session_chat_grid(&state, repository, params)
            },
        ).await,
        "/api/openCoordinatorThread" => {
            coordinator_open_http::handle_open_coordinator_thread_http(
                &state,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        "/api/openConversation" => {
            open_conversation_http::handle_open_conversation_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        chat_import_http::SCAN_IMPORTABLE_CHATS
        | chat_import_http::START_CHAT_IMPORT
        | chat_import_http::READ_CHAT_IMPORT_PROGRESS => {
            chat_import_http::handle_chat_import_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        "/api/restorePreviousSession" => {
            previous_session_restore_http::handle_restore_previous_session_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        "/api/listPreviousSessions" => {
            let worker_state = state.clone();
            let worker_endpoint = endpoint.path.clone();
            let worker_request_id = request_id.clone();
            match tokio::task::spawn_blocking(move || {
                handle_domain_http_blocking(
                    &worker_state,
                    worker_endpoint,
                    worker_request_id,
                    &body_json,
                    |_, db, params, server_id| {
                        // Read chats from outside Ghostex off: nothing is imported and imported
                        // conversations are left out (CDXC:AgentDataAccess 2026-11-29).
                        let outside_chats =
                            crate::agent_data_access::outside_chats_allowed(&worker_state.paths);
                        if params.get("exactSession") == Some(&Value::Bool(true)) {
                            return list_previous_sessions_with_chat_matches(
                                db,
                                server_id,
                                params,
                                &[],
                                outside_chats,
                            );
                        }
                        if outside_chats {
                            crate::external_sessions::discover_before_listing(
                                db,
                                server_id,
                                &worker_state.paths,
                                params
                                    .get("refreshExternalSessions")
                                    .and_then(Value::as_bool)
                                    == Some(true),
                            );
                        }
                        let chat_matches = crate::chat_search::matches_for_sessions_list(
                            &worker_state,
                            db,
                            params,
                        );
                        list_previous_sessions_with_chat_matches(
                            db,
                            server_id,
                            params,
                            &chat_matches,
                            outside_chats,
                        )
                    },
                )
            })
            .await
            {
                Ok(response) => response,
                Err(error) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::corrupt_state(format!("Session discovery failed: {error}")),
                ),
            }
        }
        /*
        CDXC:SessionFork 2026-08-28:
        Previous Sessions hides a closed row once something continues from it, so
        the branch a user forked away from can vanish from every list. This is how
        a client gets the whole family back, ancestors included, to offer a switch
        between branches that share earlier history.
        */
        "/api/sessionForkBranches" => handle_domain_http(
            state.clone(),
            endpoint.path,
            request_id,
            body_json,
            move |_, db, params, server_id| list_session_fork_branches(db, server_id, params),
        ).await,
        "/api/bringBackFork" => {
            crate::server::fork_bring_back_http::handle_bring_back_fork_http(
                state.clone(),
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/generateSessionTitle" => {
            handle_generate_session_title_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/previewSessionTitle" => {
            handle_preview_session_title_http(&state, endpoint.path, request_id, &body_json).await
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

/// CDXC:SessionTitles 2026-11-25 WHY: GitHub #750, "Names restored with `ghostex rename-session`
/// revert to '∗ Claude Session' a few minutes later while the session works." `rename-session`
/// (and a Board command terminal's rename) writes only `title` here, so the session kept the
/// `placeholder` source it was created with: the sidebar kept showing the agent's default name,
/// identity updates wrote that default back, and auto-naming and the agent's own title could
/// replace the name. A title written straight to a session without its runtime settings is a
/// name someone chose, so it is recorded as the user's (`titleSource: "user"`), as a Rename from
/// the sidebar of a Native session is (`agents/fork.rs` `request_session_rename`).
fn with_direct_title_as_users(
    current_session: Option<&Value>,
    mut params: serde_json::Map<String, Value>,
) -> serde_json::Map<String, Value> {
    let titled = params
        .get("title")
        .and_then(Value::as_str)
        .is_some_and(|title| !title.trim().is_empty());
    let Some(stored) =
        current_session.filter(|_| titled && !params.contains_key("runtimeSettings"))
    else {
        return params;
    };
    let mut runtime = stored
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime.insert("titleSource".to_string(), json!("user"));
    // A rename still waiting on the agent is replaced by this one. Who asked for the last one
    // (`pendingAgentTitleRequestTitleSource`) stays: a thread the user renamed keeps refusing
    // its own renames (coordinators/rename.rs).
    for key in [
        "pendingAgentTitleRequestRequestedAt",
        "pendingAgentTitleRequestStatus",
        "pendingAgentTitleRequestTitle",
        "pendingAgentTitleRequestFailedAt",
    ] {
        runtime.remove(key);
    }
    params.insert("runtimeSettings".to_string(), Value::Object(runtime));
    params
}

/// The thread a board card's Mark done names (`op: done`, `resolve: true`, a thread on this
/// computer): its project and session.
fn board_card_resolves_thread(body: &Value) -> Option<(String, String)> {
    let params = body.get("params")?;
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    if text("op") != "done"
        || params.get("resolve").and_then(Value::as_bool) != Some(true)
        || !text("threadServerId").is_empty()
        || text("threadSessionId").is_empty()
    {
        return None;
    }
    Some((
        text("threadProjectId").to_string(),
        text("threadSessionId").to_string(),
    ))
}

/// The session a request comes from (its own `gxs_` token), such as the coordinator running
/// `start-thread`; no_project/project.rs keeps a home coordinator's thread with it.
fn caller_session(caller: &crate::security::Principal) -> Option<(&str, &str)> {
    match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.as_str(), session_id.as_str())),
        _ => None,
    }
}
