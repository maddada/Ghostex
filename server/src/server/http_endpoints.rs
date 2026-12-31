use super::*;

/*
CDXC:Projects 2026-08-01:
Both the HUD read and the HUD settings mutation answer the same opt-in
`includeAllProjectCommands` request, because clients that render per-project
quick actions replace their whole HUD snapshot from either response. Keep the
opt-in in one place so the two cannot drift apart and silently blank project
rows after a Settings save.
*/
pub(crate) fn apply_commands_by_project_if_requested(
    hud: &mut Value,
    projects: &[Value],
    params: &Map<String, Value>,
) {
    if params
        .get("includeAllProjectCommands")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return;
    }
    if let Some(hud) = hud.as_object_mut() {
        hud.insert(
            "commandsByProject".to_string(),
            read_sidebar_hud_commands_by_project(projects),
        );
    }
}

/*
CDXC:Diagnostics 2026-06-19-14:45:
Rust must route `/api/queryLogs` instead of returning milestone `notImplemented`. Keep the TypeScript RPC envelope and local authenticated gates while returning only sanitized JSONL entries already present in the support log file.
*/
pub(crate) fn handle_query_logs_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match query_gxserver_logs(&state.paths, &params) {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(LogQueryError::Input(message)) => routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error("badRequest", message, Some(request_id)),
        ),
        Err(LogQueryError::Io(_)) => routed_json(
            Some(endpoint_path),
            StatusCode::INTERNAL_SERVER_ERROR,
            rpc_error(
                "internalError",
                "Failed to query gxserver logs.",
                Some(request_id),
            ),
        ),
    }
}

/*
CDXC:RepoStructure 2026-06-14-22:38:
Phase 3 Rust domain endpoints must share the TypeScript RPC envelope, durable SQLite database, and error-status mapping. Keep routing synchronous and explicit here so unsupported lifecycle/provider endpoints still return milestone notImplemented instead of silently mutating partial state.
*/
/*
CDXC:KeepAwake 2026-08-19:
`/api/holdSessionsAwake` takes ONE list so a phone tailing several attached tabs
renews every hold in a single SSH round trip instead of one exec per tab.

Every entry is validated against this daemon's own sessions table before a lease
is recorded: the request carries selectors, never authority, and an id that does
not resolve is reported back as `unknown` rather than failing the whole renewal —
a tab whose session was killed elsewhere must not stop the other tabs' holds.
*/
pub(crate) fn hold_sessions_awake(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> std::result::Result<Value, DomainStateError> {
    let holder_id =
        session_keep_awake::normalize_holder_id(params.get("holderId").and_then(Value::as_str));
    /*
    CDXC:Telemetry 2026-08-26:
    The mobile app reaches gxserver over SSH through the `ghostex` CLI, which
    sends no client header of its own, so its keep-awake holder id (`mobile-…`,
    minted in `apps/mobile/app/src/terminal/keepAwake.ts`) is the only signal on
    the wire that says "a mobile client is attached". Only the PREFIX is read;
    the holder id itself is an opaque routing key and never leaves the machine.
    Throttled to one per hour per client kind by the emitter, which matters here
    because keep-awake leases renew continuously.

    Since 2026-09-03 the app also sends an explicit `ghostex client-hello` with
    its OS and version on every connect, BEFORE it can attach a tab, so on a
    current app this emitter is absorbed by the hello's throttle window. It stays
    for phones running an older app, which send no hello at all.
    */
    if holder_id.starts_with("mobile-") {
        crate::telemetry::mobile_keep_awake_connected();
    }
    let ttl_ms = session_keep_awake::normalize_ttl_ms(params.get("ttlMs").and_then(Value::as_i64));
    crate::session_auto_sleep::note_shown_sessions_report(&holder_id);
    let release = params.get("release").and_then(Value::as_bool) == Some(true);
    let requested = params
        .get("sessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if requested.is_empty() {
        return Err(DomainStateError::bad_request(
            "holdSessionsAwake requires a non-empty sessions list.",
        ));
    }
    let mut held: Vec<Value> = Vec::new();
    let mut unknown: Vec<Value> = Vec::new();
    for entry in &requested {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        /*
        CDXC:KeepAwake 2026-12-04 WHY:
        A malformed id is `unknown` too, never a refusal of the whole list: desktops before this fix report an open command
        pane by its `G{n}` tab id, and the 400 that answered it dropped every other session on screen from the hold,
        once a minute, for as long as the pane stayed open (issue #1163).
        */
        let (Ok(project_id), Ok(session_id)) = (read_project_id(entry), read_session_id(entry))
        else {
            unknown.push(json!({
                "projectId": entry.get("projectId").cloned().unwrap_or(Value::Null),
                "sessionId": entry.get("sessionId").cloned().unwrap_or(Value::Null),
            }));
            continue;
        };
        let session = repository.get_session(&project_id, &session_id);
        if matches!(session, Ok(None)) {
            unknown.push(json!({ "projectId": project_id, "sessionId": session_id }));
            continue;
        }
        // One that lets go had it open too, and so had one whose chat can't be read just now.
        crate::new_chat_openers::note(db, repository, &project_id, &session_id, &holder_id);
        session?;
        if release {
            session_keep_awake::release(&project_id, &session_id, &holder_id);
            held.push(json!({
                "projectId": project_id,
                "sessionId": session_id,
                "keptAwake": session_keep_awake::is_held_awake(&project_id, &session_id),
            }));
            continue;
        }
        let expires_at = session_keep_awake::hold(&project_id, &session_id, &holder_id, ttl_ms);
        held.push(json!({
            "projectId": project_id,
            "sessionId": session_id,
            "keptAwake": true,
            "keepAwakeUntil": iso_from_ms(expires_at),
        }));
    }
    Ok(json!({
        "holderId": holder_id,
        "released": release,
        "sessions": held,
        "ttlMs": ttl_ms,
        "unknownSessions": unknown,
    }))
}

/*
CDXC:ProjectBoard 2026-08-24:
Linking a running session to a card takes the same gate as start-work: the gate
serializes every write to a bead's conversation links, so an associate call and
a concurrent dispatch cannot both decide what the card's links are. Nothing is
created here, so there is no session to materialize afterwards.
*/
pub(crate) async fn handle_board_associate_session_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let bd = match require_system_bd() {
        Ok(bd) => bd,
        Err(message) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "dependencyUnavailable",
                    message,
                },
            );
        }
    };
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let presentation_state = state.clone();
    let gate = Arc::clone(&state.board_start_work_gate);
    let bd_executable_path = bd.executable_path;
    let outcome = tokio::task::spawn_blocking(move || {
        let _gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, &server_id);
        let result = crate::board_start_work::associate_board_session(
            &repository,
            &params,
            &bd_executable_path,
        )?;
        let project_id = value_text(&result, "projectId")?;
        schedule_presentation_project_delta(
            &presentation_state,
            &db,
            &repository,
            &project_id,
            "projectUpdated",
        )?;
        Ok(result)
    })
    .await;
    let result = match outcome {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => return domain_error_response(endpoint_path, request_id, error),
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("Board associate-session task failed: {error}"),
                },
            );
        }
    };
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

/*
CDXC:ProjectBoard 2026-08-07:
The daemon-owned Project Board "Start work" dispatch. The whole
resolve → reuse-check → create → link sequence runs while holding the
process-wide start-work gate, so two concurrent calls for one bead serialize
and the second reuses the first call's link (`created: false`) instead of
creating a duplicate worker. The zmx provider start happens after the gate is
released: the link is already durable, so a concurrent caller reuses the
session whether or not its provider has finished materializing.
*/
pub(crate) async fn handle_board_start_work_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let bd = match require_system_bd() {
        Ok(bd) => bd,
        Err(message) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "dependencyUnavailable",
                    message,
                },
            );
        }
    };
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let gate = Arc::clone(&state.board_start_work_gate);
    let bd_executable_path = bd.executable_path;
    let outcome = tokio::task::spawn_blocking(move || {
        let _gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, &server_id);
        crate::board_start_work::start_board_work(
            &repository,
            &db,
            &server_id,
            &params,
            &bd_executable_path,
        )
    })
    .await;
    let mut outcome = match outcome {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => return domain_error_response(endpoint_path, request_id, error),
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("Board start-work task failed: {error}"),
                },
            );
        }
    };
    if let Some((project_id, session_id)) = outcome.created_session.clone() {
        /*
        CDXC:Zmx 2026-09-01:
        The provider start below is a full zmx/launchd materialization, so it
        belongs on the blocking pool like every other lifecycle dispatch rather
        than on an executor worker.
        */
        let blocking_state = state.clone();
        let blocking_request_id = request_id.clone();
        let mut result = std::mem::take(&mut outcome.result);
        let prompt = outcome.created_prompt.take();
        let started = tokio::task::spawn_blocking(move || {
            let status = start_board_work_session_provider(
                &blocking_state,
                &blocking_request_id,
                &project_id,
                &session_id,
                &mut result,
            );
            if status.is_ok() {
                if let Some(prompt) = prompt {
                    queue_board_work_prompt(
                        &blocking_state,
                        &project_id,
                        &session_id,
                        &prompt,
                        &mut result,
                    );
                }
            }
            (result, status)
        })
        .await;
        match started {
            Ok((result, Ok(()))) => outcome.result = result,
            Ok((_, Err(error))) => return domain_error_response(endpoint_path, request_id, error),
            Err(error) => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: format!("Board start-work provider task failed: {error}"),
                    },
                );
            }
        }
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, outcome.result),
    )
}

/// CDXC:ProjectBoard 2026-10-18 WHY: `runtimeSettings.firstUserMessage` is metadata nothing types, so a worker started by `ghostex board start-work` sat at an empty prompt. The bead prompt goes through the session's chat queue as its startup send, the way the board's own Start work (gx_store/create/board_links_host.rs), the feedback agent and orchestrator threads deliver theirs: the queue holds it until the agent's input box is up and sends it once. A failed provider start still queues it, and the send wakes the session.
fn queue_board_work_prompt(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt: &str,
    result: &mut Value,
) {
    let queued = queue_session_chat_prompt(state, project_id, session_id, prompt, true);
    if let Some(result) = result.as_object_mut() {
        result.insert("promptQueued".to_string(), Value::Bool(queued.is_ok()));
        if let Err(error) = queued {
            result.insert("promptQueueError".to_string(), Value::String(error.message));
        }
    }
}

/// Materializes the zmx provider for a freshly linked board worker session and
/// records the outcome on `result`. Errors are the ones that used to answer the
/// request directly: opening state, projecting the session, and reading agent
/// settings. A failed provider start is reported on `result` instead, exactly as
/// before.
fn start_board_work_session_provider(
    state: &AppState,
    request_id: &str,
    project_id: &str,
    session_id: &str,
    result: &mut Value,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    schedule_presentation_session_delta(state, &db, &repository, project_id, session_id)?;
    // Materialize the zmx provider like `ghostex create-agent`, so the
    // queued bead prompt reaches a live agent instead of an inert row.
    let context = ZmxServerContext {
        auth_token_file: state.paths.auth_token_file.to_string_lossy().to_string(),
        base_url: format!(
            "http://{}:{}",
            state.config.listeners.local.host, state.config.listeners.local.port
        ),
    };
    let agent_settings = read_agent_settings(&db)?;
    let mut provider_params = Map::new();
    provider_params.insert("projectId".to_string(), json!(project_id));
    provider_params.insert("sessionId".to_string(), json!(session_id));
    let provider_start = dispatch_zmx_lifecycle_endpoint(
        &repository,
        "/api/startSessionProvider",
        &provider_params,
        &context,
        &agent_settings,
    );
    if let Some(result) = result.as_object_mut() {
        match provider_start {
            Ok(_) => {
                result.insert("providerStarted".to_string(), Value::Bool(true));
            }
            Err(error) => {
                let message = match error {
                    ZmxEndpointError::DependencyUnavailable(message) => message,
                    ZmxEndpointError::Domain(error) => error.message,
                };
                let _ = state.logger.log(GxserverLogInput {
                    level: LogLevel::Warn,
                    event: "boardStartWork.providerStartFailed".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: Some(request_id.to_string()),
                    client: None,
                    duration_ms: None,
                    error: Some(message.clone()),
                    details: Some(json!({
                        "projectId": project_id,
                        "sessionId": session_id,
                    })),
                });
                result.insert("providerStarted".to_string(), Value::Bool(false));
                result.insert("providerStartError".to_string(), Value::String(message));
            }
        }
    }
    let _ = schedule_presentation_session_delta(state, &db, &repository, project_id, session_id);
    Ok(())
}

pub(crate) fn domain_error_response(
    endpoint_path: String,
    request_id: String,
    error: DomainStateError,
) -> RoutedResponse {
    let status = match error.code {
        "badRequest" => StatusCode::BAD_REQUEST,
        crate::work_mode::GITHUB_SIGN_IN_REQUIRED => StatusCode::BAD_REQUEST,
        "forbidden" => StatusCode::FORBIDDEN,
        ghostex_gx_protocol::cloud_box::error_codes::KIT_OFF => StatusCode::FORBIDDEN,
        "notFound" => StatusCode::NOT_FOUND,
        "corruptState" => StatusCode::CONFLICT,
        "conflict" => StatusCode::CONFLICT,
        crate::session_chat_send_requests::SEND_TAKEN_BACK => StatusCode::CONFLICT,
        "changesUnreadable" => StatusCode::CONFLICT,
        crate::zmx::TERMINAL_BUSY_CODE => StatusCode::CONFLICT,
        "projectPathUnavailable" => StatusCode::CONFLICT,
        crate::accounts::launch::ACCOUNT_UNAVAILABLE => StatusCode::CONFLICT,
        "dependencyUnavailable" => StatusCode::SERVICE_UNAVAILABLE,
        "rateLimited" => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    let reason = crate::session_chat_send_diagnostics::SendFailureReason {
        code: error.code.to_string(),
        message: error.message.clone(),
    };
    let mut body = serde_json::to_value(rpc_error(
        error.code,
        error.message.clone(),
        Some(request_id),
    ))
    .unwrap_or_else(|_| json!({ "ok": false, "error": error.code, "message": error.message }));
    if let Some(plain) = plain_error_message(&error.message) {
        eprintln!("[gxserver] {endpoint_path} failed: {}", error.message);
        body["message"] = Value::String(plain.to_string());
        body["details"] = Value::String(error.message);
    }
    let mut response = routed_json(Some(endpoint_path), status, body);
    response.response.extensions_mut().insert(reason);
    response
}

/// CDXC:Notices 2026-11-06 DECISION:
/// User (Q1410, Q1411): "SQLite gxserver state error: database is locked" and "Account operation failed: …" were the whole toast. A person reads the plain sentence; the raw text stays in the gxserver log, in the reply's `details` (which the ghostex CLI prints after the message, so agents keep it) and in send diagnostics. These families have about 150 call sites, so they are rewritten here, where every error reply passes, rather than at each site.
/// SEE-ALSO: server/src/ghostex_cli/rpc.rs (`rpc_error` prints `details`).
fn plain_error_message(message: &str) -> Option<&'static str> {
    const PREFIXES: &[(&str, &str)] = &[
        (
            "SQLite gxserver state error:",
            "Ghostex couldn't save that change. Try again in a moment.",
        ),
        (
            "Account operation failed:",
            "Ghostex couldn't update your accounts. Refresh Settings > Accounts and try again.",
        ),
    ];
    const CLOSED_CHAT: &str =
        "This chat was closed somewhere else. Pick another one in the sidebar.";
    if let Some((_, plain)) = PREFIXES
        .iter()
        .find(|(prefix, _)| message.starts_with(prefix))
    {
        return Some(plain);
    }
    // CDXC:Notices 2026-11-29 WHY: A busy database reached people under the other SQLite families too ("SQLite domain-state error: database is locked" when opening a session from another computer, the phone or the CLI). Nothing is wrong with their setup and trying again works, so those say so as well.
    if message.starts_with("SQLite ")
        && (message.ends_with("database is locked")
            || message.ends_with("database table is locked")
            || message.ends_with("database is busy"))
    {
        return Some("Ghostex was busy and couldn't finish that. Try again in a moment.");
    }
    // "Session P3lv0/G1c0r does not exist." and its siblings name the chat by its ids.
    let closed = (message.starts_with("Session ") && message.ends_with(" does not exist."))
        || matches!(
            message,
            "The session no longer exists."
                | "This session no longer exists."
                | "Session not found."
                | "The selected agent session no longer exists."
                | "The target session no longer exists."
        );
    if closed {
        return Some(CLOSED_CHAT);
    }
    if message.starts_with("Session ")
        && message.ends_with(" is waiting on you and cannot be settled.")
    {
        return Some(
            "Can't mark this done yet. The agent is waiting for your answer; answer it first.",
        );
    }
    if message.starts_with("Session ") && message.ends_with(" is working and cannot be settled.") {
        return Some("Can't mark this done yet. The agent is still working; let it finish first.");
    }
    None
}

pub(crate) async fn handle_automation_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    caller: &crate::security::Principal,
) -> RoutedResponse {
    /*
    CDXC:Automations 2026-06-29-15:55:
    Automation RPCs are first-class gxserver endpoints now. Route them through the modular automation runtime instead of `/api/dispatchRendererCommand` so CLI, macOS, and remote clients do not depend on a native sidebar renderer being connected.
    */
    match handle_automation_endpoint(&state.automation_runtime, &endpoint_path, body, caller).await
    {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

pub(crate) fn handle_delayed_send_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match state
        .delayed_send_runtime
        .handle_endpoint(&endpoint_path, &params)
    {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

pub(crate) async fn handle_repository_clone_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let runtime = RepositoryCloneRuntime {
        event_hub: state.event_hub.clone(),
        logger: state.logger.clone(),
        paths: state.paths.clone(),
        presentation_event_sequence: state.presentation_event_sequence.clone(),
        server_id: state.metadata.server_id.clone(),
    };
    match dispatch_repository_clone_endpoint(
        state.repository_clone_jobs.clone(),
        runtime,
        &endpoint_path,
        &params,
    )
    .await
    {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => repository_clone_error_response(endpoint_path, request_id, error),
    }
}

/*
CDXC:AddProject 2026-07-30:
Provider discovery and repository lookup shell out to `gh`/`glab`, so they run
on the async route like the clone endpoints do. The probe cwd is the daemon's
own home directory unless the caller names an existing one, which keeps the
endpoint from becoming a way to ask about arbitrary directories.
*/
pub(crate) async fn handle_source_control_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match dispatch_source_control_endpoint(&endpoint_path, &params, &state.paths.home_dir).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => source_control_error_response(endpoint_path, request_id, error),
    }
}

pub(crate) fn source_control_error_response(
    endpoint_path: String,
    request_id: String,
    error: SourceControlError,
) -> RoutedResponse {
    let status = match error.code {
        "badRequest" => StatusCode::BAD_REQUEST,
        "dependencyUnavailable" => StatusCode::SERVICE_UNAVAILABLE,
        "notFound" => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    routed_json(
        Some(endpoint_path),
        status,
        rpc_error(error.code, error.message, Some(request_id)),
    )
}

pub(crate) fn repository_clone_error_response(
    endpoint_path: String,
    request_id: String,
    error: RepositoryCloneError,
) -> RoutedResponse {
    let status = match error.code {
        "badRequest" => StatusCode::BAD_REQUEST,
        "dependencyUnavailable" => StatusCode::SERVICE_UNAVAILABLE,
        "forbidden" => StatusCode::FORBIDDEN,
        "notFound" => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    routed_json(
        Some(endpoint_path),
        status,
        rpc_error(error.code, error.message, Some(request_id)),
    )
}
