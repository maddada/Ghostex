use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{FlagValue, Flags};
use crate::ghostex_cli::rpc::{self, CliError, CliResult};
use crate::ghostex_cli::session_groups;

use super::*;

pub(super) fn create_gxserver_quick_terminal(payload: &Value, flags: &Flags) -> CliResult<Value> {
    refuse_agents_command_elsewhere(payload, flags)?;
    let cwd = node_path_resolve(&match payload.get("cwd") {
        Some(value) if !value.is_null() => js_string(value),
        _ => cwd_string(),
    });
    let project_id: Option<Value> = if let Some(value) = flags.0.get("projectId") {
        Some(value.as_json())
    } else if let Some(value) = payload.get("projectId").filter(|value| !value.is_null()) {
        Some(value.clone())
    } else if let Some(project_id) = calling_chat_project_for_folder(&cwd, payload, flags)? {
        Some(json!(project_id))
    } else {
        let project = ensure_gxserver_project_for_path(&cwd, flags)?;
        if project.is_null() {
            // JS crashes here with a TypeError when result.project is missing.
            return Err(CliError::Other(
                "Cannot read properties of undefined (reading 'projectId')".to_string(),
            ));
        }
        project.get("projectId").cloned()
    };
    let mut inner = Map::new();
    inner.insert("cwd".to_string(), json!(cwd));
    set_or_remove(&mut inner, "projectId", project_id);
    let title = match payload.get("title") {
        Some(value) if !value.is_null() => value.clone(),
        _ => {
            if js_truthy(payload.get("command")) {
                Value::String(js_slice_utf16(
                    &js_string(payload.get("command").expect("truthy command")),
                    80,
                ))
            } else {
                json!("Terminal")
            }
        }
    };
    inner.insert("title".to_string(), title);
    /*
    CDXC:Cli 2026-12-11 WHY: `ghostex terminal` used to create only the session row: gxserver starts a terminal's zmx provider lazily, and nothing started it, so the CLI printed `ok: true` while no terminal opened, the command never ran, `read-text` said the session did not exist and the sidebar showed nothing (GitHub #1557). It starts the provider like `create-session --start`, with the command as its one-shot startup text, and fails when the provider does not come up running.
    */
    let command = payload
        .get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.trim().is_empty());
    let mut created = create_gxserver_session(&Value::Object(inner), flags)?;
    if let Err(error) = start_created_session_provider(&mut created, command, flags) {
        remove_refused_quick_terminal(&created, &error, flags);
        return Err(error);
    }
    require_started_quick_terminal(&created)?;
    Ok(created)
}

/// A terminal an agent wants on another computer with a command of its own, refused before it is
/// made: its start is refused there, and from here the empty terminal could not be removed.
fn refuse_agents_command_elsewhere(payload: &Value, flags: &Flags) -> CliResult<()> {
    let command = payload.get("command").and_then(Value::as_str);
    if command.is_none_or(|command| command.trim().is_empty())
        || rpc::caller_session_from_env().is_none()
    {
        return Ok(());
    }
    let target = rpc::resolve_gxserver_server_target(flags, payload)?;
    if target.kind != "computer" {
        return Ok(());
    }
    let computer = flags.text("computer").or(target.server_id);
    let computer = computer.as_deref().unwrap_or("that computer");
    Err(CliError::Other(
        crate::connected_computers::user_acted::agents_start_refusal(computer),
    ))
}

/// Takes back the row of a terminal gxserver refused to start, so nothing ran in it.
///
/// CDXC:Cli 2026-12-29 WHY (GitHub #3009): gxserver refuses an agent's start command ("Only your own devices can pass a custom startup command."), and every refused try left an empty "New Session" in the sidebar. Any other failure keeps the row, because its terminal may be running.
fn remove_refused_quick_terminal(created: &Value, error: &CliError, flags: &Flags) {
    let CliError::Rpc { response, .. } = error else {
        return;
    };
    if response.get("error").and_then(Value::as_str) != Some("forbidden") {
        return;
    }
    let session = json!({
        "projectId": created.pointer("/session/projectId"),
        "sessionId": created.pointer("/session/sessionId"),
    });
    // The refusal is what the caller needs to read, not a failed clean-up.
    let _ = rpc::call_gxserver_rpc("/api/removeSession", &session, flags);
}

/// The project of the agent chat that runs `ghostex terminal`, for a folder that is neither a
/// project in the sidebar nor a worktree of one; `None` leaves the folder to [`ensure_gxserver_project_for_path`].
///
/// CDXC:Cli 2026-12-29 DECISION (GitHub #3009, picked by the user for the version after 15.0.0):
/// A terminal an agent opens goes under its chat's project in the sidebar and still works in its own folder, instead of making a new project from a temporary folder. A git worktree of a project in the sidebar is already listed under that project and stays as it was. A terminal the user opens from their own shell still adds the folder, and so does `--path` on `agents create` and `coordinator create` (issue #519, server/src/gbots/project.rs).
fn calling_chat_project_for_folder(
    cwd: &str,
    payload: &Value,
    flags: &Flags,
) -> CliResult<Option<String>> {
    // `--workspace` says where a new project goes, so it asks for one.
    if flags.string_value("workspace").is_some() {
        return Ok(None);
    }
    // Another computer has neither this chat's project nor this folder.
    let target = rpc::resolve_gxserver_server_target(flags, payload)?;
    if !rpc::targets_this_computer(&target) {
        return Ok(None);
    }
    let Some(caller) = crate::ghostex_cli::agents::identity::agent_caller()? else {
        return Ok(None);
    };
    let response = rpc::call_gxserver_rpc("/api/listProjects", &json!({ "slim": true }), flags)?;
    // A closed or hidden project, or a bot's own, would keep the terminal out of the user's sight.
    let shown: Vec<Value> = response
        .get("projects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|project| {
            crate::presentation::should_include_presentation_project(project)
                && !crate::bot_projects::is_bot_project(project)
        })
        .cloned()
        .collect();
    // A worktree of a project is listed under it and keeps a project row of its own for Files and
    // Changes (CDXC:Worktrees 2026-11-06, packages/gx-core/src/sidebar_view/worktree_fold.rs).
    if crate::domain::find_project_by_path_in(&shown, cwd).is_some()
        || crate::domain::detect_registered_git_worktree_metadata(&shown, cwd, "").is_some()
    {
        return Ok(None);
    }
    let chat_project = caller.get("projectId").and_then(Value::as_str);
    if !shown
        .iter()
        .any(|project| project.get("projectId").and_then(Value::as_str) == chat_project)
    {
        return Ok(None);
    }
    // Adding a missing folder as a project is refused too.
    if !std::path::Path::new(cwd).is_dir() {
        return Err(CliError::Other(format!("There is no folder at {cwd}.")));
    }
    Ok(chat_project.map(str::to_string))
}

fn require_started_quick_terminal(created: &Value) -> CliResult<()> {
    let session_id = created
        .pointer("/session/sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if session_id.is_empty() {
        return Err(CliError::Other(
            "Ghostex did not create the terminal.".to_string(),
        ));
    }
    let provider_ok = created.pointer("/provider/ok") != Some(&Value::Bool(false));
    // The provider's own state is `exists`, `missing` or `unknown`; only `exists` has a terminal.
    let state = created
        .pointer("/session/providerState/lifecycleState")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if provider_ok && state == "exists" {
        return Ok(());
    }
    let reason = created
        .pointer("/provider/error")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "its state is {}",
                if state.is_empty() { "unknown" } else { state }
            )
        });
    Err(CliError::Other(format!(
        "Created terminal {session_id} but it did not start: {reason}."
    )))
}

/// The project a create names and the session group the new session joins: `--group-id` may name
/// the project itself (`gpui-wsg:<project>:<group>`). [`require_create_group`] then checks a named
/// group exists, so a typo is refused before a session is made.
fn resolve_create_target(
    payload: &Value,
    flags: &Flags,
    command_name: &str,
) -> CliResult<(String, Option<String>)> {
    // `--no-project`: the No project project, which gxserver finds by this alias (its chats
    // start in the home folder; server/src/no_project/project.rs).
    if flags.truthy("noProject") {
        if flags.0.contains_key("projectId") || flags.0.contains_key("groupId") {
            return Err(CliError::Other(format!(
                "{command_name} --no-project can't be used with --project-id or --group-id."
            )));
        }
        return Ok((crate::no_project::NO_PROJECT_ALIAS.to_string(), None));
    }
    let project_id_value = payload
        .get("projectId")
        .filter(|value| !value.is_null())
        .cloned()
        .or_else(|| flags.0.get("projectId").map(FlagValue::as_json));
    let target = session_groups::resolve_group_target(
        session_groups::group_id_arg(payload.get("groupId"))?,
        project_id_value.as_ref().map(js_string).as_deref(),
    )?;
    let project_id =
        normalize_required_project_id(target.project_id.map(Value::String), command_name)?;
    Ok((project_id, target.group_id))
}

fn require_create_group(project_id: &str, group_id: Option<&str>, flags: &Flags) -> CliResult<()> {
    match group_id {
        Some(group_id) => session_groups::require_existing_group(project_id, group_id, flags),
        None => Ok(()),
    }
}

/// Starts a just-created session's provider. The session exists whatever happens here, so a failed
/// start does not hide it: the result keeps the session with `ok: false` and the start's `error`,
/// and the command exits 1, so a caller that retries does not make a second one.
fn start_created_session_keeping_it(
    mut created: Value,
    startup_text: Option<&str>,
    flags: &Flags,
) -> Value {
    if let Err(error) = start_created_session_provider(&mut created, startup_text, flags) {
        created["ok"] = json!(false);
        created["error"] = json!(error.to_string());
        crate::ghostex_cli::set_exit_code(1);
    }
    created
}

/// Puts a just-created (and, for a terminal, started) session in its `--group-id` group. As with
/// the start, a failure keeps the session in the result, says why it is not in the group
/// (`groupError`) and exits 1.
fn join_created_session_group(
    created: &mut Value,
    project_id: &str,
    group_id: Option<&str>,
    flags: &Flags,
) {
    let Some(group_id) = group_id else {
        return;
    };
    if created.get("ok") == Some(&Value::Bool(false)) {
        created["groupError"] = json!(format!(
            "The session did not start, so it was not put in session group {group_id}."
        ));
        return;
    }
    let (Some(session_project), Some(session_id)) = (
        created
            .pointer("/session/projectId")
            .and_then(Value::as_str)
            .map(str::to_string),
        created
            .pointer("/session/sessionId")
            .and_then(Value::as_str)
            .map(str::to_string),
    ) else {
        return;
    };
    let joined = if session_project != project_id {
        Err(format!(
            "it was created in project {session_project}, and session group {group_id} is in project {project_id}"
        ))
    } else {
        session_groups::move_created_session_to_group(
            &session_project,
            &session_id,
            group_id,
            flags,
        )
        .map(|_| ())
    };
    match joined {
        Ok(()) => created["groupId"] = json!(group_id),
        Err(reason) => {
            created["groupError"] = json!(format!(
                "Created session {session_id} but did not put it in session group {group_id}: {reason}"
            ));
            crate::ghostex_cli::set_exit_code(1);
        }
    }
}

pub(super) fn create_gxserver_session(payload: &Value, flags: &Flags) -> CliResult<Value> {
    let start = payload.get("start") == Some(&Value::Bool(true));
    let (project_id, group_id) = resolve_create_target(payload, flags, "create-session")?;
    // A terminal that has not started is not in the sidebar (gxserver lists it once its provider
    // runs), so the app has no row to put in the group, and its prune would drop it again.
    if group_id.is_some() && !start {
        return Err(CliError::Other(
            "create-session --group-id needs --start: a terminal that has not started is not in the sidebar yet, so it cannot sit in a group."
                .to_string(),
        ));
    }
    require_create_group(&project_id, group_id.as_deref(), flags)?;
    if start {
        refuse_agents_command_elsewhere(payload, flags)?;
    }
    let input = string_or_empty(payload.get("input")).trim().to_string();
    // CDXC:AgentLauncher 2026-11-03 WHY: `command` is the Terminal Action that `run-action` runs. It goes to the provider start as one-shot `startupText`, the way the desktop starts an Action's command in its command pane and on a remote project. It used to be stored as `launchSettings.startupCommand`, which nothing reads, so the session opened as a bare shell and the Action never ran. Kept out of the row, a later wake does not run it again. Without `start` nothing runs it (`ghostex terminal` always passes `start` since 2026-12-11).
    // SEE-ALSO: apps/desktop/src/app/helpers/remote/sidebar_hud.rs (`gpui_create_remote_command_terminal`), apps/desktop/src/app/helpers/project/attach_terminal.rs.
    let action_command = payload
        .get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.trim().is_empty());
    let mut launch_settings = Map::new();
    if !input.is_empty() {
        launch_settings.insert("startupText".to_string(), json!(input));
        /*
        CDXC:Cli 2026-09-27 WHY:
        gxserver runs startup text when it starts the provider only when the session marks it queued, the flag an agent launch plan sets. Without it `--start` (and the first open from the sidebar) brought up an empty shell and never ran `--input`.
        */
        launch_settings.insert(
            "runtimeRelevant".to_string(),
            json!({ "queueProviderStartupText": true }),
        );
    }
    let mut params = Map::new();
    match payload.get("cwd") {
        None | Some(Value::Null) => {}
        Some(Value::String(cwd)) if !cwd.trim().is_empty() => {
            let cwd = resolve_cli_cwd(cwd, flags, payload, "create-session")?;
            params.insert("cwd".to_string(), json!(cwd));
        }
        Some(_) => {
            return Err(CliError::Other(
                "create-session --cwd needs a folder.".to_string(),
            ))
        }
    }
    params.insert("kind".to_string(), json!("terminal"));
    /*
    CDXC:SessionTitles 2026-06-23-08:40:
    Mobile and CLI create-session callers may provide first-message input, but
    server must remain the owner of first-prompt auto-name generation.
    Pass the prompt through as runtime metadata and startup text instead of
    generating or staging title commands in the CLI.
    */
    if !launch_settings.is_empty() {
        params.insert("launchSettings".to_string(), Value::Object(launch_settings));
    }
    params.insert("projectId".to_string(), json!(project_id));
    if !input.is_empty() {
        params.insert(
            "runtimeSettings".to_string(),
            json!({ "firstUserMessage": input }),
        );
    }
    params.insert(
        "title".to_string(),
        if js_truthy(payload.get("title")) {
            payload.get("title").expect("truthy title").clone()
        } else {
            json!("Terminal")
        },
    );
    let created = rpc::call_gxserver_rpc("/api/createSession", &Value::Object(params), flags)?;
    if !start {
        return Ok(created);
    }
    /*
    CDXC:Cli 2026-07-04-17:05:
    `ghostex create-session --start` mirrors `create-agent`: gxserver rows are
    created lazily and the zmx provider only materializes once something starts
    it, so `send-text`/`send-message`/`read-text` fail with "session does not
    exist" until then. Orchestration callers pass --start so the terminal is
    live immediately without waking/focusing panes through the UI.
    */
    if group_id.is_none() {
        let mut started = created;
        start_created_session_provider(&mut started, action_command, flags)?;
        return Ok(started);
    }
    let mut started = start_created_session_keeping_it(created, action_command, flags);
    join_created_session_group(&mut started, &project_id, group_id.as_deref(), flags);
    Ok(started)
}

pub(super) fn create_gxserver_agent_session(payload: &Value, flags: &Flags) -> CliResult<Value> {
    let (project_id, group_id) = resolve_create_target(payload, flags, "create-agent")?;
    let agent_id_value = payload
        .get("agentId")
        .filter(|value| !value.is_null())
        .cloned()
        .or_else(|| flags.0.get("agentId").map(FlagValue::as_json));
    let agent_id = match agent_id_value {
        Some(value) => js_string(&value).trim().to_string(),
        None => String::new(),
    };
    if agent_id.is_empty() {
        return Err(CliError::Other(
            "create-agent requires an agent id.".to_string(),
        ));
    }
    crate::ghostex_cli::agents::require_launchable_agent(
        &agent_id,
        flags.truthy("allowHidden"),
        flags,
    )?;
    require_create_group(&project_id, group_id.as_deref(), flags)?;
    /*
    CDXC:Cli 2026-06-19-15:55:
    `ghostex create-agent` is a spawn command for automation and agent
    orchestration, not just a row-creation helper. After creating the gxserver
    session, immediately ask gxserver to materialize the zmx provider so
    subsequent `send-message` targets a live agent process instead of a shell
    prompt.
    */
    let mut params = Map::new();
    params.insert("agentId".to_string(), json!(agent_id));
    params.insert("projectId".to_string(), json!(project_id));
    // gxserver refuses a create it would move to another project (a Claude cloud session).
    if group_id.is_some() {
        params.insert("sessionGroupProjectId".to_string(), json!(project_id));
    }
    // `--account`: gxserver resolves and checks it like `coordinator start-thread --account` (agents/launch_plan.rs).
    for (key, flag) in [
        ("agentModel", "--model"),
        ("agentEffort", "--effort"),
        ("account", "--account"),
    ] {
        match payload.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(value)) if !value.trim().is_empty() => {
                params.insert(key.to_string(), json!(value));
            }
            Some(_) => {
                return Err(CliError::Other(format!(
                    "create-agent {flag} needs a value."
                )))
            }
        }
    }
    // CDXC:AgentBox 2026-10-01 SEE-ALSO: `--run-on docker|hetzner|…|docker:<host>` is the CLI spelling of the create's `runLocation` (server/src/agentbox/location.rs).
    match payload.get("runOn") {
        None | Some(Value::Null) => {}
        Some(Value::String(value)) => {
            let location =
                crate::agentbox::run_location_from_cli(value).map_err(CliError::Other)?;
            if location != "local" {
                params.insert("runLocation".to_string(), json!(location));
            }
        }
        Some(_) => {
            return Err(CliError::Other(
                "create-agent --run-on needs a location such as local, docker or hetzner."
                    .to_string(),
            ))
        }
    }
    // CDXC:SessionChat 2026-09-09 SEE-ALSO:
    // Mobile uses --defer-start to open the durable draft immediately; its background attach owns provider startup.
    if flags.truthy("deferStart") {
        params.insert("draft".to_string(), json!(true));
    }
    // Run by an agent, the new session folds under it (agents/subworker_links/); `--standalone` keeps
    // it an ordinary chat, for one the user asked for.
    if flags.truthy("standalone") {
        params.insert(
            crate::agents::subworker_links::SUBWORKER_PARAM.to_string(),
            json!(false),
        );
    }
    // CDXC:Sessions 2026-10-09 SEE-ALSO: `--replace-empty-sessions` is the phone's new-session action; gxserver then closes the project's other fully empty sessions only when the `closeEmptySessionsOnNew` setting is on and the agent opens in Chat (server/src/empty_session_cleanup.rs). Agents and scripts leave it out.
    if flags.truthy("replaceEmptySessions") {
        params.insert(
            crate::empty_session_cleanup::REPLACE_EMPTY_SESSIONS_PARAM.to_string(),
            json!(true),
        );
    }
    /*
    CDXC:Drafts 2026-08-20:
    `--first-input-draft` is the opposite of a first user message: gxserver
    types the text into the new agent's composer once the provider starts and
    never submits it, so SSH-only clients can hand the user a mention such as
    `@/path/export.md ` to write their own prompt around. The value is passed
    verbatim — a trailing space separates the mention from what the user types.
    */
    if let Some(draft) = payload
        .get("firstInputDraft")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        params.insert(
            "runtimeSettings".to_string(),
            json!({ "firstUserInputDraft": draft }),
        );
    }
    // CDXC:ClaudeCloud 2026-10-23 SEE-ALSO: `--prompt` is a Claude cloud session's task (server/src/claude_cloud/create.rs keeps it in the session's record and its terminal starts the session with it); other agents get their first message through `send-session-chat-message`.
    if let Some(prompt) = payload
        .get("prompt")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        let cloud = params.get("agentId").and_then(Value::as_str) == Some("claude-cloud")
            || params.get("runLocation").and_then(Value::as_str) == Some("claude-cloud");
        if !cloud {
            return Err(CliError::Other(
                "create-agent --prompt is for Claude cloud sessions (create-agent claude-cloud). Send other agents their first message with send-session-chat-message.".to_string(),
            ));
        }
        let mut runtime = params
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        runtime.insert("firstUserMessage".to_string(), json!(prompt));
        params.insert("runtimeSettings".to_string(), Value::Object(runtime));
    }
    let title = flags
        .0
        .get("title")
        .map(FlagValue::as_json)
        .or_else(|| payload.get("title").cloned());
    // A name given here is the user's, so a Native agent's own name never replaces it (GitHub
    // #755, the same stamp `agents create --title` makes in agents/lifecycle.rs).
    if title
        .as_ref()
        .and_then(Value::as_str)
        .is_some_and(|title| !title.trim().is_empty())
    {
        let mut runtime = params
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        runtime.insert("titleSource".to_string(), json!("user"));
        params.insert("runtimeSettings".to_string(), Value::Object(runtime));
    }
    set_or_remove(&mut params, "title", title);
    let mut created =
        rpc::call_gxserver_rpc("/api/createAgentSession", &Value::Object(params), flags)?;
    if group_id.is_none() {
        if !flags.truthy("deferStart") {
            start_created_session_provider(&mut created, None, flags)?;
        }
        return Ok(created);
    }
    // An agent row is listed from its create (gxserver makes it `running`), so it joins the group
    // before its provider starts.
    join_created_session_group(&mut created, &project_id, group_id.as_deref(), flags);
    if flags.truthy("deferStart") {
        return Ok(created);
    }
    Ok(start_created_session_keeping_it(created, None, flags))
}

/// Shared `startSessionProvider` follow-up used by create-session --start and
/// create-agent: leaves `created` untouched when the session row is missing
/// projectId/sessionId or the start fails, otherwise merges the provider result.
/// `startup_text` is what the new provider runs once (a Terminal Action's command).
fn start_created_session_provider(
    created: &mut Value,
    startup_text: Option<&str>,
    flags: &Flags,
) -> CliResult<()> {
    let Some(session) = created.get("session") else {
        return Ok(());
    };
    if !js_truthy(session.get("projectId")) || !js_truthy(session.get("sessionId")) {
        return Ok(());
    }
    let mut params = json!({
        "projectId": session.get("projectId"),
        "sessionId": session.get("sessionId"),
    });
    if let Some(startup_text) = startup_text {
        params["startupText"] = json!(startup_text);
    }
    let mut provider = rpc::call_gxserver_rpc("/api/startSessionProvider", &params, flags)?;
    let Some(object) = created.as_object_mut() else {
        return Ok(());
    };
    if let Some(started) = provider.get("session").filter(|value| !value.is_null()) {
        object.insert("session".to_string(), started.clone());
    }
    object.insert("provider".to_string(), provider.take());
    Ok(())
}

/*
CDXC:AddProject 2026-07-30:
`ghostex clone-repository` is the blocking front end to gxserver's clone JOB
endpoints, because Ghostex mobile drives the Add Project flow over one SSH exec
and cannot hold a polling loop of its own. The daemon still owns the clone, the
project registration, and the presentation delta; the CLI only waits for the job
to leave `running` and reports the final job record.

The wait timeout never cancels the job. A clone that outlives the CLI's patience
is still a clone the user asked for, so the command returns the still-running
job with `waitTimedOut: true` and leaves it to finish server-side.
*/
pub(super) fn clone_repository_and_wait(payload: &Value, flags: &Flags) -> CliResult<Value> {
    let target = rpc::resolve_gxserver_server_target(flags, payload)?;
    let started = rpc::request_gxserver_rpc(&target, "/api/startRepositoryClone", payload, flags)?;
    let Some(job_id) = started
        .get("job")
        .and_then(|job| job.get("jobId"))
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Ok(started);
    };
    let wait_timeout_ms = flags
        .number("waitTimeoutMs")
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(900_000.0) as u64;
    let poll_interval = std::time::Duration::from_millis(500);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_timeout_ms);
    let poll_params = json!({ "jobId": job_id });
    let mut latest = started;
    loop {
        if std::time::Instant::now() >= deadline {
            let mut object = latest.as_object().cloned().unwrap_or_default();
            object.insert("waitTimedOut".to_string(), Value::Bool(true));
            crate::ghostex_cli::set_exit_code(1);
            return Ok(Value::Object(object));
        }
        std::thread::sleep(poll_interval);
        latest =
            rpc::request_gxserver_rpc(&target, "/api/readRepositoryCloneJob", &poll_params, flags)?;
        let state = latest
            .get("job")
            .and_then(|job| job.get("state"))
            .and_then(Value::as_str)
            .unwrap_or("running");
        match state {
            "running" => {}
            "completed" => return Ok(latest),
            _ => {
                crate::ghostex_cli::set_exit_code(1);
                return Ok(latest);
            }
        }
    }
}
