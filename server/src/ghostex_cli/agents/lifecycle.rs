use super::{
    arguments::Arguments,
    identity::{self, text},
};
use crate::ghostex_cli::{
    args::Flags,
    free_computers,
    rpc::{call_gxserver_rpc, CliError, CliResult},
    selector, sessions,
};
use serde_json::{json, Value};

pub(super) fn types(args: &Arguments) -> CliResult<Value> {
    let hud = call_gxserver_rpc("/api/readSidebarHud", &json!({}), &args.flags)?;
    let agents = hud
        .get("agents")
        .and_then(Value::as_array)
        .ok_or_else(|| CliError::Other("The server did not return agent types.".into()))?;
    Ok(
        json!({"ok": true, "agents": agents.iter().map(|agent| json!({
        "agentId": agent["agentId"], "name": agent["name"], "command": agent["command"],
    })).collect::<Vec<_>>()}),
    )
}

/// Matches a project by name on another computer when `--lead --computer` omits `--project-id`.
fn remote_project_like(
    lead_row: &Value,
    flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<String> {
    let wanted = text(lead_row, "projectName").to_lowercase();
    let projects = call_gxserver_rpc("/api/listProjects", &json!({}), flags)?;
    let projects: Vec<(String, String)> = projects
        .get("projects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|project| {
            let id = project
                .get("projectId")
                .and_then(Value::as_str)?
                .to_string();
            let name = project
                .get("name")
                .or_else(|| project.get("title"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Some((id, name))
        })
        .collect();
    let matches: Vec<&(String, String)> = projects
        .iter()
        .filter(|(_, name)| !wanted.is_empty() && name.to_lowercase() == wanted)
        .collect();
    match matches.as_slice() {
        [(id, _)] => return Ok(id.clone()),
        [] => {}
        several => {
            // Two folders can share a name; starting in the wrong one would put the task in an
            // unrelated checkout, so the caller picks.
            return Err(CliError::Other(format!(
                "That computer has {} projects called \"{}\". Pass --project-id (or --path) with the one to use: {}.",
                several.len(),
                text(lead_row, "projectName"),
                several
                    .iter()
                    .map(|(id, name)| format!("{name} ({id})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    Err(CliError::Other(format!(
        "That computer has no project called \"{}\". Pass --project-id (or --path) with one of its projects: {}.",
        text(lead_row, "projectName"),
        projects
            .iter()
            .map(|(id, name)| format!("{name} ({id})"))
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

/// Whether a computer has the project this create is for.
fn has_the_project(args: &Arguments, row: &Value, local: &Flags) -> CliResult<()> {
    let there = free_computers::flags_for(row, local);
    if args.path.is_some() || args.flags.truthy("noProject") {
        return Ok(());
    }
    if let Some(wanted) = &args.project_id {
        let projects = call_gxserver_rpc("/api/listProjects", &json!({}), &there)?;
        return projects["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|project| project["projectId"] == json!(wanted))
            .then_some(())
            .ok_or_else(|| CliError::Other(format!("no project {wanted} there")));
    }
    if row["local"] == true {
        return Ok(());
    }
    let mut caller = identity::caller()?;
    identity::resolve_names(std::slice::from_mut(&mut caller), local);
    remote_project_like(&caller, &there).map(|_| ())
}

/// `agents create --computer auto`: the free computer with the most room that has the project and
/// the agent (CDXC:FreeComputers 2026-12-23 at `resolve_launch`).
fn create_on_a_free_one(args: &Arguments) -> CliResult<Value> {
    let mut local = args.flags.clone();
    local.0.remove("computer");
    let states = free_computers::states(&local);
    let (row, ()) = free_computers::pick(states.as_deref(), args.start_kind.light, |row| {
        has_the_project(args, row, &local)?;
        super::visibility::require_startable_agent(
            &args.positional[0],
            args.allow_hidden,
            &free_computers::flags_for(row, &local),
        )
        .map(|_| ())
    })?;
    let mut named = args.clone();
    named.flags = free_computers::flags_for(&row, &local);
    let mut created = create(&named)?;
    created["computer"] = row["name"].clone();
    created["pickedBecause"] = json!(free_computers::why(&row));
    Ok(created)
}

/// CDXC:Cli 2026-09-17 DECISION:
/// User: agents help must explain how to choose and create agents and close other sessions. Reuse configured launcher types and the existing provider startup and close operations.
pub(super) fn create(args: &Arguments) -> CliResult<Value> {
    if args.flags.text("computer").as_deref() == Some(free_computers::AUTO) {
        return create_on_a_free_one(args);
    }
    let body = match &args.body_file {
        Some(path) => {
            Some(crate::ghostex_cli::args::read_body_file(path, "task").map_err(CliError::Other)?)
        }
        None => args.task.clone(),
    }
    .map(|body| match args.start_kind.light {
        true => format!("{}\n\n{}", body.trim_end(), free_computers::LIGHT_LINE),
        false => body,
    });
    if body.as_ref().is_some_and(|body| body.trim().is_empty()) {
        return Err(CliError::Other("Task must not be empty.".into()));
    }
    let standing_role = args
        .role
        .as_deref()
        .map(super::role::validate_role)
        .transpose()?;
    let caller = if args.project_id.is_none() || body.is_some() {
        Some(identity::caller()?)
    } else {
        None
    };
    let flags = if args.project_id.is_none() && !args.flags.contains("computer") {
        identity::inventory_flags(&args.flags, text(caller.as_ref().unwrap(), "globalRef"))?
    } else {
        args.flags.clone()
    };
    let mut local_flags = flags.clone();
    local_flags.0.remove("computer");
    let remote_server_id = flags
        .contains("computer")
        .then(|| crate::ghostex_cli::rpc::resolve_gxserver_server_target(&flags, &json!({})))
        .transpose()?
        .and_then(|target| target.server_id)
        // `--computer this` (or `local`, or this computer's id) routes here: a local start.
        .filter(|id| crate::ghostex_cli::rpc::local_gxserver_server_id().as_deref() != Some(id));
    // `--lead`: the link rules (including consent) are checked before anything is created.
    let lead = args
        .lead
        .as_deref()
        .map(|lead| {
            super::leads::lead_for_new_session(lead, remote_server_id.is_some(), &args.flags)
        })
        .transpose()?;
    let project: String = if let Some(project_id) = &args.project_id {
        project_id.clone()
    } else if args.path.is_some() || args.flags.truthy("noProject") {
        String::new()
    } else if remote_server_id.is_some() {
        let mut lead_row = lead.clone().or_else(|| caller.clone()).ok_or_else(|| {
            CliError::Other("Pass --project-id or --path for another computer.".into())
        })?;
        identity::resolve_names(std::slice::from_mut(&mut lead_row), &local_flags);
        remote_project_like(&lead_row, &flags)?
    } else {
        text(caller.as_ref().unwrap(), "projectId").to_string()
    };
    let message = body
        .as_ref()
        .map(|body| identity::message(caller.as_ref().unwrap(), body));
    if message
        .as_ref()
        .is_some_and(|text| text.len() > crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES)
    {
        return Err(CliError::Other(
            "Task including sender header exceeds the send limit.".into(),
        ));
    }
    let agent_id = &args.positional[0];
    super::visibility::require_launchable_agent(agent_id, args.allow_hidden, &flags)?;
    let mut payload = json!({"projectId": project, "agentId": agent_id});
    // `--path <folder>`: gxserver adds the folder as a project and starts the session there
    // (gbots/project.rs `add_create_project_path`).
    if let (None, Some(folder)) = (&args.project_id, &args.path) {
        payload = json!({"projectPath": folder, "agentId": agent_id});
    }
    // `--no-project`: the No project project, its chat in the home folder (no_project/project.rs).
    if args.project_id.is_none() && args.flags.truthy("noProject") {
        payload = json!({"noProject": true, "agentId": agent_id});
    }
    if let Some(title) = &args.title {
        payload["title"] = json!(title);
        // CDXC:SessionTitles 2026-11-26 FIX: GitHub #755: Native Antigravity names its conversation
        // itself and replaced a `--title` name within 3 s of the first message; a Native agent's
        // own name gives way only to one the user chose (agents/title_reconcile.rs), so the name
        // given here is recorded as theirs, as a rename is.
        payload["runtimeSettings"] = json!({"titleSource": "user"});
    }
    // The computer it runs on checks the user's rule for it (free_computers/start.rs).
    payload[crate::free_computers::START_CHECK_PARAM] = args.start_kind.param();
    // gxserver checks them against the agent as it does for `create-agent --model/--effort`.
    if let Some(model) = &args.model {
        payload["agentModel"] = json!(model);
    }
    if let Some(effort) = &args.effort {
        payload["agentEffort"] = json!(effort);
    }
    if let Some(role) = &standing_role {
        payload["standingRole"] = json!(role);
    }
    if args.chrome {
        payload[crate::acp::claude_chrome::CLAUDE_CHROME_PARAM] = json!(true);
    }
    if let Some(base_branch) = &args.base_branch {
        payload["baseBranch"] = json!(base_branch);
    }
    if lead.is_some() && (args.worktree || remote_server_id.is_some()) {
        payload[crate::agents::codex_lean::LEAD_WORKER_KEY] = json!(true);
    }
    // An ordinary chat for the user, or a lead's linked session: never folded as a subworker.
    if args.standalone || lead.is_some() {
        payload[crate::agents::subworker_links::SUBWORKER_PARAM] = json!(false);
    }
    let send_request_id = uuid::Uuid::new_v4().to_string();
    // A coordinator starting a session on another computer through `agents create --computer`
    // stamps the same thread markers as `coordinator start-thread --computer`, so that computer
    // suppresses finished-turn notifications and keeps the thread out of user session lists
    // (CDXC:Notifications 2026-12-06 in server/src/worker_alerts.rs).
    if remote_server_id.is_some() && !args.standalone && lead.is_none() {
        let remote_caller = caller.clone().or_else(|| identity::caller().ok());
        if let Some(coordinator) = remote_caller
            .as_ref()
            .filter(|caller| text(caller, "coordinatorRole") == "coordinator")
        {
            let coordinator_ref = text(coordinator, "globalRef");
            // See `starts_worker` in agents/worker_folders.rs.
            if coordinator["isChief"] == true {
                payload[crate::agents::subworker_links::SUBWORKER_PARAM] = json!(false);
            }
            if !coordinator_ref.is_empty() {
                payload[crate::agents::codex_lean::COORDINATOR_THREAD_KEY] = json!(true);
                if let Some(runtime) = payload.as_object_mut().and_then(|object| {
                    object
                        .entry("runtimeSettings")
                        .or_insert_with(|| json!({}))
                        .as_object_mut()
                }) {
                    runtime.insert(
                        crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY.to_string(),
                        json!(coordinator_ref),
                    );
                }
            }
        }
    }
    let computer_name = flags.text("computer").unwrap_or_default();
    let late_start = remote_server_id.as_deref().map(|server_id| {
        let coordinator = caller.clone().or_else(|| identity::caller().ok());
        let ids = |key: &str| coordinator.as_ref().map(|caller| caller[key].clone());
        let mut watch = json!({
            "coordinatorProjectId": ids("projectId"),
            "coordinatorSessionId": ids("sessionId"),
            "link": !args.standalone && lead.is_none(),
            "title": args.title.as_deref().unwrap_or_default(),
            "task": body.as_deref().unwrap_or_default(),
            "message": message,
            "sendRequestId": send_request_id,
        });
        if let Some(lead) = &lead {
            watch["leadLink"] = json!(true);
            watch["leadProjectId"] = lead["projectId"].clone();
            watch["leadSessionId"] = lead["sessionId"].clone();
            if let Some(marker) = &args.report_marker {
                watch["reportMarker"] = json!(marker);
            }
        }
        crate::ghostex_cli::coordinator::LateStart {
            server_id,
            computer: &computer_name,
            local_flags: &local_flags,
            watch,
        }
    });
    let create_endpoint = if args.worktree {
        "/api/createWorktreeSession"
    } else {
        "/api/createAgentSession"
    };
    let created = match crate::ghostex_cli::coordinator::created_or_late(
        call_gxserver_rpc(create_endpoint, &payload, &flags).map_err(|error| {
            let states = free_computers::states(&local_flags);
            free_computers::with_free_ones(error, states.as_deref(), |row| {
                has_the_project(args, row, &local_flags)
            })
        }),
        late_start,
    )? {
        Ok(created) => created,
        Err(note) => {
            return Ok(json!({
                "ok": true,
                "status": "starting",
                "computer": computer_name,
                "sendRequestId": send_request_id,
                "note": note,
            }));
        }
    };
    let synthetic_worktree_session = if args.worktree {
        let project_id = text(&created, "projectId");
        let session_id = text(&created, "sessionId");
        if project_id.is_empty() || session_id.is_empty() {
            return Err(CliError::Other(
                "Worktree create response lacks projectId or sessionId. Inspect agents list before retrying.".into(),
            ));
        }
        // The server the session was made on: `--server <profile>` too, not only `--computer`.
        let server_id = remote_server_id
            .clone()
            .or_else(|| {
                crate::ghostex_cli::rpc::resolve_gxserver_server_target(&flags, &json!({}))
                    .ok()
                    .and_then(|target| target.server_id)
            })
            .or_else(crate::ghostex_cli::rpc::local_gxserver_server_id)
            .unwrap_or_else(|| "local".to_string());
        let global_ref = crate::ids::create_global_session_ref(&server_id, project_id, session_id);
        Some(json!({
            "projectId": project_id,
            "sessionId": session_id,
            "globalRef": global_ref,
            "title": args.title.as_deref().unwrap_or(""),
            "agentId": agent_id,
        }))
    } else {
        None
    };
    let session = match &synthetic_worktree_session {
        Some(session) => session,
        None => created.get("session").ok_or_else(|| {
            CliError::Other(
                "Create response has no session. Inspect agents list before retrying.".into(),
            )
        })?,
    };
    let reference = text(session, "globalRef");
    if text(session, "sessionId").is_empty() || reference.is_empty() {
        return Err(CliError::Other(
            "Create response lacks a session reference. Inspect agents list before retrying."
                .into(),
        ));
    }
    // `--lead`: linked before its first turn is queued, so the turn its task starts is the lead's.
    let lead_link = lead.as_ref().map(|lead| {
        let linked = if let Some(server_id) = remote_server_id.as_deref() {
            super::leads::link_new_remote_session(
                server_id,
                text(session, "projectId"),
                text(session, "sessionId"),
                args.title
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| text(session, "title")),
                lead,
                body.is_some(),
                args.report_marker.as_deref(),
                &args.flags,
            )
        } else {
            super::leads::link_new_session(
                session,
                lead,
                body.is_some(),
                args.report_marker.as_deref(),
                &args.flags,
            )
        };
        linked.map_err(|error| {
            let error = error.to_string();
            format!(
                "Created {reference}, but linking it to the lead failed: {}. Do not create another session.",
                error.trim_end_matches('.')
            )
        })
    });
    // `--role`: stored atomically by `/api/createAgentSession` and `/api/createWorktreeSession` on
    // current gxservers; fall back to `/api/sessionStandingRole` only if an older remote gxserver
    // ignored `standingRole`.
    let role_set = if let Some(saved) = created.get("standingRole").and_then(Value::as_str) {
        Some(Ok(json!({ "role": saved })))
    } else {
        standing_role.as_deref().map(|role| {
            super::role::set_session_role(session, role, &flags).map_err(|error| {
                let error = error.to_string();
                format!(
                    "Created {reference}, but setting its standing role failed: {}. Do not create another session.",
                    error.trim_end_matches('.')
                )
            })
        })
    };
    // Retain the created identity if startup fails so a retry does not create a duplicate.
    // `/api/createWorktreeSession` already started the provider, so only `/api/createAgentSession`
    // needs `/api/startSessionProvider`.
    let mut slow_start = None;
    let provider = if args.worktree {
        Value::Null
    } else {
        match call_gxserver_rpc("/api/startSessionProvider", &json!({
            "globalRef": reference, "projectId": session["projectId"], "sessionId": session["sessionId"],
        }), &flags) {
            Ok(provider) => provider,
            Err(CliError::Timeout { message, .. }) if remote_server_id.is_some() => {
                slow_start = Some(message);
                Value::Null
            }
            Err(error) => return Err(CliError::Other(format!("Created {reference}, but provider startup failed or is uncertain: {error}. Inspect this session before retrying; do not create another session."))),
        }
    };
    let live_session = provider
        .get("session")
        .filter(|value| value.is_object())
        .unwrap_or(session);
    let mut result = json!({"ok": true, "status": "created", "globalRef": reference, "session": identity::summary(live_session)});
    if args.worktree {
        if let Some(branch) = created.get("branch").and_then(Value::as_str) {
            result["branch"] = json!(branch);
        }
        if let Some(path) = created.get("worktreePath").and_then(Value::as_str) {
            result["worktreePath"] = json!(path);
        }
    }
    if let Some(why) = slow_start {
        result["status"] = json!("starting");
        result["note"] = json!(format!(
            "Its agent was still starting when the CLI stopped waiting: {why} A task you gave it is queued and goes in once the agent is up. Check with `ghostex read-session-chat {reference}`; do not create another session."
        ));
    }
    if let Some(role_set) = role_set {
        match role_set {
            Ok(saved) => result["role"] = saved["role"].clone(),
            Err(error) => result["roleError"] = json!(error),
        }
    }
    // CDXC:Coordinators 2026-09-30 WHY: a coordinator that starts a worker the `$ghostex-agents` way still gets it as a tracked thread; for any other caller the link is a no-op.
    // CDXC:Coordinators 2026-10-15 DECISION: User: "a new thread ... that i just chat to about this ... maybe could be a thread not actually under you but separate in the sidebar, better." `--standalone` skips the link, so the session is a plain sidebar row that reports to nobody.
    if let Some(lead_link) = lead_link {
        // `--lead`: a lead link instead of a coordinator thread (agents/lead_links in gxserver),
        // made before the task is queued so the turn the task starts is the lead's.
        match lead_link {
            Ok(linked) => {
                result["lead"] = linked["leadGlobalRef"].clone();
                result["leadTitle"] = linked["leadTitle"].clone();
            }
            // Without the link nobody would get its report, so its task is not sent; the
            // session stays for a retry (`ghostex lead link`, then `ghostex agents send`).
            Err(error) => {
                let held = if message.is_some() {
                    " Its task was not sent."
                } else {
                    ""
                };
                return Err(CliError::Other(format!("{error}{held}")));
            }
        }
    } else if args.standalone {
        result["coordinatorThread"] = json!(false);
    } else if let (true, Some(caller)) = (
        remote_server_id.is_some(),
        caller.clone().or_else(|| identity::caller().ok()),
    ) {
        // A session on another computer becomes a thread of a coordinator here, linked here.
        let mut local = flags.clone();
        local.0.remove("computer");
        let linked = call_gxserver_rpc(
            "/api/linkRemoteCoordinatorThread",
            &json!({
                "coordinatorProjectId": caller["projectId"], "coordinatorSessionId": caller["sessionId"],
                "serverId": reference.split(':').next().unwrap_or_default(),
                "projectId": session["projectId"], "sessionId": session["sessionId"],
                "task": body.as_deref().unwrap_or_default(), "title": args.title.as_deref().unwrap_or_default(),
                "onlyIfCoordinator": true,
            }),
            &local,
        );
        if linked.is_ok_and(|linked| linked["linked"] == json!(true)) {
            result["coordinatorThread"] = json!(true);
        }
    } else if let Some(caller) = caller.clone().or_else(|| identity::caller().ok()) {
        let linked = call_gxserver_rpc(
            "/api/linkCoordinatorThread",
            &json!({
                "coordinatorProjectId": caller["projectId"], "coordinatorSessionId": caller["sessionId"],
                "projectId": session["projectId"], "sessionId": session["sessionId"],
                "task": body.as_deref().unwrap_or_default(), "onlyIfCoordinator": true,
                "pendingMessage": body.as_deref().unwrap_or_default(),
                // This session was just made for the coordinator (work_cleanup_threads.rs).
                crate::coordinators::STARTED_BY_COORDINATOR_KEY: true,
            }),
            &flags,
        );
        if linked.is_ok_and(|linked| linked["linked"] == json!(true)) {
            result["coordinatorThread"] = json!(true);
        }
    }
    if let Some(message) = message {
        let receipt = call_gxserver_rpc("/api/queueSessionChatPrompt", &json!({
            "globalRef": reference, "projectId": session["projectId"], "sessionId": session["sessionId"],
            "text": message, "startupSend": true, "sendRequestId": send_request_id,
        }), &flags).map_err(|error| CliError::Other(format!("Created {reference}, but task delivery failed or is uncertain: {error}. Inspect this session and its queue; do not create another session to retry.")))?;
        result["taskStatus"] = json!("queued");
        // The sender's chat card shows the task from here (see `message` in delivery.rs).
        result["task"] = json!(body);
        result["receipt"] = super::delivery::receipt(&receipt);
    }
    Ok(result)
}

pub(super) fn close(args: &Arguments) -> CliResult<Value> {
    let reference = &args.positional[0];
    let flags = identity::inventory_flags(&args.flags, reference)?;
    let rows = sessions::fetch_session_list(&flags, false)?;
    let recipient = selector::resolve_one_listed_session(reference, &rows, &flags)?;
    if !identity::is_agent(&recipient) {
        return Err(CliError::Other(
            "The target is not an agent session.".into(),
        ));
    }
    let mut params = json!({
        "globalRef": recipient["globalRef"], "projectId": recipient["projectId"], "sessionId": recipient["sessionId"],
    });
    if let Some(params) = params.as_object_mut() {
        crate::ghostex_cli::wait::insert_close_source(params, &args.flags, "cli.agentsClose");
    }
    let result = call_gxserver_rpc("/api/killSession", &params, &flags)?;
    Ok(
        json!({"ok": true, "status": "closed", "session": identity::summary(&recipient), "receipt": super::delivery::receipt(&result)}),
    )
}

/// The agent session `reference` names, from the session list on its server.
fn agent_recipient(args: &Arguments) -> CliResult<(Value, crate::ghostex_cli::args::Flags)> {
    let reference = &args.positional[0];
    let mut flags = identity::inventory_flags(&args.flags, reference)?;
    let rows = sessions::fetch_session_list(&flags, false)?;
    let recipient = selector::resolve_one_listed_session(reference, &rows, &flags)?;
    if !identity::is_agent(&recipient) {
        return Err(CliError::Other(
            "The target is not an agent session.".into(),
        ));
    }
    // gxserver waits for the restart before it answers.
    flags.insert_text("timeout", "120000");
    Ok((recipient, flags))
}

/// `ghostex agents switch-account`: `/api/agentAccounts` `switchSession`, the chat's own Switch
/// Account (server/src/accounts/cli.rs).
pub(super) fn switch_account(args: &Arguments) -> CliResult<Value> {
    let (recipient, flags) = agent_recipient(args)?;
    let mut payload = json!({
        "operation": "switchSession",
        "globalRef": recipient["globalRef"], "projectId": recipient["projectId"], "sessionId": recipient["sessionId"],
        "force": args.force, "userNamed": args.user_named,
    });
    if args.computer_login {
        payload["useOwnLogin"] = json!(true);
    } else {
        payload["account"] = json!(args.account);
    }
    let result = call_gxserver_rpc("/api/agentAccounts", &payload, &flags)
    .map_err(|error| {
        let message = error.to_string();
        if message.contains("Stop the current turn") {
            CliError::Other(format!("{message} Interrupt it with ghostex interrupt-session-chat {0}, restart it with ghostex agents reload {0}, or pass --force to end the turn, switch, and send \".\" so it carries on (its current turn is lost).", text(&recipient, "globalRef")))
        } else {
            error
        }
    })?;
    let mut result = result;
    result["ok"] = json!(result["status"] != "failed");
    Ok(result)
}

/// `ghostex agents reload`: `/api/reloadSessionAgent` (server/src/session_chat_agent_restart.rs).
pub(super) fn reload(args: &Arguments) -> CliResult<Value> {
    let (recipient, flags) = agent_recipient(args)?;
    let mut result = call_gxserver_rpc(
        "/api/reloadSessionAgent",
        &json!({
            "globalRef": recipient["globalRef"], "projectId": recipient["projectId"], "sessionId": recipient["sessionId"],
        }),
        &flags,
    )?;
    result["ok"] = json!(true);
    Ok(result)
}
