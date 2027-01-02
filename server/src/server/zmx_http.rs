use super::*;

/*
CDXC:RepoStructure 2026-06-15-18:06:
Phase 5 lifecycle and session-I/O endpoints run through the same authenticated RPC envelope as the TypeScript daemon while zmx process work stays behind explicit endpoint handlers. Presentation deltas are still scheduled from durable state after lifecycle mutations so clients never infer sidebar state from subprocess output.
*/
#[crate::one_copy]
pub(crate) async fn handle_zmx_lifecycle_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    /*
    CDXC:Zmx 2026-09-01:
    Every lifecycle endpoint here is fully blocking: SQLite on the calling
    thread, `zmx` and `launchctl` subprocess spawns, and the launchd readiness
    poll's `thread::sleep`. Running that directly in the async handler parked an
    executor worker for the whole wake — which is why clients measured 60-120ms
    MORE than the handler's own span on unrelated RPCs at the same time. Hand
    the whole synchronous region to the blocking pool; the JoinError arm below
    keeps a panicking dispatch answering with an error instead of hanging.
    */
    let blocking_state = state.clone();
    let blocking_endpoint_path = endpoint_path.clone();
    let blocking_request_id = request_id.clone();
    match tokio::task::spawn_blocking(move || {
        if blocking_endpoint_path == "/api/sleepSession" {
            crate::accounts::wake_account::end_pending_restart_for_requested_sleep(
                &blocking_state,
                &params,
            );
        }
        dispatch_zmx_lifecycle_http_blocking(
            &blocking_state,
            blocking_endpoint_path,
            blocking_request_id,
            params,
        )
    })
    .await
    {
        Ok(response) => response,
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("zmx lifecycle task failed: {error}"),
            },
        ),
    }
}

pub(crate) fn dispatch_zmx_lifecycle_http_blocking(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    params: Map<String, Value>,
) -> RoutedResponse {
    if let Some(error) = crate::session_delete::refused_start(&endpoint_path, &params) {
        return domain_error_response(endpoint_path, request_id, error);
    }
    crate::session_chat_native_watch::before_start(state, &endpoint_path, &params);
    let db_result = if endpoint_path == "/api/createWorkspaceTerminal" {
        /*
        Concurrent Windows terminal clicks use independent gxserver SQLite
        connections. Apply bounded lock waiting before even the connection
        PRAGMAs so the atomic create path cannot fail immediately with
        SQLITE_BUSY midway through provider materialization or compensation.
        Other lifecycle endpoints retain their existing connection behavior.
        */
        open_gxserver_database_with_busy_timeout(&state.paths, Duration::from_secs(10))
    } else {
        open_gxserver_database(&state.paths)
    };
    let db = match db_result {
        Ok(db) => db,
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("SQLite gxserver state error: {error}"),
                },
            );
        }
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let context = ZmxServerContext {
        auth_token_file: state.paths.auth_token_file.to_string_lossy().to_string(),
        base_url: format!(
            "http://{}:{}",
            state.config.listeners.local.host, state.config.listeners.local.port
        ),
    };
    if endpoint_path == "/api/createWorkspaceTerminal" {
        return match create_started_workspace_terminal(&repository, &params, &context) {
            Ok(output) => {
                if let Some((project_id, session_id)) = output.presentation_session.as_ref() {
                    if let Err(mut error) = schedule_presentation_session_delta(
                        state,
                        &db,
                        &repository,
                        project_id,
                        session_id,
                    ) {
                        if let Some(identity) = output.created_workspace_terminal.as_ref() {
                            if let Err(cleanup_error) =
                                compensate_created_workspace_terminal(&repository, identity)
                            {
                                error.message.push_str(&format!(
                                    " Compensating cleanup also failed for the new terminal: {cleanup_error}"
                                ));
                            }
                        }
                        /*
                        The row may have appeared in a concurrent snapshot
                        before the failed revision write. Re-project its exact
                        post-cleanup state: normally sessionRemoved, or the
                        surviving exact row if durable removal itself failed.
                        */
                        if let Err(repair_error) = schedule_presentation_session_delta(
                            state,
                            &db,
                            &repository,
                            project_id,
                            session_id,
                        ) {
                            error.message.push_str(&format!(
                                " Compensating presentation reconciliation also failed: {}",
                                repair_error.message
                            ));
                        }
                        return domain_error_response(endpoint_path, request_id, error);
                    }
                }
                routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, output.result),
                )
            }
            Err(mut failure) => {
                if let Some((project_id, session_id)) = failure.presentation_session.as_ref() {
                    if let Err(repair_error) = schedule_presentation_session_delta(
                        state,
                        &db,
                        &repository,
                        project_id,
                        session_id,
                    ) {
                        append_zmx_endpoint_error_context(
                            &mut failure.error,
                            &format!(
                                " Compensating presentation reconciliation also failed: {}",
                                repair_error.message
                            ),
                        );
                    }
                }
                zmx_error_response(endpoint_path, request_id, failure.error)
            }
        };
    }
    if endpoint_path == "/api/closeSessions" {
        let Some(raw_sessions) = params.get("sessions").and_then(Value::as_array) else {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError::bad_request("closeSessions requires a sessions array."),
            );
        };
        if raw_sessions.len() > 500 {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError::bad_request("closeSessions accepts at most 500 sessions."),
            );
        }
        let mut roots: Vec<(String, String)> = Vec::with_capacity(raw_sessions.len());
        let mut deleted: Vec<(String, String)> = Vec::new();
        for entry in raw_sessions {
            let Some(obj) = entry.as_object() else {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError::bad_request("Each closeSessions entry must be an object."),
                );
            };
            let lifecycle = match crate::zmx::read_lifecycle_params(obj) {
                Ok(lifecycle) => lifecycle,
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            };
            let key = (lifecycle.project_id, lifecycle.session_id);
            if crate::session_delete::is_deleted(&key.0, &key.1) {
                deleted.push(key);
            } else if !roots.contains(&key) {
                roots.push(key);
            }
        }
        // A deleted chat is closed by its own removal (crate::session_delete); the others close.
        if roots.is_empty() && !deleted.is_empty() {
            return domain_error_response(endpoint_path, request_id, crate::session_delete::gone());
        }
        let respect_claude_cloud = params
            .get("respectClaudeCloudSleep")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        return match super::coordinator_close::execute_atomic_close(
            state,
            &db,
            &repository,
            &endpoint_path,
            &params,
            &roots,
            None,
            respect_claude_cloud,
        ) {
            Ok(outcome) => {
                let closed_sessions: Vec<Value> = outcome
                    .closed_sessions
                    .iter()
                    .map(|(pid, sid)| json!({ "projectId": pid, "sessionId": sid }))
                    .collect();
                let kept_open_sessions: Vec<Value> = outcome
                    .kept_open_sessions
                    .iter()
                    .map(|(pid, sid)| json!({ "projectId": pid, "sessionId": sid }))
                    .collect();
                let gone = crate::session_delete::gone().message;
                let failed_sessions: Vec<Value> = outcome
                    .failed_sessions
                    .iter()
                    .map(|(key, error)| (key, error))
                    .chain(deleted.iter().map(|key| (key, &gone)))
                    .map(|((pid, sid), error)| {
                        json!({ "projectId": pid, "sessionId": sid, "error": error })
                    })
                    .collect();
                routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(
                        request_id,
                        json!({
                            "closedCount": closed_sessions.len(),
                            "closedSessions": closed_sessions,
                            "closedThreads": outcome.closed_threads,
                            "keptOpenSessions": kept_open_sessions,
                            "failedSessions": failed_sessions,
                        }),
                    ),
                )
            }
            Err(error) => zmx_error_response(endpoint_path, request_id, error),
        };
    }
    if is_close_request(&endpoint_path, &params) {
        let lifecycle = match crate::zmx::read_lifecycle_params(&params) {
            Ok(lifecycle) => lifecycle,
            Err(error) => return domain_error_response(endpoint_path, request_id, error),
        };
        let root = (lifecycle.project_id.clone(), lifecycle.session_id.clone());
        let respect_claude_cloud = endpoint_path == "/api/transitionSession";
        return match super::coordinator_close::execute_atomic_close(
            state,
            &db,
            &repository,
            &endpoint_path,
            &params,
            std::slice::from_ref(&root),
            Some(&root),
            respect_claude_cloud,
        ) {
            Ok(outcome) => {
                let Some(session) = outcome.primary_session else {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError::not_found(format!(
                            "Session {}/{} does not exist.",
                            root.0, root.1
                        )),
                    );
                };
                let kill_value = outcome
                    .primary_kill
                    .as_ref()
                    .map(crate::zmx::kill_to_value)
                    .unwrap_or(Value::Null);
                let mut body = if endpoint_path == "/api/transitionSession" {
                    json!({
                        "action": "close",
                        "keptAsleep": outcome.primary_kept_asleep,
                        "session": session,
                        "transition": {
                            "kill": kill_value,
                            "session": session,
                        },
                    })
                } else {
                    json!({
                        "kill": kill_value,
                        "session": session,
                    })
                };
                if outcome.closed_threads > 0 {
                    body["closedThreads"] = json!(outcome.closed_threads);
                }
                body["closedSessions"] = json!(outcome
                    .closed_sessions
                    .iter()
                    .map(|(pid, sid)| json!({ "projectId": pid, "sessionId": sid }))
                    .collect::<Vec<_>>());
                if !outcome.kept_open_sessions.is_empty() {
                    body["keptOpenSessions"] = json!(outcome
                        .kept_open_sessions
                        .iter()
                        .map(|(pid, sid)| json!({ "projectId": pid, "sessionId": sid }))
                        .collect::<Vec<_>>());
                }
                if !outcome.failed_sessions.is_empty() {
                    body["failedSessions"] = json!(outcome
                        .failed_sessions
                        .iter()
                        .map(|((pid, sid), error)| {
                            json!({ "projectId": pid, "sessionId": sid, "error": error })
                        })
                        .collect::<Vec<_>>());
                }
                routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, body),
                )
            }
            Err(error) => {
                log_close_request(state, &endpoint_path, &params, "failed");
                zmx_error_response(endpoint_path, request_id, error)
            }
        };
    }
    let agent_settings = match read_agent_settings(&db) {
        Ok(settings) => settings,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let result = dispatch_zmx_lifecycle_endpoint(
        &repository,
        &endpoint_path,
        &params,
        &context,
        &agent_settings,
    );
    match result {
        Ok(mut output) => {
            if let Some((project_id, session_id)) = output.presentation_session.as_ref() {
                if let Err(error) = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    project_id,
                    session_id,
                ) {
                    return domain_error_response(endpoint_path, request_id, error);
                }
                if let Some(target) = claim_first_user_input_draft(
                    &repository,
                    &endpoint_path,
                    &output.result,
                    project_id,
                    session_id,
                ) {
                    schedule_first_user_input_draft(state.clone(), target);
                }
            }
            if matches!(
                endpoint_path.as_str(),
                "/api/sleepSession" | "/api/transitionSession"
            ) && output.result.get("declined").is_none()
                && matches!(
                    output
                        .result
                        .pointer("/session/lifecycleState")
                        .and_then(Value::as_str),
                    Some("sleeping" | "stopped")
                )
            {
                if let Ok(lifecycle) = crate::zmx::read_lifecycle_params(&params) {
                    crate::pi_chat_channel::close_and_ban_for_session(
                        &lifecycle.project_id,
                        &lifecycle.session_id,
                    );
                    crate::acp::startup_error::clear(&lifecycle.project_id, &lifecycle.session_id);
                }
            }
            if matches!(
                endpoint_path.as_str(),
                "/api/wakeSession" | "/api/startSessionProvider"
            ) {
                if let Ok(lifecycle) = crate::zmx::read_lifecycle_params(&params) {
                    if output.result.get("hubRefusal").is_some()
                        || output.result.pointer("/attach/hubRefusal").is_some()
                        || crate::acp::startup_error::get(
                            &lifecycle.project_id,
                            &lifecycle.session_id,
                        )
                        .is_some()
                    {
                        if let Ok(mut cache) = state.session_chat_option_cache.lock() {
                            cache.remove(&crate::server::session_observer_key(
                                &lifecycle.project_id,
                                &lifecycle.session_id,
                            ));
                        }
                        crate::session_chat_options::schedule_session_chat_option_redetect(
                            state,
                            &lifecycle.project_id,
                            &lifecycle.session_id,
                            None,
                        );
                    } else if crate::session_chat_wake_recovery::wake_result_succeeded_cleanly(
                        &output.result,
                        &lifecycle.project_id,
                        &lifecycle.session_id,
                    ) {
                        crate::session_chat_wake_recovery::recover_wake_failed_prompts_on_session_ready_with_db(
                            state,
                            &db,
                            &lifecycle.project_id,
                            &lifecycle.session_id,
                        );
                    }
                }
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, output.result),
            )
        }
        Err(error) => zmx_error_response(endpoint_path, request_id, error),
    }
}

/// `/api/killSession`, or a `/api/transitionSession` whose action is close.
fn is_close_request(endpoint_path: &str, params: &Map<String, Value>) -> bool {
    endpoint_path == "/api/killSession"
        || (endpoint_path == "/api/transitionSession"
            && params.get("action").and_then(Value::as_str) == Some("close"))
}

fn log_close_request(
    state: &AppState,
    endpoint_path: &str,
    params: &Map<String, Value>,
    outcome: &str,
) {
    if let Ok(lifecycle) = crate::zmx::read_lifecycle_params(params) {
        crate::session_close_log::log_session_close(
            &state.logger,
            state.metadata.server_id.as_str(),
            &lifecycle.project_id,
            &lifecycle.session_id,
            params,
            endpoint_path,
            outcome,
        );
    }
}

pub(crate) struct ZmxStopAllCounts {
    pub(crate) attempted: u64,
    pub(crate) failed: u64,
    pub(crate) killed: u64,
    pub(crate) skipped: u64,
}

/*
CDXC:SessionSleep 2026-08-28:
`/api/control/stopAll` promised "kill tracked zmx sessions, mark them stopped,
then stop the control plane" (gx server stop-all), but the Rust port only ever
stopped the control plane and reported zero counts. The app's Quit Ghostex &
BG Service menu item depends on the promise being real: quitting must leave no
Ghostex-spawned zmx daemon running. Sleeping and stopped sessions are skipped
because their zmx process is already gone — sleep kills the provider too and
only keeps the transcript resumable.

CDXC:SessionSleep 2026-09-01:
Killed sessions are marked "sleeping", not "stopped". "stopped" is the
terminal close state: the sidebar drops it and `effective_lifecycle_state`
refuses to ever promote it back, so Quit Ghostex & BG Service silently swept
every live session out of the user's sidebar into Quick Access history.
Quitting only needs the daemons dead; the intent is "resume my board later",
which is exactly a sleep — the same kill this endpoint already performs, and
the same state `cycle_wire_incompatible_zmx_session_daemons` writes for the
identical physical operation. The ordinary wake-on-open path restores them.
*/
pub(crate) fn kill_all_tracked_zmx_sessions(state: &AppState) -> ZmxStopAllCounts {
    let mut counts = ZmxStopAllCounts {
        attempted: 0,
        failed: 0,
        killed: 0,
        skipped: 0,
    };
    crate::zmx::wait_for_all_pending_teardowns();
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return counts;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(sessions) = repository.list_sessions(None) else {
        return counts;
    };
    for session in sessions {
        let lifecycle_state = session
            .get("lifecycleState")
            .and_then(Value::as_str)
            .unwrap_or("");
        let has_kill_error = session
            .pointer("/providerState/killError")
            .and_then(Value::as_str)
            .is_some_and(|error| !error.trim().is_empty());
        let skip = match lifecycle_state {
            "stopped" => !has_kill_error,
            "sleeping" => !has_kill_error && !crate::zmx::sleeping_row_still_runs(&session),
            _ => false,
        };
        if skip {
            counts.skipped += 1;
            continue;
        }
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            counts.skipped += 1;
            continue;
        };
        counts.attempted += 1;
        let lifecycle = crate::zmx::LifecycleParams {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
        };
        let target_lifecycle = if lifecycle_state == "stopped" {
            "stopped"
        } else {
            "sleeping"
        };
        match crate::zmx::kill_and_cache_session_provider_sync(
            &repository,
            &lifecycle,
            target_lifecycle,
        ) {
            Ok((kill, _)) if kill.killed => counts.killed += 1,
            _ => counts.failed += 1,
        }
    }
    crate::zmx::wait_for_all_pending_teardowns();
    counts
}

pub(crate) async fn handle_zmx_session_interaction_http(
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
    // Sending to an agent id (no session) was a renderer command the desktop never answered; it
    // is retired (see `RENDERER_COMMAND_ACTIONS`), so say so instead of timing out.
    if endpoint_path == "/api/sendSessionMessage" && !params.contains_key("sessionId") {
        return routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error(
                "badRequest",
                "send-message needs a session selector; sending to an agent id was retired.",
                Some(request_id),
            ),
        );
    }
    if endpoint_path == "/api/focusSession" {
        let prepared = {
            let db = match open_gxserver_database(&state.paths) {
                Ok(db) => db,
                Err(error) => {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: "internalError",
                            message: format!("SQLite gxserver state error: {error}"),
                        },
                    );
                }
            };
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            prepare_focus_session_renderer_command(&repository, &params)
        };
        let (session, payload) = match prepared {
            Ok(command) => command,
            Err(error) => return zmx_error_response(endpoint_path, request_id, error),
        };
        if let Some((caller_project_id, caller_session_id)) =
            crate::switch_requests::caller_agent_session(state, caller)
        {
            let switch_request = crate::switch_requests::emit_focus_session_toast(
                state,
                caller_project_id,
                caller_session_id,
                &session,
                payload,
            );
            return routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    merge_session_with_renderer_result(
                        session,
                        json!({
                            "ok": true,
                            "shown": false,
                            "toastShown": true,
                            "reason": "switchRequestToast",
                            "switchRequestId": switch_request.id,
                        }),
                    ),
                ),
            );
        }
        return match state
            .event_hub
            .dispatch_renderer_command("focusSession".to_string(), payload, 15_000)
            .await
        {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    merge_session_with_renderer_result(session, result),
                ),
            ),
            Err(error) => zmx_error_response(
                endpoint_path,
                request_id,
                ZmxEndpointError::DependencyUnavailable(error.message),
            ),
        };
    }
    let db = match open_gxserver_database(&state.paths) {
        Ok(db) => db,
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("SQLite gxserver state error: {error}"),
                },
            );
        }
    };
    /*
    CDXC:SessionChat 2026-08-24:
    The raw input-line writers ride the per-session send queue, so their
    delivery is awaited here rather than performed inside the synchronous
    dispatch. The repository is scoped and the connection dropped before the
    await, because a rusqlite handle cannot be held across one.
    */
    if matches!(
        endpoint_path.as_str(),
        "/api/sendSessionText" | "/api/sendSessionEnter"
    ) {
        let queued = {
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            crate::zmx::read_zmx_queued_session_write(&repository, &endpoint_path, &params)
        };
        drop(db);
        let queued = match queued {
            Ok(queued) => queued,
            Err(error) => return zmx_error_response(endpoint_path, request_id, error),
        };
        return match queued.execute().await {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => zmx_error_response(endpoint_path, request_id, error),
        };
    }
    /*
    CDXC:SessionChat 2026-08-26:
    Same shape for `/api/sendSessionMessage` (clear burst → text → settle →
    Enter, as one queued job): awaiting it here is what keeps the HTTP answer
    telling the caller whether the terminal actually took the message, now that
    the synchronous dispatch only enqueues.
    */
    if endpoint_path == "/api/sendSessionMessage" {
        let queued = {
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            crate::zmx::read_zmx_queued_session_message(&repository, &params)
        };
        drop(db);
        let queued = match queued {
            Ok(queued) => queued,
            Err(error) => return zmx_error_response(endpoint_path, request_id, error),
        };
        return match queued.execute().await {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => zmx_error_response(endpoint_path, request_id, error),
        };
    }
    /*
    CDXC:Zmx 2026-09-01:
    What is left here is `/api/readSessionText`, which spawns `zmx history` and
    reads up to 256KiB back from it. Same reason as the lifecycle handler: it
    runs on the blocking pool rather than on an executor worker. The rusqlite
    connection moves into the closure (it is `Send`) and is dropped there.
    */
    let blocking_state = state.clone();
    let blocking_endpoint_path = endpoint_path.clone();
    let blocking_request_id = request_id.clone();
    match tokio::task::spawn_blocking(move || {
        let repository = DomainRepository::new(&db, blocking_state.metadata.server_id.as_str());
        match dispatch_zmx_session_interaction_endpoint(
            &repository,
            &blocking_endpoint_path,
            &params,
        ) {
            Ok(result) => routed_json(
                Some(blocking_endpoint_path),
                StatusCode::OK,
                rpc_success(blocking_request_id, result),
            ),
            Err(error) => zmx_error_response(blocking_endpoint_path, blocking_request_id, error),
        }
    })
    .await
    {
        Ok(response) => response,
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("zmx session interaction task failed: {error}"),
            },
        ),
    }
}

pub(crate) fn zmx_error_response(
    endpoint_path: String,
    request_id: String,
    error: ZmxEndpointError,
) -> RoutedResponse {
    match error {
        ZmxEndpointError::Domain(error) => domain_error_response(endpoint_path, request_id, error),
        ZmxEndpointError::DependencyUnavailable(message) => routed_json(
            Some(endpoint_path),
            StatusCode::SERVICE_UNAVAILABLE,
            rpc_error("dependencyUnavailable", message, Some(request_id)),
        ),
    }
}

pub(crate) async fn handle_renderer_command_http(
    state: &std::sync::Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let action = match params.get("action").and_then(Value::as_str) {
        Some(action) if RENDERER_COMMAND_ACTIONS.contains(&action) => action.to_string(),
        _ => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error(
                    "badRequest",
                    format!(
                        "Unsupported renderer command action: {}",
                        params
                            .get("action")
                            .map(Value::to_string)
                            .unwrap_or_else(|| "undefined".to_string())
                    ),
                    Some(request_id),
                ),
            );
        }
    };
    let payload = match params.get("payload") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(payload)) => payload.clone(),
        Some(_) => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error(
                    "badRequest",
                    "Renderer command payload must be an object.",
                    Some(request_id),
                ),
            );
        }
    };
    let mut payload = with_renderer_session_target(payload);
    // `--show` is never trusted from a caller: removed here for every action, granted only below.
    let show_requested = crate::switch_requests::take_show_flag(&mut payload);
    // CDXC:RemoteScreen 2026-11-27 WHY: the window starts the stream with the app's own access,
    // so asking for it is the user's alone (the same rule as `may_use_screen` on the screen calls,
    // with the token file counting as the user only outside a Ghostex session), and only while
    // this computer has the remote screen switched on.
    if action == "openRemoteScreen" {
        let is_user = caller.is_owner_device()
            && !(matches!(caller, crate::security::Principal::LocalAgent)
                && crate::audit::token_file_names_session());
        let refusal = if !is_user {
            Some((
                "forbidden",
                "Only you can open a computer's screen, not an agent.",
            ))
        } else if payload.get("machineId").is_none()
            && payload.get("viewerUrl").is_none()
            && !crate::remote_screen::remote_screen_enabled(&state.paths)
        {
            Some(("remoteScreenOff", "Remote screen is off on this computer."))
        } else {
            None
        };
        if let Some((code, message)) = refusal {
            return routed_json(
                Some(endpoint_path),
                StatusCode::FORBIDDEN,
                rpc_error(code, message, Some(request_id)),
            );
        }
    }
    // `ghostex close-after-done` reaches the app through here; an orchestrator is refused before
    // the app is asked, so the CLI (and the phone, which runs it) gets the plain error.
    // Close After Done off (Staff picks): the toggle only disarms a session already armed; one
    // that would arm is refused with the Staff pick to turn on (CDXC:DelayedSend 2026-11-28,
    // delayed_actions_feature.rs).
    if action == "toggleCloseAfterDone"
        && !crate::delayed_actions_feature::close_after_done_on(&state.paths)
        && !renderer_command_targets_armed_session(state, &payload)
    {
        return routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error(
                "badRequest",
                &crate::delayed_actions_feature::close_after_done_off_message(),
                Some(request_id),
            ),
        );
    }
    if action == "toggleCloseAfterDone" && renderer_command_targets_orchestrator(state, &payload) {
        return routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error(
                "badRequest",
                crate::close_after_done::ORCHESTRATOR_REFUSAL,
                Some(request_id),
            ),
        );
    }
    // Only settings an agent may write pass the API (settings_agent_writable.rs);
    // owner devices (including paired phones) may also sync owner-only UI toggles
    // like `analyticsEnabled`.
    // CDXC:Security 2026-11-26 DECISION: Coordinator, on the user's behalf (re-check of #762,
    // N5): the token file counts as the user only from a terminal that names no Ghostex session,
    // the rule Autopilot uses (autopilot_http.rs `is_user`), so `env -u GHOSTEX_SESSION_TOKEN
    // ghostex actions dispatch updateSettingsPatch` inside a session cannot turn on "Let agents
    // open and switch pages without asking".
    if action == "updateSettingsPatch" {
        // New phones echo the identity read with this level. A changed route must not
        // apply a confirmation for Windows to its WSL server or vice versa.
        if payload
            .remove("expectedServerId")
            .is_some_and(|id| id.as_str() != Some(state.metadata.server_id.as_str()))
        {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error(
                    "badRequest",
                    "The selected computer changed. Check its permission level again.",
                    Some(request_id),
                ),
            );
        }
        let is_user = caller.is_owner_device()
            && !(matches!(caller, crate::security::Principal::LocalAgent)
                && crate::audit::token_file_names_session());
        let refused = payload
            .get("patch")
            .and_then(Value::as_object)
            .map(|patch| {
                let mut refused = crate::settings_agent_writable::refused_keys_for_caller(
                    patch,
                    is_user,
                    matches!(caller, crate::security::Principal::Device { .. }),
                );
                refused.extend(crate::settings_agent_writable::sync_switches_refused(
                    state, patch, is_user,
                ));
                refused
            })
            .unwrap_or_default();
        if !refused.is_empty() {
            let sent = payload
                .get("patch")
                .and_then(Value::as_object)
                .map_or(0, Map::len);
            let message = crate::settings_agent_writable::refusal_message(&refused, sent);
            crate::audit::record(
                crate::audit::Action::new(
                    "settings.ownerOnly",
                    "Tried to change settings only you can change",
                )
                .target(refused.join(", ")),
                crate::audit::Actor::current(),
                crate::audit::Outcome::Refused(message.clone()),
                None,
            );
            return routed_json(
                Some(endpoint_path),
                StatusCode::FORBIDDEN,
                rpc_error("forbidden", message, Some(request_id)),
            );
        }
        // A Sync switch goes on only once what it changes was seen (settings_sync/not_seen.rs).
        if let Some(Value::Object(patch)) = payload.get("patch").cloned() {
            let state = state.clone();
            let looked = crate::server::blocking_section(move || {
                crate::settings_sync::look_before_saving(&state, &patch)
            });
            if let Err(error) = looked.await {
                return domain_error_response(endpoint_path, request_id, error);
            }
        }
    }
    let timeout_ms = match normalize_renderer_command_timeout_ms(params.get("timeoutMs")) {
        Ok(timeout_ms) => timeout_ms,
        Err(message) => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error("badRequest", message, Some(request_id)),
            );
        }
    };
    // An agent session's browser requests name its own session and open web pages only
    // (browser_agent_limits.rs).
    if let Some(message) =
        crate::browser_agent_limits::pin_agent_browser_request(state, caller, &action, &mut payload)
    {
        return routed_json(
            Some(endpoint_path),
            StatusCode::FORBIDDEN,
            rpc_error("forbidden", message, Some(request_id)),
        );
    }
    // `--show`: server-authored field for an allowed agent display request (switch_requests.rs).
    let browser_action = matches!(action.as_str(), "openBrowser" | "openBrowserPane");
    let caller_session = (browser_action || action == "openPaths")
        .then(|| crate::switch_requests::caller_agent_session(state, caller))
        .flatten();
    let setting_on =
        caller_session.is_some() && crate::switch_requests::agent_pages_open_without_asking(state);
    let show_root = (action == "openPaths" && setting_on)
        .then(|| crate::switch_requests::caller_project_root(state, caller))
        .flatten();
    let showable = crate::switch_requests::show_allowed(
        &action,
        &payload,
        caller_session.is_some(),
        setting_on,
        show_root.as_deref(),
    );
    let show = show_requested && showable;
    if show && action == "openPaths" {
        if let Some(relative) =
            crate::switch_requests::show_file_relative(&payload, show_root.as_deref())
        {
            crate::browser_agent_limits::record_agent_show_file_allowed(&relative);
        }
    }
    let agent_show = caller_session
        .filter(|_| show && state.event_hub.open_apps().len() == 1)
        .map(|(p, s)| {
            crate::ids::create_global_session_ref(state.metadata.server_id.as_str(), p, s)
        });
    // An agent's background browser open shows nothing, so it needs no toast (switch_requests.rs).
    let background_open = crate::switch_requests::pin_agent_background_browser_open(
        state,
        caller,
        &action,
        &mut payload,
    );
    let asks_first =
        !background_open && crate::switch_requests::is_agent_switch_request_action(&action);
    let opens_allowed =
        asks_first && crate::switch_requests::agent_page_opens_allowed(state, &action);
    // An agent's plain open while the setting is on tells it of `--show` in the answer.
    let browser_opens_in_default_browser =
        browser_action && crate::switch_requests::agent_pages_open_in_default_browser(state);
    let plain_open_hint = caller_session.is_some()
        && !show_requested
        && showable
        && !browser_opens_in_default_browser;
    // The opens no toast asks about go into the security log once the app answered
    // (browser_agent_limits.rs): background ones, and on-screen ones the user's setting allows.
    let logged_open = if background_open {
        Some(crate::browser_agent_limits::AgentOpen::Background)
    } else if opens_allowed && crate::switch_requests::caller_agent_session(state, caller).is_some()
    {
        Some(crate::browser_agent_limits::AgentOpen::OnScreen)
    } else {
        None
    }
    .map(|kind| {
        let url = payload
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        (kind, url)
    });
    if asks_first && !opens_allowed {
        if let Some((caller_project_id, caller_session_id)) =
            crate::switch_requests::caller_agent_session(state, caller)
        {
            let opens_by_itself = agent_show.is_some();
            let switch_request = crate::switch_requests::emit_renderer_command_toast(
                state,
                caller_project_id,
                caller_session_id,
                &action,
                payload,
                show,
                agent_show,
            );
            let mut answer = json!({
                "accepted": true,
                "action": action,
                "ok": true,
                "shown": false,
                "toastShown": true,
                "reason": "switchRequestToast",
                "switchRequestId": switch_request.id,
            });
            if opens_by_itself {
                answer["toastShown"] = json!(false);
                answer["reason"] = json!("agentShow");
                answer["note"] = json!("It opens by itself when its project is on screen; otherwise it comes with an Open notice.");
            } else if plain_open_hint && action == "openPaths" {
                answer["note"] = json!(crate::switch_requests::FILE_PLAIN_OPEN_SHOW_HINT);
            }
            return routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, answer),
            );
        }
    }
    if action == "openSettings" {
        payload.remove("userInitiated");
        let is_local_user = matches!(caller, crate::security::Principal::Owner { .. })
            || (matches!(caller, crate::security::Principal::LocalAgent)
                && !crate::audit::token_file_names_session());
        if is_local_user {
            payload.insert("userInitiated".to_string(), Value::Bool(true));
        }
    }
    let background_toast_action = background_open.then(|| action.clone());
    let settings_before = if action == "updateSettingsPatch" {
        crate::agent_controls::settings_before(state, caller, payload.get("patch")).await
    } else {
        None
    };
    let answer = if action == "updateSettingsPatch" {
        save_settings_patch(state, payload, timeout_ms).await
    } else {
        state
            .event_hub
            .dispatch_renderer_command(action.clone(), payload, timeout_ms)
            .await
            .map_err(|error| SettingsSaveError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                code: error.code.to_string(),
                message: error.message,
            })
    };
    if let (Some(before), Ok(_)) = (settings_before, &answer) {
        before.saved(state).await;
    }
    if let Some((kind, url)) = &logged_open {
        crate::browser_agent_limits::record_agent_open(
            *kind,
            url,
            answer.as_ref().map_err(|error| error.message.as_str()),
        );
    }
    // The page opened where the user isn't looking: say so (switch_requests.rs, Q996).
    if let (Some(toast_action), Ok(result), Some((_, url))) =
        (&background_toast_action, &answer, &logged_open)
    {
        if result.get("ok") == Some(&Value::Bool(true)) {
            if let Some((caller_project_id, caller_session_id)) =
                crate::switch_requests::caller_agent_session(state, caller)
            {
                crate::switch_requests::emit_background_open_toast(
                    state,
                    caller_project_id,
                    caller_session_id,
                    toast_action,
                    url,
                    agent_show,
                );
            }
        }
    }
    match answer {
        Ok(mut result) => {
            if browser_action && result.get("ok") != Some(&Value::Bool(false)) {
                if show && !browser_opens_in_default_browser {
                    if let Some(object) = result.as_object_mut() {
                        object.entry("note".to_string()).or_insert_with(|| {
                            json!(crate::switch_requests::BROWSER_SHOW_GRANTED_NOTE)
                        });
                    }
                } else if plain_open_hint {
                    if let Some(object) = result.as_object_mut() {
                        object.entry("note".to_string()).or_insert_with(|| {
                            json!(crate::switch_requests::BROWSER_PLAIN_OPEN_SHOW_HINT)
                        });
                    }
                }
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            )
        }
        Err(error) => routed_json(
            Some(endpoint_path),
            error.status,
            rpc_error(error.code, error.message, Some(request_id)),
        ),
    }
}

/// A write that sets Broadcast mode by hand (`ghostex broadcast`, `ghostex settings set`, the
/// app, a phone) also clears its auto-on marker, unless it carries the marker itself.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: the contract's rule 3 ("every manual change writes
/// `screenshotModeAuto = ""`"). It was only kept by the desktop app when the switch's value changed,
/// so turning it on by hand while it was already on by itself kept the marker (and the end of the
/// sharing then turned it off), and a computer without the app never cleared it. Every API write
/// passes here, with or without the app; settings sync and Broadcast mode's own turning on and off
/// carry the marker they mean.
fn clear_broadcast_auto_marker(payload: &mut Map<String, Value>) {
    let Some(patch) = payload.get_mut("patch").and_then(Value::as_object_mut) else {
        return;
    };
    if patch.contains_key(crate::session_chat_notice::BROADCAST_MODE_SETTING) {
        patch
            .entry(crate::session_chat_notice::BROADCAST_MODE_AUTO_SETTING)
            .or_insert_with(|| Value::String(String::new()));
    }
}

/// Why a settings save did not go through, with the status the API answers it with.
pub(crate) struct SettingsSaveError {
    pub(crate) status: StatusCode,
    pub(crate) code: String,
    pub(crate) message: String,
}

/// Saves an `updateSettingsPatch` payload (`{patch, source}`) the way every API write does: the
/// running desktop app saves it with the Settings window's own save path, or, on a computer without
/// the app, gxserver itself (headless_settings.rs). Callers check the keys first
/// (settings_agent_writable.rs).
#[crate::one_copy]
pub(crate) async fn save_settings_patch(
    state: &AppState,
    mut payload: Map<String, Value>,
    timeout_ms: u64,
) -> Result<Value, SettingsSaveError> {
    clear_broadcast_auto_marker(&mut payload);
    // An API call may name New chats open in's choices in words; saved as an older Ghostex reads them.
    use ghostex_settings_catalog::new_chats_open_in;
    if let Some(view) = payload
        .get_mut("patch")
        .and_then(|patch| patch.get_mut(new_chats_open_in::SETTING_KEY))
    {
        *view = new_chats_open_in::as_saved(new_chats_open_in::SETTING_KEY, view.take());
    }
    let settings_patch = payload.get("patch").and_then(Value::as_object).cloned();
    let patch_source = payload
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let tracks_settings_switch = patch_source == "mobile:agentSessionMode"
        || patch_source.starts_with("cli")
        || patch_source == "settings:cli";
    let before_modes = if tracks_settings_switch
        && settings_patch
            .as_ref()
            .is_some_and(|p| p.contains_key("agentSessionMode"))
    {
        let existing = crate::shared_settings_file::read_shared_settings(&state.paths);
        Some(crate::telemetry::resolve_install_session_modes(
            existing.as_ref(),
        ))
    } else {
        None
    };
    let patch_keys: Vec<String> = settings_patch
        .as_ref()
        .map(|patch| patch.keys().cloned().collect())
        .unwrap_or_default();
    // The sign-ins choice and the outside-chats switch only in the shapes the app saves, also
    // when gxserver saves or holds them itself, so a malformed one never reads as "no choice"
    // (gx-core `settings_patch_value_allowed`, CDXC:AgentDataAccess 2026-11-29).
    // "No choice" (`{}`) is never saved over the sign-ins either: no client sends it, and it
    // would turn reading back on everywhere.
    if let Some(patch) = settings_patch.as_ref() {
        let refused = |key: &str| {
            patch.get(key).is_some_and(|value| {
                !ghostex_gx_core::settings_patch_value_allowed(key, value)
                    || (key == crate::agent_data_access::SIGN_INS_SETTING
                        && value.as_object().is_some_and(Map::is_empty))
            })
        };
        for (key, message) in [
            (
                crate::agent_data_access::SIGN_INS_SETTING,
                "Choose Allow or Don't allow.",
            ),
            (
                crate::agent_data_access::OUTSIDE_CHATS_SETTING,
                "Turn Read chats from outside Ghostex on or off.",
            ),
        ] {
            if refused(key) {
                return Err(SettingsSaveError {
                    status: StatusCode::BAD_REQUEST,
                    code: "invalidSettingsPatch".to_string(),
                    message: message.to_string(),
                });
            }
        }
    }
    let result = match state
        .event_hub
        .dispatch_renderer_command("updateSettingsPatch".to_string(), payload, timeout_ms)
        .await
    {
        Ok(result) if result.get("ok").and_then(Value::as_bool) == Some(false) => {
            let message = result
                .get("error")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|message| !message.is_empty())
                .unwrap_or("Ghostex rejected the settings change.");
            Err(SettingsSaveError {
                status: StatusCode::BAD_REQUEST,
                code: "invalidSettingsPatch".to_string(),
                message: message.to_string(),
            })
        }
        Ok(result) => Ok(result),
        Err(error) if error.code == "dependencyUnavailable" && settings_patch.is_some() => {
            let paths = state.paths.clone();
            let patch = settings_patch.clone().unwrap_or_default();
            match tokio::task::spawn_blocking(move || {
                crate::headless_settings::save_settings_patch(&paths, &patch)
            })
            .await
            .unwrap_or_else(|join| Err(join.to_string()))
            {
                Ok(Some(result)) => Ok(result),
                // The sign-ins choice and the outside-chats switch (the phone's What Ghostex
                // reads) are held by gxserver until the app opens (held_settings.rs), and settings
                // sync takes them to the other computers.
                Ok(None) if held_only(&patch_keys) => {
                    let paths = state.paths.clone();
                    let patch = settings_patch.clone().unwrap_or_default();
                    let held = tokio::task::spawn_blocking(move || {
                        crate::headless_settings::save_synced_data_access(&paths, &patch)
                    })
                    .await
                    .unwrap_or_else(|join| Err(join.to_string()));
                    if held.is_ok() {
                        crate::settings_sync::nudge_settings_sync();
                    }
                    held.map_err(|message| SettingsSaveError {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        code: "internalError".to_string(),
                        message,
                    })
                }
                Ok(None) => Err(SettingsSaveError {
                    status: StatusCode::SERVICE_UNAVAILABLE,
                    code: error.code.to_string(),
                    message: error.message,
                }),
                Err(message) => Err(SettingsSaveError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    code: "internalError".to_string(),
                    message,
                }),
            }
        }
        Err(error) => Err(SettingsSaveError {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: error.code.to_string(),
            message: error.message,
        }),
    };
    if result.is_ok() {
        if settings_patch
            .as_ref()
            .and_then(|patch| patch.get("analyticsEnabled"))
            .and_then(Value::as_bool)
            .is_some()
        {
            let paths = state.paths.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::telemetry::reconcile_analytics_settings(&paths);
            })
            .await;
        }
        if let (Some(before), Some(patch)) = (before_modes, settings_patch.as_ref()) {
            let mut merged = crate::shared_settings_file::read_shared_settings(&state.paths)
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            if let Some(modes_patch) = patch.get("agentSessionMode") {
                merged.insert("agentSessionMode".to_string(), modes_patch.clone());
            }
            let after =
                crate::telemetry::resolve_install_session_modes(Some(&Value::Object(merged)));
            let client = if patch_source == "mobile:agentSessionMode" {
                "mobile"
            } else {
                "server"
            };
            for (family, prev, next) in [
                ("antigravity", before.antigravity, after.antigravity),
                ("claude", before.claude, after.claude),
                ("codex", before.codex, after.codex),
            ] {
                if prev != next {
                    let direction = if next == "native" {
                        "terminal_to_native"
                    } else {
                        "native_to_terminal"
                    };
                    crate::telemetry::session_mode_switched(
                        family, direction, "settings", client, None,
                    );
                }
            }
        }
    }
    result
}

/// A patch of only the settings gxserver holds while the app is closed (held_settings.rs).
fn held_only(keys: &[String]) -> bool {
    !keys.is_empty()
        && keys
            .iter()
            .all(|key| crate::held_settings::HELD_KEYS.contains(&key.as_str()))
}

pub(crate) fn with_renderer_session_target(mut payload: Map<String, Value>) -> Map<String, Value> {
    if payload
        .get("sessionTarget")
        .and_then(Value::as_object)
        .is_some()
    {
        return payload;
    }
    let Some(project_id) = payload
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return payload;
    };
    let Some(session_id) = payload
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return payload;
    };
    /*
    CDXC:CefRuntime 2026-06-21-19:22:
    gxserver renderer commands target durable project/session ids, but macOS may
    render sessions with combined presentation ids. Add a structured target at
    the daemon boundary so every CLI or API caller gets the same renderer lookup
    contract without depending on sidebar id encoding.
    */
    let mut session_target = Map::new();
    if let Some(global_ref) = payload
        .get("globalRef")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        session_target.insert(
            "globalRef".to_string(),
            Value::String(global_ref.to_string()),
        );
    }
    session_target.insert("projectId".to_string(), Value::String(project_id));
    session_target.insert("sessionId".to_string(), Value::String(session_id));
    payload.insert("sessionTarget".to_string(), Value::Object(session_target));
    payload
}

pub(crate) fn normalize_renderer_command_timeout_ms(value: Option<&Value>) -> Result<u64, String> {
    let Some(value) = value else {
        return Ok(15_000);
    };
    let Some(raw) = value.as_f64() else {
        return Err("Renderer command timeoutMs must be a positive number.".to_string());
    };
    if !raw.is_finite() || raw <= 0.0 {
        return Err("Renderer command timeoutMs must be a positive number.".to_string());
    }
    Ok(raw.round().clamp(1_000.0, 60_000.0) as u64)
}

/// Whether a renderer command's session is one of this daemon's orchestrators, by its
/// `sessionTarget` (or `projectId`/`sessionId`), or by a bare session id when no project is named.
/// The session a renderer command names: its project id when known, and its session id.
fn renderer_command_session<'a>(
    payload: &'a Map<String, Value>,
) -> Option<(Option<&'a str>, &'a str)> {
    let target = payload
        .get("sessionTarget")
        .and_then(Value::as_object)
        .unwrap_or(payload);
    let text = |key: &str| {
        target
            .get(key)
            .or_else(|| payload.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let selector = text("sessionId")?;
    // A selector may also be a reply-to id (`S90:P3lv0:G4ldy`) or a sidebar id (`P3lv0:G4ldy`).
    let mut parts = selector.rsplit(':');
    let session_id = parts.next().unwrap_or(selector);
    let project_id = text("projectId").or_else(|| parts.next());
    Some((project_id, session_id))
}

/// Whether a renderer command names a session whose Close After Done is armed.
fn renderer_command_targets_armed_session(state: &AppState, payload: &Map<String, Value>) -> bool {
    let Some((project_id, session_id)) = renderer_command_session(payload) else {
        return false;
    };
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    crate::close_after_done::read_armed(&db).is_ok_and(|armed| {
        armed.iter().any(|(armed_project, armed_session)| {
            armed_session == session_id && project_id.is_none_or(|project| project == armed_project)
        })
    })
}

fn renderer_command_targets_orchestrator(state: &AppState, payload: &Map<String, Value>) -> bool {
    let target = payload
        .get("sessionTarget")
        .and_then(Value::as_object)
        .unwrap_or(payload);
    let text = |key: &str| {
        target
            .get(key)
            .or_else(|| payload.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let Some(selector) = text("sessionId") else {
        return false;
    };
    // A selector may also be a reply-to id (`S90:P3lv0:G4ldy`) or a sidebar id (`P3lv0:G4ldy`).
    let mut parts = selector.rsplit(':');
    let session_id = parts.next().unwrap_or(selector);
    let project_id = text("projectId").or_else(|| parts.next());
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    match project_id {
        Some(project_id) => crate::close_after_done::is_orchestrator(
            &db,
            &(project_id.to_string(), session_id.to_string()),
        ),
        None => crate::coordinators::list_coordinators(&db).is_ok_and(|coordinators| {
            coordinators
                .iter()
                .any(|coordinator| coordinator.session_id == session_id)
        }),
    }
}
