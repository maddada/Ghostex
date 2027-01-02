use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock},
};

use serde_json::{json, Map, Value};

use crate::{
    constants::GXSERVER_PROTOCOL_VERSION,
    domain::{DomainRepository, DomainStateError},
    session_status::compute_activity_update,
    toolchain::GxserverResolvedTool,
};

use super::*;

pub(crate) fn create_attach_session_metadata(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    context: &ZmxServerContext,
    agent_settings: &Map<String, Value>,
) -> ZmxEndpointResult<Value> {
    create_attach_session_metadata_with_observed_state(
        repository,
        params,
        context,
        agent_settings,
        ObservedProviderState::Unobserved,
    )
}

/// `create_attach_session_metadata`, told what this same request already
/// observed about the provider. See `ObservedProviderState`.
pub(crate) fn create_attach_session_metadata_with_observed_state(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    context: &ZmxServerContext,
    agent_settings: &Map<String, Value>,
    observed: ObservedProviderState,
) -> ZmxEndpointResult<Value> {
    let lifecycle = read_lifecycle_params(params)?;
    let existing_session = require_session(repository, &lifecycle)?;
    crate::server::stop_all_agents::check_start(repository, &existing_session)?;
    crate::server::note_started(&lifecycle.project_id, &lifecycle.session_id);
    let project = repository
        .get_project(&lifecycle.project_id)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!("Project {} does not exist.", lifecycle.project_id))
        })?;
    refuse_a_moving_coordinator(repository, &lifecycle)?;
    // A coordinator's thread whose worktree was cleaned up never runs in the project's folder.
    if let Some(message) = crate::work_mode::cleaned_thread_wake_refusal(&existing_session) {
        return Err(DomainStateError::bad_request(message).into());
    }
    let existing_session = crate::worktree_sessions::move_session_out_of_removed_worktree(
        repository,
        &project,
        &existing_session,
    )?
    .unwrap_or(existing_session);
    let cwd = string_field(&existing_session, "cwd").or_else(|| string_field(&project, "path"));
    let (probe, probed_session, zmx, zmx_name) =
        probe_and_cache_session_provider_with_observed_state(repository, &lifecycle, observed)?;
    if probe.lifecycle_state == "missing" {
        if let Some(message) = crate::joined_chat::moved_away::wake_refusal(&probed_session) {
            return Err(DomainStateError::bad_request(message).into());
        }
    }
    // The account check reads the row after the move, so a session on a removed or unusable account is
    // refused only when no other account can take it (CDXC:AgentProviders 2026-10-24 in wake_account.rs).
    let probed_session = if probe.lifecycle_state == "missing" {
        let session =
            crate::accounts::wake_account::rebind_exhausted(repository, &project, probed_session)?;
        crate::accounts::launch::validate_session(repository, &session)?;
        session
    } else {
        probed_session
    };
    let explicit_startup_text = normalize_optional_startup_text(params.get("startupText"));
    let queued_launch_startup_text = if explicit_startup_text.is_none() {
        get_queued_agent_launch_startup_text_for_session(&probed_session)
    } else {
        None
    };
    let probed_session = if probe.lifecycle_state == "missing"
        && explicit_startup_text.is_none()
        && queued_launch_startup_text.is_none()
    {
        crate::agents::seed_empryo_wake_session(
            repository,
            &project,
            probed_session,
            agent_settings,
        )?
    } else {
        probed_session
    };
    let (restart_startup_text, hub_refusal) =
        if explicit_startup_text.is_none() && queued_launch_startup_text.is_none() {
            get_provider_restart_startup_for_session(&project, &probed_session, agent_settings)
        } else {
            (None, None)
        };
    let startup_text = explicit_startup_text
        .clone()
        .or(queued_launch_startup_text.clone())
        .or(restart_startup_text)
        .map(|text| crate::accounts::default_login::route_around_signed_out_default(&text));
    let startup_text_disposition =
        decide_startup_text_disposition(&probe.lifecycle_state, startup_text.as_deref());
    let session_for_attach = if explicit_startup_text.is_none()
        && (queued_launch_startup_text.is_some() || probe.lifecycle_state == "exists")
    {
        consume_queued_agent_launch_startup_text(repository, &probed_session)?
    } else {
        probed_session.clone()
    };
    // CDXC:ChatImport 2026-12-03 WHY: a read-only imported chat (its agent transcript or folder is gone) is history only, so waking it never starts an agent; clients show any `restoreBlocked` as a session that cannot start, older phones included.
    let read_only_import = crate::chat_import::is_read_only_import(&probed_session);
    if probe.lifecycle_state == "missing"
        && (read_only_import || !cwd.as_deref().map(cwd_exists).unwrap_or(false))
    {
        let mut restore_blocked = Map::new();
        if let Some(cwd) = cwd.clone() {
            restore_blocked.insert("cwd".to_string(), Value::String(cwd));
        }
        restore_blocked.insert(
            "reason".to_string(),
            json!(if read_only_import {
                "readOnlyImport"
            } else {
                "missingCwd"
            }),
        );
        let mut attach = Map::new();
        attach.insert("provider".to_string(), json!("zmx"));
        attach.insert("providerState".to_string(), probe_to_value(&probe));
        attach.insert("restoreBlocked".to_string(), Value::Object(restore_blocked));
        attach.insert("session".to_string(), session_for_attach);
        maybe_insert_startup_text(
            &mut attach,
            &startup_text_disposition,
            startup_text.as_deref(),
        );
        attach.insert(
            "startupTextDisposition".to_string(),
            Value::String(startup_text_disposition),
        );
        if let Some(reason) = hub_refusal.as_deref() {
            attach.insert("hubRefusal".to_string(), Value::String(reason.to_string()));
        }
        attach.insert("zmxName".to_string(), Value::String(zmx_name));
        return Ok(Value::Object(attach));
    }

    let attach_command_input = ZmxAttachCommandInput {
        cwd: cwd.clone().unwrap_or_default(),
        global_session_ref: string_field(&probed_session, "globalRef"),
        gxserver_auth_token_file: Some(context.auth_token_file.clone()),
        gxserver_base_url: Some(context.base_url.clone()),
        gxserver_protocol_version: Some(GXSERVER_PROTOCOL_VERSION),
        prompt_editor: prompt_editor_mode_from_params(params)?,
        session_name: zmx_name.clone(),
        title: string_field(&session_for_attach, "title"),
        zmx_executable_path: zmx.executable_path,
    };
    /*
    This request just confirmed the provider is alive (real probe or a
    same-request observation), so the attach script's own `zmx list`
    existence pre-check is redundant: use the leaner started-variant, which
    is the normal script's exists-branch (title notice + require-existing
    attach) without the extra subprocess round trip inside the PTY. A probe
    that reported `missing` keeps the canonical script with its persistence
    notice and cwd fallback.
    */
    let attach_command = if probe.lifecycle_state == "exists" {
        build_started_zmx_attach_command(attach_command_input)
    } else {
        build_zmx_attach_command(attach_command_input)
    };
    let mut attach = Map::new();
    // CDXC:SessionChat 2026-09-21 WHY: `session` below is the stored record, whose icon lives in `launchSettings.icon` or, for an older custom-agent session, only in the project's custom agent list. The desktop decides Chat View support from the icon before any presentation row reaches it, so it gets the same resolved icon the sidebar projection publishes instead of re-deriving it from an agent id.
    if let Some(agent_icon) =
        crate::presentation::util::session_agent_icon(Some(&project), &session_for_attach)
    {
        attach.insert("agentIcon".to_string(), Value::String(agent_icon));
    }
    attach.insert("attachCommand".to_string(), Value::String(attach_command));
    if let Some(cwd) = cwd {
        attach.insert("cwd".to_string(), Value::String(cwd));
    }
    attach.insert(
        "persistenceSessionCreated".to_string(),
        Value::Bool(probe.lifecycle_state == "missing"),
    );
    attach.insert("provider".to_string(), json!("zmx"));
    attach.insert("providerState".to_string(), probe_to_value(&probe));
    attach.insert("session".to_string(), session_for_attach);
    maybe_insert_startup_text(
        &mut attach,
        &startup_text_disposition,
        startup_text.as_deref(),
    );
    attach.insert(
        "startupTextDisposition".to_string(),
        Value::String(startup_text_disposition),
    );
    if let Some(reason) = hub_refusal.as_deref() {
        attach.insert("hubRefusal".to_string(), Value::String(reason.to_string()));
    }
    attach.insert("zmxName".to_string(), Value::String(zmx_name));
    Ok(Value::Object(attach))
}

/// Running or not: a coordinator on its way to another computer has no agent here
/// (coordinator_move/mod.rs `start_refusal`).
fn refuse_a_moving_coordinator(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
) -> ZmxEndpointResult<()> {
    let key = (lifecycle.project_id.clone(), lifecycle.session_id.clone());
    match crate::coordinator_move::start_refusal(repository.connection(), &key)? {
        Some(message) => Err(DomainStateError::bad_request(message).into()),
        None => Ok(()),
    }
}

pub(crate) fn wake_requires_session_provider_start(attach: &Value) -> bool {
    attach.get("provider").and_then(Value::as_str) == Some("zmx")
        && attach
            .get("providerState")
            .and_then(|state| state.get("lifecycleState"))
            .and_then(Value::as_str)
            == Some("missing")
}

pub(crate) fn start_session_provider(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    context: &ZmxServerContext,
    agent_settings: &Map<String, Value>,
) -> ZmxEndpointResult<Value> {
    start_session_provider_with_observed_state(
        repository,
        params,
        context,
        agent_settings,
        ObservedProviderState::Unobserved,
    )
    .map(|(result, _)| result)
}

/// `start_session_provider`, told what this same request already observed about
/// the provider, and reporting back what the start itself observed so the
/// caller can skip a redundant probe of its own. See `ObservedProviderState`.
pub(crate) fn start_session_provider_with_observed_state(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    context: &ZmxServerContext,
    agent_settings: &Map<String, Value>,
    observed: ObservedProviderState,
) -> ZmxEndpointResult<(Value, ObservedProviderState)> {
    let lifecycle = read_lifecycle_params(params)?;
    let row = require_session(repository, &lifecycle)?;
    crate::server::stop_all_agents::check_start(repository, &row)?;
    crate::server::note_started(&lifecycle.project_id, &lifecycle.session_id);
    let project = repository
        .get_project(&lifecycle.project_id)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!("Project {} does not exist.", lifecycle.project_id))
        })?;
    // A coordinator's thread whose worktree was cleaned up never runs in the project's folder.
    if let Some(message) = crate::work_mode::cleaned_thread_wake_refusal(&row) {
        return Err(DomainStateError::bad_request(message).into());
    }
    refuse_a_moving_coordinator(repository, &lifecycle)?;
    // Never in a folder that is moving (project_folder_move/registry.rs).
    let session_cwd = require_session(repository, &lifecycle)?
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::to_string);
    crate::project_folder_move::refuse_if_moving(&lifecycle.project_id, session_cwd.as_deref())?;
    crate::worktree_sessions::move_session_out_of_removed_worktree(
        repository,
        &project,
        &require_session(repository, &lifecycle)?,
    )?;
    let (probe, probed_session, zmx, zmx_name) =
        probe_and_cache_session_provider_with_observed_state(repository, &lifecycle, observed)?;
    if probe.lifecycle_state == "missing" {
        if let Some(message) = crate::joined_chat::moved_away::wake_refusal(&probed_session) {
            return Err(DomainStateError::bad_request(message).into());
        }
    }
    // The account check reads the row after the move, so a session on a removed or unusable account is
    // refused only when no other account can take it (CDXC:AgentProviders 2026-10-24 in wake_account.rs).
    let probed_session = if probe.lifecycle_state == "missing" {
        let session =
            crate::accounts::wake_account::rebind_exhausted(repository, &project, probed_session)?;
        crate::accounts::launch::validate_session(repository, &session)?;
        session
    } else {
        probed_session
    };
    let explicit_startup_text = normalize_optional_startup_text(params.get("startupText"));
    let queued_launch_startup_text = if explicit_startup_text.is_none() {
        get_queued_agent_launch_startup_text_for_session(&probed_session)
    } else {
        None
    };
    let mut probed_session = if probe.lifecycle_state == "missing"
        && explicit_startup_text.is_none()
        && queued_launch_startup_text.is_none()
    {
        crate::agents::seed_empryo_wake_session(
            repository,
            &project,
            probed_session,
            agent_settings,
        )?
    } else {
        probed_session
    };
    let explicit_hub_refusal = params
        .get("hubRefusal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let (restart_startup_text, restart_hub_refusal) =
        if explicit_startup_text.is_none() && queued_launch_startup_text.is_none() {
            get_provider_restart_startup_for_session(&project, &probed_session, agent_settings)
        } else {
            (None, None)
        };
    let hub_refusal = explicit_hub_refusal.or(restart_hub_refusal);
    let startup_text = explicit_startup_text
        .clone()
        .or(queued_launch_startup_text)
        .or(restart_startup_text)
        .map(|text| crate::accounts::default_login::route_around_signed_out_default(&text));
    let startup_text_disposition =
        decide_startup_text_disposition(&probe.lifecycle_state, startup_text.as_deref());
    let should_start_with_startup_text =
        startup_text_disposition == "queueAfterTerminalReady" && startup_text.is_some();
    let should_start_plain_terminal = probe.lifecycle_state == "missing"
        && startup_text_disposition == "none"
        && string_field(&probed_session, "kind").as_deref() == Some("terminal");
    if !should_start_with_startup_text && !should_start_plain_terminal {
        /*
        Nothing was launched, so this call observed nothing beyond the probe it
        was handed: the caller keeps its own authoritative probe.
        */
        return Ok((
            json!({
                "provider": "zmx",
                "providerState": probe_to_value(&probe),
                "session": if explicit_startup_text.is_none() && has_queued_agent_launch_startup_text(&probed_session) {
                    consume_queued_agent_launch_startup_text(repository, &probed_session)?
                } else {
                    probed_session
                },
                "started": false,
                "startupTextDisposition": startup_text_disposition,
                "zmxName": zmx_name,
            }),
            ObservedProviderState::Unobserved,
        ));
    }
    let cwd = string_field(&probed_session, "cwd").or_else(|| string_field(&project, "path"));
    let Some(cwd) = cwd.clone().filter(|path| cwd_exists(path)) else {
        return Err(ZmxEndpointError::DependencyUnavailable(match cwd {
            Some(cwd) => format!("It can't start because its folder can't be reached: {cwd}."),
            None => "It can't start because it has no folder.".to_string(),
        }));
    };
    // The daemon runs from a copy of the app that outlives updates (zmx/session_host.rs).
    let zmx = super::session_daemon_zmx(zmx);
    // A daemon and its agent are launched from here on: whatever was seen of the agent before is
    // about one that is gone (CDXC:SessionStatus 2026-11-10 in session_chat_agent_gone_activity.rs).
    crate::session_chat_start_failure::forget_agent_gone(
        &lifecycle.project_id,
        &lifecycle.session_id,
    );
    crate::session_chat_start_failure::forget_start_failure_report(
        &lifecycle.project_id,
        &lifecycle.session_id,
    );
    crate::agents::forget_failed_draft_switch(&lifecycle.project_id, &lifecycle.session_id);
    let mut launched_acp: Option<(String, Option<crate::acp::AcpApprovalLevel>)> = None;
    // The start calls this once it is this request's turn: only then is it known whether the session
    // gets a new token (security/session_tokens.rs).
    let api_chat = crate::agents::is_gbot_api_chat(
        probed_session
            .get("runtimeSettings")
            .and_then(Value::as_object),
    ) || startup_text
        .as_deref()
        .is_some_and(crate::agents::starts_in_api_chat_sandbox);
    let session_token_file = |launch_env: &[(&'static str, String)], nothing_runs| {
        crate::security::session_token_file_for_launch(
            &lifecycle.project_id,
            &lifecycle.session_id,
            launch_env,
            nothing_runs,
            api_chat,
        )
        .map_err(|error| {
            ZmxEndpointError::DependencyUnavailable(format!(
                "Could not write the session's key file: {error}"
            ))
        })
    };
    // Asked after the token, which it is made from.
    let channel_secret_file = |nothing_runs| {
        crate::acp::channel::secret_file_for_launch(
            &context.auth_token_file,
            &lifecycle.project_id,
            &lifecycle.session_id,
            nothing_runs,
        )
    };
    type StartCommand<'a> = Box<dyn FnOnce(bool) -> ZmxEndpointResult<String> + 'a>;
    let command: StartCommand<'_> = if should_start_with_startup_text {
        crate::agent_folder_trust::trust_session_folder_before_launch(
            repository,
            &lifecycle.project_id,
            &lifecycle.session_id,
            &probed_session,
            &cwd,
        );
        let startup_text = startup_text.unwrap_or_default();
        crate::agent_folder_trust::allow_ghostex_in_codex_before_launch(
            &probed_session,
            crate::agent_folder_trust::codex_launches_at_full_access(&startup_text),
        );
        // OpenCode's TUI opens its conversation only when it exists already (GitHub #538).
        crate::session_chat_opencode::create_before_terminal_launch(
            &probed_session,
            Some(&project),
            &startup_text,
        );
        let startup_text =
            if crate::session_chat_composer::session_chat_composer_agent_id(&probed_session)
                .as_deref()
                == Some("grok")
            {
                super::grok_startup::restart_after_update(
                    &startup_text,
                    &zmx.executable_path,
                    &zmx_name,
                )
            } else {
                startup_text
            };
        // A thread another computer's coordinator started here keeps that coordinator on the
        // session (GitHub #523, coordinators/launch_env.rs).
        let remote_coordinator =
            crate::coordinators::remote_coordinator_of_session(&probed_session);
        let coordinator_environment = crate::coordinators::coordinator_launch_environment(
            repository.db,
            &lifecycle.project_id,
            &lifecycle.session_id,
            params
                .get(crate::coordinators::COORDINATOR_THREAD_OF_PARAM)
                .and_then(Value::as_str)
                .or(remote_coordinator.as_deref()),
            |project_id, session_id| {
                repository
                    .get_session(project_id, session_id)
                    .ok()
                    .flatten()
                    .and_then(|session| string_field(&session, "globalRef"))
            },
        );
        let mut launch_env = coordinator_environment;
        if !launch_env
            .iter()
            .any(|(key, _)| *key == crate::coordinators::COORDINATOR_ROLE_ENV)
            && (params.get(crate::coordinators::WORKER_SESSION_PARAM) == Some(&Value::Bool(true))
                || crate::coordinators::is_worker_session(repository.db, &probed_session))
        {
            launch_env.push((crate::coordinators::WORKER_SESSION_ENV, "1".to_string()));
        }
        let agent = crate::session_chat_composer::session_chat_composer_agent_id(&probed_session);
        if agent.as_deref() == Some("codex") {
            launch_env.extend(crate::codex_workers::launch_environment(
                &probed_session,
                &startup_text,
                &launch_env,
            ));
        }
        launched_acp = crate::acp::acp_family_from_launch_command(&startup_text).map(|family| {
            (
                family,
                crate::acp::acp_approval_level_from_launch_command(&startup_text),
            )
        });
        // Pre-launch `runtimeSettings` adjustments must commit to SQLite (and refresh
        // `probed_session` so the post-start update cannot restore stale keys) BEFORE zmx starts:
        // 1. The host's channel hands it the saved level as soon as it connects, so a chat that
        //    follows the level settings has its saved level brought in line before it starts
        //    (CDXC:NativeApprovals 2026-12-18 in acp/approval/level.rs `saved_level_counts`).
        // 2. A fresh Codex launch that discards an earlier unwritten thread id clears that stale
        //    id first so the new Codex's hooks are accepted at once instead of rejected as a
        //    passive identity conflict (CDXC:SessionIdentity 2026-12-27 in agents/resume_plan.rs).
        let clear_unwritten_codex_identity =
            crate::agents::codex_launch_discards_unwritten_identity(
                &project,
                &probed_session,
                agent_settings,
                &startup_text,
            );
        if launched_acp.is_some() || clear_unwritten_codex_identity {
            let mut runtime_settings = probed_session
                .get("runtimeSettings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut runtime_changed = false;
            if let Some((_, level)) = launched_acp.as_ref() {
                runtime_changed |=
                    crate::acp::approval::follow_settings_level(&mut runtime_settings, *level);
            }
            if clear_unwritten_codex_identity {
                runtime_changed |= runtime_settings.remove("agentSessionId").is_some();
                runtime_changed |= runtime_settings.remove("agentSessionPath").is_some();
                runtime_changed |= runtime_settings.remove("codexRewindProcessId").is_some();
            }
            if runtime_changed {
                let mut update = Map::new();
                update.insert("projectId".to_string(), json!(lifecycle.project_id));
                update.insert("sessionId".to_string(), json!(lifecycle.session_id));
                update.insert(
                    "runtimeSettings".to_string(),
                    Value::Object(runtime_settings.clone()),
                );
                repository.update_session_for_lifecycle(&update)?;
                if let Some(slot) = probed_session.get_mut("runtimeSettings") {
                    *slot = Value::Object(runtime_settings);
                }
                if clear_unwritten_codex_identity {
                    super::invalidate_zmx_process_identity_cache();
                }
            }
        }
        let has_host = crate::acp::session_is_acp(&probed_session) || launched_acp.is_some();
        let startup_text = if !has_host
            && agent.as_deref() == Some("claude")
            && launch_env.iter().any(|(key, _)| {
                matches!(
                    *key,
                    crate::coordinators::COORDINATOR_ROLE_ENV
                        | crate::coordinators::WORKER_SESSION_ENV
                )
            }) {
            crate::agents::claude_managed_settings::with_terminal_settings(startup_text)
        } else {
            startup_text
        };
        let mut input = ZmxRunCommandInput {
            cwd,
            global_session_ref: string_field(&probed_session, "globalRef"),
            gxserver_auth_token_file: Some(context.auth_token_file.clone()),
            gxserver_base_url: Some(context.base_url.clone()),
            gxserver_protocol_version: Some(GXSERVER_PROTOCOL_VERSION),
            prompt_editor: prompt_editor_mode_from_params(params)?,
            session_name: zmx_name.clone(),
            startup_text,
            zmx_executable_path: zmx.executable_path.clone(),
            coordinator_environment: launch_env,
            session_token_file: None,
        };
        Box::new(move |nothing_runs| {
            input.session_token_file =
                session_token_file(&input.coordinator_environment, nothing_runs)?;
            if let Some(file) = has_host
                .then(|| channel_secret_file(nothing_runs))
                .flatten()
            {
                input.coordinator_environment.push((
                    crate::acp::channel::ACP_CHANNEL_SECRET_FILE_ENV,
                    file.to_string_lossy().into_owned(),
                ));
            }
            Ok(build_zmx_run_command(input))
        })
    } else {
        let mut input = ZmxShellProviderCommandInput {
            cwd,
            global_session_ref: string_field(&probed_session, "globalRef"),
            gxserver_auth_token_file: Some(context.auth_token_file.clone()),
            gxserver_base_url: Some(context.base_url.clone()),
            gxserver_protocol_version: Some(GXSERVER_PROTOCOL_VERSION),
            prompt_editor: prompt_editor_mode_from_params(params)?,
            session_name: zmx_name.clone(),
            zmx_executable_path: zmx.executable_path.clone(),
            session_token_file: None,
        };
        Box::new(move |nothing_runs| {
            input.session_token_file = session_token_file(&[], nothing_runs)?;
            Ok(build_zmx_shell_provider_command(input))
        })
    };
    let was_stopped_before_start =
        string_field(&probed_session, "lifecycleState").as_deref() == Some("stopped");
    // Asked again inside the start gate: it may have been packed since this start began.
    let still_here = || refuse_a_moving_coordinator(repository, &lifecycle);
    let start = match run_zmx_start_command(&zmx_name, &zmx.executable_path, still_here, command) {
        Ok(start) => start,
        Err(error) => {
            crate::telemetry::reliability_error_for_session_at(
                if cfg!(windows) {
                    "wmx_start_failed"
                } else {
                    "session_launch_failed"
                },
                &probed_session,
                Some("start_command"),
            );
            return Err(error);
        }
    };
    if !was_stopped_before_start {
        let current = repository.get_session(&lifecycle.project_id, &lifecycle.session_id)?;
        let closed_while_starting = current
            .as_ref()
            .is_none_or(|row| string_field(row, "lifecycleState").as_deref() == Some("stopped"));
        if closed_while_starting {
            spawn_background_draft_kill(zmx_name.clone(), zmx.executable_path.clone());
            return Ok((
                json!({
                    "exitCode": start.result.exit_code,
                    "provider": "zmx",
                    "providerState": missing_provider_state_patch(&probed_session, &now_iso())?,
                    "session": current.unwrap_or(probed_session),
                    "started": false,
                    "startupTextDisposition": startup_text_disposition,
                    "zmxName": zmx_name,
                }),
                ObservedProviderState::Missing,
            ));
        }
    }
    // CDXC:SessionChat 2026-09-28 WHY: A new terminal is not the screen a slash command's output was being read from. A capture left open read the restore banner as that command's result and replaced it (observed 2026-09-28 with Hermes's `/compress`).
    crate::session_chat_app_command::stop_local_command_output(
        &lifecycle.project_id,
        &lifecycle.session_id,
    );
    let provider_state = ProviderProbe {
        error: None,
        lifecycle_state: "exists".to_string(),
        probed_at: now_iso(),
        zmx_name: zmx_name.clone(),
    };
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(lifecycle.project_id));
    update.insert("sessionId".to_string(), json!(lifecycle.session_id));
    update.insert("lifecycleState".to_string(), json!("running"));
    update.insert(
        "providerState".to_string(),
        Value::Object(started_provider_state_patch(
            &probed_session,
            &provider_state,
            &zmx.executable_path,
        )?),
    );
    if explicit_startup_text.is_none() {
        if let Some(launch_settings) =
            launch_settings_with_consumed_agent_launch_startup_text(&probed_session)
        {
            update.insert("launchSettings".to_string(), Value::Object(launch_settings));
        }
    }
    // Keep stored `nonCliMode`/`acpMode`/`acpFamily` aligned with the `acp-host` command that was
    // actually launched (e.g. an older sleeping session whose `resume_plan` fell back to the
    // global `agentSessionMode` default).
    if let Some((family, approval_level)) = launched_acp.as_ref() {
        let mut runtime_settings = probed_session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let followed =
            crate::acp::approval::follow_settings_level(&mut runtime_settings, *approval_level);
        if crate::acp::apply_acp_runtime_settings(&mut runtime_settings, family, *approval_level)
            || followed
        {
            update.insert(
                "runtimeSettings".to_string(),
                Value::Object(runtime_settings),
            );
        }
    }
    let session = repository.update_session_for_lifecycle(&update)?;
    /*
    CDXC:Drafts 2026-08-28:
    An agent CLI has just been launched into this pane, so re-arm layer 1 of
    CDXC:AgentScreenDetection for a DRAFT. `/api/wakeSession` already does
    this for itself further up the lifecycle dispatch, but a cold desktop attach
    and the provider restart inside `/api/switchDraftAgent` both land HERE and
    never touch the wake path — which left the CLI's startup spinner free to
    paint a working title, stamp `lastActiveAt`, and PROMOTE a draft the user
    had not typed a single character into.

    Scoped to drafts: an ordinary session's activity is untouched, exactly as
    before.
    */
    let session = crate::agents::arm_draft_launch_activity_suppression(repository, &session)?;
    if crate::agentbox::is_agentbox_session(&session) {
        crate::agentbox::wake_agentbox_activity_poller();
    }
    crate::session_chat_empryo_tabs::select_empryo_own_tab_after_start(&session, None);
    let native_without_host = launched_acp.is_none() && crate::acp::session_is_acp(&probed_session);
    // A client that read the attach metadata first (the desktop's restore, `ghostex attach`) hands
    // back only its `startupText`, so the refusal behind that text is looked up again: the check
    // made for the metadata is still kept (accounts/hub/mod.rs `checked_logins`), so this asks the
    // hub nothing new.
    let hub_refusal = hub_refusal.or_else(|| {
        (native_without_host && explicit_startup_text.is_some())
            .then(|| {
                crate::accounts::test_server_home::session_start_refusal(
                    &crate::paths::get_gxserver_paths(None),
                    &probed_session,
                )
            })
            .flatten()
    });
    if let Some((family, _)) = launched_acp.as_ref() {
        crate::acp::startup_error::clear(&lifecycle.project_id, &lifecycle.session_id);
        crate::acp::startup_error::note_host_launch(
            &lifecycle.project_id,
            &lifecycle.session_id,
            family,
        );
    } else if native_without_host {
        if let Some(reason) = hub_refusal.as_deref() {
            let family = crate::acp::session_acp_family(&probed_session).unwrap_or_default();
            crate::acp::startup_error::record(
                &lifecycle.project_id,
                &lifecycle.session_id,
                &family,
                reason,
                false,
            );
        } else if !crate::acp::channel::runs_elsewhere(&probed_session)
            && !crate::agents::session_is_draft(&probed_session)
        {
            // The chat waits for a Native agent this start did not bring: watched like one that
            // never came up, so it ends in the card with Try again, not in Starting for good.
            crate::acp::startup_error::clear(&lifecycle.project_id, &lifecycle.session_id);
            crate::acp::startup_error::note_host_launch(
                &lifecycle.project_id,
                &lifecycle.session_id,
                &crate::acp::session_acp_family(&probed_session).unwrap_or_default(),
            );
        }
    }
    let mut output = json!({
        "exitCode": start.result.exit_code,
        "provider": "zmx",
        "providerState": probe_to_value(&provider_state),
        "session": session,
        "started": true,
        "startupTextDisposition": startup_text_disposition,
        "zmxName": zmx_name,
    });
    if let Some(reason) = hub_refusal.as_deref() {
        output["hubRefusal"] = Value::String(reason.to_string());
    }
    Ok((
        output,
        if start.observed_alive {
            ObservedProviderState::Exists
        } else {
            ObservedProviderState::Unobserved
        },
    ))
}

pub(crate) fn probe_and_cache_session_provider(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
) -> ZmxEndpointResult<(ProviderProbe, Value, GxserverResolvedTool, String)> {
    probe_and_cache_session_provider_with_observed_state(
        repository,
        lifecycle,
        ObservedProviderState::Unobserved,
    )
}

/// `probe_and_cache_session_provider`, reusing a provider state this same
/// request observed milliseconds ago instead of spawning another `zmx list`.
/// The cached row is written exactly as the equivalent real probe would have
/// written it. See `ObservedProviderState`.
pub(crate) fn probe_and_cache_session_provider_with_observed_state(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    observed: ObservedProviderState,
) -> ZmxEndpointResult<(ProviderProbe, Value, GxserverResolvedTool, String)> {
    let session = require_session(repository, lifecycle)?;
    let zmx = require_zmx()?;
    let zmx_name = provider_zmx_session_name(&session)?;
    let probe = match observed {
        ObservedProviderState::Unobserved => {
            wait_for_pending_teardown(&zmx_name);
            probe_zmx_session(&zmx_name, &zmx.executable_path)
        }
        ObservedProviderState::Exists => observed_provider_probe(&zmx_name, "exists"),
        ObservedProviderState::Missing => observed_provider_probe(&zmx_name, "missing"),
    };
    let lifecycle_state = reconcile_domain_lifecycle_from_provider_probe(
        string_field(&session, "lifecycleState")
            .as_deref()
            .unwrap_or("unknown"),
        &probe.lifecycle_state,
    );
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(lifecycle.project_id));
    update.insert("sessionId".to_string(), json!(lifecycle.session_id));
    update.insert("lifecycleState".to_string(), json!(lifecycle_state));
    update.insert(
        "providerState".to_string(),
        Value::Object(provider_state_patch(&session, &probe)?),
    );
    let updated = repository.update_session_for_lifecycle(&update)?;
    Ok((probe, updated, zmx, zmx_name))
}

type TeardownBarrier = Arc<(Mutex<bool>, Condvar)>;

fn pending_teardowns() -> &'static Mutex<HashMap<String, Vec<TeardownBarrier>>> {
    static PENDING_TEARDOWNS: OnceLock<Mutex<HashMap<String, Vec<TeardownBarrier>>>> =
        OnceLock::new();
    PENDING_TEARDOWNS.get_or_init(Default::default)
}

/// RAII guard for an in-flight background provider teardown of `zmx_name`. Always removes only
/// its own barrier from the per-name queue and notifies every waiter on drop, including on panic
/// unwind, so an early error in a successor teardown never hides a still-running predecessor.
pub(crate) struct PendingTeardownGuard {
    zmx_name: String,
    barrier: TeardownBarrier,
}

impl PendingTeardownGuard {
    /// Whether this guard is still the newest registered teardown for its `zmx_name`.
    fn is_latest(&self) -> bool {
        let map = pending_teardowns()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.get(&self.zmx_name)
            .and_then(|queue| queue.last())
            .is_some_and(|last| Arc::ptr_eq(last, &self.barrier))
    }
}

impl Drop for PendingTeardownGuard {
    fn drop(&mut self) {
        {
            let mut map = pending_teardowns()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(queue) = map.get_mut(&self.zmx_name) {
                queue.retain(|entry| !Arc::ptr_eq(entry, &self.barrier));
                if queue.is_empty() {
                    map.remove(&self.zmx_name);
                }
            }
        }
        let (lock, cvar) = &*self.barrier;
        let mut done = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *done = true;
        cvar.notify_all();
    }
}

/// Registers an in-flight background teardown barrier for `zmx_name`. Returns all earlier pending
/// barriers for the same `zmx_name` so the new teardown chains behind every active predecessor
/// before running and before releasing its own guard.
pub(crate) fn begin_background_teardown(
    zmx_name: &str,
) -> (PendingTeardownGuard, Vec<TeardownBarrier>) {
    let barrier: TeardownBarrier = Arc::new((Mutex::new(false), Condvar::new()));
    let previous = {
        let mut map = pending_teardowns()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let queue = map.entry(zmx_name.to_string()).or_default();
        let previous = queue.clone();
        queue.push(barrier.clone());
        previous
    };
    (
        PendingTeardownGuard {
            zmx_name: zmx_name.to_string(),
            barrier,
        },
        previous,
    )
}

fn wait_for_barrier(barrier: &TeardownBarrier) {
    let (lock, cvar) = &**barrier;
    let mut done = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while !*done {
        done = cvar
            .wait(done)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

/// Blocks until any in-flight background teardown for `zmx_name` has finished (including any
/// chained teardown registered while waiting). Returns immediately when none is pending.
pub(crate) fn wait_for_pending_teardown(zmx_name: &str) {
    loop {
        let barriers = {
            let map = pending_teardowns()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.get(zmx_name).cloned()
        };
        let Some(barriers) = barriers else {
            return;
        };
        for barrier in barriers {
            wait_for_barrier(&barrier);
        }
    }
}

/// Blocks until every currently pending background teardown across all sessions finishes
/// (used by `/api/control/stopAll` so daemons finish exiting before gxserver stops).
pub(crate) fn wait_for_all_pending_teardowns() {
    loop {
        let barriers: Vec<TeardownBarrier> = {
            let map = pending_teardowns()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.values()
                .flat_map(|queue| queue.iter().cloned())
                .collect()
        };
        if barriers.is_empty() {
            return;
        }
        for barrier in barriers {
            wait_for_barrier(&barrier);
        }
    }
}

/// Whether `zmx_name` currently has a background teardown in flight.
pub(crate) fn has_pending_teardown(zmx_name: &str) -> bool {
    let map = pending_teardowns()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.get(zmx_name).is_some_and(|queue| !queue.is_empty())
}

struct BackgroundTeardownContext {
    project_id: String,
    session_id: String,
    lifecycle_state: String,
    db_path: Option<PathBuf>,
    server_id: String,
}

type BackgroundTeardownPayload = (
    String,
    String,
    PendingTeardownGuard,
    Vec<TeardownBarrier>,
    Option<BackgroundTeardownContext>,
);

pub(crate) struct PendingBackgroundKill {
    zmx_name: String,
    zmx_executable_path: String,
    teardown_guard: PendingTeardownGuard,
    previous_teardown: Vec<TeardownBarrier>,
    context: Option<BackgroundTeardownContext>,
}

impl PendingBackgroundKill {
    /// Launches the background `zmx kill` teardown after its SQLite transaction commits.
    pub(crate) fn spawn(self) {
        spawn_background_teardown_with_barrier(
            self.zmx_name,
            self.zmx_executable_path,
            self.teardown_guard,
            self.previous_teardown,
            self.context,
        );
    }
}

fn zmx_for_close(repository: &DomainRepository<'_>) -> ZmxEndpointResult<GxserverResolvedTool> {
    #[cfg(test)]
    if let Some(zmx) = close_test_zmx::for_database(repository) {
        return Ok(zmx);
    }
    #[cfg(not(test))]
    let _ = repository;
    require_zmx()
}

/// A `zmx` that does nothing, for tests that close sessions where none is bundled. It counts only
/// for closes in the test's own folder: a test that shares the process keeps its missing zmx.
#[cfg(test)]
pub(crate) mod close_test_zmx {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use super::{DomainRepository, GxserverResolvedTool};

    static FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    fn real(path: &Path) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    }

    pub(crate) fn install(folder: &Path) {
        FOLDERS.lock().expect("folders").push(real(folder));
    }

    pub(super) fn for_database(repository: &DomainRepository<'_>) -> Option<GxserverResolvedTool> {
        let database = real(Path::new(repository.connection().path()?));
        let folders = FOLDERS.lock().expect("folders");
        folders
            .iter()
            .any(|folder| database.starts_with(folder))
            .then(|| GxserverResolvedTool {
                executable_path: if cfg!(windows) { "cmd" } else { "/bin/true" }.to_string(),
                source: "testStub".to_string(),
                tool: "zmx".to_string(),
            })
    }
}

/// Registers the background teardown barrier, invalidates the zmx identity cache, and commits the
/// lifecycle update in SQLite (joining the caller's transaction when one is active) without
/// spawning background teardown threads yet. Callers running multiple closes in one
/// `presentation_write` transaction call [`PendingBackgroundKill::spawn`] after `tx.commit()`.
pub(crate) fn prepare_and_write_lifecycle_kill_in_tx(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    lifecycle_state: &str,
) -> ZmxEndpointResult<(ProviderKill, Value, Option<PendingBackgroundKill>)> {
    let session = require_session(repository, lifecycle)?;
    let zmx = zmx_for_close(repository)?;
    let zmx_name = provider_zmx_session_name(&session)?;
    // CDXC:SessionSleep 2026-12-25 WHY:
    // Waiting synchronously on `zmx kill --force` + `stop_orphaned_session_daemons`
    // (`settled_session_daemon_process_id` polling every 50 ms up to 1.5 s + orphan grace) stalled
    // sleep and close RPCs for 0.55-0.70 s normally (up to 3.7 s under load), whereas draft close
    // already tore down in the background. Register the per-`zmx_name` teardown barrier and
    // invalidate the probe cache BEFORE committing SQLite so presentation sync never flips the
    // dying daemon back to running, and every wake/attach/start/probe path waits on the barrier
    // until the daemon is fully gone.
    if matches!(lifecycle_state, "sleeping" | "stopped") {
        let (teardown_guard, previous_teardown) = begin_background_teardown(&zmx_name);
        super::invalidate_zmx_process_identity_cache();
        let timestamp = now_iso();
        let provider_state = missing_provider_state_patch(&session, &timestamp)?;
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(lifecycle.project_id));
        update.insert("sessionId".to_string(), json!(lifecycle.session_id));
        update.insert("lifecycleState".to_string(), json!(lifecycle_state));
        update.insert("providerState".to_string(), Value::Object(provider_state));
        let updated = repository.update_session_for_lifecycle(&update)?;
        let kill = ProviderKill {
            error: None,
            exit_code: 0,
            killed: true,
            stderr: String::new(),
            stdout: String::new(),
            zmx_name: zmx_name.clone(),
        };
        let is_draft_close =
            lifecycle_state == "stopped" && crate::agents::session_is_draft(&session);
        let db_path = (!is_draft_close)
            .then(|| {
                repository
                    .connection()
                    .path()
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from)
            })
            .flatten();
        let context = (!is_draft_close).then(|| BackgroundTeardownContext {
            project_id: lifecycle.project_id.clone(),
            session_id: lifecycle.session_id.clone(),
            lifecycle_state: lifecycle_state.to_string(),
            db_path,
            server_id: repository.server_id.clone(),
        });
        let pending = PendingBackgroundKill {
            zmx_name,
            zmx_executable_path: zmx.executable_path,
            teardown_guard,
            previous_teardown,
            context,
        };
        return Ok((kill, updated, Some(pending)));
    }
    let (kill, updated) =
        kill_and_cache_session_provider_sync(repository, lifecycle, lifecycle_state)?;
    Ok((kill, updated, None))
}

pub(crate) fn kill_and_cache_session_provider(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    lifecycle_state: &str,
) -> ZmxEndpointResult<(ProviderKill, Value)> {
    let (kill, updated, pending) =
        prepare_and_write_lifecycle_kill_in_tx(repository, lifecycle, lifecycle_state)?;
    // Every close passes here; closing a box session stops its box (agentbox/lifecycle.rs).
    if lifecycle_state == "stopped" {
        crate::agentbox::stop_session_box_in_background(repository, &updated);
    }
    if let Some(pending) = pending {
        pending.spawn();
    }
    Ok((kill, updated))
}

/// Synchronous kill + cache commit for callers that must observe daemon exit before returning
/// (such as `/api/control/stopAll`, right before gxserver exits).
pub(crate) fn kill_and_cache_session_provider_sync(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    lifecycle_state: &str,
) -> ZmxEndpointResult<(ProviderKill, Value)> {
    let session = require_session(repository, lifecycle)?;
    let zmx = require_zmx()?;
    let zmx_name = provider_zmx_session_name(&session)?;
    wait_for_pending_teardown(&zmx_name);
    let kill = run_session_provider_kill(&zmx_name, &zmx.executable_path);
    super::invalidate_zmx_process_identity_cache();
    let timestamp = now_iso();
    let provider_state = if kill.killed {
        missing_provider_state_patch(&session, &timestamp)?
    } else {
        failed_kill_provider_state_patch(&session, &kill, &timestamp)?
    };
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(lifecycle.project_id));
    update.insert("sessionId".to_string(), json!(lifecycle.session_id));
    /*
    CDXC:SessionSleep 2026-09-01:
    A failed kill used to write lifecycleState "unknown", which no surface
    shows: the sidebar requires running/sleeping and the Sessions history
    requires "stopped", so one zmx hiccup made the session invisible
    everywhere. The transition did not happen, so the durable state keeps what
    it was; the failure itself stays recorded in providerState
    (killError/probeError via `failed_kill_provider_state_patch`).
    */
    let preserved_lifecycle_state =
        string_field(&session, "lifecycleState").unwrap_or_else(|| "unknown".to_string());
    update.insert(
        "lifecycleState".to_string(),
        json!(if kill.killed {
            lifecycle_state
        } else {
            preserved_lifecycle_state.as_str()
        }),
    );
    update.insert("providerState".to_string(), Value::Object(provider_state));
    let updated = repository.update_session_for_lifecycle(&update)?;
    // Every close passes here; closing a box session stops its box (agentbox/lifecycle.rs).
    if kill.killed && lifecycle_state == "stopped" {
        crate::agentbox::stop_session_box_in_background(repository, &updated);
    }
    Ok((kill, updated))
}

fn run_session_provider_kill(zmx_name: &str, zmx_executable_path: &str) -> ProviderKill {
    let mut kill = kill_zmx_session(zmx_name, zmx_executable_path);
    // `zmx kill` cannot reach a daemon that lost its socket and reports success for it, which left
    // that daemon's agent running behind a closed or sleeping session (GitHub #786 follow-up).
    #[cfg(unix)]
    if let Err(message) = stop_orphaned_session_daemons(zmx_name) {
        kill.killed = false;
        kill.error = Some(message.clone());
        kill.stderr = message;
    }
    // CDXC:SessionSleep 2026-09-27 WHY:
    // A daemon that already exited makes `kill` fail (wmx: "cannot find the file specified"), and
    // keeping the old lifecycle left a dead session "running" that no Close could retire. Only a
    // probe that finds the session missing turns the failure into the stop it asked for.
    if !kill.killed && probe_zmx_session(zmx_name, zmx_executable_path).lifecycle_state == "missing"
    {
        kill.killed = true;
        kill.error = None;
    }
    kill
}

fn run_background_teardown_payload(slot: Arc<Mutex<Option<BackgroundTeardownPayload>>>) {
    let Some((zmx_name, zmx_executable_path, guard, previous, context)) = slot
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
    else {
        return;
    };
    let had_previous = !previous.is_empty();
    for barrier in previous {
        wait_for_barrier(&barrier);
    }
    let kill = run_session_provider_kill(&zmx_name, &zmx_executable_path);
    if !kill.killed {
        if let Some(context) = context {
            record_background_kill_error(&context, &guard, &kill);
        }
    } else if had_previous {
        if let Some(context) = context {
            record_background_kill_success(&context, &guard);
        }
    }
    super::invalidate_zmx_process_identity_cache();
    drop(guard);
}

fn spawn_background_teardown_with_barrier(
    zmx_name: String,
    zmx_executable_path: String,
    guard: PendingTeardownGuard,
    previous: Vec<TeardownBarrier>,
    context: Option<BackgroundTeardownContext>,
) {
    let payload: Arc<Mutex<Option<BackgroundTeardownPayload>>> = Arc::new(Mutex::new(Some((
        zmx_name,
        zmx_executable_path,
        guard,
        previous,
        context,
    ))));
    let bg_payload = payload.clone();
    if std::thread::Builder::new()
        .name("zmx-teardown".to_string())
        .spawn(move || run_background_teardown_payload(bg_payload))
        .is_err()
    {
        run_background_teardown_payload(payload);
    }
}

fn record_background_kill_error(
    context: &BackgroundTeardownContext,
    guard: &PendingTeardownGuard,
    kill: &ProviderKill,
) {
    let message = kill
        .error
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| (!kill.stderr.trim().is_empty()).then(|| kill.stderr.clone()))
        .unwrap_or_else(|| format!("zmx kill command exited {}", kill.exit_code));
    eprintln!(
        "[gxserver] background session teardown failed for {}/{} ({}): {}",
        context.project_id, context.session_id, kill.zmx_name, message
    );
    if !guard.is_latest() {
        return;
    }
    let Some(db_path) = context.db_path.as_deref() else {
        return;
    };
    let Ok(mut db) = crate::storage::open_state_db_file(db_path, std::time::Duration::from_secs(2))
    else {
        return;
    };
    let Ok(transaction) = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
    else {
        return;
    };
    // Re-check ownership after taking the SQLite writer lock so a stale worker never stamps an
    // error over a newer teardown's commit.
    if !guard.is_latest() {
        return;
    }
    let repository = DomainRepository::new(&transaction, context.server_id.as_str());
    let Ok(Some(current)) = repository.get_session(&context.project_id, &context.session_id) else {
        return;
    };
    // Only stamp `killError` while the session still sits in the target lifecycle state inside
    // this IMMEDIATE transaction, and never rewrite `lifecycleState` so a concurrent `"stopped"`
    // close or `"running"` wake is never overwritten.
    if string_field(&current, "lifecycleState").as_deref() != Some(context.lifecycle_state.as_str())
    {
        return;
    }
    let Ok(provider_state) = failed_kill_provider_state_patch(&current, kill, &now_iso()) else {
        return;
    };
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(context.project_id));
    update.insert("sessionId".to_string(), json!(context.session_id));
    update.insert("providerState".to_string(), Value::Object(provider_state));
    if repository.update_session_for_lifecycle(&update).is_ok() {
        let _ = transaction.commit();
    }
}

/// Clears stale `killError`/`probeError` left by an earlier failed teardown in the chain once
/// this chained teardown succeeds and is still the latest teardown for the session.
fn record_background_kill_success(
    context: &BackgroundTeardownContext,
    guard: &PendingTeardownGuard,
) {
    if !guard.is_latest() {
        return;
    }
    let Some(db_path) = context.db_path.as_deref() else {
        return;
    };
    let Ok(mut db) = crate::storage::open_state_db_file(db_path, std::time::Duration::from_secs(2))
    else {
        return;
    };
    let Ok(transaction) = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
    else {
        return;
    };
    if !guard.is_latest() {
        return;
    }
    let repository = DomainRepository::new(&transaction, context.server_id.as_str());
    let Ok(Some(current)) = repository.get_session(&context.project_id, &context.session_id) else {
        return;
    };
    if string_field(&current, "lifecycleState").as_deref() != Some(context.lifecycle_state.as_str())
    {
        return;
    }
    let needs_cleanup = current
        .get("providerState")
        .and_then(Value::as_object)
        .is_none_or(|provider| {
            provider.get("lifecycleState").and_then(Value::as_str) != Some("missing")
                || provider.contains_key("killError")
                || provider.contains_key("probeError")
        });
    if !needs_cleanup {
        return;
    }
    let Ok(provider_state) = missing_provider_state_patch(&current, &now_iso()) else {
        return;
    };
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(context.project_id));
    update.insert("sessionId".to_string(), json!(context.session_id));
    update.insert("providerState".to_string(), Value::Object(provider_state));
    if repository.update_session_for_lifecycle(&update).is_ok() {
        let _ = transaction.commit();
    }
}

fn spawn_background_draft_kill(zmx_name: String, zmx_executable_path: String) {
    let (guard, previous) = begin_background_teardown(&zmx_name);
    super::invalidate_zmx_process_identity_cache();
    spawn_background_teardown_with_barrier(zmx_name, zmx_executable_path, guard, previous, None);
}

pub(crate) fn apply_wake_session_activity_suppression(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Result<Value, DomainStateError> {
    /*
    CDXC:Zmx 2026-06-22-07:16:
    Waking a session must clear stale working/attention state before title observation can replay an old zmx title. Keep Rust wake aligned with TypeScript by forcing the shared `wake` activity transition inside the lifecycle endpoint result rather than waiting for a later renderer or title event.
    */
    let params = Map::new();
    let update = compute_activity_update(session, &params, Some("wake"));
    if !should_persist_activity_update(session, &update.activity, update.last_active_at.as_deref())
    {
        return Ok(session.clone());
    }
    let mut runtime_settings = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime_settings.insert("agentActivity".to_string(), update.activity);
    let mut session_update = Map::new();
    session_update.insert("projectId".to_string(), value_field(session, "projectId")?);
    session_update.insert("sessionId".to_string(), value_field(session, "sessionId")?);
    session_update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    if let Some(last_active_at) = update.last_active_at {
        session_update.insert("lastActiveAt".to_string(), json!(last_active_at));
    }
    repository.update_session(&session_update)
}

fn should_persist_activity_update(
    session: &Value,
    activity: &Value,
    last_active_at: Option<&str>,
) -> bool {
    string_field(session, "lastActiveAt").as_deref() != last_active_at
        || session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("agentActivity"))
            != Some(activity)
}

/// The exact `ProviderProbe` a real probe would have produced for a state this
/// request already observed: `exists` and `missing` are both clean outcomes, so
/// they carry no probe error, and `probedAt` is stamped now because that is when
/// the observation is being recorded.
fn observed_provider_probe(session_name: &str, lifecycle_state: &str) -> ProviderProbe {
    ProviderProbe {
        error: None,
        lifecycle_state: lifecycle_state.to_string(),
        probed_at: now_iso(),
        zmx_name: session_name.to_string(),
    }
}

pub(crate) fn session_daemon_process_id(zmx_name: &str) -> Result<Option<i64>, ()> {
    #[cfg(target_os = "macos")]
    {
        Ok(super::process_table_macos::zmx_daemon_pid(zmx_name))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        super::session_tree::linux_zmx_daemon_pid(zmx_name)
    }
    #[cfg(windows)]
    {
        Ok(super::session_tree::windows_wmx_daemon_pid(zmx_name))
    }
}

/// How long a daemon process that no longer answers for its name may take to exit before it
/// counts as alive. zmx unlinks its socket first and then gives the shell up to 500 ms (SIGHUP,
/// then SIGKILL) before it exits, and `zmx kill` can return before that ends.
const DYING_DAEMON_EXIT_WAIT: std::time::Duration = std::time::Duration::from_millis(1_500);
const DYING_DAEMON_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// `session_daemon_process_id`, except that a daemon that is only shutting down does not count.
///
/// CDXC:Zmx 2026-11-27 WHY (GitHub #786 review):
/// Restart, wake-after-sleep and self-heal all `zmx kill` a session and start it again right away.
/// A zmx daemon removes its socket before it tears down and exits, so for a moment the process is
/// still in the table while its name is already free; taking that as a live daemon made the start
/// skip launching and the session stayed dead. A daemon that still has its socket is alive. One
/// without it is waited for briefly: a dying one exits, while one whose socket was removed under
/// it (an orphan of a busy server, the #786 duplicate's origin) is still there and counts as alive.
pub(crate) fn settled_session_daemon_process_id(zmx_name: &str) -> Result<Option<i64>, ()> {
    let Some(pid) = session_daemon_process_id(zmx_name)? else {
        return Ok(None);
    };
    #[cfg(unix)]
    if zmx_session_daemon_socket_present(zmx_name) == Some(true) {
        return Ok(Some(pid));
    }
    let deadline = std::time::Instant::now() + DYING_DAEMON_EXIT_WAIT;
    let mut pid = pid;
    while std::time::Instant::now() < deadline {
        std::thread::sleep(DYING_DAEMON_POLL);
        match session_daemon_process_id(zmx_name)? {
            Some(current) => pid = current,
            None => return Ok(None),
        }
    }
    Ok(Some(pid))
}

/// How long an orphaned daemon gets to shut down on SIGTERM before it is sent SIGKILL. zmx's own
/// shutdown gives the shell 500 ms before its SIGKILL, so this leaves room for that.
#[cfg(unix)]
const ORPHAN_TERM_GRACE: std::time::Duration = std::time::Duration::from_millis(2_500);
#[cfg(unix)]
const ORPHAN_KILL_GRACE: std::time::Duration = std::time::Duration::from_millis(1_500);

/// Waits up to `grace` for daemon `pid` of `zmx_name` to leave the process table. Matching on the
/// session name as well as the pid means a reused pid never reads as the daemon still running.
#[cfg(unix)]
fn wait_for_daemon_exit(zmx_name: &str, pid: i64, grace: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + grace;
    loop {
        if !matches!(session_daemon_process_id(zmx_name), Ok(Some(current)) if current == pid) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(DYING_DAEMON_POLL);
    }
}

/// Stops the daemons of `zmx_name` that are still running without their socket, by pid, and
/// returns the pids it stopped. A daemon that has its socket is never touched.
///
/// CDXC:Zmx 2026-11-27 WHY (GitHub #786 follow-up):
/// A daemon whose socket was removed under it (a busy server's `zmx run`/`kill --force` took it for
/// stale) keeps running its agent but can never be attached, listed or killed by name: `zmx kill
/// --force` finds no socket and reports success. Self-heal leaves such a daemon alone so it never
/// starts a duplicate beside it, so the session's own close, sleep and wake must end it, or the
/// user can neither stop that agent nor get the session back. SIGTERM is zmx's clean shutdown (it
/// hangs up its shell, then SIGKILLs it); SIGKILL follows only if that does not end it. The caller
/// starts nothing until this returns: a shutting-down daemon deletes the socket file of its name,
/// which would orphan a new daemon that had already claimed it.
#[cfg(unix)]
pub(crate) fn stop_orphaned_session_daemons(zmx_name: &str) -> Result<Vec<i64>, String> {
    let mut stopped = Vec::new();
    // More than one orphan of one name is possible (each one was a restart's start); stop a few.
    for _ in 0..4 {
        if zmx_session_daemon_socket_present(zmx_name) == Some(true) {
            break;
        }
        let pid = match settled_session_daemon_process_id(zmx_name) {
            Ok(Some(pid)) => pid,
            Ok(None) => break,
            Err(()) => return Err("Could not read the process list.".to_string()),
        };
        if zmx_session_daemon_socket_present(zmx_name) == Some(true) {
            break;
        }
        let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
            break;
        };
        unsafe {
            libc::kill(raw_pid, libc::SIGTERM);
        }
        if !wait_for_daemon_exit(zmx_name, pid, ORPHAN_TERM_GRACE) {
            unsafe {
                libc::kill(raw_pid, libc::SIGKILL);
            }
            if !wait_for_daemon_exit(zmx_name, pid, ORPHAN_KILL_GRACE) {
                log_orphaned_daemon(zmx_name, "sessionOrphanDaemonStopFailed", &[pid]);
                return Err(format!(
                    "The session's earlier terminal (pid {pid}) is still running and could not be stopped."
                ));
            }
        }
        stopped.push(pid);
    }
    if !stopped.is_empty() {
        log_orphaned_daemon(zmx_name, "sessionOrphanDaemonStopped", &stopped);
    }
    Ok(stopped)
}

#[cfg(unix)]
fn log_orphaned_daemon(zmx_name: &str, event: &str, pids: &[i64]) {
    use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
    static LOGGER: std::sync::OnceLock<GxserverLogger> = std::sync::OnceLock::new();
    let logger = LOGGER.get_or_init(|| GxserverLogger::new(crate::paths::get_gxserver_paths(None)));
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({ "providerSessionId": zmx_name, "daemonPids": pids })),
    });
}

/// Secondary liveness signal when `zmx list --short` / `wmx exists` did not find a session:
/// checks the OS process list and the daemon's socket/lock so a busy daemon that dropped off
/// `zmx list --short` is not mistaken for dead.
pub(crate) fn session_daemon_alive_fallback(zmx_name: &str) -> Result<Option<&'static str>, ()> {
    if settled_session_daemon_process_id(zmx_name)?.is_some() {
        return Ok(Some("process"));
    }
    #[cfg(unix)]
    {
        if zmx_session_daemon_socket_present(zmx_name) == Some(true)
            && zmx_socket_accepts_connection(zmx_name)
        {
            return Ok(Some("socket"));
        }
    }
    #[cfg(windows)]
    {
        if wmx_lock_held(zmx_name) {
            return Ok(Some("lock"));
        }
        if wmx_endpoint_owner_pid(zmx_name).is_some() {
            return Ok(Some("endpoint"));
        }
    }
    Ok(None)
}

fn probe_zmx_session(session_name: &str, zmx_executable_path: &str) -> ProviderProbe {
    let probed_at = now_iso();
    #[cfg(unix)]
    {
        match super::unix_client::probe_session_info(session_name) {
            super::unix_client::SocketProbeOutcome::Alive(_) => {
                return ProviderProbe {
                    error: None,
                    lifecycle_state: "exists".to_string(),
                    probed_at,
                    zmx_name: session_name.to_string(),
                };
            }
            super::unix_client::SocketProbeOutcome::Missing
            | super::unix_client::SocketProbeOutcome::TimedOut
            | super::unix_client::SocketProbeOutcome::Unresponsive => {
                let (lifecycle_state, error) = match session_daemon_alive_fallback(session_name) {
                    Ok(Some(_)) => ("exists", None),
                    Ok(None) => ("missing", None),
                    Err(()) => (
                        "unknown",
                        Some("Could not inspect session daemon process list.".to_string()),
                    ),
                };
                return ProviderProbe {
                    error,
                    lifecycle_state: lifecycle_state.to_string(),
                    probed_at,
                    zmx_name: session_name.to_string(),
                };
            }
            super::unix_client::SocketProbeOutcome::ProtocolMismatch => {
                // Already logged once in `unix_client`; fall back to `zmx list --short`.
            }
        }
    }
    let result = run_zmx_probe_script(
        build_zmx_exists_command(session_name, zmx_executable_path),
        ZmxCommandOptions::default(),
    );
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            return ProviderProbe {
                error: Some(format!("zmx probe command failed: {error}")),
                lifecycle_state: "unknown".to_string(),
                probed_at,
                zmx_name: session_name.to_string(),
            };
        }
    };
    let mut fallback_error: Option<String> = None;
    let lifecycle_state = if result.exit_code == 0 {
        "exists"
    } else if result.exit_code == 1 {
        match session_daemon_alive_fallback(session_name) {
            Ok(Some(_)) => "exists",
            Ok(None) => "missing",
            Err(()) => {
                fallback_error = Some("Could not inspect session daemon process list.".to_string());
                "unknown"
            }
        }
    } else {
        "unknown"
    };
    ProviderProbe {
        error: (lifecycle_state == "unknown")
            .then(|| fallback_error.unwrap_or_else(|| zmx_probe_exit_error_message(&result))),
        lifecycle_state: lifecycle_state.to_string(),
        probed_at,
        zmx_name: session_name.to_string(),
    }
}

#[cfg(not(windows))]
fn run_direct_zmx_kill(
    session_name: &str,
    zmx_executable_path: &str,
) -> Result<ZmxCommandResult, String> {
    let is_executable = std::fs::metadata(zmx_executable_path)
        .ok()
        .is_some_and(|meta| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            {
                meta.is_file()
            }
        });
    if !is_executable {
        return Ok(ZmxCommandResult {
            exit_code: 127,
            stderr: String::new(),
            stdout: "session persistence is set to zmx, but Ghostex bundled zmx was not found."
                .to_string(),
            stdout_truncated: false,
        });
    }
    let mut command = std::process::Command::new(zmx_executable_path);
    command
        .args(["kill", session_name, "--force"])
        .env_remove("ZMX_SESSION")
        .env_remove("ZMX_SESSION_PREFIX");
    let output = crate::platform::process::run_bounded(
        command,
        crate::platform::process::RunLimits {
            timeout: std::time::Duration::from_millis(ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS),
            stdin: None,
            stdout: crate::platform::process::Keep::Head(GXSERVER_ZMX_COMMAND_STDOUT_LIMIT_BYTES),
            stderr: crate::platform::process::Keep::Head(GXSERVER_ZMX_COMMAND_STDERR_LIMIT_BYTES),
        },
    );
    match output {
        Ok(output) => Ok(ZmxCommandResult {
            exit_code: output.status.code().unwrap_or(1),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
            stdout_truncated: false,
        }),
        Err(crate::platform::process::Unfinished::TimedOut(timeout)) => Ok(ZmxCommandResult {
            exit_code: 124,
            stderr: format!(
                "zmx lifecycle command timed out after {}ms",
                timeout.as_millis()
            ),
            stdout: String::new(),
            stdout_truncated: false,
        }),
        Err(crate::platform::process::Unfinished::Start(error)) => Err(error.to_string()),
        Err(crate::platform::process::Unfinished::TooLarge(limit)) => Ok(ZmxCommandResult {
            exit_code: 125,
            stderr: format!("zmx kill output exceeded {limit} bytes"),
            stdout: String::new(),
            stdout_truncated: true,
        }),
    }
}

pub(crate) fn kill_zmx_session(session_name: &str, zmx_executable_path: &str) -> ProviderKill {
    #[cfg(windows)]
    let result = run_zmx_probe_script(
        build_zmx_kill_command(session_name, zmx_executable_path),
        ZmxCommandOptions::default(),
    );
    #[cfg(not(windows))]
    let result = run_direct_zmx_kill(session_name, zmx_executable_path);
    #[cfg(target_os = "macos")]
    cleanup_macos_zmx_launchd_job(session_name);
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            let message = format!("zmx kill command failed: {error}");
            return ProviderKill {
                error: Some(message.clone()),
                exit_code: 1,
                killed: false,
                stderr: message,
                stdout: String::new(),
                zmx_name: session_name.to_string(),
            };
        }
    };
    let killed = result.exit_code == 0;
    ProviderKill {
        error: (!killed).then(|| {
            if result.stderr.is_empty() {
                format!("exit-{}", result.exit_code)
            } else {
                result.stderr.clone()
            }
        }),
        exit_code: result.exit_code,
        killed,
        stderr: result.stderr,
        stdout: result.stdout,
        zmx_name: session_name.to_string(),
    }
}

/// The agent process of one session, read now: `Ok(None)` only when its daemon answered (or is
/// gone) and no agent runs in it. [`read_zmx_session_process_identities`] reads a daemon that did
/// not answer in time as having no agent, which is no proof that the agent exited.
pub(crate) fn read_proven_zmx_session_process_identity(
    session_name: &str,
    home_dir: &Path,
) -> ZmxEndpointResult<Option<ZmxProcessIdentity>> {
    let names = [session_name.to_string()];
    #[cfg(unix)]
    let mut identities = {
        use super::unix_client::SocketProbeOutcome;
        let root_pids = match super::unix_client::probe_session_info(session_name) {
            SocketProbeOutcome::Alive(pid) => HashMap::from([(session_name.to_string(), pid)]),
            SocketProbeOutcome::Missing => return Ok(None),
            SocketProbeOutcome::TimedOut | SocketProbeOutcome::Unresponsive => {
                return Err(process_snapshot_unreadable())
            }
            SocketProbeOutcome::ProtocolMismatch => run_unix_zmx_list_cli_pids()?,
        };
        zmx_session_process_identities_from_root_pids(&root_pids, &names, home_dir)
    };
    #[cfg(windows)]
    let mut identities = read_zmx_session_process_identities(&names, home_dir)?;
    Ok(identities.remove(session_name))
}

pub fn read_zmx_session_process_identities(
    session_names: &[String],
    home_dir: &Path,
) -> ZmxEndpointResult<HashMap<String, ZmxProcessIdentity>> {
    if session_names.is_empty() {
        return Ok(HashMap::new());
    }
    #[cfg(unix)]
    {
        let root_pids_by_session_name = if session_names.len() == 1 {
            let session_name = &session_names[0];
            match super::unix_client::probe_session_info(session_name) {
                super::unix_client::SocketProbeOutcome::Alive(pid) => {
                    let mut pids = HashMap::with_capacity(1);
                    pids.insert(session_name.clone(), pid);
                    pids
                }
                super::unix_client::SocketProbeOutcome::Missing
                | super::unix_client::SocketProbeOutcome::TimedOut
                | super::unix_client::SocketProbeOutcome::Unresponsive => HashMap::new(),
                super::unix_client::SocketProbeOutcome::ProtocolMismatch => {
                    run_unix_zmx_list_cli_pids()?
                }
            }
        } else {
            read_unix_zmx_session_pids()?
        };
        Ok(zmx_session_process_identities_from_root_pids(
            &root_pids_by_session_name,
            session_names,
            home_dir,
        ))
    }
    #[cfg(windows)]
    {
        let (stdout, whole) = run_zmx_process_snapshot_probe()?;
        if !whole {
            return Err(process_snapshot_unreadable());
        }
        Ok(zmx_session_process_identities_from_probe(
            &stdout,
            session_names,
            home_dir,
        ))
    }
}

pub(super) fn process_snapshot_unreadable() -> ZmxEndpointError {
    ZmxEndpointError::DependencyUnavailable(
        "Could not read the session process snapshot.".to_string(),
    )
}

/// Lists live Unix `zmx` sessions (`name -> pid`) directly over `ZMX_DIR` sockets, falling back
/// to the existing `zmx list` CLI path on unexpected `read_dir` errors or wire mismatches.
#[cfg(unix)]
pub(super) fn read_unix_zmx_session_pids() -> ZmxEndpointResult<HashMap<String, i64>> {
    let mut sessions = match super::unix_client::list_live_sessions() {
        Ok(sessions) => sessions,
        Err(
            super::unix_client::UnixListError::ReadDir
            | super::unix_client::UnixListError::ProtocolMismatch,
        ) => run_unix_zmx_list_cli_pids()?,
        Err(
            super::unix_client::UnixListError::TimedOut
            | super::unix_client::UnixListError::Incomplete,
        ) => return Err(process_snapshot_unreadable()),
    };
    sessions.retain(|name, _| !has_pending_teardown(name));
    Ok(sessions)
}

#[cfg(unix)]
fn run_unix_zmx_list_cli_pids() -> ZmxEndpointResult<HashMap<String, i64>> {
    let zmx = require_zmx()?;
    let result = run_zmx_probe_script(
        build_zmx_process_snapshot_command(&zmx.executable_path),
        ZmxCommandOptions {
            stdout_limit_bytes: Some(GXSERVER_ZMX_PROCESS_SNAPSHOT_STDOUT_LIMIT_BYTES),
            ..ZmxCommandOptions::default()
        },
    )
    .map_err(ZmxEndpointError::DependencyUnavailable)?;
    match result.exit_code {
        0 => Ok(parse_all_zmx_list_pids(&result.stdout)),
        _ => Err(process_snapshot_unreadable()),
    }
}

/// The process-snapshot probe's output on Windows (`wmx process-snapshot`, its session list and
/// then every process row) and whether it is whole: `false` when it was cut at the stdout cap,
/// where only its head can be read.
#[cfg(windows)]
pub(super) fn run_zmx_process_snapshot_probe() -> ZmxEndpointResult<(String, bool)> {
    let directory = super::session_directory();
    super::wmx_client::windows_process_snapshot(Path::new(&directory))
        .map_err(|_| process_snapshot_unreadable())
}

/// Each named session's agent identity from a Unix `name -> pid` snapshot (`read_unix_zmx_session_pids`).
#[cfg(unix)]
pub(super) fn zmx_session_process_identities_from_root_pids(
    all_pids_by_session_name: &HashMap<String, i64>,
    session_names: &[String],
    home_dir: &Path,
) -> HashMap<String, ZmxProcessIdentity> {
    let mut root_pids_by_session_name = HashMap::new();
    for session_name in session_names {
        if let Some(&pid) = all_pids_by_session_name.get(session_name) {
            if pid > 0 {
                root_pids_by_session_name.insert(session_name.clone(), pid);
            }
        }
    }
    let mut root_pids = root_pids_by_session_name
        .values()
        .copied()
        .collect::<Vec<_>>();
    root_pids.sort_unstable();
    #[cfg(target_os = "macos")]
    let processes = super::process_table_macos::process_tree_rows(&root_pids);
    #[cfg(not(target_os = "macos"))]
    let processes = super::session_tree::linux_process_tree_rows(&root_pids);
    let mut identities = resolve_zmx_session_process_identities(
        processes,
        session_names,
        &root_pids_by_session_name,
    );
    enrich_zmx_session_process_identities(&mut identities, home_dir);
    identities
}

/// Each named session's agent identity from one probe output (`run_zmx_process_snapshot_probe`).
#[cfg(windows)]
pub(super) fn zmx_session_process_identities_from_probe(
    stdout: &str,
    session_names: &[String],
    home_dir: &Path,
) -> HashMap<String, ZmxProcessIdentity> {
    let (ps_output, zmx_list_output) = parse_zmx_process_snapshot_sections(stdout);
    let mut identities =
        parse_zmx_session_process_identities(&ps_output, session_names, &zmx_list_output);
    enrich_zmx_session_process_identities(&mut identities, home_dir);
    identities
}

fn enrich_zmx_session_process_identities(
    identities: &mut HashMap<String, ZmxProcessIdentity>,
    home_dir: &Path,
) {
    let needs_open_files = |identity: &ZmxProcessIdentity| {
        identity.agent_id.as_deref() == Some("codex")
            && (identity.agent_session_id.is_none() || identity.agent_session_path.is_none())
    };
    // One read for every Codex process of the probe (on Windows a single helper process).
    let codex_pids: Vec<i64> = identities
        .values()
        .filter(|identity| needs_open_files(identity))
        .filter_map(|identity| identity.process_id.filter(|pid| *pid > 0))
        .collect();
    let mut open_files_by_pid = process_open_file_paths_many(&codex_pids);
    for identity in identities.values_mut() {
        if needs_open_files(identity) {
            /*
            CDXC:SessionTitles 2026-08-11:
            A live Codex process started as plain `codex` can resume or switch
            threads inside the TUI, so argv contains no conversation id. Codex
            keeps the exact active rollout open for append; resolve that
            process-owned file descriptor instead of guessing from cwd or
            transcript recency. This gives title reconciliation the canonical
            session_index identity after desktop restore as well as first run.
            */
            if let Some(paths) = identity
                .process_id
                .and_then(|pid| open_files_by_pid.remove(&pid))
            {
                if let Some((agent_session_id, agent_session_path)) =
                    codex_process_session_identity_from_paths(paths.iter().cloned())
                {
                    // CDXC:SessionIdentity 2026-09-11 WHY: Codex keeps its original resume argv after rewind. The live rollout must replace both fields together, or polling restores the old ID beside the new branch's path.
                    identity.agent_session_id = Some(agent_session_id);
                    identity.agent_session_path = Some(agent_session_path);
                }
                if paths.len() <= 4096 {
                    identity.open_file_paths = Some(paths.into());
                }
            }
        }
        if identity.agent_id.as_deref() != Some("omp")
            || (identity.agent_session_id.is_some() && identity.agent_session_path.is_some())
        {
            continue;
        }
        let Some((agent_session_id, agent_session_path)) = read_omp_terminal_session_identity(
            home_dir,
            identity.terminal_name.as_deref(),
            identity.process_id,
        ) else {
            continue;
        };
        // The validated live record also follows /new and in-app session switches after a resume.
        identity.agent_session_id = Some(agent_session_id);
        identity.agent_session_path = Some(agent_session_path);
    }
}

/// Every session `wmx process-snapshot` listed, the same set `wmx list --short` prints (both are
/// wmx's `client::list`, run at the start of the snapshot). The list comes before the process
/// rows, so it can be read from an output cut at the stdout cap; `None` unless both section
/// markers are there in order, so an output cut inside the list never reads as "no sessions".
#[cfg(windows)]
pub(super) fn process_snapshot_live_names(stdout: &str) -> Option<HashSet<String>> {
    let list_at = stdout.find("__GHOSTEX_ZMX_LIST__")?;
    let ps_at = stdout.find("__GHOSTEX_PS__")?;
    if ps_at <= list_at {
        return None;
    }
    let (_, zmx_list_output) = parse_zmx_process_snapshot_sections(stdout);
    Some(
        zmx_list_output
            .lines()
            .filter_map(parse_zmx_list_name)
            .filter(|name| !has_pending_teardown(name))
            .collect(),
    )
}

pub fn read_zmx_existing_session_names() -> Result<HashSet<String>, ZmxEndpointError> {
    #[cfg(windows)]
    {
        let directory = super::session_directory();
        let endpoints = super::wmx_client::list_live_endpoints(Path::new(&directory))
            .map_err(ZmxEndpointError::DependencyUnavailable)?;
        return Ok(endpoints
            .into_iter()
            .filter(|ep| !has_pending_teardown(&ep.name))
            .map(|ep| ep.name)
            .collect());
    }
    #[cfg(unix)]
    {
        read_unix_zmx_session_pids().map(|sessions| sessions.into_keys().collect())
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let zmx = require_zmx()?;
        let result = run_zmx_profileless_command(
            format!(
                "unset ZMX_SESSION ZMX_SESSION_PREFIX\nexec {} list --short",
                shell_quote(&zmx.executable_path)
            ),
            ZmxCommandOptions {
                stdout_limit_bytes: Some(GXSERVER_ZMX_PROCESS_SNAPSHOT_STDOUT_LIMIT_BYTES),
                timeout_ms: Some(ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS),
                ..ZmxCommandOptions::default()
            },
        )?;
        Ok(result
            .stdout
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect())
    }
}

pub fn parse_zmx_session_process_identities(
    ps_output: &str,
    session_names: &[String],
    zmx_list_output: &str,
) -> HashMap<String, ZmxProcessIdentity> {
    let root_pids_by_session_name = parse_zmx_root_pids(zmx_list_output, session_names);
    resolve_zmx_session_process_identities(
        parse_process_rows(ps_output),
        session_names,
        &root_pids_by_session_name,
    )
}

/// Each session's agent identity from process rows that hold its zmx root and everything below it.
fn resolve_zmx_session_process_identities(
    processes: Vec<ProcessRow>,
    session_names: &[String],
    root_pids_by_session_name: &HashMap<String, i64>,
) -> HashMap<String, ZmxProcessIdentity> {
    let children_by_parent_pid = group_processes_by_parent_pid(&processes);
    let mut identities = HashMap::new();
    for session_name in session_names {
        let Some(root_pid) = root_pids_by_session_name.get(session_name) else {
            continue;
        };
        if let Some(identity) =
            resolve_process_tree_agent_identity(*root_pid, &processes, &children_by_parent_pid)
        {
            if identity.agent_id.is_some() {
                identities.insert(session_name.clone(), identity);
            }
        }
    }
    identities
}

#[cfg_attr(windows, allow(dead_code))]
pub(super) fn build_zmx_process_snapshot_command(zmx_executable_path: &str) -> String {
    #[cfg(windows)]
    return super::scripts_windows::process_snapshot_command(zmx_executable_path);
    // macOS and Linux read the process rows in-process (process_table_macos.rs, session_tree.rs), so
    // the script lists sessions only. Linux used to append `ps -axo pid=,ppid=,tty=,command=` for
    // the whole machine, which passed the 1 MiB cap with about 60 sessions (GitHub #630).
    #[cfg(not(windows))]
    return format!(
        r#"
zmx_bin={}
if [ ! -x "$zmx_bin" ]; then
  printf '%s\n' 'session persistence is set to zmx, but Ghostex bundled zmx was not found.' >&2
  exit 127
fi
unset ZMX_SESSION ZMX_SESSION_PREFIX
exec "$zmx_bin" list
"#,
        shell_quote(zmx_executable_path)
    )
    .trim()
    .to_string();
}

#[cfg(windows)]
pub(super) fn parse_zmx_process_snapshot_sections(stdout: &str) -> (String, String) {
    let zmx_marker = "__GHOSTEX_ZMX_LIST__";
    let ps_marker = "__GHOSTEX_PS__";
    let Some(zmx_index) = stdout.find(zmx_marker) else {
        return (String::new(), String::new());
    };
    let Some(ps_index) = stdout.find(ps_marker) else {
        return (String::new(), String::new());
    };
    if ps_index <= zmx_index {
        return (String::new(), String::new());
    }
    (
        stdout[ps_index + ps_marker.len()..].trim().to_string(),
        stdout[zmx_index + zmx_marker.len()..ps_index]
            .trim()
            .to_string(),
    )
}

pub(super) fn parse_zmx_root_pids(
    zmx_list_output: &str,
    session_names: &[String],
) -> HashMap<String, i64> {
    let wanted = session_names.iter().cloned().collect::<HashSet<_>>();
    let mut root_pids = HashMap::new();
    for line in zmx_list_output.lines() {
        let Some(name) = parse_zmx_list_name(line) else {
            continue;
        };
        if !wanted.contains(&name) {
            continue;
        }
        if let Some(pid) = parse_zmx_list_pid(line) {
            root_pids.insert(name, pid);
        }
    }
    root_pids
}

fn parse_zmx_list_name(line: &str) -> Option<String> {
    // Full `zmx list` lines are tab-delimited (`  name=work space\tpid=123\t...`),
    // so parse tab fields first to preserve spaces in session names while keeping
    // the space-delimited fallback for Windows `windows_process_snapshot` lines.
    if line.contains('\t') {
        for part in line.split('\t') {
            let trimmed = part.trim_start();
            let without_arrow = trimmed
                .strip_prefix('→')
                .map(str::trim_start)
                .unwrap_or(trimmed);
            let Some(value) = without_arrow.strip_prefix("name=") else {
                continue;
            };
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
        return None;
    }
    for part in line.split_whitespace() {
        let Some(value) = part
            .strip_prefix("name=")
            .or_else(|| part.strip_prefix("→name="))
        else {
            continue;
        };
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

#[cfg(unix)]
fn parse_all_zmx_list_pids(zmx_list_output: &str) -> HashMap<String, i64> {
    let mut sessions = HashMap::new();
    for line in zmx_list_output.lines() {
        let Some(name) = parse_zmx_list_name(line) else {
            continue;
        };
        // Healthy `zmx list` lines always carry `pid=<n>`; error/unreachable lines carry `err=`
        // without `pid=`, matching `zmx list --short` which omits errored sessions.
        let Some(pid) = parse_zmx_list_pid_raw(line) else {
            continue;
        };
        sessions.insert(name, pid);
    }
    sessions
}

fn parse_zmx_list_pid_raw(line: &str) -> Option<i64> {
    if line.contains('\t') {
        for part in line.split('\t') {
            let Some(value) = part.trim().strip_prefix("pid=") else {
                continue;
            };
            return value.parse::<i64>().ok();
        }
        return None;
    }
    for part in line.split_whitespace() {
        let Some(value) = part.strip_prefix("pid=") else {
            continue;
        };
        return value.parse::<i64>().ok();
    }
    None
}

fn parse_zmx_list_pid(line: &str) -> Option<i64> {
    parse_zmx_list_pid_raw(line).filter(|&pid| pid > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_kill_is_seen_by_the_next_reader_and_outlives_the_next_edit() {
        let folder = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(folder.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).unwrap();
        let open = || crate::storage::open_gxserver_database(&paths).unwrap();
        open()
            .execute_batch(
                "INSERT INTO projects (projectId, name, createdAt, updatedAt) VALUES ('P1', 'One', '1', '1');
                 INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson, zmxName, runtimeSettingsJson, createdAt, updatedAt)
                 VALUES ('P1', 'G1', 'agent', 'Chat', 'stopped', '{\"lifecycleState\":\"missing\"}', 'z1', '{}', '1', '1');",
            )
            .unwrap();
        let kill_error = || {
            let db = open();
            let session = DomainRepository::new(&db, "S1")
                .get_session("P1", "G1")
                .unwrap()
                .unwrap();
            session.pointer("/providerState/killError").cloned()
        };
        assert_eq!(kill_error(), None);

        let (guard, _) = begin_background_teardown("kill-error-test-z1");
        let context = BackgroundTeardownContext {
            project_id: "P1".to_string(),
            session_id: "G1".to_string(),
            lifecycle_state: "stopped".to_string(),
            db_path: Some(PathBuf::from(&paths.state_db_file)),
            server_id: "S1".to_string(),
        };
        let kill = ProviderKill {
            error: Some("the agent did not stop".to_string()),
            exit_code: 1,
            killed: false,
            stderr: String::new(),
            stdout: String::new(),
            zmx_name: "z1".to_string(),
        };
        record_background_kill_error(&context, &guard, &kill);
        assert_eq!(kill_error(), Some(json!("the agent did not stop")));

        let edit = json!({ "projectId": "P1", "sessionId": "G1", "title": "Renamed" });
        DomainRepository::new(&open(), "S1")
            .update_session(edit.as_object().unwrap())
            .unwrap();
        assert_eq!(kill_error(), Some(json!("the agent did not stop")));

        record_background_kill_success(&context, &guard);
        assert_eq!(kill_error(), None);
    }
}
