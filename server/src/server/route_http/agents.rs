//! Agent routes: automations, agent CLI maintenance, managed tools, agent boxes, accounts, agent settings and resume plans, hooks, zmx session lifecycle and interaction, and renderer commands.

use super::*;

pub(super) async fn route_agents_http(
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
        "/api/readAutomationState"
        | "/api/saveAutomation"
        | "/api/deleteAutomation"
        | "/api/runAutomationNow"
        | "/api/setAutomationEnabled"
        | "/api/archiveAutomationRun"
        | "/api/markAutomationRunRead"
        | "/api/cancelAgentReminder"
        | "/api/agentReminders"
        | "/api/fireAutomationEvent" => {
            handle_automation_http(&state, endpoint.path, request_id, &body_json, &caller).await
        }
        "/api/readComputerLoad" => routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            rpc_success(
                request_id,
                crate::computer_load::read_endpoint_value(&state),
            ),
        ),
        crate::free_computers::READ_ENDPOINT => {
            let blocking = state.clone();
            let reading = tokio::task::spawn_blocking(move || {
                crate::free_computers::read_endpoint_value(&blocking)
            })
            .await
            .unwrap_or_default();
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, reading),
            )
        }
        crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let reading = tokio::task::spawn_blocking(move || {
                crate::coordinators::agent_room::read_thread_model_room(&state, &params)
            })
            .await
            .unwrap_or_else(|_| {
                Err(crate::domain::DomainStateError {
                    code: "internalError",
                    message: "Usage readings are unavailable on this computer.".into(),
                })
            });
            match reading {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        crate::accounts::reset_asks::READ_ENDPOINT => {
            let blocking = state.clone();
            let asks = tokio::task::spawn_blocking(move || {
                crate::accounts::reset_asks::read_endpoint_value(&blocking)
            })
            .await
            .unwrap_or_default();
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, asks),
            )
        }
        crate::free_computers::LIST_ENDPOINT => {
            let params = read_domain_rpc_params(&body_json).unwrap_or_default();
            let computers = crate::free_computers::list_computer_states(&state, &params).await;
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, computers),
            )
        }
        crate::free_computers::REPORT_ENDPOINT => {
            let params = read_domain_rpc_params(&body_json).unwrap_or_default();
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    crate::free_computers::report_endpoint_value(&params),
                ),
            )
        }
        "/api/dismissComputerLoad" => {
            let params = read_domain_rpc_params(&body_json).unwrap_or_default();
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    crate::computer_load::dismiss_endpoint_value(&state, &params),
                ),
            )
        }
        "/api/readResources" => {
            let params = read_domain_rpc_params(&body_json).unwrap_or_default();
            let result = crate::resources::read_endpoint_value(&state, &params).await;
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, result),
            )
        }
        "/api/resourcesAction" => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            match crate::resources::action_endpoint_value(&state, &params).await {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/readMemoryGuard" => routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            rpc_success(
                request_id,
                crate::memory_guard::read_endpoint_value(&state.paths),
            ),
        ),
        "/api/readAgentDataAccess" => routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            rpc_success(
                request_id,
                crate::agent_data_access::read_endpoint_value(&state.paths),
            ),
        ),
        "/api/readClaudeCompaction" => routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            rpc_success(
                request_id,
                crate::agents::claude_idle_compaction::read_endpoint_value(
                    &state.paths,
                    state.metadata.server_id.as_str(),
                ),
            ),
        ),
        "/api/readSettingsPagesInUse" => {
            let blocking = state.clone();
            let pages = tokio::task::spawn_blocking(move || {
                crate::settings_pages_in_use::read_endpoint_value(&blocking)
            })
            .await
            .unwrap_or_default();
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, pages),
            )
        }
        crate::acp::command_check::CHECK_ENDPOINT => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            match crate::acp::command_check::check(&caller, &Value::Object(params)).await {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        crate::acp::local_command_api::ACP_AGENTS_ENDPOINT => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            match crate::acp::local_command_api::handle(&caller, &Value::Object(params)) {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/agentCliMaintenance" => {
            agent_cli_http::handle(&state, endpoint.path, request_id, body_json).await
        }
        "/api/managedTools" => {
            managed_tools_http::handle(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/machineIntegrations" => {
            machine_integrations_http::handle(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/agentbox" => {
            agentbox_http::handle(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/cloudBoxes" => {
            agentbox_http::handle_cloud_boxes(state, &caller, endpoint.path, request_id, &body_json)
                .await
        }
        crate::accounts::long_token::ENDPOINT => {
            let (state, caller) = (state.clone(), caller.clone());
            let answer = match read_domain_rpc_params(&body_json) {
                Ok(params) => tokio::task::spawn_blocking(move || {
                    crate::accounts::long_token::handle(&state, &caller, &params)
                })
                .await
                .unwrap_or_else(|_| {
                    Err(DomainStateError::corrupt_state(
                        "Changing the account's token stopped unexpectedly.",
                    ))
                }),
                Err(error) => Err(error),
            };
            match answer {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        crate::accounts::shape::ENDPOINT => {
            let shape = match read_domain_rpc_params(&body_json) {
                Ok(params) => crate::accounts::shape::read(&state, &params).await,
                Err(error) => Err(error),
            };
            match shape {
                Ok(shape) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, shape),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/agentAccounts" => {
            accounts_http::handle_accounts_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::acp::claude_session_start_hook::READ_SESSION_START_CONTEXT_ENDPOINT => {
            if let Some(error) = refuse_other_sessions_hook_event(&caller, &body_json) {
                return Ok(domain_error_response(endpoint.path, request_id, error));
            }
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| {
                    let project_id = crate::domain::read_project_id(params)?;
                    let session_id = crate::domain::read_session_id(params)?;
                    let agent_name = params
                        .get("agentName")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("claude");
                    let hook_source = params
                        .get("hookSource")
                        .or_else(|| params.get("source"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("startup");
                    let Some(session) = repository.get_session(&project_id, &session_id)? else {
                        return Ok(json!({}));
                    };
                    let context = crate::agents::activity::read_session_start_context(
                        repository,
                        &project_id,
                        &session_id,
                        agent_name,
                        hook_source,
                        &session,
                    )?;
                    let mut result = Map::new();
                    if let Some(context) = context {
                        result.insert("additionalContext".to_string(), Value::String(context));
                    }
                    Ok(Value::Object(result))
                },
            )
            .await
        }
        "/api/readAgentSettings"
        | "/api/updateAgentSettings"
        | "/api/readAgentResumePlan"
        | "/api/forkSession"
        | "/api/startSideChat"
        | "/api/switchDraftAgent"
        | "/api/moveDraftSession"
        | "/api/draftRunLocation"
        | "/api/switchSessionAgent"
        | "/api/cancelFirstPromptAutoTitle"
        | "/api/ingestTerminalTitleEvent"
        | "/api/updateAgentActivity"
        | "/api/ingestAgentHookEvent" => {
            if endpoint.path == "/api/moveDraftSession"
                && !caller.is_users_own_caller()
                && read_domain_rpc_params(&body_json).ok().is_some_and(|p| {
                    Value::Object(p)
                        .pointer("/promoteCoordinator/control")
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
            if endpoint.path == "/api/ingestAgentHookEvent" {
                if let Some(error) = refuse_other_sessions_hook_event(&caller, &body_json) {
                    return Ok(domain_error_response(endpoint.path, request_id, error));
                }
            }
            handle_agent_http(&state, endpoint.path, request_id, &body_json).await
        }
        // A session's token renaming another session gives it a title and nothing else: the mark
        // is set here, from the caller, never taken from the request (security_gates.rs
        // `other_session_rename_refused`).
        "/api/requestSessionRename" => {
            let mut body = body_json;
            if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
                let title_only = crate::server::security_gates::session_token_names_another_session(
                    &caller, params,
                );
                params.remove(crate::agents::RENAME_TITLE_ONLY_KEY);
                if title_only {
                    params.insert(
                        crate::agents::RENAME_TITLE_ONLY_KEY.to_string(),
                        Value::Bool(true),
                    );
                }
            }
            handle_agent_http(&state, endpoint.path, request_id, &body).await
        }
        // The Ghostex Pi, OMP and ACP chat channel (pi_chat_channel.rs).
        "/api/agentChatChannel" => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            // A session token may only poll, ack, close or check trust for its own `sessionRef`
            // channel, never hijack another session's channel.
            if let crate::security::Principal::Session {
                project_id: own_project,
                session_id: own_session,
                ..
            } = &caller
            {
                let reference = params
                    .get("sessionRef")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let matches_self =
                    match crate::agent_hooks::probing::parse_global_session_ref(reference) {
                        (Some(pid), Some(sid)) => pid == *own_project && sid == *own_session,
                        _ => false,
                    };
                if !matches_self {
                    return Ok(domain_error_response(
                        endpoint.path,
                        request_id,
                        DomainStateError {
                            code: "forbidden",
                            message: "A session token may only access its own chat channel."
                                .to_string(),
                        },
                    ));
                }
                // An ACP child agent shares its session's token and must never impersonate
                // `acp-host` on its own `/api/agentChatChannel` to steal or fake-ACK `"mode"`
                // downgrades. Require the per-session host channel secret (which `acp-host`
                // takes from a one-shot file and never hands to the agent).
                // Verify the secret first so authenticated `acp-host` traffic (the hot path)
                // never touches SQLite, and short-circuit `agent_is_acp`/`live_is_acp` before
                // running `session_is_acp_in_db` off the async runtime.
                let provided = params.get("channelSecret").and_then(Value::as_str);
                if !crate::acp::channel::verify_channel_secret(
                    &state.auth_token,
                    &state.security.session_tokens,
                    own_project,
                    own_session,
                    provided,
                ) {
                    let agent_is_acp = params
                        .get("agent")
                        .and_then(Value::as_str)
                        .is_some_and(|a| a.starts_with("acp:"));
                    let is_acp = agent_is_acp
                        || crate::pi_chat_channel::live(own_project, own_session)
                            .is_some_and(|info| info.agent.starts_with("acp:"))
                        || {
                            let state = state.clone();
                            let pid = own_project.clone();
                            let sid = own_session.clone();
                            tokio::task::spawn_blocking(move || {
                                crate::acp::channel::session_is_acp_in_db(&state, &pid, &sid)
                            })
                            .await
                            .unwrap_or(true)
                        };
                    if is_acp {
                        return Ok(domain_error_response(
                            endpoint.path,
                            request_id,
                            DomainStateError {
                                code: "forbidden",
                                message: "A Native session token cannot access its chat channel without the host channel secret.".to_string(),
                            },
                        ));
                    }
                }
            }
            match crate::pi_chat_channel::dispatch(&state, &params).await {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/listSideChats" | "/api/bringBackSideChat" | "/api/deleteSideChat" => {
            handle_side_chat_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/readAgentHookStatus" | "/api/installAgentHooks" | "/api/uninstallAgentHooks" => {
            handle_agent_hook_http(&state, endpoint.path, request_id, &body_json)
        }
        // First-run setup's sign-in check (agent_sign_in.rs): off the async runtime, since a
        // CLI's status command can take seconds.
        "/api/agentSignIn" => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            // Starting or stopping a CLI's own sign-in is the user's, on this computer
            // (accounts_http.rs `refuse_unless_user_here`); the status reads stay open.
            let operation = params
                .get("operation")
                .and_then(Value::as_str)
                .unwrap_or("");
            let agent = params
                .get("agentId")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if matches!(operation, "start" | "cancel") {
                if let Some(error) = accounts_http::refuse_unless_user_here(
                    &caller,
                    &format!(
                        "agentSignIn.{}",
                        operation.chars().take(32).collect::<String>()
                    ),
                    "Start or stop an agent CLI's sign-in",
                    "Only the user can start or stop an agent CLI's sign-in, in Ghostex's setup or Settings on the computer it runs on.",
                    agent.chars().take(64).collect(),
                ) {
                    return Ok(domain_error_response(endpoint.path, request_id, error));
                }
            }
            let worker_state = state.clone();
            let result = tokio::task::spawn_blocking(move || {
                crate::agent_sign_in::dispatch(&worker_state, &params)
            })
            .await
            .unwrap_or_else(|error| {
                Err(DomainStateError::corrupt_state(format!(
                    "The sign-in check stopped unexpectedly: {error}"
                )))
            });
            match result {
                Ok(mut result) => {
                    // The sign-in page's address, the id its code answers and what became of the
                    // code go only to callers the server counts as the user's own
                    // (`is_users_own_caller`; Q216 in gx-chat-core questions/sign_in.rs).
                    // Which sign-in it is, where it started and how far it got go with them.
                    if !caller.is_users_own_caller() {
                        for field in [
                            "signInUrl",
                            "signInId",
                            "signInError",
                            "codeFailure",
                            "codeRefused",
                            "endedSignInId",
                            "switching",
                            "switchEnded",
                            "keptAccount",
                            "startedFrom",
                            "codeSent",
                        ] {
                            if let Some(value) = result.get_mut(field) {
                                *value = Value::Null;
                            }
                        }
                    } else if accounts_http::caller_is_phone(&caller) {
                        crate::agent_sign_in::hide_switch_from_phone(&mut result);
                    }
                    routed_json(
                        Some(endpoint.path),
                        StatusCode::OK,
                        rpc_success(request_id, result),
                    )
                }
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        // CDXC:AgentProviders 2026-12-01 DECISION: Q215 ("Build it") and Q216 ("On the phone"): the code an agent's sign-in page shows is pasted into the sign-in card (or setup) and goes into that agent's running login here. Only callers the server counts as the user's own send it (`is_users_own_caller`): this computer's app, the token file outside a Ghostex pane, the owner's paired phones, and the owner's other desktop over an SSH tunnel (a chat there hides the box itself; its Settings › Accounts shows it for Antigravity, GitHub #2960). Agent sessions, connected computers' agents, extensions and Collab guests are refused. Antigravity's private profile takes it only from the user on this computer, as `/api/agentSignIn` does. The check and the write run on the request task; the security log gets the agent and the outcome, never the code (agent_sign_in.rs `send_code`).
        "/api/agentSignInCode" => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let agent: String = params
                .get("agentId")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .chars()
                .take(64)
                .collect();
            let refused = accounts_http::refuse_unless_user(
                    &caller,
                    "agentSignIn.code",
                    "Send a sign-in code to an agent CLI",
                    "Only the user can finish an agent CLI's sign-in, in Ghostex on their computer or paired phone.",
                    agent.clone(),
                );
            if let Some(error) = refused {
                return Ok(domain_error_response(endpoint.path, request_id, error));
            }
            if agent.is_empty() {
                return Ok(domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::bad_request("agentId is required".to_string()),
                ));
            }
            let code = params.get("code").and_then(Value::as_str).unwrap_or("");
            let sign_in_id = params.get("signInId").and_then(Value::as_str).unwrap_or("");
            let sent = crate::agent_sign_in::send_code(
                &agent,
                sign_in_id,
                code,
                accounts_http::caller_is_phone(&caller),
            );
            crate::audit::record(
                crate::audit::Action::new(
                    "agentSignIn.code".to_string(),
                    "Send a sign-in code to an agent CLI",
                )
                .target(agent.clone()),
                crate::audit::Actor::current(),
                match &sent {
                    Ok(()) => crate::audit::Outcome::Done,
                    Err(error) => crate::audit::Outcome::Failed(error.message.clone()),
                },
                None,
            );
            if let Err(error) = sent {
                return Ok(domain_error_response(endpoint.path, request_id, error));
            }
            let worker_state = state.clone();
            let mut result = tokio::task::spawn_blocking(move || {
                crate::agent_sign_in::status_after_code(&worker_state, &agent)
            })
            .await
            .unwrap_or_else(|_| json!({}));
            // Only the user's own callers get here, so the page's address may stay; it is spent
            // once the code went in anyway.
            if let Some(url) = result.get_mut("signInUrl") {
                *url = Value::Null;
            }
            if accounts_http::caller_is_phone(&caller) {
                crate::agent_sign_in::hide_switch_from_phone(&mut result);
            }
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, result),
            )
        }
        "/api/readHooklessActivityComparison" => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let result = crate::hookless_activity::read_comparison(&state, &params);
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, result),
            )
        }
        "/api/createWorkspaceTerminal"
        | "/api/attachSessionMetadata"
        | "/api/startSessionProvider"
        | "/api/transitionSession"
        | "/api/sleepSession"
        | "/api/wakeSession"
        | "/api/killSession"
        | "/api/closeSessions" => {
            // A chat on Skip permissions starts its own new terminal with a command; everyone else
            // goes on into the refusal below.
            if crate::agents::own_terminal::lets_through(
                &state,
                &caller,
                &endpoint.path,
                &body_json,
            )
            .await
            {
                return Ok(handle_zmx_lifecycle_http(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
                .await);
            }
            if matches!(
                endpoint.path.as_str(),
                "/api/startSessionProvider" | "/api/wakeSession" | "/api/attachSessionMetadata"
            ) && !caller.may_raise_level()
            {
                if let Ok(params) = read_domain_rpc_params(&body_json) {
                    let has_startup_text = params
                        .get("startupText")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.trim().is_empty());
                    if has_startup_text {
                        let message =
                            crate::connected_computers::user_acted::start_refusal(&caller);
                        if message.is_some() && endpoint.path == "/api/startSessionProvider" {
                            let (state, caller) = (state.clone(), caller.clone());
                            let removed = crate::server::blocking_section(move || {
                                crate::server::remove_unstarted_terminal(&state, &caller, &params)
                            });
                            if let Err(error) = removed.await {
                                eprintln!("take back a refused terminal failed: {}", error.message);
                            }
                        }
                        return Ok(domain_error_response(
                            endpoint.path,
                            request_id,
                            DomainStateError {
                                code: "forbidden",
                                message: message.unwrap_or_else(|| {
                                    "Only your own devices can pass a custom startup command."
                                        .to_string()
                                }),
                            },
                        ));
                    }
                }
            }
            let mut body_json = body_json;
            // `ghostex attach`.
            if body_json.pointer("/params/showsTerminal") == Some(&Value::Bool(true)) {
                let id = |name: &str| {
                    let id = body_json["params"][name].as_str();
                    id.unwrap_or_default().to_string()
                };
                let (state, chat) = (state.clone(), (id("projectId"), id("sessionId")));
                crate::server::blocking_section(move || {
                    crate::new_chat_openers::note_in(
                        &state.paths,
                        &state.metadata.server_id,
                        &chat.0,
                        &chat.1,
                        crate::new_chat_openers::TERMINAL,
                    );
                })
                .await;
            }
            if matches!(
                endpoint.path.as_str(),
                "/api/killSession" | "/api/transitionSession" | "/api/closeSessions"
            ) {
                if let crate::security::Principal::Session {
                    project_id,
                    session_id,
                    ..
                } = &caller
                {
                    if let Some(params) = body_json.get_mut("params").and_then(Value::as_object_mut)
                    {
                        params.insert(
                            crate::session_close_log::CLOSED_BY_PARAM.to_string(),
                            Value::String(crate::ids::create_global_session_ref(
                                state.metadata.server_id.as_str(),
                                project_id,
                                session_id,
                            )),
                        );
                    }
                }
            }
            handle_zmx_lifecycle_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/reloadSessionAgent" => {
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            match crate::session_chat_agent_restart::reload(&state, &params).await {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/readSessionText"
        | "/api/sendSessionText"
        | "/api/sendSessionMessage"
        | "/api/sendSessionEnter"
        | "/api/focusSession" => {
            // A message typed into another session says who sent it (session_chat_send/sender_mark.rs).
            let mut body_json = body_json;
            let as_user_log = if endpoint.path == "/api/sendSessionMessage" {
                crate::session_chat_send::sender_mark::prepare(
                    &state.paths,
                    state.metadata.server_id.as_str(),
                    &endpoint.path,
                    &caller,
                    &mut body_json,
                )
            } else {
                None
            };
            let response = handle_zmx_session_interaction_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await;
            crate::session_chat_send::sender_mark::record_as_user_log(as_user_log, &response);
            response
        }
        "/api/dispatchRendererCommand" => {
            if !debug_modal_caller_allowed(&caller, &body_json) {
                return Ok(routed_json(
                    Some(endpoint.path),
                    StatusCode::FORBIDDEN,
                    rpc_error(
                        "forbidden",
                        "ghostex debug show-modal opens a pop-up in this computer's own Ghostex app, so only this computer can ask for it, not a phone or another computer.",
                        Some(request_id),
                    ),
                ));
            }
            handle_renderer_command_http(&state, &caller, endpoint.path, request_id, &body_json)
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

/// `showDebugModal` (`ghostex debug show-modal`) puts a pop-up on the app's window here, for the
/// user's own checks: the app's owner, the CLI with this computer's token file, or a session on
/// this computer may ask; a phone, another computer, a Collab guest or an extension may not.
/// Every other renderer command keeps its own rules.
fn debug_modal_caller_allowed(caller: &crate::security::Principal, body: &Value) -> bool {
    use crate::security::Principal;
    let action = body.pointer("/params/action").and_then(Value::as_str);
    action != Some("showDebugModal")
        || matches!(
            caller,
            Principal::Owner { .. } | Principal::LocalAgent | Principal::Session { .. }
        )
}

/// A session's own token reports hook events for its own session only: what its agent is doing
/// and the card it waits on are that agent's to report.
///
/// CDXC:Security 2026-11-30 WHY:
/// A hook event replaces or clears the chat's stored card, which Autopilot's rules and the chat's own Allow read, so another agent's token could make an `ls` card stand for the `git push` its neighbour was really asking for. A session's hooks and its Native host post with that session's own token; the user's devices and the token file are not limited here.
fn refuse_other_sessions_hook_event(
    caller: &crate::security::Principal,
    body: &Value,
) -> Option<DomainStateError> {
    let crate::security::Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return None;
    };
    let params = body.get("params");
    let named = |key: &str| params.and_then(|p| p.get(key)).and_then(Value::as_str);
    if named("projectId") == Some(project_id.as_str())
        && named("sessionId") == Some(session_id.as_str())
    {
        return None;
    }
    Some(DomainStateError {
        code: "forbidden",
        message: "A session reports only its own agent's activity.".to_string(),
    })
}
