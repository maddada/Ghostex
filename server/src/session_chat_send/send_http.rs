use super::*;

/*
CDXC:SessionChat 2026-07-31:
Send-side endpoints. Every write goes through the per-session async send
queue in session_chat_send/queue.rs (upstream chat spec §7 pacing: clear burst → bracketed-paste
body → separate delayed Enter; answer keystroke groups 1000ms apart), so the
HTTP handlers only validate, build steps, enqueue, and return — they never
hold the connection across the pacing delays.
*/
pub(crate) struct SessionChatSendTarget {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) zmx_name: String,
    pub(crate) session: Value,
}

pub(crate) fn resolve_session_chat_send_target(
    state: &AppState,
    params: &Map<String, Value>,
    operation: &str,
) -> std::result::Result<SessionChatSendTarget, DomainStateError> {
    let project_id = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if project_id.is_empty() || session_id.is_empty() {
        return Err(DomainStateError {
            code: "invalidParams",
            message: format!("{operation} requires projectId and sessionId."),
        });
    }
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    // Nothing is typed into a chat the user deleted, whoever asks, but the stop of its turn.
    if operation != "interruptSessionChat"
        && crate::session_delete::is_deleted(&project_id, &session_id)
    {
        return Err(crate::session_delete::gone());
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(&project_id, &session_id)?
        .ok_or_else(|| DomainStateError {
            code: "notFound",
            message: "The session no longer exists.".to_string(),
        })?;
    let zmx_name = crate::zmx::provider_zmx_session_name(&session)?;
    Ok(SessionChatSendTarget {
        project_id,
        session_id,
        zmx_name,
        session,
    })
}

/// Metadata returned when a send to a retired/handed-off target was transparently routed to its
/// verified open successor (GitHub #1604).
#[derive(Clone, Debug)]
pub(crate) struct SendRouteInfo {
    pub from_ref: String,
    pub to_ref: String,
    pub reason: String,
    pub handoff_id: Option<String>,
    pub role_address: Option<String>,
}

/// Checks whether a chat send targets a retired/handed-off owner and either rewrites the body
/// to the verified local successor BEFORE `send_once` (preserving `sendRequestId` duplicate
/// protection), returns a structured cross-computer redirect error, or refuses waking a closed
/// retired copy. Direct interactive user composer typing into a still-open backup chat is left
/// untouched unless the target is closed (`stopped`).
pub(crate) fn resolve_handoff_send_body(
    state: &AppState,
    body: &Value,
    is_interactive_user_composer: bool,
) -> Result<(Value, Option<SendRouteInfo>), DomainStateError> {
    let Some(params) = body.get("params").and_then(Value::as_object) else {
        return Ok((body.clone(), None));
    };
    if params
        .get("key")
        .and_then(Value::as_str)
        .is_some_and(|v| !v.is_empty())
        || params.get("allowWakeRetired").and_then(Value::as_bool) == Some(true)
    {
        return Ok((body.clone(), None));
    }
    let (Some(project_id), Some(session_id)) = (
        params
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        params
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) else {
        return Ok((body.clone(), None));
    };
    let db = open_gxserver_database(&state.paths)
        .map_err(|_| DomainStateError::corrupt_state("Could not check the message destination."))?;
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    let key = (project_id.to_string(), session_id.to_string());
    let retired = crate::coordinators::is_session_retired_owner(&db, &key);
    if !retired {
        return Ok((body.clone(), None));
    }
    // CDXC:SessionChat 2027-01-01 WHY:
    // The send ledger is per session. A phone sends a message whose answer it never got again under
    // the same id, hours later when the computer was away. With the chat handed off in between, the
    // successor's ledger did not know the id, and the message was delivered there a second time.
    let taken_before_the_handoff = params
        .get(crate::session_chat_send_requests::SEND_REQUEST_ID_PARAM)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .is_some_and(|id| {
            let key =
                crate::session_chat_send_requests::SendRequestKey::new(project_id, session_id, id);
            crate::session_chat_send_requests::was_attempted(&state.paths, &key)
        });
    if taken_before_the_handoff {
        return Ok((body.clone(), None));
    }
    let target_lifecycle = repository
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .map(|s| crate::presentation::effective_lifecycle_state(&s).to_string())
        .unwrap_or_else(|| "missing".to_string());
    if is_interactive_user_composer && target_lifecycle == "running" {
        return Ok((body.clone(), None));
    }
    if let Some(succ) =
        crate::coordinators::resolve_verified_successor(&db, &repository, server_id, &key)
    {
        let from_ref = crate::ids::create_global_session_ref(server_id, &key.0, &key.1);
        if !succ.same_server {
            return Err(DomainStateError {
                code: "roleRedirected",
                message: format!(
                    "Target {from_ref} handed off to {} ({}). Retry with the same sendRequestId against {}.",
                    succ.global_ref, succ.reason, succ.global_ref
                ),
            });
        }
        let mut rewritten = body.clone();
        if let Some(p) = rewritten.get_mut("params").and_then(Value::as_object_mut) {
            p.insert("projectId".into(), json!(succ.project_id));
            p.insert("sessionId".into(), json!(succ.session_id));
            if p.contains_key("globalRef") {
                p.insert("globalRef".into(), json!(succ.global_ref));
            }
        }
        return Ok((
            rewritten,
            Some(SendRouteInfo {
                from_ref,
                to_ref: succ.global_ref,
                reason: succ.reason,
                handoff_id: succ.handoff_id,
                role_address: succ.role_address,
            }),
        ));
    }
    Err(DomainStateError {
        code: "targetRetired",
        message: "No verified successor is available. Check the handoff before sending again."
            .into(),
    })
}

/// The key a message went under that was sent to this chat after it was handed off, and so to its
/// successor. `None` for one the successor never had.
pub(crate) fn taken_by_successor(
    state: &AppState,
    asked: &crate::session_chat_send_requests::SendRequestKey,
) -> Option<crate::session_chat_send_requests::SendRequestKey> {
    let body = json!({ "params": { "projectId": asked.project_id, "sessionId": asked.session_id,
        "sendRequestId": asked.send_request_id } });
    let (body, route) = resolve_handoff_send_body(state, &body, false).ok()?;
    route?;
    let named = |name: &str| body["params"][name].as_str().unwrap_or_default();
    let key = crate::session_chat_send_requests::SendRequestKey::new(
        named("projectId"),
        named("sessionId"),
        &asked.send_request_id,
    );
    crate::session_chat_send_requests::was_attempted(&state.paths, &key).then_some(key)
}

/// Stamps `routedFrom` / `routedTo` / `handoffId` / `roleAddress` onto a successful send JSON
/// response when the message was transparently forwarded to a verified successor.
#[crate::one_copy]
pub(crate) async fn attach_send_route_info(
    mut routed: RoutedResponse,
    route: Option<SendRouteInfo>,
) -> RoutedResponse {
    let Some(route) = route else {
        return routed;
    };
    if !routed.response.status().is_success() {
        return routed;
    }
    let (mut parts, body) = routed.response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 16 * 1024 * 1024).await else {
        return RoutedResponse {
            endpoint_path: routed.endpoint_path,
            response: axum::http::Response::from_parts(parts, axum::body::Body::empty()),
        };
    };
    let Ok(mut payload) = serde_json::from_slice::<Value>(&bytes) else {
        routed.response = axum::http::Response::from_parts(parts, axum::body::Body::from(bytes));
        return routed;
    };
    if let Some(result) = payload.get_mut("result").and_then(Value::as_object_mut) {
        result.insert("routedFrom".into(), json!(route.from_ref));
        result.insert("routedTo".into(), json!(route.to_ref));
        result.insert("routeReason".into(), json!(route.reason));
        if let Some(hid) = route.handoff_id {
            result.insert("handoffId".into(), json!(hid));
        }
        if let Some(addr) = route.role_address {
            result.insert("roleAddress".into(), json!(addr));
        }
    }
    let next = serde_json::to_vec(&payload).unwrap_or_else(|_| bytes.to_vec());
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    routed.response = axum::http::Response::from_parts(parts, axum::body::Body::from(next));
    routed
}

/// Every chat send, including gxserver's own (coordinator reports), passes the send ledger, so a
/// repeated `sendRequestId` answers with the first attempt's result instead of typing again.
#[crate::one_copy]
pub(crate) async fn handle_send_session_chat_message_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let (body, route_info) = match resolve_handoff_send_body(state, body, false) {
        Ok(pair) => pair,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let routed = crate::session_chat_send_requests::send_once(
        state,
        endpoint_path,
        request_id,
        &body,
        |state, endpoint_path, request_id, body| async move {
            send_session_chat_message_attempt(&state, endpoint_path, request_id, &body, NOT_RAISING)
                .await
        },
    )
    .await;
    attach_send_route_info(routed, route_info).await
}

/// For a message gxserver sends itself: it never raises what the chat may do without asking.
pub(super) const NOT_RAISING: Option<&str> = Some(crate::acp::channel::RAISE_REFUSED);

/// `raise_refusal`: what the sender hears when the Shift+Tab key would raise what the chat may do
/// without asking; `None` for one that may.
#[crate::one_copy]
pub(super) async fn send_session_chat_message_attempt(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    raise_refusal: Option<&str>,
) -> RoutedResponse {
    // A `/compact` Ghostex sends names why (chat_compactions.rs).
    let cause = body
        .get("params")
        .and_then(Value::as_object)
        .and_then(crate::chat_compactions::cause_param);
    crate::chat_compactions::with_cause(
        cause,
        Box::pin(send_message_attempt(
            state,
            endpoint_path,
            request_id,
            body,
            raise_refusal,
        )),
    )
    .await
}

/// The answer to a message whose chat is on another computer now (joined_chat/moved_away.rs).
pub(crate) fn passed_on_response(
    endpoint_path: String,
    request_id: String,
    passed: Result<Value, DomainStateError>,
) -> RoutedResponse {
    match passed {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

#[crate::one_copy]
async fn send_message_attempt(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    raise_refusal: Option<&str>,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    if let Some(passed) =
        crate::joined_chat::moved_away::pass_on(state, "/api/sendSessionChatMessage", &params).await
    {
        return passed_on_response(endpoint_path, request_id, passed);
    }
    if let Some(passed) = crate::server::draft_move_messages::pass_on(state, &params, false).await {
        return passed_on_response(endpoint_path, request_id, passed);
    }
    let target = match resolve_session_chat_send_target(state, &params, "sendSessionChatMessage") {
        Ok(target) => target,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // A new coordinator's first message waiting for Start goes first (session_chat_first_message.rs).
    if params.get("key").is_none() {
        crate::session_chat_first_message::before_send(
            state,
            &target.project_id,
            &target.session_id,
            &text,
            params
                .get("imagePaths")
                .and_then(Value::as_array)
                .is_some_and(|paths| !paths.is_empty()),
        )
        .await;
    }
    /*
    Raw-key mode: `key` carries a keystroke that has no text form (Claude
    Code's Shift+Tab permission-mode cycle or Codex's shifted effort arrows).
    It is mutually exclusive with a message body — the key writes one verbatim
    burst with none of the message pacing (no clear, no paste framing, no
    delayed Enter).
    */
    if let Some(key) = params.get("key").and_then(Value::as_str) {
        if !text.trim().is_empty() || params.get("imagePaths").is_some() {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message:
                        "sendSessionChatMessage key cannot be combined with text or imagePaths."
                            .to_string(),
                },
            );
        }
        // Serialize raw key sends (Escape / Shift+Tab) with any in-flight Terminal <-> Native
        // switch and re-read `target` under the lock so `session_is_acp` never races a mode flip.
        let switch_lock =
            crate::acp::channel::session_switch_lock(&target.project_id, &target.session_id);
        let _switch_guard = match tokio::time::timeout(
            std::time::Duration::from_secs(5),
            switch_lock.lock_owned(),
        )
        .await
        {
            Ok(guard) => guard,
            Err(_) => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "dependencyUnavailable",
                        message: "This chat is switching between Terminal and Native mode. Try again in a moment.".to_string(),
                    },
                );
            }
        };
        let target =
            match resolve_session_chat_send_target(state, &params, "sendSessionChatMessage") {
                Ok(fresh) => fresh,
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            };
        // An ACP session does not run an interactive TUI in its PTY, so raw keystrokes cannot be
        // typed into zmx; route supported keys through the structured ACP channel instead.
        let live_acp_key_channel =
            crate::acp::channel::live(&target.project_id, &target.session_id, "abort");
        if crate::acp::session_is_acp(&target.session) || live_acp_key_channel.is_some() {
            if !crate::acp::session_is_acp(&target.session) {
                if let Some(channel) = live_acp_key_channel.as_ref() {
                    crate::acp::channel::reconcile_live_host_mode_locked(
                        state,
                        &target.project_id,
                        &target.session_id,
                        &channel.agent,
                        "send_key",
                    )
                    .await;
                }
            }
            return match key {
                "escape" => {
                    let antigravity_was_active = antigravity_turn_active(&target.session);
                    // Record the user interrupt BEFORE awaiting ACP abort so any idle/stop event
                    // posted while the driver unwinds never races ahead and enters `attention`.
                    record_session_chat_interrupt(state, &target, &request_id);
                    match crate::acp::channel::abort(&target.project_id, &target.session_id).await {
                        Ok(()) => {
                            if antigravity_was_active {
                                record_antigravity_user_interrupt(state, &target);
                            }
                            routed_json(
                                Some(endpoint_path),
                                StatusCode::OK,
                                rpc_success(request_id, json!({ "queued": true, "textBytes": 0 })),
                            )
                        }
                        Err(error) => {
                            if let Some(host_exited) =
                                settle_dead_acp_host_on_abort(state, &target, antigravity_was_active)
                                    .await
                            {
                                routed_json(
                                    Some(endpoint_path),
                                    StatusCode::OK,
                                    rpc_success(
                                        request_id,
                                        json!({ "queued": true, "textBytes": 0, "hostExited": host_exited }),
                                    ),
                                )
                            } else {
                                domain_error_response(endpoint_path, request_id, error)
                            }
                        }
                    }
                }
                "shift-tab" => {
                    match crate::acp::channel::cycle_mode(
                        state,
                        &target.project_id,
                        &target.session_id,
                        raise_refusal,
                    )
                    .await
                    {
                        Ok(_) => {
                            if let Ok(mut cache) = state.session_chat_option_cache.lock() {
                                cache.remove(&crate::server::session_observer_key(
                                    &target.project_id,
                                    &target.session_id,
                                ));
                            }
                            let agent =
                                crate::session_chat_follower::session_chat_display_agent_for_session(
                                    &target.session,
                                );
                            schedule_session_chat_option_redetect(
                                state,
                                &target.project_id,
                                &target.session_id,
                                agent.as_deref(),
                            );
                            routed_json(
                                Some(endpoint_path),
                                StatusCode::OK,
                                rpc_success(request_id, json!({ "queued": true, "textBytes": 0 })),
                            )
                        }
                        Err(error) => domain_error_response(endpoint_path, request_id, error),
                    }
                }
                _ => domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidParams",
                        message: format!(
                            "This chat has no terminal to press \"{key}\" in. Use the buttons in the chat instead."
                        ),
                    },
                ),
            };
        }
        let steps = if key == "escape" {
            let requested_at = Instant::now();
            let session = target.session.clone();
            let transcript =
                tokio::task::spawn_blocking(move || QueuedPromptTranscriptMark::sample(&session))
                    .await
                    .ok()
                    .flatten();
            let agent = session_chat_agent_for_session(&target.session);
            let mut steps = vec![SessionChatSendStep::GuardQueuedPromptEscape {
                requested_at,
                agent: agent.clone(),
                transcript,
            }];
            steps.extend(session_chat_interrupt_escape_steps(agent.as_deref()));
            if crate::agents::identity::normalize_agent_id(agent.as_deref()).as_deref()
                == Some("antigravity")
            {
                steps.push(SessionChatSendStep::SubmitAntigravityPoppedQueue);
            }
            Some(steps)
        } else {
            crate::session_chat_send::build_session_chat_key_steps(key)
        };
        let Some(steps) = steps else {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: format!("sendSessionChatMessage does not know the key \"{key}\"."),
                },
            );
        };
        // CDXC:AgentScreenDetection 2026-10-17 WHY: the Mode row cycles Cursor with Shift+Tab, which
        // on Cursor's command approval is "Run Everything" and would turn approvals off for the
        // whole session, so a mode step waits until the approval is answered.
        if key == "shift-tab"
            && session_chat_agent_for_session(&target.session).as_deref() == Some("cursor")
            && capture_session_terminal_text(&target.zmx_name)
                .await
                .is_some_and(|screen| {
                    crate::session_chat_cursor_decision::cursor_decision_visible(&screen)
                })
        {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "sessionInputFailed",
                    message: "Cursor is waiting for an answer in the terminal; answer it before changing the mode.".to_string(),
                },
            );
        }
        if key == "escape" {
            record_session_chat_interrupt(state, &target, &request_id);
        }
        if let Err(error) = crate::session_chat_send::execute_session_chat_send(
            &target.project_id,
            &target.session_id,
            &target.zmx_name,
            "session-chat-key",
            steps,
        )
        .await
        {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "sessionInputFailed",
                    message: error.message,
                },
            );
        }
        /*
        Raw option keys repaint the footer just like `/model` and `/effort`:
        Shift+Tab changes Claude's permission mode, while shifted arrows change
        Codex effort. Re-read after delivery so the pill confirms the value
        promptly instead of waiting for the idle probe.
        */
        let agent =
            crate::session_chat_follower::session_chat_display_agent_for_session(&target.session);
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            agent.as_deref(),
        );
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, json!({ "queued": true, "textBytes": 0 })),
        );
    }
    let image_paths: Vec<String> = params
        .get("imagePaths")
        .and_then(Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if text.trim().is_empty() && image_paths.is_empty() {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "invalidParams",
                message: "sendSessionChatMessage requires text or imagePaths.".to_string(),
            },
        );
    }
    // CDXC:ChatImport 2026-12-05: an imported chat whose agent history is gone continues when you
    // send in it: this first message hands it over to a fresh conversation of its own agent, the
    // handover's lead-in going before your words (chat_import/continued.rs). Every other send
    // passes straight through.
    let begun = if crate::chat_import::continued::may_begin(&target.session) {
        crate::chat_import::continued::begin(state, &target.project_id, &target.session_id)
    } else {
        Ok(None)
    };
    let (params, target, text) = match begun {
        Ok(None) => (params, target, text),
        Ok(Some(lead_in)) => {
            let mut params = params;
            // A composer's send names the draft it came from, and the draft holds only what
            // the user wrote, so it is checked and used up against those words here, before
            // the handover goes in front of them.
            match crate::session_chat_draft_versions::parse(&params) {
                Ok(None) => {}
                Ok(Some(version)) => {
                    let checked = crate::storage::open_gxserver_database(&state.paths)
                        .map_err(|error| DomainStateError::bad_request(error.to_string()))
                        .and_then(|db| {
                            crate::session_chat_draft_versions::require_saved(
                                &db,
                                &target.project_id,
                                &target.session_id,
                                &text,
                                &version,
                            )?;
                            crate::session_chat_draft_versions::consume(
                                &db,
                                &target.project_id,
                                &target.session_id,
                                &version,
                            )
                        });
                    if let Err(error) = checked {
                        return domain_error_response(endpoint_path, request_id, error);
                    }
                    params.remove("draftVersion");
                }
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            }
            let text = format!("{lead_in}{text}");
            params.insert("text".to_string(), json!(text));
            match resolve_session_chat_send_target(state, &params, "sendSessionChatMessage") {
                Ok(target) => (params, target, text),
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            }
        }
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let rewind_failure_gen_at_entry = crate::session_chat_rewind::native::late_failure_generation(
        &target.project_id,
        &target.session_id,
    );
    let rewinding_at_entry =
        crate::session_chat_rewind::rewind_in_flight(&target.project_id, &target.session_id);
    if !rewinding_at_entry {
        crate::session_chat_rewind::native::clear_late_failure(
            &target.project_id,
            &target.session_id,
        );
    }
    if (crate::acp::session_is_acp(&target.session)
        || crate::acp::channel::live(&target.project_id, &target.session_id, "send").is_some())
        && !image_paths.is_empty()
    {
        if let Err(error) = crate::acp::validate_acp_image_paths(&state.paths, &image_paths) {
            return domain_error_response(endpoint_path, request_id, error);
        }
    }
    if text.len() > crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "invalidParams",
                // CDXC:Notices 2026-11-06: plain words for the toast (Q1410), not the endpoint name and byte limit.
                message: "This message is too long to send at once. Split it into smaller parts, or attach it as a file.".to_string(),
            },
        );
    }
    let draft_version = match crate::session_chat_draft_versions::parse(&params) {
        Ok(version) => version,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // Interrupt and send (chat Ctrl+Enter): stop the agent's running turn and send this message
    // now. A draft or a waking session has no turn to stop, so the paths below that start one
    // ignore it.
    let interrupt = params.get("interrupt").and_then(Value::as_bool) == Some(true);
    // CDXC:SessionChat 2026-09-09 DECISION:
    // User: sending in a new chat is immediate, but delivery waits for the agent's input box. A durable queue receipt lets both apps clear the composer while startup continues.
    // A draft whose Run on row picked a box has no agent to wait for: its first message starts the
    // box (agents/draft_run_location.rs), so it takes the direct send below.
    if crate::agents::session_is_draft(&target.session)
        && crate::agentbox::pending_session_agentbox(&target.session).is_none()
    {
        let queued = crate::session_chat_send_wake::queue_startup_send(
            state,
            endpoint_path,
            request_id,
            &params,
            &target,
            &text,
        );
        if queued.response.status().is_success() {
            crate::session_chat_send_wake::start_draft_agent_if_missing(state, &target);
        }
        return queued;
    }
    // The chat sleeps while its account's sign-in is judged, and a Claude started now would hold that
    // up (accounts/long_token/night_cover.rs).
    if crate::accounts::long_token::night_cover::checks_chat(&target.project_id, &target.session_id)
    {
        return crate::session_chat_send_wake::queue_startup_send_with_reason(
            state,
            endpoint_path,
            request_id,
            &params,
            &target,
            &text,
            Some("accountRecovery"),
        );
    }
    // A sleeping chat whose saved account was removed from Ghostex and has no other usable saved
    // account cannot wake until the user clicks "Use this computer's login" or switches accounts
    // (CDXC:AgentProviders 2026-12-30, Q3646). Hold the message cleanly instead of failing wake.
    if !interrupt
        && crate::presentation::effective_lifecycle_state(&target.session) == "sleeping"
        && crate::accounts::removed_account::blocks_without_replacement_for_state(
            state,
            &target.session,
        )
    {
        return crate::session_chat_send_wake::queue_startup_send_with_reason(
            state,
            endpoint_path,
            request_id,
            &params,
            &target,
            &text,
            Some("accountRecovery"),
        );
    }
    let waits_for_account =
        !interrupt && crate::accounts::limit_hold::hold_sent(state, &target.session, &text).await;
    // A message never reaches the agent ahead of the model change the user picked before it
    // (2026-09-27 decision in session_chat_model_selection_alert.rs): it waits behind the change in
    // the queue, which applies the change first. A sleeping session keeps the wake path, which
    // queues behind it too.
    if crate::presentation::effective_lifecycle_state(&target.session) == "running" {
        let pending = crate::session_chat_model_selection::read_pending_for_state(
            state,
            &target.project_id,
            &target.session_id,
        );
        let pending = match pending {
            Some(failed) if failed.can_confirm_from_codex(&target.session) => {
                crate::session_chat_codex_picker::confirm_failed_pick(state, &target, &failed)
                    .await;
                // Another device may have picked again while the terminal was being read.
                crate::session_chat_model_selection::read_pending_for_state(
                    state,
                    &target.project_id,
                    &target.session_id,
                )
            }
            other => other,
        };
        if let Some(pending) = pending {
            // A failed change holds nothing: the message goes on the model the agent runs now
            // (CDXC:SessionChat 2026-12-15 in session_chat_model_selection_alert.rs). An
            // options/mode-only failure has no red dot to keep, so it is cleared.
            if pending.state == "failed" {
                if pending.model.is_empty() && pending.effort.is_empty() {
                    crate::session_chat_model_selection::clear_failed_selection(
                        state,
                        &target.project_id,
                        &target.session_id,
                    );
                }
            } else {
                return crate::session_chat_send_wake::queue_startup_send(
                    state,
                    endpoint_path,
                    request_id,
                    &params,
                    &target,
                    &text,
                );
            }
        }
    }
    /*
    CDXC:SessionChat 2026-11-07 WHY: GitHub #479 follow-up: a message sent while Claude's
    question was open waited six seconds for an input box the question keeps off screen, then
    was queued anyway. When the screen shows the question picker the message is queued at once;
    the queue holds it as "Answer the agent’s question first." and sends it once the
    question is answered. Interrupt and send keeps its direct path: stopping the turn is what it
    asks for.

    CDXC:SessionChat 2026-12-10 DECISION:
    GitHub #1535 (@cagatay-io, user pick `fix-now-all` on Q1080): deliveries (thread reports,
    system notes, chat sends) landing on an open permission prompt caused phantom "User rejected
    tool use" cancellations (especially on Claude Code 2.1.339 where text typed at a permission
    prompt rejects the tool call, and in Native/ACP sessions which skip terminal screen checks).
    Hold every non-interrupt delivery while either a permission approval or a question waits on
    the user, across CLI and Native (ACP) sessions alike.
    */
    if !interrupt && crate::presentation::effective_lifecycle_state(&target.session) == "running" {
        // After a safety check stop the user's own message is their answer to the card
        // (model_switch_question/take_back.rs), so it doesn't wait for one.
        let answers_card = draft_version.is_some()
            && crate::model_switch_question::open_card(&target.session).is_some();
        let prompt_open = if answers_card {
            None
        } else {
            session_prompt_open(state, &target).await
        };
        if let Some(reason) = prompt_open {
            crate::session_chat_send_diagnostics::record_send_recovery(
                state,
                "sessionChatSendHeldForQuestion",
                &target.project_id,
                &target.session_id,
                reason,
                &[],
            );
            return crate::session_chat_send_wake::queue_startup_send_with_reason(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                Some("waitingForAnswer"),
            );
        }
        // CDXC:AgentProviders 2026-12-12 DECISION (Q3 `hold-switch-replay`):
        // Hold deliveries when a session is already signed out or in login/account recovery
        // instead of firing into a dead auth token (which wiped the sign-in card and flashed
        // "Thinking..." on every incoming message during the 66-minute Codex blackout).
        // Wake account recovery immediately so it self-heals or shows the card, then replays.
        let recovery_status = target
            .session
            .pointer("/runtimeSettings/accountRecovery/status")
            .and_then(Value::as_str);
        let recovery_trigger = target
            .session
            .pointer("/runtimeSettings/accountRecovery/trigger")
            .and_then(Value::as_str);
        let switch_phase = target
            .session
            .pointer("/runtimeSettings/accountSwitch/phase")
            .and_then(Value::as_str);
        let sign_in_blocked = crate::session_chat_options::cached_session_chat_terminal_notice(
            state,
            &target.project_id,
            &target.session_id,
        )
        .is_some_and(|notice| notice.sign_in_error() || notice.account_removed_blocking())
            || matches!(switch_phase, Some("switching" | "resuming"))
            || recovery_status == Some("retrying")
            || (recovery_trigger == Some("loginExpired")
                && matches!(
                    recovery_status,
                    Some("waiting" | "retrying" | "needsAttention")
                ));
        // CDXC:AgentProviders 2026-12-15 WHY: GitHub #1629: `/login` typed into a signed-out chat
        // waited behind the sign-in with every other message, so the one thing that fixes the chat
        // never reached Claude. A Terminal-based Claude signs in from it, the card's own Sign in;
        // a Native chat can't run it, so it is refused with what to press instead of held.
        let login_command = text.trim().eq_ignore_ascii_case("/login")
            && crate::agents::identity::normalize_agent_id(
                target
                    .session
                    .pointer("/runtimeSettings/agentName")
                    .and_then(Value::as_str),
            )
            .as_deref()
                == Some("claude");
        if sign_in_blocked && login_command && crate::acp::session_is_acp(&target.session) {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidState",
                    message: "To sign in, press the sign-in button on the card above the chat box."
                        .to_string(),
                },
            );
        }
        if sign_in_blocked && !login_command {
            state
                .accounts
                .recovery
                .wake(&target.project_id, &target.session_id);
            return crate::session_chat_send_wake::queue_startup_send_with_reason(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                Some("accountRecovery"),
            );
        }
        // A chat at its usage limit: the message waits for an account (limit_hold.rs).
        if waits_for_account {
            return crate::session_chat_send_wake::queue_startup_send_with_reason(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                Some(crate::accounts::limit_hold::QUEUED_REASON),
            );
        }
        // Keep FIFO order when earlier sent messages are still draining from the queue (for
        // example, right after a pending model change failed and released waiting messages).
        let waiting = crate::storage::open_gxserver_database(&state.paths)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))
            .and_then(|db| {
                use crate::session_chat_queue_agents::agent_message;
                let (project, session) = (&target.project_id, &target.session_id);
                let queue = crate::session_chat_queue::read_snapshot(&db, project, session)?;
                let sender = agent_message(&db, project, session, &text).map(|(sender, _)| sender);
                let mut startup = false;
                for prompt in &queue.queue {
                    if prompt.paused || !matches!(prompt.state.as_str(), "queued" | "sending") {
                        continue;
                    }
                    startup |= prompt.startup_send;
                    if sender.is_some_and(|sender| {
                        agent_message(&db, project, session, &prompt.text)
                            .is_some_and(|(from, _)| from == sender)
                    }) {
                        return Ok((true, Some(crate::session_chat_queue::BEHIND_EARLIER)));
                    }
                }
                Ok((startup, None))
            });
        let (startup, reason) = match waiting {
            Ok(waiting) => waiting,
            // Nothing has been submitted. The ledger must allow a retry with this id.
            Err(error) => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "dependencyUnavailable",
                        message: format!(
                            "Could not check earlier messages. Try sending again. {}",
                            error.message
                        ),
                    },
                )
            }
        };
        // Release the older messages only in the transaction that adds this one.
        if startup {
            return crate::session_chat_send_wake::queue_startup_send_with_reason(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                reason,
            );
        }
    }
    if rewinding_at_entry
        || crate::session_chat_rewind::rewind_in_flight(&target.project_id, &target.session_id)
    {
        return crate::session_chat_send_wake::queue_startup_send_for_rewind(
            state,
            endpoint_path,
            request_id,
            &params,
            &target,
            &text,
            rewind_failure_gen_at_entry,
        );
    }
    match crate::session_chat_queue_runtime::send_session_chat_message_with_draft(
        state,
        &target.project_id,
        &target.session_id,
        &text,
        &image_paths,
        // Like Send now on a queued prompt, a panel click owns its text independently
        // of the composer. Even an identical unversioned draft must survive the send.
        if endpoint_path == crate::extensions::ext_api::PANEL_ACTION_RPC_ENDPOINT {
            SessionChatMessageSource::ManualQueue
        } else {
            SessionChatMessageSource::Composer
        },
        draft_version.as_ref(),
        interrupt,
    )
    .await
    {
        Ok(text_bytes) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(
                request_id,
                json!({ "queued": true, "textBytes": text_bytes }),
            ),
        ),
        Err(error)
            if matches!(
                error.code,
                crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY
                    | crate::session_chat_send_wake::SESSION_CHAT_TERMINAL_DRAFT
            ) =>
        {
            let held_for_rewind = error.code
                == crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY
                && (crate::session_chat_rewind::rewind_in_flight(
                    &target.project_id,
                    &target.session_id,
                ) || crate::session_chat_rewind::native::late_failure_generation(
                    &target.project_id,
                    &target.session_id,
                ) != rewind_failure_gen_at_entry);
            if held_for_rewind {
                crate::session_chat_send_wake::queue_startup_send_for_rewind(
                    state,
                    endpoint_path,
                    request_id,
                    &params,
                    &target,
                    &text,
                    rewind_failure_gen_at_entry,
                )
            } else {
                crate::session_chat_send_wake::queue_startup_send_with_reason(
                    state,
                    endpoint_path,
                    request_id,
                    &params,
                    &target,
                    &text,
                    Some("agentBusy"),
                )
            }
        }
        Err(error)
            if error.code == crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING =>
        {
            let now_iso = chrono::Utc::now().to_rfc3339();
            let reason = if crate::session_approval::session_awaits_answer(&target.session)
                || crate::session_approval::session_awaits_approval(&target.session, &now_iso)
            {
                Some("waitingForAnswer")
            } else if crate::presentation::presentation_activity(&target.session, &now_iso)
                == "working"
            {
                Some("agentBusy")
            } else {
                Some("starting")
            };
            crate::session_chat_send_wake::queue_startup_send_with_reason(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                reason,
            )
        }
        Err(error)
            if error.code == crate::accounts::continuation::NOT_READY
                && crate::session_chat_options::cached_session_chat_terminal_notice(
                    state,
                    &target.project_id,
                    &target.session_id,
                )
                .is_some_and(|notice| notice.sign_in_error()) =>
        {
            crate::session_chat_send_wake::queue_startup_send_with_reason(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                Some("accountRecovery"),
            )
        }
        Err(error) if crate::session_chat_send_wake::holds_until_agent_takes_input(&error) => {
            crate::session_chat_send_diagnostics::record_send_recovery(
                state,
                "sessionChatSendHeldForInputBox",
                &target.project_id,
                &target.session_id,
                &error.message,
                &[],
            );
            let reason = (error.code == crate::session_chat_send::SESSION_CHAT_PROMPT_WAITING_CODE)
                .then_some("waitingForAnswer");
            if let Some(front) = crate::session_chat_send::refused_not_in_front(&error) {
                crate::gbots::note_refused_send(
                    &target.project_id,
                    &target.session_id,
                    &text,
                    front,
                );
            }
            crate::session_chat_send_wake::queue_startup_send_with_reason(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                reason,
            )
        }
        // CDXC:SessionChat 2026-10-31 WHY: a chat box send names its draft revision, and only the chat
        // box has a thread to keep the message in. Everything else that sends here (`ghostex`, Slack,
        // automations) gets the error to act on. See the DECISION in session_chat_send_failure.rs.
        Err(error)
            if draft_version.is_some()
                && matches!(error.code, "dependencyUnavailable" | "composerNotCleared") =>
        {
            crate::session_chat_send_wake::queue_failed_composer_send(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                error,
            )
        }
        // A form's or page's answers that could not be typed are kept as the chat's failed message
        // card too, whoever sent them, and the form stays answered while the card holds them
        // (CDXC:SessionChat 2026-11-26 DECISION in apps/desktop/src/app/native_chat/resource_modal.rs).
        Err(error)
            if !crate::visual_pages::is_retried_answer_send(&params)
                && !ghostex_gx_chat_core::transcript::page_answers::answers_page_ids(&text)
                    .is_empty() =>
        {
            crate::session_chat_send_wake::queue_failed_composer_send(
                state,
                endpoint_path,
                request_id,
                &params,
                &target,
                &text,
                error,
            )
        }
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

fn antigravity_turn_active(session: &Value) -> bool {
    session_chat_agent_for_session(session).as_deref() == Some("antigravity")
        && turn_active(session)
}

/// Whether gxserver's record of the session has a turn running, or waiting for an approval.
fn turn_active(session: &Value) -> bool {
    let now_iso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    crate::session_chat_follower::session_chat_hook_working(session)
        || crate::session_approval::session_awaits_approval(session, &now_iso)
}

/// Records an interrupted-turn timestamp for Antigravity, whose CLI writes no closing row on
/// cancel, so the chat draws "Agent was interrupted" and settles `lifecycle` to `interrupted`
/// like Claude and Codex (`session_chat_agent_restarts.rs`).
fn record_antigravity_user_interrupt(state: &AppState, target: &SessionChatSendTarget) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let _ = crate::session_chat_agent_restarts::record_agent_restarted_mid_turn(
            &db,
            &target.project_id,
            &target.session_id,
            now_ms,
        );
    }
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state,
        &target.project_id,
        &target.session_id,
    );
}

/// What a chat interrupt changes besides the keys it types: shared by Stop and by interrupt and
/// send.
pub(crate) fn record_session_chat_interrupt(
    state: &AppState,
    target: &SessionChatSendTarget,
    request_id: &str,
) {
    crate::coordinators::task_wait::cancel(&target.project_id, &target.session_id);
    let non_acp_antigravity_active =
        !crate::acp::session_is_acp(&target.session) && antigravity_turn_active(&target.session);
    // The interrupt is an Escape as far as the activity state machine is
    // concerned: it ends the hook-backed working claim the way the
    // terminal-pane Escape key does (see the escape branch in
    // session_status/transition.rs), because no agent hook reports an interrupted turn.
    let _ =
        crate::accounts::recovery::user_action(state, &target.project_id, &target.session_id, true);
    let mut escape_params = Map::new();
    escape_params.insert("projectId".to_string(), json!(target.project_id));
    escape_params.insert("sessionId".to_string(), json!(target.session_id));
    escape_params.insert("event".to_string(), json!("escape"));
    let _ = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/updateAgentActivity".to_string(),
        request_id.to_string(),
        escape_params,
    );
    /*
    CDXC:SessionChat 2026-10-17 WHY:
    Copilot's Stop is a Ctrl+C that aborts the turn (session_chat_copilot_interrupt.rs), and Copilot fires no hook for an aborted turn and keeps no status in its terminal title, so the Escape rule above left the session "working" for good. Its chat Stop settles it idle; an Escape typed in Copilot's terminal pane only backgrounds a running shell and keeps the rule above. OpenCode titles also carry no status (`titles_carry_no_status`), so an interrupt settles it idle too (GitHub #721).
    */
    if matches!(
        session_chat_agent_for_session(&target.session).as_deref(),
        Some("copilot" | "opencode")
    ) {
        let mut idle_params = Map::new();
        idle_params.insert("projectId".to_string(), json!(target.project_id));
        idle_params.insert("sessionId".to_string(), json!(target.session_id));
        idle_params.insert("activity".to_string(), json!("idle"));
        let _ = crate::server::dispatch_agent_http_blocking(
            state,
            "/api/updateAgentActivity".to_string(),
            request_id.to_string(),
            idle_params,
        );
    }
    crate::session_chat_interactive::retire_interrupted_session_chat_prompt(
        state,
        &target.project_id,
        &target.session_id,
    );
    if non_acp_antigravity_active {
        record_antigravity_user_interrupt(state, target);
    }
}

/// Clears any pending user-interrupt suppression once a new chat message has been delivered
/// (Interrupt & Send, coordinator interrupt followed by a new prompt, or any prompt after a
/// prior Escape), so the new turn's own completion is never swallowed.
pub(crate) fn clear_session_chat_interrupt(
    state: &AppState,
    target: &SessionChatSendTarget,
    request_id: &str,
) {
    crate::program_status::clear_program_status_interrupt(&target.project_id, &target.session_id);
    let mut clear_params = Map::new();
    clear_params.insert("projectId".to_string(), json!(target.project_id));
    clear_params.insert("sessionId".to_string(), json!(target.session_id));
    clear_params.insert("event".to_string(), json!("clearInterrupt"));
    let _ = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/updateAgentActivity".to_string(),
        request_id.to_string(),
        clear_params,
    );
}

/// If the Native host already exited back to the shell, stopping the turn has nothing to cancel;
/// settle any stale `"working"` state to `"idle"` cleanly so the chat does not stay wedged.
/// A host that has not connected yet has nothing to cancel either: a sleeping chat was just opened,
/// and until its host is up no turn runs. `Some` when the stop is done with, saying whether the
/// host had exited; `None` when a running turn could not be stopped.
async fn settle_dead_acp_host_on_abort(
    state: &AppState,
    target: &SessionChatSendTarget,
    antigravity_was_active: bool,
) -> Option<bool> {
    let zmx_name = target.zmx_name.clone();
    let host_running =
        tokio::task::spawn_blocking(move || crate::acp::host_process_running(&zmx_name))
            .await
            .unwrap_or(true);
    if host_running {
        let connected =
            crate::acp::channel::live(&target.project_id, &target.session_id, "abort").is_some();
        return (!connected && !turn_active(&target.session)).then_some(false);
    }
    let agent_name = target
        .session
        .pointer("/runtimeSettings/acpFamily")
        .or_else(|| target.session.get("agentId"))
        .and_then(Value::as_str)
        .unwrap_or("antigravity")
        .to_string();
    let state_bg = state.clone();
    let pid = target.project_id.clone();
    let sid = target.session_id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let mut params = Map::new();
        params.insert("projectId".to_string(), json!(pid));
        params.insert("sessionId".to_string(), json!(sid));
        params.insert("agentName".to_string(), json!(agent_name));
        params.insert("eventName".to_string(), json!("Interrupt"));
        params.insert("status".to_string(), json!("idle"));
        params.insert(
            "timestamp".to_string(),
            json!(chrono::Utc::now().timestamp_millis()),
        );
        let _ = crate::server::dispatch_agent_http_blocking(
            &state_bg,
            "/api/ingestAgentHookEvent".to_string(),
            format!("acp-abort-dead-host-{pid}-{sid}"),
            params,
        );
    })
    .await;
    if antigravity_was_active {
        record_antigravity_user_interrupt(state, target);
    }
    Some(true)
}

/// Whether an interrupt is a person stopping the session (the chat's Stop or Escape, desktop or
/// phone, or `ghostex interrupt-session-chat` from a terminal), which pauses Autopilot on it.
///
/// CDXC:Autopilot 2026-12-15 DECISION:
/// User (Q1631, "Only a person's Stop pauses it"), after a coordinator's `ghostex agents send --interrupt` to its thread paused Autopilot on that thread for 30 minutes without a word, so every approval after it waited for the user. An interrupt that comes with a message (it names the send, `sendRequestId`) or from an agent's own token (a session, another computer's agents through a connected computer or a peer grant, an extension) is an agent steering the session, not a person taking it back, and leaves Autopilot on. Supersedes the 2026-11-07 rule that every interrupt through here pauses it.
pub(super) fn interrupt_is_a_persons_stop(params: &serde_json::Map<String, Value>) -> bool {
    if params
        .get("sendRequestId")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.trim().is_empty())
    {
        return false;
    }
    !matches!(
        crate::audit::current_caller().map(|(caller, _)| caller),
        Some(
            crate::audit::Caller::ConnectedComputer { .. }
                | crate::audit::Caller::Principal(
                    crate::security::Principal::Session { .. }
                        | crate::security::Principal::Peer { .. }
                        | crate::security::Principal::Extension { .. }
                )
        )
    )
}

#[crate::one_copy]
pub(crate) async fn handle_interrupt_session_chat_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let target = match resolve_session_chat_send_target(state, &params, "interruptSessionChat") {
        Ok(target) => target,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    if interrupt_is_a_persons_stop(&params) {
        crate::autopilot::note_user_interrupt(&target.project_id, &target.session_id);
    }
    // An interrupt that precedes a send (`ghostex agents send --interrupt`) names that send; when
    // the send already went out, this is its retry, and a second Escape would stop the turn the
    // message started.
    match crate::session_chat_send_requests::read_send_request_id(&params) {
        Ok(Some(id))
            if crate::session_chat_send_requests::was_attempted(
                &state.paths,
                &crate::session_chat_send_requests::SendRequestKey::new(
                    &target.project_id,
                    &target.session_id,
                    &id,
                ),
            ) =>
        {
            return routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({ "interrupted": false, "duplicate": true, "sendRequestId": id }),
                ),
            );
        }
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
        _ => {}
    }
    // Cancel first so queued sends (and an in-flight sequence's remaining
    // steps) drop, then deliver ESC through the queue's new generation.
    crate::session_chat_send::cancel_session_chat_sends(&target.project_id, &target.session_id);
    if session_chat_agent_for_session(&target.session).as_deref() == Some("opencode")
        && !crate::acp::session_is_acp(&target.session)
        && crate::acp::channel::live(&target.project_id, &target.session_id, "abort").is_none()
    {
        let id = crate::session_chat_opencode::session_id(&target.session);
        let prompt_id = params
            .get("toolUseId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let cancelling_prompt = prompt_id.is_some();
        let result = tokio::task::spawn_blocking(move || {
            let id = id?;
            crate::session_chat_opencode::interrupt(&id, prompt_id.as_deref())?;
            crate::session_chat_opencode::invalidate(&id);
            Ok::<_, DomainStateError>(())
        })
        .await
        .unwrap_or_else(|_| {
            Err(crate::session_chat_opencode::error(
                "OpenCode interrupt task failed.",
            ))
        });
        if result.is_ok() && !cancelling_prompt {
            record_session_chat_interrupt(state, &target, &request_id);
        }
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            Some("opencode"),
        );
        return match result {
            Ok(()) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({"interrupted":true})),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    // An ACP-mode session cancels its active turn via ACP `session/cancel` (acp/channel.rs).
    // Record the user interrupt BEFORE awaiting abort so any activity report from the host while
    // cancelling never enters finished-turn `attention`.
    let live_acp_abort_channel =
        crate::acp::channel::live(&target.project_id, &target.session_id, "abort");
    if crate::acp::session_is_acp(&target.session) || live_acp_abort_channel.is_some() {
        if !crate::acp::session_is_acp(&target.session) {
            if let Some(channel) = live_acp_abort_channel.as_ref() {
                crate::acp::channel::reconcile_live_host_mode(
                    state,
                    &target.project_id,
                    &target.session_id,
                    &channel.agent,
                    "interrupt_chat",
                )
                .await;
            }
        }
        let antigravity_was_active = antigravity_turn_active(&target.session);
        record_session_chat_interrupt(state, &target, &request_id);
        // Stop on a safety check's card also takes what was stopped out of the chat.
        if crate::model_switch_question::open_card(&target.session).is_some() {
            return match crate::model_switch_question::take_back::go_back(state, &target).await {
                Ok(()) => routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, json!({ "interrupted": true })),
                ),
                Err(error) => domain_error_response(endpoint_path, request_id, error),
            };
        }
        return match crate::acp::channel::abort(&target.project_id, &target.session_id).await {
            Ok(()) => {
                if antigravity_was_active {
                    record_antigravity_user_interrupt(state, &target);
                }
                routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, json!({ "interrupted": true })),
                )
            }
            Err(error) => {
                if let Some(host_exited) =
                    settle_dead_acp_host_on_abort(state, &target, antigravity_was_active).await
                {
                    routed_json(
                        Some(endpoint_path),
                        StatusCode::OK,
                        rpc_success(
                            request_id,
                            json!({ "interrupted": true, "hostExited": host_exited }),
                        ),
                    )
                } else {
                    domain_error_response(endpoint_path, request_id, error)
                }
            }
        };
    }
    // Pi and OMP (OMP shares Pi's transcript family) stop through the chat channel when their
    // Ghostex extension has it open (CDXC:PiChatChannel 2026-11-05 in pi_chat_channel.rs).
    if session_chat_agent_for_session(&target.session).as_deref() == Some("pi") {
        let (project, session) = (target.project_id.clone(), target.session_id.clone());
        let stopped = tokio::task::spawn_blocking(move || {
            crate::pi_chat_channel::request(
                &project,
                &session,
                "abort",
                json!({}),
                std::time::Duration::from_secs(8),
            )
        })
        .await;
        match stopped {
            Ok(Ok(_)) => {
                record_session_chat_interrupt(state, &target, &request_id);
                return routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, json!({ "interrupted": true })),
                );
            }
            Ok(Err(reason)) => crate::pi_chat_channel::log_screen_fallback(
                &target.project_id,
                &target.session_id,
                "interrupt",
                &reason.to_string(),
            ),
            Err(_) => {}
        }
    }
    // DeepSeek Harness stops through dsh-tui's own Ctrl+C in Ghostex's plugin
    // (CDXC:DshChatChannel 2026-11-05 in dsh_chat_plugin.rs).
    if session_chat_agent_for_session(&target.session).as_deref() == Some("dsh")
        && crate::dsh_chat_channel::abort(&target.project_id, &target.session_id)
            .await
            .is_some()
    {
        record_session_chat_interrupt(state, &target, &request_id);
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, json!({ "interrupted": true })),
        );
    }
    // Hermes 0.22 stops through its gateway's `session.interrupt`, with no Ctrl+C to time against
    // the force-quit window (CDXC:HermesGateway 2026-11-05 in hermes_gateway.rs).
    if session_chat_agent_for_session(&target.session).as_deref() == Some("hermes") {
        let session = target.session.clone();
        match tokio::task::spawn_blocking(move || crate::hermes_gateway::interrupt(&session)).await
        {
            Ok(Ok(_)) => {
                crate::hermes_gateway::invalidate(&target.session);
                record_session_chat_interrupt(state, &target, &request_id);
                return routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, json!({ "interrupted": true })),
                );
            }
            Ok(Err(reason)) => crate::hermes_gateway::log_screen_fallback(
                &target.project_id,
                &target.session_id,
                "interrupt",
                &reason.to_string(),
            ),
            Err(_) => {}
        }
    }
    let steps = session_chat_interrupt_escape_steps(
        session_chat_agent_for_session(&target.session).as_deref(),
    );
    crate::session_chat_send::enqueue_session_chat_send(
        &target.project_id,
        &target.session_id,
        &target.zmx_name,
        "session-chat-interrupt",
        steps,
    );
    record_session_chat_interrupt(state, &target, &request_id);
    // Claude Code may answer this Escape by handing the prompt back to its
    // composer; the detector decides after the write lands (CDXC:SessionChat
    // in session_chat_returned_prompt.rs).
    crate::session_chat_returned_prompt::schedule_session_chat_returned_prompt_detection(
        state,
        &target,
        &request_id,
    );
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, json!({ "interrupted": true })),
    )
}

const CLAUDE_QUESTION_OPEN: &str = "Claude is waiting for you to answer its question.";
const AGENT_APPROVAL_OPEN: &str = "The agent is waiting for your approval before continuing.";

/// Whether a running session is currently waiting on an open permission approval or question prompt
/// (CLI or Native/ACP). An ordinary idle or working send with no stored card or cached prompt
/// notice pays for no extra terminal capture or ACP host RPC.
async fn session_prompt_open(
    state: &AppState,
    target: &SessionChatSendTarget,
) -> Option<&'static str> {
    if crate::session_chat_start_failure::agent_gone_confirmed(
        &target.project_id,
        &target.session_id,
    ) {
        return None;
    }
    let now_iso = chrono::Utc::now().to_rfc3339();
    let awaits_answer = crate::session_approval::session_awaits_answer(&target.session);
    let awaits_approval =
        crate::session_approval::session_awaits_approval(&target.session, &now_iso);
    let holds_approval_card =
        crate::session_approval::session_holds_approval_card(&target.session, &now_iso);

    // Native (ACP) sessions skip terminal screen captures, so check the live host when a card is
    // stored (fail closed on NoAnswer or offline host; only HostRequest::Nothing proves stale).
    let live_acp = crate::acp::channel::live(&target.project_id, &target.session_id, "send");
    if crate::acp::session_is_acp(&target.session) || live_acp.is_some() {
        if !awaits_approval && !awaits_answer {
            return None;
        }
        if live_acp.is_some() {
            let (project, session) = (target.project_id.clone(), target.session_id.clone());
            let host = tokio::task::spawn_blocking(move || {
                crate::acp::waiting_request::host_front_request(&project, &session)
            })
            .await
            .ok();
            if matches!(
                host,
                Some(crate::acp::waiting_request::HostRequest::Nothing)
            ) {
                return None;
            }
        }
        return Some(if awaits_approval {
            AGENT_APPROVAL_OPEN
        } else {
            CLAUDE_QUESTION_OPEN
        });
    }

    // Hook-stored approval card (PermissionRequest not yet cleared by PostToolUse/Stop/working):
    // hold even if the CLI (e.g. Claude Code 2.1.339) keeps an input area on screen while waiting.
    if holds_approval_card {
        return Some(AGENT_APPROVAL_OPEN);
    }

    let agent = crate::session_chat_composer::session_chat_composer_agent_id(&target.session);
    let cached_composer = crate::session_chat_options::cached_session_chat_composer_readiness(
        state,
        &target.project_id,
        &target.session_id,
    );
    let cached_notice = crate::session_chat_options::cached_session_chat_terminal_notice(
        state,
        &target.project_id,
        &target.session_id,
    );
    let maybe_screen_prompt = cached_composer.waits_on_question()
        || cached_notice.as_ref().is_some_and(|notice| {
            notice.is_screen_approval() || notice.blocks_input() || notice.is_answerable()
        });
    if !awaits_answer && !awaits_approval && !maybe_screen_prompt {
        return None;
    }

    let Some(screen) = capture_session_terminal_text(&target.zmx_name).await else {
        return (awaits_approval || awaits_answer).then_some(if awaits_approval {
            AGENT_APPROVAL_OPEN
        } else {
            CLAUDE_QUESTION_OPEN
        });
    };
    let plain = crate::session_chat_options::strip_ansi_sgr(&screen);
    let shown = if agent.as_deref() == Some("codex") {
        screen.as_str()
    } else {
        plain.as_str()
    };
    let notice =
        crate::session_chat_notice::classify_session_chat_terminal_notice(agent.as_deref(), shown);
    let verdict = crate::session_chat_composer::detect_session_chat_composer_readiness(
        agent.as_deref(),
        shown,
        notice.as_ref(),
    );
    if verdict.should_dismiss() {
        return None;
    }
    if notice
        .as_ref()
        .is_some_and(|notice| notice.is_screen_approval())
    {
        return Some(AGENT_APPROVAL_OPEN);
    }
    if verdict.waits_on_question()
        || notice
            .as_ref()
            .is_some_and(|notice| notice.blocks_input() || notice.is_answerable())
    {
        return Some(CLAUDE_QUESTION_OPEN);
    }
    None
}

#[cfg(test)]
mod redirect_tests {
    use super::*;
    use crate::session_chat_send_requests::{begin, Begin, Outcome, SendRequestKey};

    /// A message the retired chat took already is answered from its own ledger; any other one is
    /// never typed there.
    #[tokio::test]
    async fn a_repeat_of_a_message_taken_before_the_handoff_stays_with_the_old_chat() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let state = crate::server::tests::helpers::test_app_state(paths.clone());
        let key = SendRequestKey::new("P1", "G1", "id-1");
        let Ok(Begin::Send(attempt)) = begin(&paths, &key, "/api/sendSessionChatMessage", &[])
        else {
            panic!("the first attempt goes");
        };
        attempt.settle(Outcome::Sent(json!({ "queued": true })));
        let db = open_gxserver_database(&paths).expect("database");
        db.execute(
            "INSERT INTO role_handoffs (handoffId, roleKind, sourceServerId, sourceProjectId, \
             sourceSessionId, sourceGlobalRef, state, createdAt, updatedAt) \
             VALUES ('H1', 'coordinator', 'S7k', 'P1', 'G1', 'S7k:P1:G1', 'committed', 't', 't')",
            [],
        )
        .expect("handoff");
        let message = |id: &str| {
            json!({ "params": { "projectId": "P1", "sessionId": "G1",
            "text": "hello", "sendRequestId": id } })
        };
        let redirected = |id: &str| resolve_handoff_send_body(&state, &message(id), true);
        let (body, route) = redirected("id-1").expect("answered where it was taken");
        assert_eq!(body["params"]["sessionId"], "G1");
        assert!(route.is_none());
        assert_eq!(
            redirected("id-2").map(|_| ()).unwrap_err().code,
            "targetRetired"
        );
    }

    /// A message that went to the chat which took over is asked about in the old one: the answer
    /// comes from where it was taken.
    #[tokio::test]
    async fn a_message_taken_after_the_handoff_is_found_at_the_successor() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let state = crate::server::tests::helpers::test_app_state(paths.clone());
        let server_id = state.metadata.server_id.clone();
        let db = open_gxserver_database(&paths).expect("database");
        let repository = DomainRepository::new(&db, server_id.as_str());
        let project = json!({ "name": "Shop", "path": temp.path() });
        let project = repository
            .create_project(project.as_object().expect("params"))
            .expect("project");
        let project_id = project["projectId"].as_str().expect("projectId");
        let next = json!({ "projectId": project_id, "kind": "agent", "agentId": "claude",
            "title": "Next", "lifecycleState": "running",
            "providerState": { "lifecycleState": "exists" } });
        let next = repository
            .create_session(next.as_object().expect("params"), false)
            .expect("session");
        let next_id = next["sessionId"].as_str().expect("sessionId");
        db.execute(
            "INSERT INTO role_handoffs (handoffId, roleKind, sourceServerId, sourceProjectId, \
             sourceSessionId, sourceGlobalRef, targetServerId, targetProjectId, targetSessionId, \
             state, createdAt, updatedAt, committedAt) \
             VALUES ('H1', 'coordinator', ?1, 'P1', 'G1', 'S7k:P1:G1', ?1, ?2, ?3, 'committed', \
             't', 't', 't')",
            rusqlite::params![server_id, project_id, next_id],
        )
        .expect("handoff");
        let asked = |id: &str| taken_by_successor(&state, &SendRequestKey::new("P1", "G1", id));
        assert!(asked("id-1").is_none(), "nobody had it");
        let key = SendRequestKey::new(project_id, next_id, "id-1");
        let Ok(Begin::Send(attempt)) = begin(&paths, &key, "/api/sendSessionChatMessage", &[])
        else {
            panic!("the first attempt goes");
        };
        attempt.settle(Outcome::Sent(json!({ "queued": true })));
        assert!(asked("id-1") == Some(key));
        assert!(asked("id-2").is_none());
    }
}
