use super::*;

// ---------------------------------------------------------------------------
// /api/selectSessionChatModel
// ---------------------------------------------------------------------------

pub(crate) async fn handle_select_session_chat_model_http(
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
    let is_user_device = caller.is_user_device();
    let project_id = read_trimmed(&params, "projectId");
    let session_id = read_trimmed(&params, "sessionId");
    // A pick sent while a new chat switches agent is queued like a deferred one, so it waits out
    // the switch there (`session_chat_model_selection::hold_for_agent_switch`) instead of reaching
    // the agent being left.
    let defer = params.get("defer").and_then(Value::as_bool) == Some(true)
        || crate::agents::draft_agent_switch_in_progress(&project_id, &session_id);
    // Validate options and enforce user-device gating BEFORE either deferred enqueue or immediate
    // execution so an agent (`Principal::Session`) cannot queue or apply an ACP approval level
    // raise via either `--mode` or `--permissions`, and invalid options fail right away instead of
    // exiting 0 "queued" and failing silently later.
    if !project_id.is_empty() && !session_id.is_empty() {
        let session = match crate::storage::open_gxserver_database(&state.paths)
            .map_err(|error| DomainStateError {
                code: "internalError",
                message: format!("SQLite gxserver state error: {error}"),
            })
            .and_then(|db| {
                let repository =
                    crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
                repository
                    .get_session(&project_id, &session_id)?
                    .ok_or_else(|| DomainStateError {
                        code: "notFound",
                        message: "The session no longer exists.".to_string(),
                    })
            }) {
            Ok(session) => session,
            Err(error) => return domain_error_response(endpoint_path, request_id, error),
        };
        let is_acp = crate::acp::session_is_acp(&session);
        // A Native session's own family (`kiro`), not its chat's transcript family (`acp`).
        let provider = crate::acp::session_acp_family(&session)
            .or_else(|| crate::session_chat_follower::session_chat_agent_for_session(&session))
            .unwrap_or_default();
        let parsed_options =
            match crate::session_chat_model_selection::read_options(&provider, is_acp, &params) {
                Ok(opts) => opts,
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            };
        if is_acp && provider == "codex" {
            let plan = parsed_options.mode.as_deref().and_then(|mode| {
                crate::session_chat_model_selection::native_codex_plan_mode(&provider, true, mode)
            });
            if plan.is_some() || parsed_options.fast_mode.is_some() {
                if let Some(error) =
                    crate::acp::channel::codex_turn_options_refusal(&project_id, &session_id)
                {
                    return domain_error_response(endpoint_path, request_id, error);
                }
            }
        }
        // CDXC:AgentProviders 2026-11-30 WHY: A Kiro agent brings its own trusted tools, hooks and MCP servers (from `~/.kiro/agents` or the project's `.kiro/agents`, which a chat at Auto-edits may write), so picking one can turn off Kiro's asks while the chat still shows the level the user picked. Like a Mode raise, only the user's own devices may pick it (security review of PR #891, finding 5).
        if !is_user_device && is_acp && parsed_options.agent.is_some() {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "forbidden",
                    message: "Only your own devices can pick the agent a chat runs.".to_string(),
                },
            );
        }
        if !is_user_device && is_acp {
            // Plan mode is not an approval level, so it needs no owner.
            if let Some(raw_mode) = parsed_options
                .mode
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter(|mode| {
                    crate::session_chat_model_selection::native_codex_plan_mode(
                        &provider, is_acp, mode,
                    )
                    .is_none()
                })
            {
                let level = match crate::acp::AcpApprovalLevel::parse(raw_mode) {
                    Some(level) => level,
                    None => {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            invalid_params(format!("Unsupported approval level: {raw_mode}")),
                        );
                    }
                };
                if let Err(error) = crate::acp::channel::check_approval_level_change_allowed(
                    state,
                    &project_id,
                    &session_id,
                    level,
                    Some(crate::acp::channel::RAISE_REFUSED),
                )
                .await
                {
                    return domain_error_response(endpoint_path, request_id, error);
                }
            }
        }
        if !is_user_device
            && crate::session_chat_model_selection::mode_needs_owner(
                &provider,
                is_acp,
                parsed_options.mode.as_deref(),
            )
        {
            return domain_error_response(
                endpoint_path,
                request_id,
                crate::session_chat_model_selection::owner_only_mode_error(),
            );
        }
    }
    let result = if defer {
        crate::session_chat_model_selection::enqueue_for_caller(state, &params, is_user_device)
    } else {
        let immediate = select_session_chat_model(state, &params, is_user_device).await;
        if immediate.is_ok() {
            crate::session_chat_model_selection::keep_picked_level(state, &params, is_user_device)
                .await;
        }
        if immediate.is_ok() && !project_id.is_empty() && !session_id.is_empty() {
            // A successful non-deferred pick also clears any earlier failed deferred pick so the
            // session's queue is not left blocked behind it.
            if crate::session_chat_model_selection::clear_failed_selection(
                state,
                &project_id,
                &session_id,
            ) {
                crate::session_chat_queue_runtime::kick_session_chat_queue();
            }
        }
        immediate
    };
    if let Err(error) = &result {
        // A pick the queue is not carrying (`ghostex select-session-chat-model`): the queued ones
        // remember theirs in session_chat_model_selection.rs.
        let (project_id, session_id) = (
            read_trimmed(&params, "projectId"),
            read_trimmed(&params, "sessionId"),
        );
        crate::session_chat_mode_availability::remember_refusal(
            state,
            &project_id,
            &session_id,
            &error.message,
        );
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state,
            &project_id,
            &session_id,
        );
    }
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

fn read_trimmed(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// Why the session's own agent can't take `model`, though its CLI could: Neon Hub keeps to the
/// gateway's models, which the chat's picker already lists alone.
pub(crate) fn other_agents_model_refusal(session: &Value, model: &str) -> Option<String> {
    let agent_id = session["agentId"].as_str().unwrap_or_default();
    (!model.is_empty() && !ghostex_gx_protocol::agent_presets::agent_offers_model(agent_id, model))
        .then(|| {
            format!(
                "Neon Hub runs the models of Neon's AI Gateway, such as {}. Switch this chat to OpenCode to use {model}.",
                ghostex_gx_protocol::agent_presets::NEON_HUB_DEFAULT_MODEL
            )
        })
}

pub(crate) async fn select_session_chat_model(
    state: &AppState,
    params: &Map<String, Value>,
    is_user_device: bool,
) -> Result<Value, DomainStateError> {
    let model = read_trimmed(params, "model");
    let effort = read_trimmed(params, "effort");
    if model.is_empty() && !effort.is_empty() {
        return Err(invalid_params("An effort change requires its model."));
    }
    let target = resolve_session_chat_send_target(state, params, "selectSessionChatModel")?;
    let agent = crate::session_chat_follower::session_chat_agent_for_session(&target.session);
    if let Some(refusal) = other_agents_model_refusal(&target.session, &model) {
        return Err(unsupported_selection(refusal));
    }
    // ACP (Non-CLI) sessions apply approval level and model switches directly over the structured
    // host channel without typing into the PTY, taking effect on the next permission request with
    // no restart and persisting the approval level per session. Checked before agent-name gates so
    // any future ACP adapter works without silent rejection.
    if crate::acp::session_is_acp(&target.session) {
        let acp_agent = crate::acp::session_acp_family(&target.session).or_else(|| agent.clone());
        let options = crate::session_chat_model_selection::read_options(
            acp_agent.as_deref().unwrap_or_default(),
            true,
            params,
        )?;
        let scope = crate::session_chat_model_selection::read_scope(
            acp_agent.as_deref().unwrap_or_default(),
            params,
        )?;
        let session_only = scope == crate::session_chat_model_selection::SCOPE_SESSION;
        if session_only && model.is_empty() {
            return Err(invalid_params(
                "A session-only change needs the model to apply in this session.",
            ));
        }
        if !model.is_empty() || options.is_empty() {
            crate::session_chat_model_selection::validate_selection(
                acp_agent.as_deref().unwrap_or_default(),
                &model,
                &effort,
            )?;
        }
        if let Some(refusal) = crate::session_chat_model_selection::foreign_model_refusal(
            acp_agent.as_deref().unwrap_or_default(),
            &model,
        ) {
            return Err(unsupported_selection(refusal));
        }
        let model_change = !model.is_empty() || !effort.is_empty();
        if model_change
            && crate::presentation::effective_lifecycle_state(&target.session) != "running"
        {
            return Err(session_not_running(
                "Waiting for the session to be running before applying the selection.",
            ));
        }
        if model_change {
            let family = acp_agent.as_deref().unwrap_or_default();
            if crate::acp::local_command::is_local_family(family) {
                crate::acp::family_options::apply_local_pick(
                    &target.project_id,
                    &target.session_id,
                    family,
                    &model,
                    &effort,
                )
                .await?;
            } else {
                crate::acp::channel::set_model(
                    &target.project_id,
                    &target.session_id,
                    family,
                    &model,
                    &effort,
                )
                .await?;
            }
            // Remember the pick as this session's choice and (unless session-only) as the agent's
            // default for new chats and threads, matching Terminal mode.
            if let Err(error) = persist_session_chat_model_resume(
                state,
                &target,
                &model,
                &effort,
                session_only,
                false,
            ) {
                log_picker(
                    LogLevel::Warn,
                    "sessionChatModelResumeCommandUnchanged",
                    json!({
                        "projectId": target.project_id,
                        "sessionId": target.session_id,
                        "model": model,
                        "effort": effort,
                    }),
                    Some(error.message),
                );
            }
            crate::agent_model_pins::record_coordinator_pick(
                &target.session,
                acp_agent.as_deref().unwrap_or_default(),
                &model,
                &effort,
            );
            crate::chief::remember_hand_pick(
                &state.paths,
                &target.project_id,
                &target.session_id,
                acp_agent.as_deref().unwrap_or_default(),
                &model,
                &effort,
            );
        }
        if let Some(kiro_agent) = options.agent.as_deref().filter(|a| !a.is_empty()) {
            crate::acp::channel::set_agent(&target.project_id, &target.session_id, kiro_agent)
                .await?;
        }
        let plan_mode = options.mode.as_deref().and_then(|mode| {
            crate::session_chat_model_selection::native_codex_plan_mode(
                acp_agent.as_deref().unwrap_or_default(),
                true,
                mode,
            )
        });
        if let Some(mode) = options
            .mode
            .as_deref()
            .filter(|m| !m.is_empty() && plan_mode.is_none())
        {
            crate::acp::channel::set_approval_level(
                state,
                &target.project_id,
                &target.session_id,
                mode,
                is_user_device,
            )
            .await?;
        }
        let fast_mode = options
            .fast_mode
            .as_deref()
            .filter(|_| acp_agent.as_deref() == Some("codex"))
            .map(|value| value == "on");
        if plan_mode.is_some() || fast_mode.is_some() {
            crate::acp::channel::set_codex_turn_options(
                &target.project_id,
                &target.session_id,
                plan_mode,
                fast_mode,
            )
            .await?;
        }
        if let Ok(mut cache) = state.session_chat_option_cache.lock() {
            cache.remove(&crate::server::session_observer_key(
                &target.project_id,
                &target.session_id,
            ));
        }
        crate::session_chat_options::schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            agent.as_deref(),
        );
        return Ok(json!({ "ok": true, "model": model, "effort": effort, "scope": scope }));
    }
    if agent.as_deref() == Some("opencode") {
        // A chat's model can be picked before its first message, so the conversation may not exist yet.
        let conversation = crate::session_chat_opencode::chat_conversation(
            state,
            &target.project_id,
            &target.session_id,
            &target.session,
        )?;
        let args = params.clone();
        let result = tokio::task::spawn_blocking(move || {
            crate::session_chat_opencode::ensure_conversation(
                &conversation.id,
                conversation.directory.as_deref(),
            )?;
            crate::session_chat_opencode::select(&conversation.id, &args)
        })
        .await
        .map_err(|_| invalid_params("OpenCode model operation failed."))??;
        // Remembered as this chat's model and, unless picked for this chat only, as the model new
        // OpenCode chats start on (CDXC:AgentProviders 2026-12-05 in session_chat_opencode/controls.rs).
        let picked_model = result["model"].as_str().unwrap_or_default();
        if !picked_model.is_empty() {
            if let Err(error) = persist_session_chat_model_resume(
                state,
                &target,
                picked_model,
                result["effort"].as_str().unwrap_or_default(),
                result["scope"].as_str() == Some("session"),
                false,
            ) {
                log_picker(
                    LogLevel::Warn,
                    "sessionChatModelResumeCommandUnchanged",
                    json!({
                        "projectId": target.project_id,
                        "sessionId": target.session_id,
                        "model": picked_model,
                    }),
                    Some(error.message),
                );
            }
        }
        crate::session_chat_options::schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            Some("opencode"),
        );
        return Ok(result);
    }
    // OMP shares Pi's transcript family; its commands and footer are its own.
    let agent = match agent.as_deref() {
        Some("pi") => crate::session_chat_composer::session_chat_composer_agent_id(&target.session)
            .filter(|display| display == "omp")
            .or(agent),
        // Kiro and fx share the host's `acp` mirror; a Native host applies their picks.
        Some("acp") => {
            crate::session_chat_composer::session_chat_composer_agent_id(&target.session)
                .filter(|display| matches!(display.as_str(), "kiro" | "fx"))
                .or(agent)
        }
        _ => agent,
    };
    if !matches!(
        agent.as_deref(),
        Some(
            "codex"
                | "claude"
                | "cursor"
                | "grok"
                | "antigravity"
                | "hermes"
                | "pi"
                | "omp"
                | "empryo"
                | "dsh"
                | "kiro"
                | "fx"
                | "command-code"
        )
    ) {
        return Err(DomainStateError {
            code: "unsupportedAgent",
            message: "This agent does not support the quick model picker.".to_string(),
        });
    }
    let options = crate::session_chat_model_selection::read_options(
        agent.as_deref().unwrap_or_default(),
        false,
        params,
    )?;
    // Checked where the pick is applied too: a queued pick carries who asked for its mode.
    if !is_user_device
        && crate::session_chat_model_selection::mode_needs_owner(
            agent.as_deref().unwrap_or_default(),
            false,
            options.mode.as_deref(),
        )
    {
        return Err(crate::session_chat_model_selection::owner_only_mode_error());
    }
    let scope = crate::session_chat_model_selection::read_scope(
        agent.as_deref().unwrap_or_default(),
        params,
    )?;
    let session_only = scope == crate::session_chat_model_selection::SCOPE_SESSION;
    if session_only && model.is_empty() {
        return Err(invalid_params(
            "A session-only change needs the model to apply in this session.",
        ));
    }
    if !model.is_empty() || options.is_empty() {
        crate::session_chat_model_selection::validate_selection(
            agent.as_deref().unwrap_or_default(),
            &model,
            &effort,
        )?;
    }
    if let Some(refusal) = crate::session_chat_model_selection::foreign_model_refusal(
        agent.as_deref().unwrap_or_default(),
        &model,
    ) {
        return Err(unsupported_selection(refusal));
    }
    if !model.is_empty() && agent.as_deref() == Some("codex") && effort_row_label(&effort).is_none()
    {
        return Err(invalid_params(format!("Unknown Codex effort {effort}.")));
    }
    if crate::presentation::effective_lifecycle_state(&target.session) != "running" {
        return Err(session_not_running(
            "Waiting for the session to be running before applying the selection.",
        ));
    }
    let Some(_guard) = PickInFlightGuard::claim(&target.project_id, &target.session_id) else {
        return Err(agent_busy(
            "A model change is already running for this session.",
        ));
    };
    // Reads the profile's session store and config, so it stays off the async workers.
    let hermes_provider = if agent.as_deref() == Some("hermes") {
        let (session, model) = (target.session.clone(), model.clone());
        tokio::task::spawn_blocking(move || {
            crate::session_chat_hermes_status::hermes_switch_provider(&session, &model)
        })
        .await
        .ok()
        .flatten()
    } else {
        None
    };
    let job_id = register_job(CodexPickerPlan {
        provider: agent.clone().unwrap_or_default(),
        model: model.clone(),
        effort: effort.clone(),
        options,
        session_only,
        claude_statusline: crate::server::read_runtime_text(&target.session, "agentSessionId")
            .map(|id| (state.paths.app_state_dir.join("agent-hooks"), id)),
        claude_started_at: crate::server::read_runtime_text(
            &target.session,
            "sessionChatClaudeStartedAt",
        )
        .and_then(|started| chrono::DateTime::parse_from_rfc3339(&started).ok())
        .map(std::time::SystemTime::from),
        hermes_provider,
        empryo_session_log: empryo_picker::plan_session_log(
            state,
            agent.as_deref(),
            &target.session,
        ),
        commandcode_transcript: provider_model_picker::commandcode_picker::plan_transcript(
            agent.as_deref(),
            &target.session,
        ),
        agent_working: crate::session_chat_model_selection::agent_turn_running(
            &target.session,
            &chrono::Utc::now().to_rfc3339(),
        ),
    });
    let send = execute_session_chat_send(
        &target.project_id,
        &target.session_id,
        &target.zmx_name,
        "session-chat-model-picker",
        vec![if agent.as_deref() == Some("claude") {
            SessionChatSendStep::DriveClaudeModelPicker { job_id }
        } else if agent.as_deref() == Some("codex") {
            SessionChatSendStep::DriveCodexModelPicker { job_id }
        } else {
            SessionChatSendStep::DriveProviderModelPicker { job_id }
        }],
    )
    .await;
    let job_result = take_job_result(job_id);
    let default_kept = match (send, job_result) {
        (_, Some((Err(error), _))) => return Err(error),
        (Err(error), _) => {
            return Err(DomainStateError {
                code: TERMINAL_UNREACHABLE_CODE,
                message: format!("{} The model was not changed.", error.message),
            });
        }
        (Ok(()), None) => {
            return Err(agent_busy(
                "The session's terminal queue dropped the model change before it ran.",
            ));
        }
        (Ok(()), Some((Ok(()), default_kept))) => default_kept,
    };
    let effective_session_only = session_only || default_kept;
    let effective_scope = if effective_session_only {
        crate::session_chat_model_selection::SCOPE_SESSION
    } else {
        scope.as_str()
    };
    // Publish the completed selection promptly and recheck slower footer repaints.
    crate::session_chat_options::schedule_session_chat_option_redetect(
        state,
        &target.project_id,
        &target.session_id,
        agent.as_deref(),
    );
    // CDXC:SessionChat 2026-09-18 DECISION:
    // User: every pick rewrites the session's saved resume command, so waking a slept pane comes
    // back on the model that is running rather than the one it was launched with. Without this a
    // session-only pick would silently mean "until this pane sleeps", and a default-changing pick
    // on a session launched with --model/--effort would snap back to its launch flags.
    // SEE-ALSO: server/src/agents/session_command.rs with_agent_model_options, server/src/agents/launch_plan.rs.
    if let Err(error) = persist_session_chat_model_resume(
        state,
        &target,
        &model,
        &effort,
        effective_session_only,
        default_kept,
    ) {
        log_picker(
            LogLevel::Warn,
            "sessionChatModelResumeCommandUnchanged",
            json!({
                "projectId": target.project_id,
                "sessionId": target.session_id,
                "model": model,
                "effort": effort,
            }),
            Some(error.message),
        );
    }
    // CDXC:Coordinators 2026-11-18 SEE-ALSO: `coordinator_choice` in agent_model_pins.rs (the
    // user's decision): a coordinator's pick, session-only or not, is what its agent's next
    // coordinator starts on.
    if !model.is_empty() || !effort.is_empty() {
        crate::agent_model_pins::record_coordinator_pick(
            &target.session,
            agent.as_deref().unwrap_or_default(),
            &model,
            &effort,
        );
        // Chief of Staff keeps the user's pick for its next chats (CDXC:Chief 2026-11-21 in
        // chief/model.rs).
        crate::chief::remember_hand_pick(
            &state.paths,
            &target.project_id,
            &target.session_id,
            agent.as_deref().unwrap_or_default(),
            &model,
            &effort,
        );
    }
    log_picker(
        LogLevel::Info,
        "sessionChatCodexModelPicked",
        json!({
            "projectId": target.project_id,
            "sessionId": target.session_id,
            "model": model,
            "effort": effort,
            "scope": effective_scope,
            "defaultKept": default_kept,
        }),
        None,
    );
    if default_kept {
        return Ok(json!({
            "ok": true,
            "model": model,
            "effort": effort,
            "scope": effective_scope,
            "defaultKept": true,
            "notice": codex_default_kept_notice(&effort),
        }));
    }
    Ok(json!({ "ok": true, "model": model, "effort": effort, "scope": effective_scope }))
}
