use std::path::Path;

use serde_json::{json, Map, Value};

use crate::{
    agents::get_agent_resume_plan_startup_for_session,
    domain::{read_project_id, read_session_id, DomainRepository, DomainStateError},
    toolchain::{require_bundled_zmx, GxserverResolvedTool},
};

use super::*;

pub(crate) fn read_lifecycle_params(
    params: &Map<String, Value>,
) -> Result<LifecycleParams, DomainStateError> {
    Ok(LifecycleParams {
        project_id: read_project_id(params)?,
        session_id: read_session_id(params)?,
    })
}

pub(crate) fn prompt_editor_mode_from_params(
    params: &Map<String, Value>,
) -> Result<Option<String>, DomainStateError> {
    match params.get("promptEditor") {
        None => Ok(None),
        Some(Value::String(value)) if matches!(value.as_str(), "monaco" | "code-server") => {
            Ok(Some(value.clone()))
        }
        Some(_) => Err(DomainStateError::bad_request(
            "promptEditor must be monaco or code-server when provided.",
        )),
    }
}

pub(crate) fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Value::String(value)) => value.clone(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| js_string(Some(value)))
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_string(),
        Some(value) => value.to_string(),
    }
}

pub(crate) fn require_session(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
) -> Result<Value, DomainStateError> {
    repository
        .get_session(&lifecycle.project_id, &lifecycle.session_id)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Session {}/{} does not exist.",
                lifecycle.project_id, lifecycle.session_id
            ))
        })
}

/// Whether this session has ever entered working or attention.
///
/// CDXC:SessionSleep 2026-08-22: the durable `lastActiveAt` column is
/// written only by an activity transition, so its absence is the daemon's own
/// record that nobody has prompted this terminal yet. Presentation publishes the
/// same fact as `hasEverBeenActive` because the projected `lastActiveAt` there
/// falls back to `createdAt`.
pub(crate) fn session_has_ever_been_active(session: &Value) -> bool {
    session
        .get("lastActiveAt")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

pub(crate) fn require_zmx() -> ZmxEndpointResult<GxserverResolvedTool> {
    require_bundled_zmx().map_err(ZmxEndpointError::DependencyUnavailable)
}

pub(crate) fn provider_zmx_session_name(session: &Value) -> Result<String, DomainStateError> {
    /*
    CDXC:Sessions 2026-06-22-07:30:
    TypeScript gxserver does not have an unsupported-session branch for zmx lifecycle or session-I/O endpoints. Route every persisted session through the canonical top-level zmxName, ignoring providerState.provider, providerState.zmxName, and runtimeSettings.sessionPersistenceProvider so provider-off, missing-provider, and migrated rows keep the same error/order behavior.
    */
    string_field(session, "zmxName").ok_or_else(|| {
        DomainStateError::corrupt_state("zmxName missing from session domain state.")
    })
}

pub(crate) fn provider_state_patch(
    session: &Value,
    probe: &ProviderProbe,
) -> Result<Map<String, Value>, DomainStateError> {
    let mut provider_state = session
        .get("providerState")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    provider_state.remove("killError");
    provider_state.insert(
        "lifecycleState".to_string(),
        Value::String(probe.lifecycle_state.clone()),
    );
    if let Some(error) = &probe.error {
        provider_state.insert("probeError".to_string(), Value::String(error.clone()));
    } else {
        provider_state.remove("probeError");
    }
    provider_state.insert(
        "probedAt".to_string(),
        Value::String(probe.probed_at.clone()),
    );
    provider_state.insert("zmxName".to_string(), Value::String(probe.zmx_name.clone()));
    Ok(provider_state)
}

pub(crate) fn missing_provider_state_patch(
    session: &Value,
    timestamp: &str,
) -> Result<Map<String, Value>, DomainStateError> {
    let mut provider_state = session
        .get("providerState")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    provider_state.remove("killError");
    provider_state.remove("probeError");
    // No daemon, so nothing was spawned by any zmx binary. See CDXC:ZmxWireGeneration.
    provider_state.remove(ZMX_WIRE_GENERATION_KEY);
    provider_state.remove(LEGACY_ZMX_BINARY_STAMP_KEY);
    provider_state.insert("lifecycleState".to_string(), json!("missing"));
    provider_state.insert("probedAt".to_string(), json!(timestamp));
    provider_state.insert(
        "zmxName".to_string(),
        json!(provider_zmx_session_name(session)?),
    );
    Ok(provider_state)
}

pub(crate) fn failed_kill_provider_state_patch(
    session: &Value,
    kill: &ProviderKill,
    timestamp: &str,
) -> Result<Map<String, Value>, DomainStateError> {
    let error = kill
        .error
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| (!kill.stderr.trim().is_empty()).then(|| kill.stderr.clone()))
        .unwrap_or_else(|| format!("zmx kill command exited {}", kill.exit_code));
    let mut provider_state = session
        .get("providerState")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    provider_state.insert("killError".to_string(), Value::String(error.clone()));
    provider_state.insert("lifecycleState".to_string(), json!("unknown"));
    provider_state.insert("probeError".to_string(), Value::String(error));
    provider_state.insert("probedAt".to_string(), json!(timestamp));
    provider_state.insert(
        "zmxName".to_string(),
        json!(provider_zmx_session_name(session)?),
    );
    Ok(provider_state)
}

pub(crate) fn reconcile_domain_lifecycle_from_provider_probe(
    current_lifecycle_state: &str,
    provider_lifecycle_state: &str,
) -> String {
    /*
    CDXC:SessionSleep 2026-11-08 WHY:
    A probe that finds the daemon missing does not write "sleeping" here. The probe is one
    `zmx list --short`, which leaves out a daemon that missed its 1s probe while busy, and a row
    durably written "sleeping" for a live session stayed that way until the next probe. The
    running row with a missing daemon already reads as sleeping wherever it is shown
    (`effective_lifecycle_state`, `to_cli_session`; GitHub #512) and opening it wakes it, so
    durable state is changed only by the user's sleep or close and by the start that revives it.
    */
    if provider_lifecycle_state == "exists" && current_lifecycle_state != "stopped" {
        "running".to_string()
    } else {
        current_lifecycle_state.to_string()
    }
}

pub(crate) fn probe_to_value(probe: &ProviderProbe) -> Value {
    let mut value = Map::new();
    if let Some(error) = &probe.error {
        value.insert("error".to_string(), Value::String(error.clone()));
    }
    value.insert(
        "lifecycleState".to_string(),
        Value::String(probe.lifecycle_state.clone()),
    );
    value.insert(
        "probedAt".to_string(),
        Value::String(probe.probed_at.clone()),
    );
    value.insert("zmxName".to_string(), Value::String(probe.zmx_name.clone()));
    Value::Object(value)
}

pub(crate) fn kill_to_value(kill: &ProviderKill) -> Value {
    let mut value = Map::new();
    if let Some(error) = &kill.error {
        value.insert("error".to_string(), Value::String(error.clone()));
    }
    value.insert("exitCode".to_string(), json!(kill.exit_code));
    value.insert("killed".to_string(), Value::Bool(kill.killed));
    value.insert("stderr".to_string(), Value::String(kill.stderr.clone()));
    value.insert("stdout".to_string(), Value::String(kill.stdout.clone()));
    value.insert("zmxName".to_string(), Value::String(kill.zmx_name.clone()));
    Value::Object(value)
}

pub(crate) fn decide_startup_text_disposition(
    provider_state: &str,
    startup_text: Option<&str>,
) -> String {
    if startup_text
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_none()
    {
        return "none".to_string();
    }
    if provider_state == "exists" {
        "discardExistingProvider".to_string()
    } else if provider_state == "unknown" {
        "discardUnknownProvider".to_string()
    } else {
        "queueAfterTerminalReady".to_string()
    }
}

pub(crate) fn maybe_insert_startup_text(
    output: &mut Map<String, Value>,
    disposition: &str,
    startup_text: Option<&str>,
) {
    if disposition == "queueAfterTerminalReady" {
        if let Some(startup_text) = startup_text.filter(|value| !value.trim().is_empty()) {
            output.insert(
                "startupText".to_string(),
                Value::String(startup_text.to_string()),
            );
        }
    }
}

pub(crate) fn normalize_optional_startup_text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty())
}

fn get_agent_launch_startup_text_for_session(session: &Value) -> Option<String> {
    let text = saved_launch_text(session)?;
    if crate::acp::session_is_acp(session)
        && crate::acp::approval::chat_names_ask(session)
        && crate::acp::is_acp_host_command(&text)
    {
        return Some(crate::acp::spec::asking_host_launch(&text));
    }
    Some(text)
}

fn saved_launch_text(session: &Value) -> Option<String> {
    let plan = session
        .get("launchSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("agentLaunchPlan"))
        .and_then(Value::as_object)?;
    // A chat switched to Terminal-based keeps the plan it was created with, whose command starts the
    // Native host: it starts on the agent's own command instead.
    if !crate::acp::session_is_acp(session)
        && plan
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(crate::acp::is_acp_host_command)
    {
        return session
            .pointer("/runtimeSettings/agentCommand")
            .and_then(Value::as_str)
            .filter(|command| !command.trim().is_empty())
            .map(crate::agent_cli::launch_path::with_reachable_program)
            .map(|command| crate::agents::as_atuin_ignored_shell_input(&command));
    }
    // The plan froze the OpenCode the PATH named when the session was created; a session restarted
    // after OpenCode 2 was installed beside OpenCode 1 must start the OpenCode 2 (agent_cli/opencode.rs).
    if let (Some(agent), Some(command)) = (
        crate::session_chat_follower::session_chat_agent_for_session(session),
        plan.get("command").and_then(Value::as_str),
    ) {
        let current = crate::agent_cli::opencode::with_opencode2(&agent, None, command);
        // An agent mise installed: the plan may predate the launch that runs it through mise
        // (agent_cli/launch_path.rs), which Try again on a failed start must pick up.
        let current = crate::agent_cli::launch_path::with_reachable_program(&current);
        // A session `agents create --lead` started is marked a lean Codex worker by its link,
        // after its plan was made and before its first start (agents/codex_lean.rs).
        let current = crate::agents::with_lean_codex_worker(
            Some(agent.as_str()),
            session.get("runtimeSettings").and_then(Value::as_object),
            &current,
        );
        // A Codex profile Ghostex added to the plan runs under a new name on every start, the
        // one an older Ghostex saved under a fixed name included (agents/home_secret_folders.rs).
        let fresh_names = |text: &str| {
            if agent == "codex" {
                crate::agents::with_fresh_codex_profile_names(text)
            } else {
                text.to_string()
            }
        };
        if current != command {
            return Some(crate::agents::as_atuin_ignored_shell_input(&fresh_names(
                &current,
            )));
        }
        // CDXC:AgentSandbox 2026-11-30 WHY:
        // Security review of PR #893, finding 2: the plan's saved startup text is more than its
        // command when an automation continues a conversation: it is the restore script, which
        // runs the saved fallback when the exact resume fails. Renaming the profile in the command
        // made every start of such a Codex chat type the bare command and lose that script, so
        // the name is changed inside the saved text and the text is kept.
        return match saved_startup_text(plan) {
            Some(text) => Some(fresh_names(&text)),
            None => {
                let renamed = fresh_names(command);
                (renamed != command).then(|| crate::agents::as_atuin_ignored_shell_input(&renamed))
            }
        };
    }
    saved_startup_text(plan)
}

/// The startup text a launch plan saved, when it holds any.
fn saved_startup_text(plan: &Map<String, Value>) -> Option<String> {
    plan.get("startupText")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty())
}

/// CDXC:Cli 2026-09-27 WHY:
/// A terminal made by `ghostex create-session --input` has no agent launch plan; its queued text is the session's own `launchSettings.startupText`, which the first provider start runs and then marks consumed like an agent launch.
pub(crate) fn get_queued_agent_launch_startup_text_for_session(session: &Value) -> Option<String> {
    if !has_queued_agent_launch_startup_text(session)
        || crate::agentbox::pending_session_agentbox(session).is_some()
    {
        return None;
    }
    get_agent_launch_startup_text_for_session(session).or_else(|| {
        session
            .pointer("/launchSettings/startupText")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|value| !value.trim().is_empty())
    })
}

pub(crate) fn get_persisted_provider_startup_text_for_session(
    project: &Value,
    session: &Value,
    agent_settings: &Map<String, Value>,
) -> Option<String> {
    get_queued_agent_launch_startup_text_for_session(session)
        .or_else(|| get_provider_restart_startup_text_for_session(project, session, agent_settings))
}

/*
CDXC:Drafts 2026-08-28:
The last step of startup-text precedence — what to run when the queued
fresh-launch text has already been consumed and the provider has to come back.
For an ordinary session that is the daemon-owned resume plan: reopen the agent
on the conversation it was in.

A DRAFT has no conversation to reopen. It publishes an agent session id at
startup but writes no transcript until the first prompt, so `build_agent_resume_plan`
would either resume a conversation that was never recorded or, with no identity
at all, degrade to a bare shell — and the user would come back to a terminal with
no agent in it. Relaunch it from its stored launch plan instead, applying a later Ask
before the host starts.
*/
/// CDXC:SessionSleep 2026-10-17 WHY:
/// An agent session with no conversation to reopen comes back on the command it was created with. This supersedes the 2026-09-23 rule, which relaunched only when the session had no stored id, no first message and no `lastActiveAt`: a login or approval screen stamps `lastActiveAt` before any prompt (Grok, Antigravity CLI), and OMP stores its id at launch but writes nothing until the first prompt, so those sessions slept before their first prompt ran nothing on wake. The row still flipped to running, `ghostex wake` said "woke", and a chat message that woke it waited forever. The launch command is the agent alone (the first prompt is typed by the queue), so relaunching never repeats a prompt.
pub(crate) fn get_provider_restart_startup_for_session(
    project: &Value,
    session: &Value,
    agent_settings: &Map<String, Value>,
) -> (Option<String>, Option<String>) {
    // A box session, draft or not, always comes back by reattaching to its box (agentbox/restore.rs).
    if crate::agentbox::is_agentbox_session(session) {
        return get_agent_resume_plan_startup_for_session(project, session, agent_settings);
    }
    // A draft whose Run on row picked a box runs nothing until its first message creates the box
    // (agents/draft_run_location.rs); its stored plan is that box's create command.
    if crate::agentbox::pending_session_agentbox(session).is_some() {
        return (None, None);
    }
    if crate::agents::session_is_draft(session) {
        // A draft comes back on the command it was created with, which `build_agent_resume_plan`
        // never sees, so the hub check every resume makes is made here too: a draft On a hub that
        // gained a Google login since it was created prints why instead of starting on that hub.
        let paths = crate::paths::get_gxserver_paths(None);
        if let Some(reason) =
            crate::accounts::test_server_home::session_start_refusal(&paths, session)
        {
            let plan = crate::agents::hub_refused_resume_plan(
                session
                    .get("agentId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                &reason,
            );
            let startup_text = plan
                .get("startupText")
                .and_then(Value::as_str)
                .map(str::to_string);
            return (startup_text, Some(reason));
        }
        return (get_agent_launch_startup_text_for_session(session), None);
    }
    let (resume_startup_text, hub_refusal) =
        get_agent_resume_plan_startup_for_session(project, session, agent_settings);
    if resume_startup_text.is_some() || session.get("kind").and_then(Value::as_str) != Some("agent")
    {
        return (resume_startup_text, hub_refusal);
    }
    (get_agent_launch_startup_text_for_session(session), None)
}

pub(crate) fn get_provider_restart_startup_text_for_session(
    project: &Value,
    session: &Value,
    agent_settings: &Map<String, Value>,
) -> Option<String> {
    get_provider_restart_startup_for_session(project, session, agent_settings).0
}

pub(crate) fn has_queued_agent_launch_startup_text(session: &Value) -> bool {
    session
        .get("launchSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("runtimeRelevant"))
        .and_then(Value::as_object)
        .and_then(|runtime| runtime.get("queueProviderStartupText"))
        .and_then(Value::as_bool)
        == Some(true)
}

pub(crate) fn launch_settings_with_consumed_agent_launch_startup_text(
    session: &Value,
) -> Option<Map<String, Value>> {
    if !has_queued_agent_launch_startup_text(session) {
        return None;
    }
    let mut launch_settings = session
        .get("launchSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut runtime_relevant = launch_settings
        .get("runtimeRelevant")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime_relevant.insert("queueProviderStartupText".to_string(), Value::Bool(false));
    launch_settings.insert(
        "runtimeRelevant".to_string(),
        Value::Object(runtime_relevant),
    );
    Some(launch_settings)
}

pub(crate) fn consume_queued_agent_launch_startup_text(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> ZmxEndpointResult<Value> {
    let Some(launch_settings) = launch_settings_with_consumed_agent_launch_startup_text(session)
    else {
        return Ok(session.clone());
    };
    let mut update = Map::new();
    update.insert("projectId".to_string(), value_field(session, "projectId")?);
    update.insert("sessionId".to_string(), value_field(session, "sessionId")?);
    update.insert("launchSettings".to_string(), Value::Object(launch_settings));
    repository
        .update_session_for_lifecycle(&update)
        .map_err(ZmxEndpointError::Domain)
}

pub(crate) fn read_interaction_text(
    value: Option<&Value>,
    command_name: &str,
) -> Result<String, DomainStateError> {
    let Some(text) = value
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return Err(DomainStateError::bad_request(format!(
            "{command_name} requires non-empty text."
        )));
    };
    if text.len() > GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES {
        return Err(DomainStateError::bad_request(format!(
            "{command_name} text exceeds the {GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES}-byte zmx send limit."
        )));
    }
    Ok(text.to_string())
}

pub(crate) fn zmx_probe_exit_error_message(result: &ZmxCommandResult) -> String {
    if !result.stderr.trim().is_empty() {
        return result.stderr.trim().to_string();
    }
    if !result.stdout.trim().is_empty() {
        return result.stdout.trim().to_string();
    }
    format!("zmx probe command exited {}", result.exit_code)
}

pub(crate) fn session_target_from_lifecycle_result(result: &Value) -> Option<(String, String)> {
    let session = result.get("session").or_else(|| {
        result
            .get("attach")
            .and_then(|attach| attach.get("session"))
    })?;
    Some((
        string_field(session, "projectId")?,
        string_field(session, "sessionId")?,
    ))
}

pub(crate) fn value_field(value: &Value, key: &str) -> Result<Value, DomainStateError> {
    value.get(key).cloned().ok_or_else(|| {
        DomainStateError::corrupt_state(format!("{key} missing from gxserver response state."))
    })
}

pub(crate) fn string_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn cwd_exists(cwd: &str) -> bool {
    let trimmed = cwd.trim();
    !trimmed.is_empty() && Path::new(trimmed).is_dir()
}

pub(crate) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod switched_to_terminal_tests {
    use super::*;

    #[test]
    fn a_chat_switched_to_terminal_never_starts_its_native_host_again() {
        let mut session = json!({
            "agentId": "claude",
            "launchSettings": { "agentLaunchPlan": {
                "command": "\"${GHOSTEX_CLI_EXECUTABLE:-ghostex}\" acp-host --agent claude",
                "startupText": " \"${GHOSTEX_CLI_EXECUTABLE:-ghostex}\" acp-host --agent claude\r",
            } },
            "runtimeSettings": {
                "agentCommand": "claude --effort high",
                "acpFamily": "claude",
                "acpMode": true,
                "nonCliMode": true,
            },
        });
        let native = get_agent_launch_startup_text_for_session(&session).expect("native start");
        assert!(native.contains("acp-host"), "{native}");
        session["runtimeSettings"]["acpMode"] = json!(false);
        session["runtimeSettings"]["nonCliMode"] = json!(false);
        let terminal = get_agent_launch_startup_text_for_session(&session).expect("terminal start");
        assert!(!terminal.contains("acp-host"), "{terminal}");
        assert!(terminal.contains("--effort high"), "{terminal}");
    }
}

#[cfg(test)]
mod saved_launch_tests {
    use super::*;

    fn draft(command: &str) -> Value {
        json!({
            "kind": "agent", "agentId": "antigravity",
            "runtimeSettings": {
                "draftStatus": "draft", "agentCommand": "agy",
                "acpFamily": "antigravity", "nonCliMode": true,
                "acpApprovalLevel": "ask", "acpApprovalLevelPicked": true,
            },
            "launchSettings": {
                "runtimeRelevant": { "queueProviderStartupText": true },
                "agentLaunchPlan": {
                    "command": command,
                    "startupText": crate::agents::as_atuin_ignored_shell_input(command),
                },
            },
        })
    }

    #[test]
    fn antigravity_uses_the_chats_ask_on_each_fresh_start() {
        let start = |session: &Value| {
            get_provider_restart_startup_text_for_session(&json!({}), session, &Map::new())
                .expect("restart")
        };
        for original in ["", " --approval-level full-access"] {
            let command = format!("ghostex acp-host --agent antigravity{original} --model test");
            let mut session = draft(&command);
            let expected =
                " ghostex acp-host --agent antigravity --approval-level ask --model test\r";
            assert_eq!(
                get_queued_agent_launch_startup_text_for_session(&session).unwrap(),
                expected
            );
            assert_eq!(start(&session), expected);
            session["runtimeSettings"]
                .as_object_mut()
                .unwrap()
                .remove("draftStatus");
            assert_eq!(start(&session), expected);
            assert_eq!(
                session["launchSettings"]["agentLaunchPlan"]["command"],
                command
            );
        }
    }

    #[test]
    fn antigravity_keeps_the_plan_unless_the_chat_names_ask() {
        for (saved, picked, original) in [
            (Value::Null, false, "full-access"),
            (json!("ask"), false, "full-access"),
            (json!("full-access"), true, "ask"),
            (json!("auto"), true, "ask"),
        ] {
            let command =
                format!("ghostex acp-host --agent antigravity --approval-level {original}");
            let mut session = draft(&command);
            session["runtimeSettings"]["acpApprovalLevel"] = saved;
            session["runtimeSettings"]["acpApprovalLevelPicked"] = json!(picked);
            assert_eq!(
                get_agent_launch_startup_text_for_session(&session).unwrap(),
                crate::agents::as_atuin_ignored_shell_input(&command)
            );
        }
    }

    #[test]
    fn antigravity_keeps_the_restore_script_and_asks_in_both_commands() {
        let script = |level: &str| {
            let first = format!("ghostex acp-host --agent antigravity --resume first --approval-level {level} --model test");
            let second = format!(
                "ghostex acp-host --agent antigravity --approval-level {level} --effort low"
            );
            crate::agents::wrap_restored_terminal_resume_command(&first, &first, Some(&second))
        };
        let mut session = draft("ghostex acp-host --agent antigravity");
        session["launchSettings"]["agentLaunchPlan"]["startupText"] = json!(script("full-access"));
        assert_eq!(
            get_agent_launch_startup_text_for_session(&session).unwrap(),
            script("ask")
        );
    }
}
