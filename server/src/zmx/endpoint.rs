use std::sync::OnceLock;

use serde_json::{json, Map, Value};

use crate::{
    agents::apply_created_session_identity,
    constants::GXSERVER_PROTOCOL_VERSION,
    domain::{read_project_id, DomainRepository, DomainStateError},
    logging::{DiagnosticLogScenario, GxserverLogInput, GxserverLogger, LogLevel},
    paths::get_gxserver_paths,
    toolchain::require_bundled_zmx,
};

use super::*;

static TEMPORARY_TERMINAL_INPUT_LOGGER: OnceLock<GxserverLogger> = OnceLock::new();

/*
Temporary cross-session interruption diagnosis (2026-08-07): record only
control-byte classifications and stable session identities at the last
gxserver boundary before `zmx send`. Never persist terminal text. Title-flow
writes are included even when they contain no control bytes so a future report
can prove which exact session every command/submit step targeted.
*/
pub(crate) fn log_temporary_zmx_input_write(
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    operation: &str,
    source: &str,
    payload: &str,
) {
    let bytes = payload.as_bytes();
    let mut controls = Vec::new();
    if payload.contains("\u{1b}[27u") {
        controls.push("kitty-escape");
    } else if bytes == [0x1b] {
        controls.push("raw-escape");
    }
    for (byte, label) in [
        (0x03, "ctrl-c"),
        (0x04, "ctrl-d"),
        (0x15, "ctrl-u"),
        (0x19, "ctrl-y"),
        (0x1a, "ctrl-z"),
        (0x1c, "ctrl-backslash"),
    ] {
        if bytes.contains(&byte) {
            controls.push(label);
        }
    }
    let title_flow = source.contains("title");
    /*
    CDXC:Clipboard 2026-08-24: chat's queue writes are recorded
    whatever they carry. A lost message's paste body and its Enter contain no
    listed control byte, so the control-byte filter used to drop exactly the
    two entries a delivery report needs — the sequence left no trace at all.
    Still metadata only (byte length and classifications, never the text), and
    still gated behind the diagnostic scenario like every other routine entry.
    */
    let session_chat_queue_write = operation == "sessionChatQueueWrite";
    if controls.is_empty() && !title_flow && !session_chat_queue_write {
        return;
    }
    let paths = get_gxserver_paths(None);
    let logger = TEMPORARY_TERMINAL_INPUT_LOGGER.get_or_init(|| GxserverLogger::new(paths));
    let _ = logger.log_routine(
        DiagnosticLogScenario::TerminalFocus,
        GxserverLogInput {
            level: LogLevel::Debug,
            event: "temporaryTerminalInputWrite".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({
                "byteLength": bytes.len(),
                "controls": controls,
                "operation": operation.trim_start_matches("/api/"),
                "projectId": project_id,
                "providerSessionId": zmx_name,
                "sessionId": session_id,
                "source": source,
            })),
        },
    );
}

/*
CDXC:PlatformSupport 2026-07-26:
Windows GPUI quick terminals use one daemon-owned create/start/attach-plan
operation. A newly allocated gxserver session id is never reused, so its zmx
name cannot already own a provider and probing it before and after startup only
adds serial process launches. Create the row, start that exact provider once,
persist the successful provider state, and return the ordinary require-existing
attach command. Other create/attach/wake paths keep their existing probe-based
race handling.
*/
pub(crate) fn create_started_workspace_terminal(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    context: &ZmxServerContext,
) -> Result<ZmxEndpointOutput, CreatedWorkspaceTerminalError> {
    if params
        .keys()
        .any(|key| key != "projectId" && key != "promptEditor")
    {
        return Err(DomainStateError::bad_request(
            "createWorkspaceTerminal accepts only projectId and promptEditor.",
        )
        .into());
    }
    let prompt_editor = prompt_editor_mode_from_params(params)?;
    let project_id = read_project_id(params)?;
    let project = repository.get_project(&project_id)?.ok_or_else(|| {
        DomainStateError::not_found(format!("Project {project_id} does not exist."))
    })?;
    let path = string_field(&project, "path").unwrap_or_default();
    if !cwd_exists(&path) {
        return Err(ZmxEndpointError::DependencyUnavailable(format!(
            "The terminal can't start because the project's folder can't be reached: {path}."
        ))
        .into());
    }
    let cwd = path;
    // The new terminal's daemon runs from a copy of the app that outlives updates (zmx/session_host.rs).
    let zmx = super::session_daemon_zmx(require_zmx()?);
    let mut create_params = Map::new();
    create_params.insert("kind".to_string(), json!("terminal"));
    create_params.insert("lifecycleState".to_string(), json!("running"));
    create_params.insert("projectId".to_string(), json!(project_id));
    create_params.insert("surface".to_string(), json!("workspace"));
    create_params.insert("title".to_string(), json!("Terminal Session"));

    let created = repository.create_session_transactional(&create_params, false)?;
    let created_project_id = match string_field(&created, "projectId") {
        Some(project_id) => project_id,
        None => {
            return Err(
                DomainStateError::corrupt_state("Created terminal missing projectId.").into(),
            );
        }
    };
    let created_session_id = match string_field(&created, "sessionId") {
        Some(session_id) => session_id,
        None => {
            return Err(
                DomainStateError::corrupt_state("Created terminal missing sessionId.").into(),
            );
        }
    };
    let session = match apply_created_session_identity(repository, &created, &create_params) {
        Ok(session) => session,
        Err(error) => {
            return Err(workspace_terminal_failure_with_cleanup(
                error.into(),
                remove_created_workspace_terminal(
                    repository,
                    &created_project_id,
                    &created_session_id,
                )
                .map_err(|error| error.message),
                &created_project_id,
                &created_session_id,
            ));
        }
    };
    let project_id = created_project_id;
    let session_id = created_session_id;
    let zmx_name = match provider_zmx_session_name(&session) {
        Ok(zmx_name) => zmx_name,
        Err(error) => {
            return Err(workspace_terminal_failure_with_cleanup(
                error.into(),
                remove_created_workspace_terminal(repository, &project_id, &session_id)
                    .map_err(|error| error.message),
                &project_id,
                &session_id,
            ));
        }
    };
    let created_identity = CreatedWorkspaceTerminalIdentity {
        project_id: project_id.clone(),
        session_id: session_id.clone(),
        zmx_executable_path: zmx.executable_path.clone(),
        zmx_name: zmx_name.clone(),
    };
    let global_session_ref = string_field(&session, "globalRef");
    let start_command = |nothing_runs| -> ZmxEndpointResult<String> {
        let session_token_file = crate::security::session_token_file_for_launch(
            &project_id,
            &session_id,
            &[],
            nothing_runs,
            false,
        )
        .map_err(|error| {
            ZmxEndpointError::DependencyUnavailable(format!(
                "Could not write the session's key file: {error}"
            ))
        })?;
        Ok(build_zmx_shell_provider_command(
            ZmxShellProviderCommandInput {
                cwd: cwd.clone(),
                global_session_ref: global_session_ref.clone(),
                gxserver_auth_token_file: Some(context.auth_token_file.clone()),
                gxserver_base_url: Some(context.base_url.clone()),
                gxserver_protocol_version: Some(GXSERVER_PROTOCOL_VERSION),
                prompt_editor: prompt_editor.clone(),
                session_name: zmx_name.clone(),
                zmx_executable_path: zmx.executable_path.clone(),
                session_token_file,
            },
        ))
    };
    let new_terminal = || Ok(());
    if let Err(error) =
        run_zmx_start_command(&zmx_name, &zmx.executable_path, new_terminal, start_command)
    {
        crate::telemetry::reliability_error_at(
            if cfg!(windows) {
                "wmx_start_failed"
            } else {
                "session_launch_failed"
            },
            None,
            Some("start_command"),
        );
        return Err(workspace_terminal_failure_with_cleanup(
            error,
            compensate_created_workspace_terminal(repository, &created_identity),
            &project_id,
            &session_id,
        ));
    }

    let provider_state = ProviderProbe {
        error: None,
        lifecycle_state: "exists".to_string(),
        probed_at: now_iso(),
        zmx_name: zmx_name.clone(),
    };
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    update.insert("sessionId".to_string(), json!(session_id));
    update.insert("lifecycleState".to_string(), json!("running"));
    let provider_state_patch =
        match started_provider_state_patch(&session, &provider_state, &zmx.executable_path) {
            Ok(provider_state_patch) => provider_state_patch,
            Err(error) => {
                return Err(workspace_terminal_failure_with_cleanup(
                    error.into(),
                    compensate_created_workspace_terminal(repository, &created_identity),
                    &project_id,
                    &session_id,
                ));
            }
        };
    update.insert(
        "providerState".to_string(),
        Value::Object(provider_state_patch),
    );
    let session = match repository.update_session_for_lifecycle(&update) {
        Ok(session) => session,
        Err(error) => {
            return Err(workspace_terminal_failure_with_cleanup(
                error.into(),
                compensate_created_workspace_terminal(repository, &created_identity),
                &project_id,
                &session_id,
            ));
        }
    };
    let attach_command = build_started_zmx_attach_command(ZmxAttachCommandInput {
        cwd: cwd.clone(),
        global_session_ref,
        gxserver_auth_token_file: Some(context.auth_token_file.clone()),
        gxserver_base_url: Some(context.base_url.clone()),
        gxserver_protocol_version: Some(GXSERVER_PROTOCOL_VERSION),
        prompt_editor,
        session_name: zmx_name.clone(),
        title: string_field(&session, "title"),
        zmx_executable_path: zmx.executable_path,
    });
    let attach = json!({
        "attachCommand": attach_command,
        "cwd": cwd,
        "persistenceSessionCreated": false,
        "provider": "zmx",
        "providerState": probe_to_value(&provider_state),
        "session": session,
        "startupTextDisposition": "none",
        "zmxName": zmx_name,
    });
    Ok(ZmxEndpointOutput {
        created_workspace_terminal: Some(created_identity),
        presentation_session: Some((project_id, session_id)),
        result: json!({
            "attach": attach,
            "session": session,
        }),
    })
}

pub(crate) fn compensate_created_workspace_terminal(
    repository: &DomainRepository<'_>,
    identity: &CreatedWorkspaceTerminalIdentity,
) -> Result<(), String> {
    /*
    A detached `zmx run -d` may have created the provider even when the wrapper
    command times out or reports an error. The allocated session identity is
    unique, so terminate exactly that known zmx name without a list/exists
    probe, then remove exactly its durable row. Attempt both cleanup steps and
    report every cleanup failure to the caller.
    */
    let mut cleanup_errors = Vec::new();
    let kill = kill_zmx_session(&identity.zmx_name, &identity.zmx_executable_path);
    if !kill.killed {
        cleanup_errors.push(
            kill.error
                .clone()
                .or_else(|| (!kill.stderr.is_empty()).then_some(kill.stderr.clone()))
                .unwrap_or_else(|| format!("zmx kill exited {}", kill.exit_code)),
        );
    }
    if let Err(error) =
        remove_created_workspace_terminal(repository, &identity.project_id, &identity.session_id)
    {
        cleanup_errors.push(format!("durable session removal failed: {}", error.message));
    }
    if cleanup_errors.is_empty() {
        Ok(())
    } else {
        Err(cleanup_errors.join("; "))
    }
}

fn remove_created_workspace_terminal(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    repository.remove_session(&params).map(|_| ())
}

fn workspace_terminal_failure_with_cleanup(
    mut error: ZmxEndpointError,
    cleanup: Result<(), String>,
    project_id: &str,
    session_id: &str,
) -> CreatedWorkspaceTerminalError {
    if let Err(cleanup_error) = cleanup {
        append_zmx_endpoint_error_context(
            &mut error,
            &format!(" Compensating cleanup also failed for the new terminal: {cleanup_error}"),
        );
    }
    CreatedWorkspaceTerminalError {
        error,
        presentation_session: Some((project_id.to_string(), session_id.to_string())),
    }
}

pub(crate) fn append_zmx_endpoint_error_context(error: &mut ZmxEndpointError, context: &str) {
    match error {
        ZmxEndpointError::DependencyUnavailable(message) => {
            message.push_str(context);
        }
        ZmxEndpointError::Domain(error) => {
            error.message.push_str(context);
        }
    }
}

/*
CDXC:RepoStructure 2026-06-15-18:06:
Phase 5 Rust must own zmx-backed lifecycle and session I/O through Ghostex-managed zmx artifacts only. Keep command builders explicit, pass user send text through stdin, cap subprocess output, and never add PATH fallback or automatic listener-port fallback.
*/
pub fn dispatch_zmx_lifecycle_endpoint(
    repository: &DomainRepository<'_>,
    endpoint_path: &str,
    params: &Map<String, Value>,
    context: &ZmxServerContext,
    agent_settings: &Map<String, Value>,
) -> ZmxEndpointResult<ZmxEndpointOutput> {
    let result = match endpoint_path {
        // CDXC:ServerApi 2026-10-22 WHY: an internal dispatch key only (drafts.rs, draft_run_location.rs); the HTTP route lost its last client in 7.13.0 and was removed from `endpoint_for`.
        "/api/probeSessionProvider" => {
            let lifecycle = read_lifecycle_params(params)?;
            let (probe, session, _, _) = probe_and_cache_session_provider(repository, &lifecycle)?;
            json!({
                "provider": "zmx",
                "providerState": probe_to_value(&probe),
                "session": session,
            })
        }
        "/api/wakeSession" if params.get("asleep") == Some(&Value::Bool(true)) => {
            json!({ "session": bring_back_asleep(repository, params)? })
        }
        "/api/attachSessionMetadata" | "/api/wakeSession" => {
            if endpoint_path == "/api/wakeSession" {
                crate::server::stop_all_agents::check_start(
                    repository,
                    &require_session(repository, &read_lifecycle_params(params)?)?,
                )?;
            }
            // Wait for any in-flight background sleep/close teardown for this session before
            // inspecting or starting its provider so a fast sleep -> wake never races a dying
            // daemon or loses its socket.
            wait_for_session_pending_teardown(repository, params);
            // A wake asks for a working session. A daemon that lost its socket reads as alive to
            // the probe but can never be attached, so the wake stops it first and then finds the
            // session missing and starts it fresh (GitHub #786 follow-up). Self-heal's own wake
            // never gets here with one: it backs off while such a daemon runs.
            #[cfg(unix)]
            if endpoint_path == "/api/wakeSession" {
                stop_orphaned_daemon_before_wake(repository, params)?;
            }
            let was_closed = is_closed(repository, params)?;
            if was_closed && params.get("unlessClosed") == Some(&Value::Bool(true)) {
                return Err(DomainStateError::bad_request("This chat was closed.").into());
            }
            // A start only for the compaction: the user put the chat to sleep since it was picked.
            if params.get("keepActivity") == Some(&Value::Bool(true))
                && !crate::agents::idle_compaction::released_by_ghostex(&require_session(
                    repository,
                    &read_lifecycle_params(params)?,
                )?)
            {
                return Err(DomainStateError::bad_request("This chat was put to sleep.").into());
            }
            if endpoint_path == "/api/wakeSession" {
                let lifecycle = read_lifecycle_params(params)?;
                crate::session_chat_queue_hold::end(&lifecycle.project_id, &lifecycle.session_id);
            }
            let mut attach =
                match create_attach_session_metadata(repository, params, context, agent_settings) {
                    Ok(attach) => attach,
                    Err(error) => {
                        if matches!(error, ZmxEndpointError::DependencyUnavailable(_)) {
                            crate::telemetry::reliability_error("zmx_attach_failed", None);
                        }
                        return Err(error);
                    }
                };
            let restore_blocked = attach.get("restoreBlocked").is_some();
            // Its folder is gone: the folder watch reads the project now, so its header gets the
            // missing folder's mark even on a disk it otherwise leaves alone
            // (project_folder_problem.rs).
            if restore_blocked {
                if let Some(project_id) = params.get("projectId").and_then(Value::as_str) {
                    crate::project_folder_problem::recheck_project_folder(project_id);
                }
            }
            let mut provider_started = false;
            if endpoint_path == "/api/wakeSession"
                && !restore_blocked
                && wake_requires_session_provider_start(&attach)
            {
                /*
                CDXC:Zmx 2026-07-12-15:10:
                Wake must revive the provider itself, not just flip lifecycleState to
                "running". Headless wakers (ghostex CLI and React Native Android) never follow up
                with /api/startSessionProvider, so a wake that only writes the DB leaves
                a dead daemon behind a "running" row, and their zmx attach fast paths
                then auto-create a plain shell with no agent restore. Spawn synchronously
                before returning so the wake response already reflects a live provider;
                desktop clients that still call startSessionProvider afterwards probe
                "exists" and skip.
                */
                let mut provider_params = params.clone();
                if let Some(startup_text) = attach.get("startupText").and_then(Value::as_str) {
                    provider_params.insert("startupText".to_string(), json!(startup_text));
                }
                if let Some(hub_refusal) = attach.get("hubRefusal").and_then(Value::as_str) {
                    provider_params.insert("hubRefusal".to_string(), json!(hub_refusal));
                }
                /*
                CDXC:Zmx 2026-09-01:
                `create_attach_session_metadata` probed this exact session
                milliseconds ago and got `missing` — that IS the condition that
                brought us here — so the provider start does not re-probe it,
                and if the start itself watched the session appear in `zmx list`
                the attach re-run reuses that observation too. Both hand-offs
                are scoped to this one request; nothing else skips a probe.
                */
                let (start, observed_after_start) = start_session_provider_with_observed_state(
                    repository,
                    &provider_params,
                    context,
                    agent_settings,
                    ObservedProviderState::Missing,
                )?;
                provider_started = start.get("started").and_then(Value::as_bool) == Some(true);
                attach = create_attach_session_metadata_with_observed_state(
                    repository,
                    params,
                    context,
                    agent_settings,
                    observed_after_start,
                )?;
            }
            // Closed while it was starting: the close stands, and its daemon is being stopped
            // (start_session_provider).
            let closed_meanwhile = !was_closed && is_closed(repository, params)?;
            if endpoint_path == "/api/wakeSession" && !restore_blocked && !closed_meanwhile {
                let attach_session = attach
                    .get("session")
                    .cloned()
                    .ok_or_else(|| DomainStateError::corrupt_state("Attach session missing."))?;
                let provider_state = attach_session
                    .get("providerState")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let mut update = Map::new();
                update.insert(
                    "projectId".to_string(),
                    value_field(&attach_session, "projectId")?,
                );
                update.insert(
                    "sessionId".to_string(),
                    value_field(&attach_session, "sessionId")?,
                );
                update.insert("lifecycleState".to_string(), json!("running"));
                update.insert("providerState".to_string(), provider_state);
                // CDXC:SessionSleep 2027-01-01 WHY: `keepActivity` is for a start nobody asked for
                // (agents/idle_compaction.rs). The idle release stops only a chat that is idle or
                // finished, so nothing is stale there, and resetting it marked an unread reply read.
                // Any other wake ends the sleep the release made, so its mark goes: after a crash
                // the chat would otherwise still read as stopped by Ghostex.
                let keeps_activity = params.get("keepActivity") == Some(&Value::Bool(true));
                if !keeps_activity {
                    let lifecycle = read_lifecycle_params(params)?;
                    crate::agents::idle_compaction::note_stop(
                        repository.connection(),
                        &lifecycle.project_id,
                        &lifecycle.session_id,
                        false,
                    );
                }
                let lifecycle_session = repository.update_session_for_lifecycle(&update)?;
                crate::accounts::quota_wait::clear_on_lifecycle_change(
                    repository,
                    &lifecycle_session,
                );
                // CDXC:SessionSleep 2026-12-12 WHY: A wake can reattach to a live agent.
                // Resetting its activity erases its approval card until the host reports
                // the same pending request again. Only a fresh start has stale activity.
                let session = if provider_started && !keeps_activity {
                    apply_wake_session_activity_suppression(repository, &lifecycle_session)?
                } else {
                    lifecycle_session
                };
                attach
                    .as_object_mut()
                    .expect("attach object")
                    .insert("session".to_string(), session.clone());
                json!({ "attach": attach, "session": session })
            } else if endpoint_path == "/api/wakeSession" {
                let session = attach
                    .get("session")
                    .cloned()
                    .ok_or_else(|| DomainStateError::corrupt_state("Attach session missing."))?;
                json!({ "attach": attach, "session": session })
            } else {
                json!({ "attach": attach })
            }
        }
        "/api/startSessionProvider" => {
            wait_for_session_pending_teardown(repository, params);
            start_session_provider(repository, params, context, agent_settings)?
        }
        "/api/transitionSession" => {
            let lifecycle = read_lifecycle_params(params)?;
            let action = match params.get("action").and_then(Value::as_str) {
                Some("close") => "close",
                Some("sleep") => "sleep",
                _ => {
                    return Err(DomainStateError::bad_request(format!(
                        "Invalid session transition action: {}.",
                        js_string(params.get("action"))
                    ))
                    .into());
                }
            };
            if action == "sleep" {
                let session = require_session(repository, &lifecycle)?;
                if crate::presentation::effective_lifecycle_state(&session) != "running"
                    && !(explicit_sleep(params) && sleeping_row_still_runs(&session))
                {
                    if explicit_sleep(params) {
                        note_stop(repository, params, &lifecycle);
                    }
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({
                            "action": action,
                            "declined": "notRunning",
                            "session": session,
                            "transition": { "session": session },
                        }),
                        presentation_session: None,
                    });
                }
            }
            // CDXC:ClaudeCloud 2026-10-23: Close on an awake cloud session keeps its row, asleep
            // (the DECISION is on `close_keeps_session_asleep`); the answer says so in `keptAsleep`.
            let kept_asleep = action == "close"
                && repository
                    .get_session(&lifecycle.project_id, &lifecycle.session_id)?
                    .is_some_and(|session| {
                        crate::claude_cloud::close_keeps_session_asleep(&session)
                    });
            let target_lifecycle = if action == "sleep" || kept_asleep {
                "sleeping"
            } else {
                "stopped"
            };
            let (kill, session) =
                kill_and_cache_session_provider(repository, &lifecycle, target_lifecycle)?;
            crate::accounts::quota_wait::clear_on_lifecycle_change(repository, &session);
            crate::accounts::carry_on::clear_when_closed(repository, &session);
            crate::accounts::asleep::note_sleep(repository, &session, false);
            note_stop(repository, params, &lifecycle);
            json!({
                "action": action,
                "keptAsleep": kept_asleep,
                "session": session,
                "transition": {
                    "kill": kill_to_value(&kill),
                    "session": session,
                },
            })
        }
        "/api/sleepSession" | "/api/killSession" => {
            let lifecycle = read_lifecycle_params(params)?;
            if endpoint_path == "/api/sleepSession" {
                let session = require_session(repository, &lifecycle)?;
                if crate::presentation::effective_lifecycle_state(&session) != "running"
                    && !(explicit_sleep(params) && sleeping_row_still_runs(&session))
                {
                    if explicit_sleep(params) {
                        note_stop(repository, params, &lifecycle);
                    }
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "notRunning", "session": session }),
                        presentation_session: None,
                    });
                }
            }
            /*
            CDXC:KeepAwake 2026-08-19:
            An AUTOMATIC sleep (a client's "Sleep inactive agents" sweep) loses to
            a live keep-awake lease, because the sweeping client cannot see that a
            phone is attached to this terminal. The decision belongs here rather
            than in each client's sweep: gxserver owns the lease, so every client's
            sweep gets the same answer without learning a new presentation field.

            A user-triggered Sleep bypasses these automatic-policy declines.
            The lifecycle guard above still rejects a stale request whose
            target is no longer running.

            CDXC:SessionChat 2026-08-21: a session holding queued chat
            prompts declines the same way. The scheduler can only deliver into a
            RUNNING session, so letting an inactivity sweep retire one would park
            the user's queued text until they happened to wake the session again.
            The queue is emptied by delivering it, not by sleeping through it.
            Rows that already failed do not count: they are waiting on the user,
            not on the agent.
            */
            if endpoint_path == "/api/sleepSession"
                && crate::session_keep_awake::sleep_trigger_is_automatic(
                    params.get("sleepTrigger").and_then(Value::as_str),
                )
            {
                let native_idle = crate::session_keep_awake::sleep_trigger_is_native_idle(
                    params.get("sleepTrigger").and_then(Value::as_str),
                );
                if (!native_idle
                    && crate::session_keep_awake::is_held_awake(
                        &lifecycle.project_id,
                        &lifecycle.session_id,
                    ))
                    || crate::session_chat_queue::session_has_pending_session_chat_queue(
                        repository.connection(),
                        &lifecycle.project_id,
                        &lifecycle.session_id,
                    )
                {
                    let session = require_session(repository, &lifecycle)?;
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "keptAwake", "session": session }),
                        presentation_session: None,
                    });
                }
                /*
                CDXC:SessionSleep 2026-08-22:
                A session that has never been active has never been prompted:
                `lastActiveAt` is written only when a session enters working or
                attention. An inactivity sweep has no idle time to measure on
                such a row, and sleeping it is destructive rather than thrifty —
                an agent publishes its session id at startup but writes no
                transcript until the first prompt, so waking one resumes a
                conversation that was never recorded and the terminal is lost.
                The decision lives here, next to the keep-awake decline, so every
                client's sweep gets the same answer. A user-triggered Sleep
                bypasses this inactivity-only decline.

                CDXC:Drafts 2026-08-28:
                A DRAFT is the one never-active session that IS safe to sleep,
                and the one it matters most for: it is by definition unprompted,
                so it would otherwise be the only session class that can never
                auto-sleep at all, and a user who opens several drafts would
                leave that many agent CLIs running forever. There is nothing to
                lose by killing its provider because there is no conversation —
                waking one relaunches the agent fresh from its stored launch
                plan (see `get_provider_restart_startup_text_for_session`)
                rather than resuming anything.
                */
                let session = require_session(repository, &lifecycle)?;
                if !session_has_ever_been_active(&session)
                    && !crate::agents::session_is_draft(&session)
                {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "neverActive", "session": session }),
                        presentation_session: None,
                    });
                }
                /*
                CDXC:SessionSleep 2026-09-24 DECISION:
                User: a session whose agent still has a background shell or monitor running (the grey
                dot) is not inactive, so Sleep Inactive, Close Inactive and Auto Sleep skip it. The
                decline lives here so every client's sweep gets the same answer; an explicit Sleep on
                the row still goes through.
                */
                if crate::presentation::session_background_work_detected_at(&session).is_some() {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "backgroundWork", "session": session }),
                        presentation_session: None,
                    });
                }
                /*
                CDXC:SessionSleep 2026-10-01 DECISION:
                User: "please don't sleep terminal sessions that have shell running or a question
                status". A session with an unanswered question card (the pink question dot) is
                waiting on the user, so every client's inactivity sweep is declined here too; an
                explicit Sleep on the row still goes through.
                Cards and (for Terminal-based Auto Sleep) Needs you to-dos put the pink dot there
                too, and one can open after the sweep picked the session.

                CDXC:SessionSleep 2026-12-29 DECISION:
                User (Q3568, "Yes, both, and its pink dot stays", GitHub #3244 point 5): an open
                Needs you to-do alone no longer holds a Native chat back from Native idle release
                (`sleepTrigger: nativeIdle`), because released Native chats keep their pink dot
                (`presentation/session_projection.rs`) and answering the to-do wakes the chat.
                Approvals, question cards, unanswered pages/forms, coordinator asks, owner asks,
                queued messages and background work still decline here, and Terminal-based Auto
                Sleep still declines open to-dos.
                */
                let key = (lifecycle.project_id.clone(), lifecycle.session_id.clone());
                let include_todos = !(native_idle && crate::acp::session_is_non_cli(&session));
                if crate::session_approval::session_has_question(&session)
                    || crate::coordinators::inbox_waits_on_user(
                        repository.connection(),
                        &key,
                        &session,
                        include_todos,
                    )
                {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "pendingQuestion", "session": session }),
                        presentation_session: None,
                    });
                }
                /*
                CDXC:SessionSleep 2026-12-22 WHY:
                GitHub #2078: a session waiting for an approval waits on the user exactly as one
                with an open question does, also after opening the chat acknowledged its attention
                to idle, so every client's inactivity sweep is declined; an explicit Sleep on the
                row still goes through. Some agents say they wait without leaving a card (Rovo
                Dev's permission question), which counts too.
                */
                if crate::session_approval::session_awaits_approval(
                    &session,
                    &crate::presentation::now_iso(),
                ) || crate::session_approval::session_agent_waits_on_user(&session)
                {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "pendingApproval", "session": session }),
                        presentation_session: None,
                    });
                }
                /*
                CDXC:SessionSleep 2026-10-21 DECISION:
                User: "let's please not sleep main coordinator when there's threads under it that
                are active". A coordinator with a thread that is working or waiting on a question
                or approval is declined here too, so every automatic sleep agrees with the sweep
                (server/src/session_auto_sleep.rs); an explicit Sleep on the row still goes through.
                */
                if crate::coordinators::coordinator_has_active_thread(
                    repository,
                    &lifecycle.project_id,
                    &lifecycle.session_id,
                ) {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "activeThreads", "session": session }),
                        presentation_session: None,
                    });
                }
                /*
                CDXC:Coordinators 2026-11-06 DECISION:
                User, of a thread put to sleep while it was still running a command, which the board
                then showed as parked: "why is board not up to date?? what can we do to avoid this
                please?". A coordinator's thread the supervisor reads as working (its transcript
                shows a turn running although its hooks say it stopped), or whose last turn left work
                it has not done (a background job's result, a task it stopped in the middle of, a
                turn cut off), is not inactive (server/src/coordinators/live.rs). An explicit Sleep
                on the row, or the coordinator's own sleep-inactive-threads, still goes through.
                */
                if crate::coordinators::thread_owes_work(
                    &lifecycle.project_id,
                    &lifecycle.session_id,
                ) {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "threadOwesWork", "session": session }),
                        presentation_session: None,
                    });
                }
                // Autopilot carries this chat on in a few minutes: CDXC:Autopilot 2026-12-23 in
                // autopilot/mod.rs.
                if crate::autopilot::nudge_due(&lifecycle.project_id, &lifecycle.session_id) {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "autopilotNudgeDue", "session": session }),
                        presentation_session: None,
                    });
                }
                /*
                CDXC:SessionSleep 2026-11-22 DECISION:
                User (Q4395, "sleep waits"): a Claude Code session that qualifies for built-in
                idle compaction (at or above Compact chats above on a warm 1-hour cache) waits
                until idle compaction finishes or the 1-hour cache window expires before automatic
                sleep puts it down. An explicit Sleep from the user still goes through.
                */
                let paths = get_gxserver_paths(None);
                if crate::agents::claude_idle_compaction::session_waiting_for_idle_compaction(
                    &paths,
                    &session,
                    chrono::Utc::now().timestamp_millis(),
                ) {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "awaitingIdleCompaction", "session": session }),
                        presentation_session: None,
                    });
                }
                // The same wait for a chat Ghostex itself compacts while idle (Antigravity,
                // OpenCode, Grok): CDXC:SessionSleep 2026-11-30 in agents/idle_compaction.rs.
                if crate::agents::idle_compaction::session_waiting_for_idle_compaction(
                    &session,
                    chrono::Utc::now().timestamp_millis(),
                ) {
                    return Ok(ZmxEndpointOutput {
                        created_workspace_terminal: None,
                        result: json!({ "declined": "awaitingIdleCompaction", "session": session }),
                        presentation_session: None,
                    });
                }
            }
            let target_lifecycle = if endpoint_path == "/api/sleepSession" {
                crate::session_chat_queue_hold::note_sleep(
                    params,
                    &lifecycle.project_id,
                    &lifecycle.session_id,
                );
                "sleeping"
            } else {
                "stopped"
            };
            let (kill, session) =
                kill_and_cache_session_provider(repository, &lifecycle, target_lifecycle)?;
            crate::accounts::quota_wait::clear_on_lifecycle_change(repository, &session);
            crate::accounts::carry_on::clear_when_closed(repository, &session);
            crate::accounts::asleep::note_sleep(repository, &session, !explicit_sleep(params));
            note_stop(repository, params, &lifecycle);
            // Claude's SessionEnd hook cannot post from a pane a sleep killed; the hook-free
            // comparison counts the observer's SessionEnd for it as expected (comparison.rs).
            if endpoint_path == "/api/sleepSession" {
                crate::hookless_activity::note_session_slept(
                    &lifecycle.project_id,
                    &lifecycle.session_id,
                );
            }
            json!({ "kill": kill_to_value(&kill), "session": session })
        }
        _ => {
            return Err(DomainStateError::not_found(format!(
                "{endpoint_path} is not a gxserver zmx lifecycle endpoint."
            ))
            .into());
        }
    };
    let presentation_session = session_target_from_lifecycle_result(&result);
    Ok(ZmxEndpointOutput {
        created_workspace_terminal: None,
        result,
        presentation_session,
    })
}

/// `/api/wakeSession` with `asleep` (added 2026-12-28): a closed session is listed again, asleep, so
/// its chat can be read without its agent; the next message sent to it wakes it, as for any sleeping
/// one (session_chat_send_wake.rs). One that isn't closed stays as it is.
/// SEE-ALSO: server/src/server/coordinator_open_http.rs (`read`).
fn bring_back_asleep(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> ZmxEndpointResult<Value> {
    let lifecycle = read_lifecycle_params(params)?;
    let session = require_session(repository, &lifecycle)?;
    if session.get("lifecycleState").and_then(Value::as_str) != Some("stopped") {
        return Ok(session);
    }
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(lifecycle.project_id));
    update.insert("sessionId".to_string(), json!(lifecycle.session_id));
    update.insert("lifecycleState".to_string(), json!("sleeping"));
    Ok(repository.update_session_for_lifecycle(&update)?)
}

/// A row that reads as sleeping while its session's daemon, or a Native chat's `acp-host`, is
/// still in the process table.
///
/// CDXC:SessionSleep 2026-12-17 WHY:
/// GitHub #1747: Native Claude chats listed as asleep (provider `missing`) still had their whole
/// tree running for 19-21 hours (zmx daemon, `acp-host`, `acp-child-watch`, Claude and its MCP
/// servers, 2.1 GB), and `ghostex sleep` answered ok without stopping anything because a row that
/// is not running was declined as `notRunning`. An explicit Sleep now stops what is still there; a
/// stopped row (the user's Close) is left alone, and only a process actually found counts (an
/// unreadable process table does not). Automatic sleeps still decline: a wake that is starting the
/// daemon (a coordinator's report, an open) has not written its row yet and must not be cut down;
/// once the daemon answers, the row reads running again and the ordinary idle rules apply.
/// SEE-ALSO: `sync_zmx_provider_existence` (server/session_state_sync.rs), which shows such a row
/// running again once its daemon answers.
/// A sleep the user (or an agent for them) asked for, not an automatic sweep's.
fn explicit_sleep(params: &Map<String, Value>) -> bool {
    !crate::session_keep_awake::sleep_trigger_is_automatic(
        params.get("sleepTrigger").and_then(Value::as_str),
    )
}

/// Keeps whether Ghostex's own idle release stopped the chat (`RELEASED_AT_KEY` in
/// agents/idle_compaction.rs). An automatic sleep that comes too late changes nothing; the user's
/// own, also of a chat that sleeps already, takes the mark off.
fn note_stop(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    lifecycle: &LifecycleParams,
) {
    let by_release = crate::session_keep_awake::sleep_trigger_is_native_idle(
        params.get("sleepTrigger").and_then(Value::as_str),
    );
    crate::agents::idle_compaction::note_stop(
        repository.connection(),
        &lifecycle.project_id,
        &lifecycle.session_id,
        by_release,
    );
}

pub(crate) fn sleeping_row_still_runs(session: &Value) -> bool {
    if crate::presentation::effective_lifecycle_state(session) != "sleeping" {
        return false;
    }
    let Ok(zmx_name) = provider_zmx_session_name(session) else {
        return false;
    };
    if has_pending_teardown(&zmx_name) {
        return false;
    }
    if zmx_session_daemon_socket_present(&zmx_name) == Some(true)
        || matches!(session_daemon_process_id(&zmx_name), Ok(Some(_)))
    {
        return true;
    }
    crate::acp::session_is_acp(session) && matches!(native_host_process(&zmx_name), Ok(Some(_)))
}

/// The live `ghostex acp-host` for `zmx_name`, from its lock or the process table; `Err` when that
/// can't be read, so that nobody takes "can't tell" for "gone".
pub(super) fn native_host_process(zmx_name: &str) -> Result<Option<u32>, ()> {
    let mut parts = zmx_name.split('-');
    let (Some(server_id), Some(project_id), Some(session_id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Ok(None);
    };
    let paths = get_gxserver_paths(None);
    crate::acp::find_running_host_pid(&paths, server_id, project_id, session_id, zmx_name)
}

/// The same question where "can't tell" matters: `None` for an unreadable table.
pub(super) fn native_host_runs(zmx_name: &str) -> Option<bool> {
    native_host_process(zmx_name)
        .ok()
        .map(|found| found.is_some())
}

/// Whether the session named by `params` is a closed one.
fn is_closed(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<bool, DomainStateError> {
    let lifecycle = read_lifecycle_params(params)?;
    Ok(repository
        .get_session(&lifecycle.project_id, &lifecycle.session_id)?
        .is_some_and(|session| {
            string_field(&session, "lifecycleState").as_deref() == Some("stopped")
        }))
}

/// Waits for any in-flight background teardown of the target session's provider to finish.
/// A request it cannot read is left to the endpoint's own validation to refuse.
fn wait_for_session_pending_teardown(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) {
    let Ok(lifecycle) = read_lifecycle_params(params) else {
        return;
    };
    let Ok(Some(session)) = repository.get_session(&lifecycle.project_id, &lifecycle.session_id)
    else {
        return;
    };
    let Ok(zmx_name) = provider_zmx_session_name(&session) else {
        return;
    };
    wait_for_pending_teardown(&zmx_name);
}

/// Stops a woken session's daemon that runs without its socket (`stop_orphaned_session_daemons`).
/// A request it cannot read is left to the wake's own checks to refuse.
#[cfg(unix)]
fn stop_orphaned_daemon_before_wake(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> ZmxEndpointResult<()> {
    let Ok(lifecycle) = read_lifecycle_params(params) else {
        return Ok(());
    };
    let Ok(Some(session)) = repository.get_session(&lifecycle.project_id, &lifecycle.session_id)
    else {
        return Ok(());
    };
    let Ok(zmx_name) = provider_zmx_session_name(&session) else {
        return Ok(());
    };
    wait_for_pending_teardown(&zmx_name);
    stop_orphaned_session_daemons(&zmx_name)
        .map(|_| ())
        .map_err(ZmxEndpointError::DependencyUnavailable)
}

/// Screen-state read for one session, by repository identity.
///
/// CDXC:AgentScreenDetection 2026-08-19: the truncation flag travels with
/// the text now. A capture that hit the cap lost its TAIL — the live screen —
/// so screen-state readers must not conclude anything from it.
pub(crate) fn read_zmx_session_history_capture(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> ZmxEndpointResult<ZmxHistoryCapture> {
    let lifecycle = LifecycleParams {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    let session = require_session(repository, &lifecycle)?;
    let zmx_name = provider_zmx_session_name(&session)?;
    // CDXC:AgentScreenDetection 2026-09-14 SEE-ALSO:
    // Codex readiness in session_chat_composer.rs distinguishes enabled input from disabled prompts using VT style. Keep the cached chat verdict on the same capture format as the send gate.
    let capture = if crate::session_chat_composer::session_chat_composer_agent_id(&session)
        .as_deref()
        == Some("codex")
    {
        read_zmx_session_screen_capture_vt(&zmx_name)
    } else {
        read_zmx_session_screen_capture(&zmx_name)
    };
    capture.map_err(ZmxEndpointError::DependencyUnavailable)
}

/// The session's screen as a VT capture whatever the agent, for a reader that needs the styling.
pub(crate) fn read_zmx_session_history_capture_vt(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> ZmxEndpointResult<ZmxHistoryCapture> {
    let lifecycle = LifecycleParams {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    let session = require_session(repository, &lifecycle)?;
    let zmx_name = provider_zmx_session_name(&session)?;
    read_zmx_session_screen_capture_vt(&zmx_name).map_err(ZmxEndpointError::DependencyUnavailable)
}

/*
CDXC:SessionChat 2026-08-24:
One `/api/sendSessionText` or `/api/sendSessionEnter` call, resolved against the
repository BEFORE anything is awaited — a rusqlite handle cannot be held across
an await point, and the awaited variant needs the queue's answer.
*/
pub struct ZmxQueuedSessionWrite {
    pub project_id: String,
    pub session_id: String,
    pub zmx_name: String,
    pub session: Value,
    /// `diagnosticInputSource`, carried through so the temporary input log keeps
    /// attributing the write to its caller instead of to the queue.
    pub source: String,
    pub text: String,
    /// `atPromptOnly`: written only while the terminal waits at its shell's prompt, which is
    /// emptied first.
    pub at_prompt_only: bool,
    pub asked: std::time::Instant,
}

pub fn read_zmx_queued_session_write(
    repository: &DomainRepository<'_>,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> ZmxEndpointResult<ZmxQueuedSessionWrite> {
    require_zmx()?;
    let lifecycle = read_lifecycle_params(params)?;
    let session = require_session(repository, &lifecycle)?;
    let zmx_name = provider_zmx_session_name(&session)?;
    let text = if endpoint_path == "/api/sendSessionEnter" {
        "\r".to_string()
    } else {
        read_interaction_text(params.get("text"), "sendSessionText")?
    };
    Ok(ZmxQueuedSessionWrite {
        project_id: lifecycle.project_id,
        session_id: lifecycle.session_id,
        zmx_name,
        session,
        source: read_diagnostic_input_source(params).to_string(),
        text,
        at_prompt_only: at_prompt_only(params),
        asked: std::time::Instant::now(),
    })
}

fn at_prompt_only(params: &Map<String, Value>) -> bool {
    params.get("atPromptOnly").and_then(Value::as_bool) == Some(true)
}

impl ZmxQueuedSessionWrite {
    fn steps(&self) -> Vec<crate::session_chat_send::SessionChatSendStep> {
        let mut steps = self.write_steps();
        if self.at_prompt_only {
            let asked = self.asked;
            steps.insert(
                0,
                crate::session_chat_send::SessionChatSendStep::GuardShellPrompt { asked },
            );
        }
        steps
    }

    fn write_steps(&self) -> Vec<crate::session_chat_send::SessionChatSendStep> {
        if self.at_prompt_only {
            let text = super::prompt_line_clear::interrupted_prompt_text(&self.text);
            return vec![crate::session_chat_send::SessionChatSendStep::Write(text)];
        }
        if crate::session_chat_composer::session_chat_composer_agent_id(&self.session).is_none() {
            return vec![super::prompt_line_clear::plain_shell_text_step(&self.text)];
        }
        vec![crate::session_chat_send::SessionChatSendStep::Write(
            self.text.clone(),
        )]
    }

    /// The unchanged `sendSession*` response shape. `exitCode` is 0 because the
    /// queue reports a refused burst as an error rather than as a zmx status.
    fn into_result(self) -> Value {
        send_result(0, self.session, &self.text, false, self.zmx_name)
    }

    /// Awaited delivery, used by the HTTP layer.
    pub async fn execute(self) -> ZmxEndpointResult<Value> {
        let steps = self.steps();
        crate::session_chat_send::execute_session_chat_send(
            &self.project_id,
            &self.session_id,
            &self.zmx_name,
            &self.source,
            steps,
        )
        .await
        .map_err(|error| match error.failure {
            crate::session_chat_send::SessionChatSendFailure::TerminalBusy => {
                ZmxEndpointError::Domain(DomainStateError {
                    code: super::TERMINAL_BUSY_CODE,
                    message: error.message,
                })
            }
            _ => ZmxEndpointError::DependencyUnavailable(error.message),
        })?;
        Ok(self.into_result())
    }

    /// Fire-and-forget enqueue, used by the synchronous in-process dispatch.
    pub fn enqueue(self) -> Value {
        crate::session_chat_send::enqueue_session_chat_send(
            &self.project_id,
            &self.session_id,
            &self.zmx_name,
            &self.source,
            self.steps(),
        );
        self.into_result()
    }
}

/*
CDXC:SessionChat 2026-08-26:
`/api/sendSessionMessage` — the automation prompt, the worktree first prompt,
the fork rename, the remote rename, and `gx sendMessage` — is the last writer of
the session's TUI input line that bypassed the per-session queue. It wrote its
text straight to the pty and slept a whole HTTP worker thread before the Enter,
so its bytes could land inside another sequence (and its own text/Enter pair
could be split by somebody else's job). It rides the queue now, as ONE job whose
settle is a queue step rather than a `thread::sleep`.

It also opens with the measured clear burst, as its own write plus the settle:
this endpoint types a whole message and submits it, so a draft on that line was
previously prepended to the message and submitted with it. The API shape is
unchanged — `submit`, `sendDelayMs` (same default and clamp), and the same
result object.
*/
pub struct ZmxQueuedSessionMessage {
    pub project_id: String,
    pub session_id: String,
    pub zmx_name: String,
    pub session: Value,
    /// `diagnosticInputSource`, carried through so every write of this job is
    /// still attributed to its caller instead of to the queue.
    pub source: String,
    pub text: String,
    pub submit: bool,
    pub send_delay_ms: u64,
}

/// How many times a sendSessionMessage job a prompt refused is run again once it closes.
const RETRY_AFTER_PROMPT: crate::session_chat_send::SessionChatSendStep =
    crate::session_chat_send::SessionChatSendStep::RetryAfterPrompt { tries_left: 3 };

/// Callers that widen the settle window past this are clamped, so a bad value
/// cannot park the session's queue.
const SEND_SESSION_MESSAGE_SUBMIT_DELAY_DEFAULT_MS: u64 = 150;
const SEND_SESSION_MESSAGE_SUBMIT_DELAY_MAX_MS: u64 = 2_000;

impl ZmxQueuedSessionMessage {
    fn read(
        lifecycle: &LifecycleParams,
        session: Value,
        zmx_name: String,
        source: &str,
        params: &Map<String, Value>,
    ) -> ZmxEndpointResult<Self> {
        Ok(Self {
            project_id: lifecycle.project_id.clone(),
            session_id: lifecycle.session_id.clone(),
            zmx_name,
            session,
            source: source.to_string(),
            text: read_interaction_text(params.get("text"), "sendSessionMessage")?,
            submit: params.get("submit").and_then(Value::as_bool) != Some(false),
            send_delay_ms: params
                .get("sendDelayMs")
                .and_then(Value::as_u64)
                .unwrap_or(SEND_SESSION_MESSAGE_SUBMIT_DELAY_DEFAULT_MS)
                .min(SEND_SESSION_MESSAGE_SUBMIT_DELAY_MAX_MS),
        })
    }

    /*
    CDXC:SessionChat 2026-07-04-17:02:
    Submit must be a separate zmx send after a short settle delay, never a
    trailing \r inside the same stdin burst. Bracketed-paste TUIs (Claude Code
    and similar composers) treat a \r that arrives in the same paste burst as
    newline text, leaving the message staged in the composer instead of
    submitted. The clear burst obeys the same rule for the same reason.
    */
    fn steps(&self) -> Vec<crate::session_chat_send::SessionChatSendStep> {
        let agent = crate::session_chat_composer::session_chat_composer_agent_id(&self.session);
        // Empryo opens its command palette on the Ctrl+K below and steers a running turn on a
        // bare Return, so it takes the chat send's own clear and submit (CDXC:SessionChat
        // 2026-10-06 in session_chat_send/steps.rs).
        if let Some(agent @ ("grok" | "empryo")) = agent.as_deref() {
            let mut steps = crate::session_chat_send::build_session_chat_message_steps(
                Some(agent),
                &self.text,
                &[],
                false,
            );
            let submit = steps.pop();
            if self.submit {
                steps.push(crate::session_chat_send::SessionChatSendStep::SleepMs(
                    self.send_delay_ms,
                ));
                steps.extend(submit);
            }
            steps.insert(0, RETRY_AFTER_PROMPT);
            return steps;
        }
        // CDXC:SessionChat 2026-12-03 WHY:
        // A plain shell on native Windows clears its input with PowerShell's own Ctrl+End/Ctrl+Home (`plain_shell_clear_input`): the agent Ctrl+U/Ctrl+K burst is inserted literally by its console reader, and the Escape used before 2026-12-03 entered PSReadLine's Vi command mode (the message then ran as Vi commands) or started an Alt chord in Emacs mode. Supersedes the 2026-09-26 Escape clear.
        let plain_shell_clear =
            super::prompt_line_clear::plain_shell_clear_input().filter(|_| agent.is_none());
        let mut steps = if let Some(clear) = plain_shell_clear {
            vec![
                crate::session_chat_send::SessionChatSendStep::Write(clear.to_string()),
                crate::session_chat_send::SessionChatSendStep::SleepMs(
                    crate::session_chat_send::SESSION_CHAT_CLEAR_INPUT_SETTLE_MS,
                ),
            ]
        } else {
            crate::session_chat_send::guard_clear_burst(
                agent.as_deref(),
                crate::session_chat_send::build_agent_tui_clear_input_steps(None, &self.text),
            )
        };
        // CDXC:SessionChat 2026-11-12 WHY: GitHub #555 review: this endpoint carries `ghostex
        // sendMessage`, automations, worktree first prompts and Ghostex's own typed commands (the
        // Claude diff-panel hide, /rename), and wrote their text and Return blind, so an approval
        // that was up took them as its answer. For an agent the guard can read, both are guarded
        // writes that need the input box ready with no prompt waiting (guarded_write.rs). The
        // Return checks the input box rather than the typed text, which a slow agent may not have
        // drawn yet, so a slow repaint never holds a message back. Nobody waits on this job, so a
        // job a prompt refused is run again once the prompt closes, its leftover cleared first
        // (RetryAfterPrompt, the 2026-11-12 WHY on `clear_refused_message_when_prompt_closes`).
        let write =
            |payload: String, guard: crate::session_chat_send::InputGuard| match agent.as_deref() {
                Some(agent) => crate::session_chat_send::SessionChatSendStep::GuardedWrite {
                    agent: Some(agent.to_string()),
                    guard,
                    payload,
                },
                None => crate::session_chat_send::SessionChatSendStep::Write(payload),
            };
        if agent.is_some() {
            steps.insert(0, RETRY_AFTER_PROMPT);
        }
        steps.push(write(
            if self.submit {
                crate::session_chat_send::disambiguate_agent_tui_submit_text(&self.text)
            } else if crate::session_chat_send::is_multiline_draft(&self.text) {
                // CDXC:TranscriptExport 2026-10-31 WHY:
                // Staged text is never sent, and a bare line break in a raw write is the Return key: a handoff's multi-line first message pressed Enter on Codex's "Update available" prompt in testing, which ran its "Update now". As one paste it is text to a composer and nothing to a prompt.
                crate::session_chat_send::wrap_terminal_bracketed_paste_text(&self.text)
            } else {
                self.text.clone()
            },
            crate::session_chat_send::InputGuard::InputBox,
        ));
        if self.submit {
            if self.send_delay_ms > 0 {
                steps.push(crate::session_chat_send::SessionChatSendStep::SleepMs(
                    self.send_delay_ms,
                ));
            }
            steps.push(write(
                crate::session_chat_send::SESSION_CHAT_SUBMIT.to_string(),
                crate::session_chat_send::InputGuard::ReturnFor(self.text.clone()),
            ));
        }
        steps
    }

    /// The unchanged `sendSessionMessage` response shape. `exitCode` is 0
    /// because the queue reports a refused burst as an error rather than as a
    /// zmx status.
    fn into_result(self) -> Value {
        let submit = self.submit;
        let mut value = send_result(0, self.session, &self.text, false, self.zmx_name);
        value
            .as_object_mut()
            .expect("send result object")
            .insert("submit".to_string(), Value::Bool(submit));
        value
    }

    /// Awaited delivery, used by the HTTP layer so its callers still learn that
    /// the terminal refused the message.
    pub async fn execute(self) -> ZmxEndpointResult<Value> {
        let steps = self.steps();
        crate::session_chat_send::execute_session_chat_send(
            &self.project_id,
            &self.session_id,
            &self.zmx_name,
            &self.source,
            steps,
        )
        .await
        .map_err(|error| ZmxEndpointError::DependencyUnavailable(error.message))?;
        self.capture_prompt_sent();
        Ok(self.into_result())
    }

    /// Awaited delivery that is never run again: no `RetryAfterPrompt` step, so a job a prompt or
    /// a missing input box refused answers with that refusal and is never typed later (only a
    /// leftover in the input box is cleared once the prompt closes), and only while no other write
    /// is queued or running for the session (`writes_pending` otherwise). For `ghostex
    /// clear-command`, whose caller must know whether the command was typed
    /// (server/session_clear_http.rs).
    pub async fn execute_once(
        self,
    ) -> Result<Value, crate::session_chat_send::SessionChatSendError> {
        let steps = self
            .steps()
            .into_iter()
            .filter(|step| {
                !matches!(
                    step,
                    crate::session_chat_send::SessionChatSendStep::RetryAfterPrompt { .. }
                )
            })
            .collect();
        crate::session_chat_send::execute_session_chat_send_if_idle(
            &self.project_id,
            &self.session_id,
            &self.zmx_name,
            &self.source,
            steps,
        )
        .await?;
        self.capture_prompt_sent();
        Ok(self.into_result())
    }

    /// Fire-and-forget enqueue, used by the synchronous in-process dispatch.
    pub fn enqueue(self) -> Value {
        crate::session_chat_send::enqueue_session_chat_send(
            &self.project_id,
            &self.session_id,
            &self.zmx_name,
            &self.source,
            self.steps(),
        );
        self.capture_prompt_sent();
        self.into_result()
    }

    /*
    CDXC:Telemetry 2026-08-26:
    `/api/sendSessionMessage` carries two very different things: real user
    prompts (automation runs, the worktree first prompt, `gx sendMessage`) and
    gxserver's own non-prompt writes (auto-title generation, the fork rename,
    the remote rename). `diagnosticInputSource` already distinguishes them —
    every caller tags itself — so the mapping is an explicit ALLOW table:
    unrecognised tags emit nothing rather than being guessed at. Counting a
    rename as a prompt would inflate every per-user prompt metric.
    */
    fn capture_prompt_sent(&self) {
        let Some(prompt_source) =
            crate::telemetry::prompt_source_for_diagnostic_input_source(&self.source)
        else {
            return;
        };
        crate::telemetry::prompt_sent(&self.session, prompt_source);
    }
}

pub fn read_zmx_queued_session_message(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> ZmxEndpointResult<ZmxQueuedSessionMessage> {
    require_zmx()?;
    let lifecycle = read_lifecycle_params(params)?;
    let session = require_session(repository, &lifecycle)?;
    let zmx_name = provider_zmx_session_name(&session)?;
    ZmxQueuedSessionMessage::read(
        &lifecycle,
        session,
        zmx_name,
        read_diagnostic_input_source(params),
        params,
    )
}

fn read_diagnostic_input_source(params: &Map<String, Value>) -> &str {
    params
        .get("diagnosticInputSource")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("external-api")
}

pub fn dispatch_zmx_session_interaction_endpoint(
    repository: &DomainRepository<'_>,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> ZmxEndpointResult<Value> {
    let zmx = require_zmx()?;
    let lifecycle = read_lifecycle_params(params)?;
    let session = require_session(repository, &lifecycle)?;
    let zmx_name = provider_zmx_session_name(&session)?;
    let diagnostic_source = read_diagnostic_input_source(params);
    match endpoint_path {
        "/api/readSessionText" => {
            let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
            let result = run_zmx_interaction_command(
                build_zmx_history_command(&zmx_name, &zmx.executable_path),
                ZmxCommandOptions {
                    allow_stdout_truncation: true,
                    stdout_limit_bytes: Some(GXSERVER_ZMX_HISTORY_STDOUT_LIMIT_BYTES),
                    ..ZmxCommandOptions::default()
                },
            )?;
            let mut output = Map::new();
            output.insert("capturedBytes".to_string(), json!(result.stdout.len()));
            output.insert(
                "limitBytes".to_string(),
                json!(GXSERVER_ZMX_HISTORY_STDOUT_LIMIT_BYTES),
            );
            output.insert("provider".to_string(), json!("zmx"));
            output.insert("session".to_string(), session);
            output.insert("source".to_string(), json!("history"));
            // Asked to pick a terminal for a command. A server that answers it also knows
            // `atPromptOnly` of `/api/sendSessionText`; an older one would type without looking.
            if params.get("withPrompt").and_then(Value::as_bool) == Some(true) {
                let at_prompt = super::zmx_session_is_at_prompt(&zmx_name);
                output.insert("atPrompt".to_string(), Value::Bool(at_prompt));
                let idle = at_prompt && super::zmx_session_is_idle(&zmx_name);
                output.insert("idle".to_string(), Value::Bool(idle));
            }
            let (text, suggestion) = super::read_text_suggestion::mark_claude_input_suggestion(
                agent.as_deref(),
                &zmx_name,
                result.stdout,
            );
            if let Some(suggestion) = suggestion {
                output.insert("inputSuggestion".to_string(), Value::String(suggestion));
            }
            output.insert("text".to_string(), Value::String(text));
            output.insert(
                "truncated".to_string(),
                Value::Bool(result.stdout_truncated),
            );
            if result.stdout_truncated {
                output.insert(
                    "truncatedReason".to_string(),
                    json!("historyOutputLimitExceeded"),
                );
            }
            output.insert("zmxName".to_string(), Value::String(zmx_name));
            Ok(Value::Object(output))
        }
        /*
        CDXC:SessionChat 2026-08-24: these two write raw bytes
        into the session's TUI input line, which is the same line an in-flight
        Session Chat send owns from its clear burst until its Enter, so they go
        through that per-session queue instead of straight to the pty. This
        synchronous dispatch enqueues without waiting; the HTTP layer takes the
        awaited path below so its callers still learn that the terminal refused
        the bytes.
        */
        "/api/sendSessionText" | "/api/sendSessionEnter" => {
            let text = if endpoint_path == "/api/sendSessionEnter" {
                "\r".to_string()
            } else {
                read_interaction_text(params.get("text"), "sendSessionText")?
            };
            Ok(ZmxQueuedSessionWrite {
                project_id: lifecycle.project_id.clone(),
                session_id: lifecycle.session_id.clone(),
                zmx_name,
                session,
                source: diagnostic_source.to_string(),
                text,
                at_prompt_only: at_prompt_only(params),
                asked: std::time::Instant::now(),
            }
            .enqueue())
        }
        "/api/sendSessionMessage" => Ok(ZmxQueuedSessionMessage::read(
            &lifecycle,
            session,
            zmx_name,
            diagnostic_source,
            params,
        )?
        .enqueue()),
        _ => Err(DomainStateError::not_found(format!(
            "{endpoint_path} is not a gxserver zmx session interaction endpoint."
        ))
        .into()),
    }
}

pub fn prepare_focus_session_renderer_command(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> ZmxEndpointResult<(Value, Map<String, Value>)> {
    let lifecycle = read_lifecycle_params(params)?;
    let session = require_session(repository, &lifecycle)?;
    let mut payload = params.clone();
    payload.insert("projectId".to_string(), json!(lifecycle.project_id));
    payload.insert("sessionId".to_string(), json!(lifecycle.session_id));
    Ok((session, payload))
}

pub fn merge_session_with_renderer_result(session: Value, result: Value) -> Value {
    let mut output = result.as_object().cloned().unwrap_or_default();
    output.insert("session".to_string(), session);
    Value::Object(output)
}

pub(crate) fn send_result(
    exit_code: i32,
    session: Value,
    text: &str,
    _submit: bool,
    zmx_name: String,
) -> Value {
    json!({
        "exitCode": exit_code,
        "provider": "zmx",
        "session": session,
        "textBytes": text.len(),
        "textLength": js_string_length(text),
        "zmxName": zmx_name,
    })
}

/*
CDXC:ServerApi 2026-06-22-07:09:
sendSessionText, sendSessionMessage, and sendSessionEnter report `textLength` through the TypeScript API contract. Count UTF-16 code units like JavaScript `string.length` while keeping send limits and `textBytes` byte-based.
*/
fn js_string_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/*
CDXC:SessionChat 2026-07-31:
Session Chat's server-side send queue reuses the exact zmx stdin path the
sendSession* endpoints use (`zmx send <session>` reading raw payload bytes
from stdin) instead of growing a second pty-write mechanism. One call = one
stdin burst; the queue owns all pacing (clear burst, bracketed-paste body,
separate delayed Enter) between bursts.
*/
/// CDXC:SessionChat 2026-09-16 WHY:
/// Escape and terminal controls must not wait for a fresh login shell to source the user's profile on every keystroke.
/// The bundled provider receives these bytes on stdin; the user's existing terminal shell owns their interpretation.
pub(crate) fn session_chat_zmx_write(zmx_name: &str, payload: &str) -> Result<i32, String> {
    use super::input_chunks::{
        unfinished_paste_end, zmx_input_chunks, ZMX_INPUT_DRAIN_WAIT, ZMX_INPUT_STALL_LIMIT,
        ZMX_SEND_BUFFER_FULL_MESSAGE,
    };
    let zmx = require_bundled_zmx()?;
    let write = |chunk: &str| {
        run_zmx_profileless_command(
            build_zmx_send_command(zmx_name, &zmx.executable_path),
            ZmxCommandOptions {
                stdin: Some(chunk.to_string()),
                ..ZmxCommandOptions::default()
            },
        )
        .map(|result| result.exit_code)
        .map_err(|error| match error {
            ZmxEndpointError::DependencyUnavailable(message) => message,
            ZmxEndpointError::Domain(error) => error.message,
        })
    };
    // Long input goes in pieces the daemon's input buffer can take (input_chunks.rs).
    let mut sent = 0;
    for chunk in zmx_input_chunks(payload) {
        let started = std::time::Instant::now();
        let outcome = loop {
            match write(chunk) {
                Err(message)
                    if message.contains(ZMX_SEND_BUFFER_FULL_MESSAGE)
                        && started.elapsed() < ZMX_INPUT_STALL_LIMIT =>
                {
                    std::thread::sleep(ZMX_INPUT_DRAIN_WAIT);
                }
                outcome => break outcome,
            }
        };
        match outcome {
            Ok(0) => sent += chunk.len(),
            outcome => {
                if let Some(end) = unfinished_paste_end(payload, sent) {
                    let _ = write(end);
                }
                return outcome;
            }
        }
    }
    Ok(0)
}

#[cfg(test)]
mod staged_message_tests {
    use super::*;

    fn message(text: &str, submit: bool) -> ZmxQueuedSessionMessage {
        ZmxQueuedSessionMessage {
            project_id: "P1".to_string(),
            session_id: "S1".to_string(),
            zmx_name: "S90-P1-S1".to_string(),
            session: json!({"agentId": "codex"}),
            source: "first-user-input-draft".to_string(),
            text: text.to_string(),
            submit,
            send_delay_ms: 0,
        }
    }

    fn writes(message: &ZmxQueuedSessionMessage) -> Vec<String> {
        message
            .steps()
            .into_iter()
            .filter_map(|step| step.written_payload().map(str::to_string))
            .collect()
    }

    #[test]
    fn a_staged_multi_line_draft_goes_as_one_paste_and_never_as_the_return_key() {
        let draft = "You are continuing from \"A\" in B.\n\n[A Handoff](/tmp/a.md)\n\n";
        let written = writes(&message(draft, false));
        let body = written.last().expect("the draft is written");
        assert_eq!(
            body,
            "\u{1b}[200~You are continuing from \"A\" in B.\r\r[A Handoff](/tmp/a.md)\r\r\u{1b}[201~"
        );
        // Nothing outside the paste frame is a line break, so nothing submits.
        assert!(written
            .iter()
            .all(|write| !matches!(write.as_str(), "\r" | "\n")));
    }

    #[test]
    fn a_one_line_staged_draft_is_still_typed_as_it_was() {
        let written = writes(&message("[A Handoff](/tmp/a.md) ", false));
        assert_eq!(
            written.last().map(String::as_str),
            Some("[A Handoff](/tmp/a.md) ")
        );
    }
}
