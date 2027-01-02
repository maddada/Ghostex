use serde_json::{json, Value};

use super::command::{
    flag_text, launch_settings_for, read_view, resolve_session, resolve_thread_session,
    server_flags, target_coordinator, text_or_file,
};
use super::delivery::{confirm_brief_started, BriefOutcome};
use crate::coordinators::{agent_message, BriefContext, MessageSender};
use crate::ghostex_cli::{
    agents,
    args::ParsedArgs,
    free_computers,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

fn sender(row: &Value) -> MessageSender {
    let summary = agents::summary(row);
    MessageSender {
        agent_name: agents::text(&summary, "agentName").to_string(),
        title: agents::text(&summary, "title").to_string(),
        session_id: agents::text(&summary, "sessionId").to_string(),
        agent_id: agents::text(&summary, "agentId").to_string(),
        agent_session_id: agents::text(&summary, "agentSessionId").to_string(),
        global_ref: agents::text(&summary, "globalRef").to_string(),
    }
}

/// A session ref of another computer: its server, project and session ids, plus the flags that
/// reach that computer when it is connected with Agent access on (`None` while it is away).
struct RemoteRef {
    server_id: String,
    project_id: String,
    session_id: String,
    flags: Option<crate::ghostex_cli::args::Flags>,
}

/// `reference` is a session of another computer that this computer either links already (so a
/// thread whose computer is away can still be resolved or unlinked here) or can reach now.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// Deciding by "its computer is connected" left a thread on a computer that went away (or turned off Agent access) impossible to resolve or unlink: the command fell into the local path and failed. The coordinator's own computer holds the link, so its row is enough; only closing or waking the session there needs the computer.
fn remote_ref(reference: &str, linked_only: bool) -> Option<RemoteRef> {
    if !crate::ghostex_cli::rpc::is_gxserver_global_session_ref(reference) {
        return None;
    }
    let mut parts = reference.splitn(3, ':');
    let (server_id, project_id, session_id) = (parts.next()?, parts.next()?, parts.next()?);
    if crate::ghostex_cli::rpc::local_gxserver_server_id().as_deref() == Some(server_id) {
        return None;
    }
    let flags = crate::ghostex_cli::rpc::resolve_gxserver_server_target(
        &crate::ghostex_cli::args::Flags::default(),
        &json!({ "globalRef": reference }),
    )
    .ok()
    .filter(|target| target.kind == "computer")
    .map(|_| {
        let mut flags = crate::ghostex_cli::args::Flags::default();
        flags.insert_text("computer", server_id);
        flags
    });
    let linked = call_gxserver_rpc(
        "/api/listRemoteCoordinatorThreads",
        &json!({}),
        &crate::ghostex_cli::args::Flags::default(),
    )
    .ok()
    .and_then(|listed| listed.get("threads").and_then(Value::as_array).cloned())
    .is_some_and(|threads| {
        threads
            .iter()
            .any(|thread| thread.get("globalRef").and_then(Value::as_str) == Some(reference))
    });
    (linked || (!linked_only && flags.is_some())).then(|| RemoteRef {
        server_id: server_id.to_string(),
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
        flags,
    })
}

fn update_remote_thread(
    server_id: &str,
    project_id: &str,
    session_id: &str,
    action: &str,
    keep_open: bool,
) -> CliResult<Value> {
    call_gxserver_rpc(
        "/api/updateRemoteCoordinatorThread",
        &json!({ "serverId": server_id, "projectId": project_id, "sessionId": session_id, "action": action, "keepOpen": keep_open }),
        &crate::ghostex_cli::args::Flags::default(),
    )
}

/// The flags that reach the computer `--computer` names, and its server id; this computer's own
/// flags and `None` without it (or when it names this computer).
pub(super) fn thread_computer_flags(
    parsed: &ParsedArgs,
    local_flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<(crate::ghostex_cli::args::Flags, Option<String>)> {
    let Some(computer) = flag_text(&parsed.flags, "computer") else {
        return Ok((local_flags.clone(), None));
    };
    let mut flags = local_flags.clone();
    flags.0.remove("server");
    flags.insert_text("computer", &computer);
    let target = crate::ghostex_cli::rpc::resolve_gxserver_server_target(&flags, &json!({}))?;
    if target.kind != "computer" {
        return Ok((local_flags.clone(), None));
    }
    Ok((flags, target.server_id))
}

/// The other computer's project for a thread started there without `--project-id`: the one with
/// the coordinator's project name, else an error that lists that computer's projects.
fn remote_project_like(
    coordinator_row: &Value,
    flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<String> {
    let wanted = agents::text(coordinator_row, "projectName").to_lowercase();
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
    if let Some((id, _)) = projects
        .iter()
        .find(|(_, name)| !wanted.is_empty() && name.to_lowercase() == wanted)
    {
        return Ok(id.clone());
    }
    Err(CliError::Other(format!(
        "That computer has no project called \"{}\". Pass --project-id with one of its projects: {}.",
        agents::text(coordinator_row, "projectName"),
        projects
            .iter()
            .map(|(id, name)| format!("{name} ({id})"))
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

/// Where a thread runs: the panel's or `--computer`'s choice, checked against the user's rule for
/// that computer. For any free computer it picks the one with the most room that has this project
/// and the agent, and answers why it took that one.
///
/// CDXC:FreeComputers 2026-12-23 DECISION:
/// User: "Agents pick by themselves: They choose among the free ones and say where the work ran." "Your rules always apply, and a computer you name always goes first."
pub(super) fn resolve_launch(
    coordinator_row: &Value,
    view: &Value,
    flags: &crate::ghostex_cli::args::Flags,
    parsed: &ParsedArgs,
) -> CliResult<(super::control::Launch, Option<String>)> {
    use super::control::Launch;
    let states = free_computers::states_for(flags, coordinator_row);
    let fits = |row: &Value, agent_id: Option<&str>| -> CliResult<()> {
        let there = free_computers::flags_for(row, flags);
        match flag_text(&parsed.flags, "projectId") {
            // An id names a project of one computer.
            Some(wanted) => project_is_there(&wanted, &there)?,
            None if row["local"] == true
                || parsed.flags.truthy("noProject")
                || flag_text(&parsed.flags, "path").is_some() => {}
            None => {
                remote_project_like(coordinator_row, &there)?;
            }
        }
        if let Some(agent_id) = agent_id {
            agents::require_startable_agent(agent_id, parsed.flags.truthy("allowHidden"), &there)?;
        }
        Ok(())
    };
    let launch = Launch::resolve(coordinator_row, flags, parsed).map_err(|error| {
        free_computers::with_free_ones(error, states.as_deref(), |row| fits(row, None))
    })?;
    if !launch.auto() {
        return Ok((launch, None));
    }
    let light = parsed.flags.truthy("light");
    let (row, ()) = free_computers::pick(states.as_deref(), light, |row| {
        let there = free_computers::flags_for(row, flags);
        let (pick, _) = thread_pick(&launch, view, flags, &there)?;
        fits(row, Some(agents::text(&pick, "agentId")))
    })?;
    let mut named = parsed.clone();
    named
        .flags
        .insert_text("computer", agents::text(&row, "serverId"));
    Ok((
        Launch::resolve(coordinator_row, flags, &named)?,
        Some(free_computers::why(&row)),
    ))
}

/// Whether a computer has the project `--project-id` names.
fn project_is_there(project_id: &str, flags: &crate::ghostex_cli::args::Flags) -> CliResult<()> {
    let projects = call_gxserver_rpc("/api/listProjects", &json!({}), flags)?;
    projects["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|project| project["projectId"] == project_id)
        .then_some(())
        .ok_or_else(|| CliError::Other(format!("no project {project_id} there")))
}

/// CDXC:Coordinators 2026-09-30 WHY:
/// The task reaches the thread as a message from the coordinator (so its chat shows who sent it and `Reply to` names the coordinator), wrapped with the goal, standing instructions and reporting rules (memory notes are the coordinator's own since 2026-11-07, brief.rs `thread_brief`). The thread is linked before its agent starts, so the supervisor sees its first turn from the beginning.
pub(super) fn start_thread(raw_args: &[String], parsed: &ParsedArgs) -> CliResult<()> {
    let title = flag_text(&parsed.flags, "title")
        .ok_or_else(|| CliError::Other("start-thread needs --title \"<3 to 6 words>\".".into()))?;
    let task = text_or_file(parsed, "task", "no thread was started")?
        .filter(|task| !task.trim().is_empty())
        .ok_or_else(|| {
            CliError::Other("start-thread needs --task \"<brief>\" or --body-file <path>.".into())
        })?;
    // `--card`: the thread does what one card of a Live page asked for, and the card says so
    // (visual_pages/cards.rs). Checked before anything starts.
    let card = flag_text(&parsed.flags, "card")
        .map(|raw| crate::ghostex_cli::page::card_ref(&raw))
        .transpose()?;
    // `--page`: the thread's Live page is on the user's Being built list under that title, so the
    // thread gives its page that <title> and the coordinator's show of it takes it off
    // (coordinators/coming_pages.rs).
    let task = match flag_text(&parsed.flags, "page") {
        Some(page) => format!(
            "{}\n\nThe Live page you make is on the user's In progress list as \"{page}\": give the page's <title> exactly that.",
            task.trim_end()
        ),
        None => task,
    };
    let kind = free_computers::Kind {
        light: parsed.flags.truthy("light"),
        release_install: parsed.flags.truthy("installRelease"),
    };
    let task = if kind.light {
        format!("{}\n\n{}", task.trim_end(), free_computers::LIGHT_LINE)
    } else {
        task
    };
    let (coordinator_row, flags) = target_coordinator(parsed)?;
    let view = read_view(&coordinator_row, &flags)?;
    let (launch, picked_because) = resolve_launch(&coordinator_row, &view, &flags, parsed)?;
    let parsed = &launch.parsed;
    // `--computer` runs the thread on a connected computer; the coordinator stays here.
    let local_flags = flags.clone();
    let (flags, remote_server_id) = thread_computer_flags(parsed, &local_flags)?;
    let coordinator = &view["coordinator"];
    let custom_obj = &coordinator["customization"];
    let owns_ticket =
        remote_server_id.is_none() && agents::text(coordinator, "version").trim().starts_with('2');
    // `--cloud-subworkers`, or the user's lasting yes (`panel set cloud-subworkers on`): the thread
    // may give parts of its task to Claude's cloud (claude_cloud/subworker.rs). Only a thread here:
    // its subworkers' news comes from this computer.
    let task = if remote_server_id.is_none()
        && (parsed.flags.truthy("cloudSubworkers")
            || custom_obj["cloudSubworkers"].as_bool().unwrap_or(false))
    {
        format!(
            "{}{}",
            task.trim_end(),
            crate::claude_cloud::CLOUD_SUBWORKER_BRIEF
        )
    } else {
        task
    };
    let build_brief = |task: &str, tells: bool| {
        crate::coordinators::thread_brief_with_custom(
            &BriefContext {
                goal: agents::text(coordinator, "goal"),
                instructions: agents::text(coordinator, "instructions"),
                worktree: parsed.flags.truthy("worktree"),
            },
            &crate::coordinators::WorkerBriefCustom {
                custom_mode: custom_obj["mode"].as_str() == Some("custom"),
                worker_rules: agents::text(custom_obj, "workerRules"),
                work_items: custom_obj["workItems"].as_bool().unwrap_or(true),
                inbox_and_pages: custom_obj["inboxAndPages"].as_bool().unwrap_or(true),
                owns_ticket,
                tells,
            },
            task,
        )
    };
    let on_v2 = agents::text(coordinator, "version").trim().starts_with('2');
    let brief = build_brief(&task, on_v2);
    let mut sender_row = coordinator_row.clone();
    agents::resolve_names(std::slice::from_mut(&mut sender_row), &local_flags);
    let message = agent_message(&sender(&sender_row), &brief);
    if message.len() > crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES {
        return Err(CliError::Other(
            "The task with its standing instructions is too long to send. Put the details in a file and point the thread at it.".into(),
        ));
    }
    // `--path <folder>`: gxserver adds the folder as a project (on the `--computer` one too) and
    // starts the thread there (gbots/project.rs `add_create_project_path`).
    let folder = flag_text(&parsed.flags, "path");
    let project_id = match (flag_text(&parsed.flags, "projectId"), &remote_server_id) {
        (Some(project_id), _) => project_id,
        // `--no-project`: the thread starts in No project, in the home folder
        // (server/src/no_project/project.rs resolves the alias).
        (None, _) if parsed.flags.truthy("noProject") => {
            crate::no_project::NO_PROJECT_ALIAS.to_string()
        }
        (None, _) if folder.is_some() => String::new(),
        (None, None) => agents::text(coordinator, "projectId").to_string(),
        (None, Some(_)) => remote_project_like(&coordinator_row, &flags)?,
    };
    // `--work`: the shared setup's pick for that kind of work (work_pick.rs).
    let (pick, why) = thread_pick(&launch, &view, &local_flags, &flags)?;
    let agent_id = agents::text(&pick, "agentId").to_string();
    let agent_row =
        agents::require_launchable_agent(&agent_id, parsed.flags.truthy("allowHidden"), &flags)?;
    let agent_rows = [agent_row];
    let mut create = json!({
        "projectId": project_id,
        "agentId": agent_id,
        "launchSettings": launch_settings_for(&agent_rows, &agent_id),
        "title": title,
        "markedHandovers": true,
        // Kept on the session, for Lean Codex workers (agents/codex_lean.rs).
        crate::agents::codex_lean::COORDINATOR_THREAD_KEY: true,
        // The computer it runs on checks the user's rule for it (free_computers/start.rs).
        crate::free_computers::START_CHECK_PARAM: kind.param(),
    });
    if project_id.is_empty() {
        if let Some(folder) = &folder {
            create["projectPath"] = json!(folder);
        }
    }
    // What Ghostex AI starts stays in its own project, also on another computer
    // (agents/worker_folders.rs `starts_worker`).
    if coordinator_row["isChief"] == true {
        create[crate::agents::subworker_links::SUBWORKER_PARAM] = json!(false);
    }
    for field in [
        "agentModel",
        "agentEffort",
        crate::coordinators::THREAD_MODELS_KEY,
    ] {
        if let Some(v) = pick.get(field) {
            create[field] = v.clone();
        }
    }
    // Here a kind of work's list is read from Settings when it is needed; the thread on another
    // computer takes this one's along.
    if let Some(models) = create[crate::coordinators::THREAD_MODELS_KEY].as_object_mut() {
        if remote_server_id.is_some() {
            models.remove("kind");
        } else {
            models.remove("carryOn");
            // An own kind keeps its list for when it is removed while the thread works.
            if models
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| crate::coordinators::kinds::fixed_index(kind).is_some())
            {
                models.remove("models");
            }
        }
    }
    let work_note = Some(format!(
        "{} · {} · {} {} {} on {}",
        why,
        launch.pick["rule"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("default"),
        agent_id,
        agents::text(&create, "agentModel"),
        agents::text(&create, "agentEffort"),
        match &picked_because {
            Some(why) => format!("{} ({why})", agents::text(&launch.pick["computer"], "name")),
            None => agents::text(&launch.pick["computer"], "name").to_string(),
        }
    ));
    // gxserver resolves and checks it the way switch-account does (accounts/launch.rs `requested_account`).
    // `--user-named`: the user named this account, so a manual-only one is allowed (refused
    // otherwise, as switch-account refuses it).
    if let Some(account) = flag_text(&parsed.flags, "account") {
        create["account"] = json!(account);
        if parsed.flags.truthy("userNamed") {
            create["accountUserNamed"] = json!(true);
        }
    }
    // Without --account, a Claude or Codex thread starts on its agent's account with the most
    // room left (issue #970, thread_account.rs), and the receipt says which and why.
    if flag_text(&parsed.flags, "maxWeekly").is_some() {
        return Err(CliError::Other(
            "Ghostex has no weekly cap any more, so --max-weekly does nothing. Start the thread without it.".into(),
        ));
    }
    let account_receipt = if create.get("account").is_none() {
        // The coordinator's own Manual (rigid) account is read on this computer, and passed on
        // only to a thread that runs here too (thread_account.rs `coordinator_rigid`).
        let coordinator_session = remote_server_id
            .is_none()
            .then(|| coordinator_session_ids(&coordinator_row))
            .flatten();
        let choice = thread_account_choice(
            &agent_rows[0],
            &agent_id,
            &project_id,
            coordinator_session.as_ref(),
            agents::text(&coordinator_row, "globalRef"),
            &flags,
        )?;
        match &choice {
            super::thread_account::Choice::Picked { number, .. } => {
                create["account"] = json!(number);
            }
            super::thread_account::Choice::Coordinator { number, .. } => {
                create["account"] = json!(number);
                // A manual account is refused unless the user chose it; the user chose it by
                // setting it to Manual (rigid) for this coordinator (accounts/launch.rs).
                create["accountUserNamed"] = json!(true);
            }
            _ => {}
        }
        super::thread_account::receipt(&choice)
    } else {
        None
    };
    // `--read-only`: gxserver starts the agent in its read-only mode, or refuses an agent that has
    // none (CDXC:Coordinators 2026-11-13 in server/src/coordinators/read_only.rs).
    let read_only = parsed.flags.truthy("readOnly");
    if read_only {
        create[crate::coordinators::READ_ONLY_THREAD_PARAM] = json!(true);
    }
    let chrome = parsed.flags.truthy("chrome");
    if chrome {
        create[crate::acp::claude_chrome::CLAUDE_CHROME_PARAM] = json!(true);
    }
    // The brief's send id: its delivery watch keeps it, and the confirmation below names it.
    let brief_send_id = uuid::Uuid::new_v4().to_string();
    // An OpenCode thread's `--model`/`--effort` are set for this session only by a deferred model
    // pick the queue applies before the brief (GitHub #747 and #1845; the create below checks
    // them, agents/launch_plan.rs). A ZCode thread's `--model` goes in as a `/model <model>` line
    // ahead of the brief (GitHub #1698), and so does an OpenCode thread's on a connected
    // computer, whose relay does not pass model picks (connected_computers/scope.rs).
    let family = agent_rows
        .first()
        .and_then(crate::coordinators::coordinator_launcher_family);
    let model_selection = family
        .filter(|_| remote_server_id.is_none())
        .and_then(|family| {
            create
                .as_object()
                .and_then(|create| crate::coordinators::coordinator_model_selection(family, create))
        });
    let model_line = family
        .filter(|_| model_selection.is_none())
        .and_then(|family| {
            create
                .as_object()
                .and_then(|create| crate::coordinators::coordinator_model_line(family, create))
        });
    // A create on another computer that runs past the CLI's wait is finished by this computer's
    // gxserver (`created_or_late`).
    let computer_name = agents::text(&launch.pick["computer"], "name").to_owned();
    let late_start = || {
        remote_server_id.as_deref().map(|server_id| LateStart {
            server_id,
            computer: &computer_name,
            local_flags: &local_flags,
            watch: json!({
                "coordinatorProjectId": coordinator["projectId"],
                "coordinatorSessionId": coordinator["sessionId"],
                "link": true,
                "title": title,
                "task": task.trim(),
                // Linked without this command's help, so its turns' ends are reported as before.
                "message": agent_message(&sender(&sender_row), &build_brief(&task, false)),
                "modelLine": model_line,
                "sendRequestId": brief_send_id,
                "readOnly": read_only,
            }),
        })
    };
    let starting = |note: String| {
        let mut thread = json!({ "title": title, "agentId": agent_id });
        if read_only {
            thread["readOnly"] = json!(true);
        }
        if chrome {
            thread["chrome"] = json!(true);
        }
        if !computer_name.is_empty() {
            thread["computer"] = json!(computer_name);
        }
        let mut result =
            json!({ "ok": true, "status": "starting", "note": note, "thread": thread });
        if let Some(account) = &account_receipt {
            result["account"] = account.clone();
        }
        if let Some(work) = &work_note {
            result["work"] = json!(work);
        }
        if let Some((page, card)) = &card {
            result["card"] = json!(format!("Its card {card} does not show it yet. Once the thread has started, run ghostex page card {page} {card} working --thread <its ref>."));
        }
        if parsed.flags.truthy("json") {
            print_json(&result);
        } else {
            let mut compact = json!({"status": "starting", "title": title, "agentId": agent_id,
                "req": brief_send_id, "sendRequestId": brief_send_id, "note": note});
            for key in ["readOnly", "chrome", "computer"] {
                if let Some(value) = result["thread"].get(key) {
                    compact[key] = value.clone();
                }
            }
            if let Some(account) = &account_receipt {
                compact["account"] = account.clone();
            }
            if let Some(work) = &work_note {
                compact["work"] = json!(work);
            }
            if card.is_some() {
                compact["card"] = result["card"].clone();
            }
            println!("{compact}");
        }
    };
    let worktree = parsed.flags.truthy("worktree");
    launch.check(&local_flags, remote_server_id.as_deref(), &flags, &create)?;
    let (session_id, branch, worktree_path, created_project, knows_words) = if worktree {
        if let Some(base) = flag_text(&parsed.flags, "baseBranch") {
            create["baseBranch"] = json!(base);
        }
        // A worktree thread's agent starts inside this create, before the link below is written,
        // so its coordinator markers name the coordinator here (coordinators/launch_env.rs). Not
        // on another computer: that one keeps no record of the link (issue #463).
        let coordinator_ref = agents::text(&coordinator_row, "globalRef");
        if remote_server_id.is_none() && !coordinator_ref.is_empty() {
            create[crate::coordinators::COORDINATOR_THREAD_OF_PARAM] = json!(coordinator_ref);
        }
        // There it is kept on the session instead, so the worktree it gets is trusted like a local
        // thread's (CDXC:Coordinators 2026-11-08 at `coordinator_thread_folder_trusted`) and its
        // agent starts with the thread markers (2026-11-09, GitHub #523).
        if remote_server_id.is_some() && !coordinator_ref.is_empty() {
            create[crate::coordinators::REMOTE_COORDINATOR_THREAD_OF_PARAM] =
                json!(coordinator_ref);
        }
        let created = match created_or_late(
            call_gxserver_rpc("/api/createWorktreeSession", &create, &flags),
            late_start(),
        )? {
            Ok(created) => created,
            Err(note) => {
                starting(note);
                return Ok(());
            }
        };
        if read_only && created["readOnly"] != true {
            undo_unrestricted_thread(&created, &flags)?;
        }
        (
            agents::text(&created, "sessionId").to_string(),
            Some(agents::text(&created, "branch").to_string()),
            Some(agents::text(&created, "worktreePath").to_string()),
            agents::text(&created, "projectId").to_string(),
            created[crate::coordinators::KNOWS_WORKER_WORDS] == true,
        )
    } else {
        // A plain thread on another computer names its coordinator the same way, in the session's
        // runtime settings, which `createAgentSession` stores as given (GitHub #523).
        let coordinator_ref = agents::text(&coordinator_row, "globalRef");
        if remote_server_id.is_some() && !coordinator_ref.is_empty() {
            create["runtimeSettings"] = json!({
                crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY: coordinator_ref,
            });
        }
        // Here the link below names it; until then the create does, for the Space whose accounts
        // the thread starts on (accounts/space_pool.rs).
        if remote_server_id.is_none() && !coordinator_ref.is_empty() {
            create[crate::coordinators::COORDINATOR_THREAD_OF_PARAM] = json!(coordinator_ref);
        }
        let created = match created_or_late(
            call_gxserver_rpc("/api/createAgentSession", &create, &flags),
            late_start(),
        )? {
            Ok(created) => created,
            Err(note) => {
                starting(note);
                return Ok(());
            }
        };
        if read_only
            && created["session"]["runtimeSettings"][crate::coordinators::READ_ONLY_THREAD_KEY]
                != true
        {
            undo_unrestricted_thread(&created["session"], &flags)?;
        }
        (
            agents::text(&created["session"], "sessionId").to_string(),
            None,
            None,
            agents::text(&created["session"], "projectId").to_string(),
            created[crate::coordinators::KNOWS_WORKER_WORDS] == true,
        )
    };
    // A worker elsewhere is told to write to its coordinator only when that computer's Ghostex knows
    // the command (coordinators/worker_words.rs); from an older one its turns' ends are reported.
    let tells = on_v2 && (remote_server_id.is_none() || knows_words);
    // The project the session was created in: the one gxserver added for `--path`, or, for a
    // worktree of a project with several repos or submodules, the worktree project gxserver
    // registered for its folder (worktree_ops/multi_repo.rs `register_worktree_session_folder`).
    // Addressed by the coordinator's project instead, the session is not found and its brief is
    // never delivered.
    let project_id = if created_project.is_empty() {
        project_id
    } else {
        created_project
    };
    if session_id.is_empty() {
        return Err(CliError::Other(
            "The create response has no session id. Run ghostex coordinator status before retrying.".into(),
        ));
    }
    let explicit_links: Vec<String> = {
        let mut values = Vec::new();
        let mut i = 0;
        while i < raw_args.len() {
            if let Some(v) = raw_args[i].strip_prefix("--link=") {
                if !v.trim().is_empty() {
                    values.push(v.trim().to_string());
                }
            } else if raw_args[i] == "--link" {
                if let Some(v) = raw_args.get(i + 1) {
                    if !v.trim().is_empty() {
                        values.push(v.trim().to_string());
                    }
                    i += 1;
                }
            }
            i += 1;
        }
        values
    };
    let explicit_item = flag_text(&parsed.flags, "item");
    let explicit_from = flag_text(&parsed.flags, "from");
    let explicit_parent = flag_text(&parsed.flags, "parent");
    let explicit_target = flag_text(&parsed.flags, "target");
    let explicit_done_when = flag_text(&parsed.flags, "doneWhen");
    let no_item = parsed.flags.truthy("noItem");
    let linked = match &remote_server_id {
        Some(server_id) => {
            let mut body = json!({
                "coordinatorProjectId": coordinator["projectId"],
                "coordinatorSessionId": coordinator["sessionId"],
                "serverId": server_id,
                "projectId": project_id,
                "sessionId": session_id,
                "task": task.trim(),
                "title": title,
                // The Live page it makes, for the user's Being built list (coming_pages.rs).
                "page": flag_text(&parsed.flags, "page"),
                "pageAsk": flag_text(&parsed.flags, "pageAsk"),
            });
            body[crate::coordinators::STARTED_BY_COORDINATOR_KEY] = json!(true);
            if tells {
                body["tells"] = json!(true);
            }
            if let Some(ref item_ref) = explicit_item {
                body["item"] = json!(item_ref);
            }
            if let Some(ref from_ref) = explicit_from {
                body["from"] = json!(from_ref);
            }
            if let Some(ref parent_ref) = explicit_parent {
                body["parent"] = json!(parent_ref);
            }
            if let Some(ref target_val) = explicit_target {
                body["target"] = json!(target_val);
            }
            if let Some(ref done_when_val) = explicit_done_when {
                body["doneWhen"] = json!(done_when_val);
            }
            if !explicit_links.is_empty() {
                body["links"] = json!(explicit_links);
            }
            if no_item {
                body["noItem"] = json!(true);
            }
            if read_only {
                body["readOnly"] = json!(true);
            }
            call_gxserver_rpc("/api/linkRemoteCoordinatorThread", &body, &local_flags)?
        }
        None => {
            let mut body = json!({
                "coordinatorProjectId": coordinator["projectId"],
                "coordinatorSessionId": coordinator["sessionId"],
                "projectId": project_id,
                "sessionId": session_id,
                "task": task.trim(),
                "pendingMessage": task.trim(),
                "sendRequestId": brief_send_id,
                crate::coordinators::STARTED_BY_COORDINATOR_KEY: true,
                // The Live page it makes, for the user's Being built list (coming_pages.rs): the
                // title `--page` names, else gxserver finds it in the brief and uses `title`.
                "title": title,
                "page": flag_text(&parsed.flags, "page"),
                "pageAsk": flag_text(&parsed.flags, "pageAsk"),
            });
            if let Some(ref item_ref) = explicit_item {
                body["item"] = json!(item_ref);
            }
            if let Some(ref from_ref) = explicit_from {
                body["from"] = json!(from_ref);
            }
            if let Some(ref parent_ref) = explicit_parent {
                body["parent"] = json!(parent_ref);
            }
            if let Some(ref target_val) = explicit_target {
                body["target"] = json!(target_val);
            }
            if let Some(ref done_when_val) = explicit_done_when {
                body["doneWhen"] = json!(done_when_val);
            }
            if !explicit_links.is_empty() {
                body["links"] = json!(explicit_links);
            }
            if no_item {
                body["noItem"] = json!(true);
            }
            if read_only {
                body["readOnly"] = json!(true);
            }
            call_gxserver_rpc("/api/linkCoordinatorThread", &body, &flags)?
        }
    };
    let auto_item_ref = linked
        .get("itemRef")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // Re-wrap the brief with the assigned work item ref (`W<n>`) so the worker thread can move its
    // own ticket directly (`ghostex coordinator item now/done`).
    let message = match auto_item_ref.as_deref() {
        Some(item_ref) => {
            let tagged_task = format!("{}\n\nYour work item: {item_ref}.", task.trim_end());
            let updated_brief = build_brief(&tagged_task, tells);
            agent_message(&sender(&sender_row), &updated_brief)
        }
        None if tells != on_v2 => agent_message(&sender(&sender_row), &build_brief(&task, tells)),
        None => message,
    };
    // The new thread may read where its brief came from (a thread on this computer only: the
    // file is here).
    if remote_server_id.is_none() {
        super::hand_body_file(
            parsed.flags.string_value("bodyFile"),
            &project_id,
            &session_id,
            &flags,
        );
    }
    let reference = agents::text(&linked, "globalRef").to_string();
    // An agent start on another computer that runs past the CLI's wait goes on there: the brief
    // is queued behind it and the confirmation below says what is still open (GitHub #789).
    let mut slow_start = None;
    if !worktree {
        match call_gxserver_rpc(
            "/api/startSessionProvider",
            &json!({"globalRef": reference, "projectId": project_id, "sessionId": session_id}),
            &flags,
        ) {
            Ok(_) => {}
            Err(CliError::Timeout { message, .. }) if remote_server_id.is_some() => {
                slow_start = Some(message);
            }
            Err(error) => {
                return Err(CliError::Other(format!(
                    "Started thread {reference}, but its agent did not start: {error}. Check ghostex coordinator status; do not start another."
                )));
            }
        }
    }
    if let Some(mut selection) = model_selection {
        selection["globalRef"] = json!(reference);
        selection["projectId"] = json!(project_id);
        selection["sessionId"] = json!(session_id);
        call_gxserver_rpc("/api/selectSessionChatModel", &selection, &flags).map_err(|error| {
            CliError::Other(format!(
                "Started thread {reference}, but its model was not set ({error}), so its task was not sent. Resolve it with ghostex coordinator resolve {reference} and start it again."
            ))
        })?;
    }
    if let Some(line) = model_line {
        call_gxserver_rpc(
            "/api/queueSessionChatPrompt",
            &json!({
                "globalRef": reference, "projectId": project_id, "sessionId": session_id,
                "text": line, "startupSend": true,
            }),
            &flags,
        )
        .map_err(|error| {
            CliError::Other(format!(
                "Started thread {reference}, but its model was not set ({error}), so its task was not sent. Resolve it with ghostex coordinator resolve {reference} and start it again."
            ))
        })?;
    }
    // Just before it gets its task: a thread that fails to start is resolved, which would show the
    // card as finished, and one that has its task may report before this would. The thread is there
    // whether or not its card can be marked, so a failure is only told.
    let card_note = card.as_ref().and_then(|(page, card)| {
        call_gxserver_rpc(
            crate::visual_pages::REPORT_VISUAL_PAGE_CARD_ENDPOINT,
            &json!({"page": page, "card": card, "state": "working", "thread": reference}),
            &local_flags,
        )
        .err()
        .map(|error| format!("Its card {card} does not show it as working: {error}"))
    });
    let queued = call_gxserver_rpc(
        "/api/queueSessionChatPrompt",
        &json!({
            "globalRef": reference, "projectId": project_id, "sessionId": session_id,
            "text": message, "startupSend": true, "sendRequestId": brief_send_id,
        }),
        &flags,
    )
    .map_err(|error| {
        CliError::Other(format!(
            "Started thread {reference}, but its task was not delivered: {error}. Send it with ghostex agents send {reference} --body-file <file>; do not start another."
        ))
    })?;
    let thread =
        json!({ "globalRef": reference, "projectId": project_id, "sessionId": session_id });
    let outcome = confirm_brief_started(
        &thread,
        &task,
        queued.pointer("/prompt/id").and_then(Value::as_str),
        &flags,
    )?;
    if matches!(outcome, BriefOutcome::Started) && remote_server_id.is_none() {
        agents::confirm_coordinator_delivery(coordinator, &thread, &brief_send_id, &flags);
    }
    let (status, note) = match &outcome {
        BriefOutcome::Started => ("started", "Its transcript shows the brief: it is working on it.".to_string()),
        BriefOutcome::Pending(reason) => ("pending", format!("Its brief has not started yet: {reason}. Ghostex keeps watching and reports to you if it never arrives; do not start another thread or resend the brief.")),
    };
    let note = match slow_start.filter(|_| status == "pending") {
        Some(why) => {
            format!("{note} Its agent was still starting when the CLI stopped waiting: {why}")
        }
        None => note,
    };
    let mut result = json!({
        "ok": true,
        "status": status,
        "note": note,
        "thread": { "globalRef": reference, "projectId": project_id, "sessionId": session_id, "title": title },
    });
    if read_only {
        result["thread"]["readOnly"] = json!(true);
    }
    if chrome {
        result["thread"]["chrome"] = json!(true);
    }
    if let Some(account) = &account_receipt {
        result["account"] = account.clone();
    }
    if let Some(ref item_ref) = auto_item_ref {
        result["itemRef"] = json!(item_ref);
    }
    // The user's huge request may have gone to this one worker (coordinators/huge_prompt.rs).
    if let Some(hint) = linked.get("splitHint").and_then(Value::as_str) {
        result["splitHint"] = json!(hint);
    }
    if let Some(work) = &work_note {
        result["work"] = json!(work);
    }
    if let Some(note) = &card_note {
        result["card"] = json!(note);
    }
    if let Some(branch) = branch.filter(|branch| !branch.is_empty()) {
        result["thread"]["branch"] = json!(branch);
    }
    if let Some(path) = worktree_path.filter(|path| !path.is_empty()) {
        result["thread"]["worktreePath"] = json!(path);
    }
    if let Some(computer) =
        flag_text(&parsed.flags, "computer").filter(|_| remote_server_id.is_some())
    {
        result["thread"]["computer"] = json!(computer);
    }
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        // Older phone chat cores recognise `thread` and `sendRequestId` in the receipt.
        let mut compact = json!({"status": status, "to": reference, "title": title,
            "agentId": agent_id, "req": brief_send_id, "sendRequestId": brief_send_id,
            "thread": {"globalRef": reference, "title": title, "agentId": agent_id}});
        for key in ["readOnly", "chrome", "branch", "worktreePath", "computer"] {
            if let Some(value) = result["thread"].get(key) {
                compact[key] = value.clone();
            }
        }
        if crate::ghostex_cli::args::named_body_file(parsed.flags.string_value("bodyFile")) {
            compact["message"] = json!(task);
        }
        if status == "pending" {
            compact["note"] = json!(note);
        }
        for key in ["account", "work", "itemRef", "card", "splitHint"] {
            if let Some(value) = result.get(key) {
                compact[key] = value.clone();
            }
        }
        println!("{compact}");
    }
    Ok(())
}

/// What start-thread does about the account of a thread on `agent_row` without `--account`: reads
/// the agent's accounts fresh on the computer the thread runs on (`flags`) and picks one
/// (thread_account.rs). An agent that is not Claude or Codex, or runs on its own login, has
/// nothing to pick.
/// The coordinator's project and session ids: its row's own fields, else its `S..:P..:G..` ref.
fn coordinator_session_ids(row: &Value) -> Option<(String, String)> {
    let project = agents::text(row, "projectId");
    let session = agents::text(row, "sessionId");
    if !project.is_empty() && !session.is_empty() {
        return Some((project.to_string(), session.to_string()));
    }
    let mut parts = agents::text(row, "globalRef").split(':').skip(1);
    match (parts.next(), parts.next()) {
        (Some(project), Some(session)) if !project.is_empty() && !session.is_empty() => {
            Some((project.to_string(), session.to_string()))
        }
        _ => None,
    }
}

fn thread_account_choice(
    agent_row: &Value,
    agent_id: &str,
    project_id: &str,
    coordinator: Option<&(String, String)>,
    coordinator_ref: &str,
    flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<super::thread_account::Choice> {
    use super::thread_account::Choice;
    let icon = agents::text(agent_row, "icon");
    let provider = match icon {
        "claude" | "codex" => Some(icon),
        // Only with several accounts is there one to choose.
        "grok" | "grok-build" => (agent_row["grokAccounts"] == true).then_some("grok"),
        _ => crate::coordinators::agent_room::provider_of(agent_id)
            .filter(|p| matches!(*p, "claude" | "codex")),
    };
    let Some(provider) = provider else {
        return Ok(Choice::Nothing);
    };
    if agent_row["usesOwnLogin"] == true {
        return Ok(Choice::Nothing);
    }
    // The other computer applies its own new-session rule. Account details stay there.
    if flag_text(flags, "computer").is_some() {
        return Ok(Choice::Left {
            why: "The destination computer chooses the account for new sessions.".into(),
            rule: None,
        });
    }
    let label = match provider {
        "claude" => "Claude",
        "grok" => "Grok Build",
        _ => "Codex",
    };
    if let Some((coordinator_project, coordinator_session)) = coordinator {
        let params = json!({
            "operation": "session",
            "projectId": coordinator_project,
            "sessionId": coordinator_session,
        });
        if let Some(choice) = call_gxserver_rpc("/api/agentAccounts", &params, flags)
            .ok()
            .and_then(|reply| super::thread_account::coordinator_rigid(provider, label, &reply))
        {
            return Ok(choice);
        }
    }
    // A reading older than two minutes is read again (accounts/runtime.rs `refresh`); if that
    // fails, the last one kept.
    let mut params = json!({ "operation": "roster" });
    if !project_id.is_empty() {
        params["projectId"] = json!(project_id);
        // A thread is in its coordinator's Space, whatever project it works in.
        params[crate::coordinators::COORDINATOR_THREAD_OF_PARAM] = json!(coordinator_ref);
    }
    let roster = match call_gxserver_rpc("/api/agentAccounts", &params, flags) {
        Ok(roster) => roster,
        Err(_) => {
            params["cachedOnly"] = json!(true);
            match call_gxserver_rpc("/api/agentAccounts", &params, flags) {
                Ok(roster) => roster,
                Err(error) => {
                    return Ok(Choice::Left {
                        why: format!(
                            "the {label} accounts could not be read ({error}), so Ghostex's Account for new sessions rule decides"
                        ),
                        rule: None,
                    })
                }
            }
        }
    };
    Ok(super::thread_account::choose(
        provider,
        label,
        &roster,
        chrono::Utc::now(),
    ))
}

/// What `created_or_late` needs to hand a late create over to this computer's gxserver.
pub(crate) struct LateStart<'a> {
    pub(crate) server_id: &'a str,
    /// The computer as the user named it (`--computer`), for the note.
    pub(crate) computer: &'a str,
    /// The flags that reach this computer's gxserver.
    pub(crate) local_flags: &'a crate::ghostex_cli::args::Flags,
    /// `/relay/watchStart`'s params, without the call's `requestId`.
    pub(crate) watch: Value,
}

/// A create call's answer. `Ok(Err(note))` when a create on another computer ran past the CLI's
/// wait and this computer's gxserver took over the rest of the start: the caller answers
/// `starting` with that note and does nothing more.
///
/// CDXC:Coordinators 2026-11-28 WHY:
/// GitHub #789: `start-thread --computer` on a busy gxserver answered "did not answer
/// /api/createWorktreeSession within 15000 ms … the request may still complete" and stopped.
/// The create did complete later, but nothing linked that session to its coordinator or sent it
/// its brief, so no thread ever appeared. The CLI now leaves the rest with this computer's
/// gxserver, which is still waiting for that answer (connected_computers/relay_watch.rs
/// `/relay/watchStart`): it links the thread, starts its agent and queues its brief when the
/// create ends, and tells the coordinator if a step fails. A create that ended just as the wait
/// did comes back with its answer, and the CLI goes on as usual.
pub(crate) fn created_or_late(
    answer: CliResult<Value>,
    late: Option<LateStart<'_>>,
) -> CliResult<Result<Value, String>> {
    let (message, request_id, created, late) = match (answer, late) {
        (
            Err(CliError::Timeout {
                message,
                request_id: Some(request_id),
                created,
            }),
            Some(late),
        ) => (message, request_id, created, late),
        (answer, _) => return answer.map(Ok),
    };
    if let Some(created) = created {
        return Ok(Ok(created));
    }
    let computer = if late.computer.is_empty() {
        late.server_id
    } else {
        late.computer
    };
    let mut watch = late.watch;
    watch["requestId"] = json!(request_id);
    let rest = if watch["link"] == true {
        "the link to you, the agent and its task"
    } else {
        "the agent and its task"
    };
    let handed_over = crate::ghostex_cli::rpc::resolve_local_gxserver_target().and_then(|local| {
        let mut target = crate::ghostex_cli::computers::relay_target(&local, late.server_id);
        // A request to this computer's gxserver itself, not one it passes on.
        target.kind = "local".to_string();
        crate::ghostex_cli::rpc::request_gxserver_rpc(
            &target,
            "/watchStart",
            &watch,
            late.local_flags,
        )
    });
    match handed_over {
        Ok(_) => Ok(Err(format!(
            "Still starting on {computer}. {message} Ghostex keeps waiting here: when {computer} answers it finishes the start ({rest}) and sends you a message with the new session's ref, or what failed. Until then, check with `ghostex coordinator status` or `ghostex sessions --computer {computer}`; do not start another."
        ))),
        Err(error) => Err(CliError::Other(format!(
            "{message} Ghostex could not keep watching this start ({error}), so a session it still creates on {computer} has no brief and no link to you. Check `ghostex sessions --computer {computer}` before starting another."
        ))),
    }
}

/// A `--read-only` thread whose gxserver did not say it started read-only (another computer on a
/// Ghostex from before read-only threads ignores the request): its session is ended and removed
/// before it gets the brief, and start-thread fails instead of handing work to an agent with full
/// rights.
fn undo_unrestricted_thread(
    created: &Value,
    flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<()> {
    let session = json!({
        "projectId": agents::text(created, "projectId"),
        "sessionId": agents::text(created, "sessionId"),
    });
    let _ = call_gxserver_rpc("/api/killSession", &session, flags);
    let _ = call_gxserver_rpc("/api/removeSession", &session, flags);
    Err(CliError::Other(
        "Not started: that computer's Ghostex is older than read-only threads, so its agent would have had full rights. Its session was removed and no brief was sent. Update Ghostex there, or start the thread without --read-only.".into(),
    ))
}

pub(super) fn link(parsed: &ParsedArgs) -> CliResult<()> {
    let reference = parsed.rest.first().cloned().ok_or_else(|| {
        CliError::Other("Usage: ghostex coordinator link <session-ref> [--task <text>]".into())
    })?;
    let (coordinator, coordinator_flags) = target_coordinator(parsed)?;
    if let Some(remote) = remote_ref(&reference, false) {
        let result = call_gxserver_rpc(
            "/api/linkRemoteCoordinatorThread",
            &json!({
                "coordinatorProjectId": coordinator["projectId"],
                "coordinatorSessionId": coordinator["sessionId"],
                "serverId": remote.server_id, "projectId": remote.project_id, "sessionId": remote.session_id,
                "task": flag_text(&parsed.flags, "task").unwrap_or_default(),
            }),
            &coordinator_flags,
        )?;
        if parsed.flags.truthy("json") {
            print_json(&result);
        } else {
            println!(
                "Linked {reference} (on another computer) as a thread of {}.",
                agents::text(&coordinator, "title")
            );
        }
        return Ok(());
    }
    let (thread, flags) = resolve_session(&reference, &server_flags(&parsed.flags))?;
    let result = call_gxserver_rpc(
        "/api/linkCoordinatorThread",
        &json!({
            "coordinatorProjectId": coordinator["projectId"],
            "coordinatorSessionId": coordinator["sessionId"],
            "projectId": thread["projectId"],
            "sessionId": thread["sessionId"],
            "task": flag_text(&parsed.flags, "task").unwrap_or_default(),
        }),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        println!(
            "Linked {} as a thread of {}.",
            agents::text(&thread, "globalRef"),
            agents::text(&coordinator, "title")
        );
    }
    Ok(())
}

/// `unlink` takes one of the orchestrator's threads out of its tree: gxserver deletes the thread
/// record and the session becomes an ordinary one in its project, left running as it is
/// (server/src/coordinators/endpoint.rs).
///
/// CDXC:Coordinators 2026-10-15 DECISION:
/// User: "a new thread ... that i just chat to about this ... maybe could be a thread not actually under you but separate in the sidebar, better." An orchestrator can start a session that is not its thread (`ghostex agents create --standalone`) and detach one that is (`unlink`), so a session the user chats to directly neither nests under the orchestrator nor sends it turn-end reports.
pub(super) fn unlink(parsed: &ParsedArgs) -> CliResult<()> {
    let [reference] = parsed.rest.as_slice() else {
        return Err(CliError::Other(
            "Usage: ghostex coordinator unlink <thread-ref> [--coordinator <ref>] [--json]".into(),
        ));
    };
    let (coordinator, _) = target_coordinator(parsed)?;
    if let Some(remote) = remote_ref(reference, true) {
        let result = update_remote_thread(
            &remote.server_id,
            &remote.project_id,
            &remote.session_id,
            "unlink",
            false,
        )?;
        if parsed.flags.truthy("json") {
            print_json(&result);
        } else {
            println!("{reference} is no longer a thread of {}; its session keeps running on its computer.", agents::text(&coordinator, "title"));
        }
        return Ok(());
    }
    let (thread, flags) = resolve_thread_session(reference, &server_flags(&parsed.flags))?;
    let global_ref = agents::text(&thread, "globalRef").to_string();
    let result = call_gxserver_rpc(
        "/api/unlinkCoordinatorThread",
        &json!({
            "coordinatorProjectId": coordinator["projectId"],
            "coordinatorSessionId": coordinator["sessionId"],
            "projectId": thread["projectId"],
            "sessionId": thread["sessionId"],
        }),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        println!(
            "Unlinked {global_ref}: it is a standalone session now, no longer a thread of {}. Its session was left as it is.",
            agents::text(&coordinator, "title")
        );
    }
    Ok(())
}

/// The running threads of a coordinator on another computer that closing it there would stop,
/// asked of that computer (GitHub #1554). One that runs an older Ghostex without the call is read
/// from its coordinator list instead, which counts them without names; one that answers neither
/// is closed as before.
fn remote_running_threads(
    remote: &RemoteRef,
    flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<Vec<Value>> {
    let ids = json!({ "projectId": remote.project_id, "sessionId": remote.session_id });
    if let Ok(result) = call_gxserver_rpc("/api/readCoordinatorRunningThreads", &ids, flags) {
        return Ok(result["threads"].as_array().cloned().unwrap_or_default());
    }
    let Ok(listed) = call_gxserver_rpc("/api/listCoordinators", &json!({}), flags) else {
        return Ok(Vec::new());
    };
    let Some(row) = listed["coordinators"].as_array().and_then(|rows| {
        rows.iter().find(|row| {
            row["projectId"].as_str() == Some(remote.project_id.as_str())
                && row["sessionId"].as_str() == Some(remote.session_id.as_str())
        })
    }) else {
        return Ok(Vec::new());
    };
    let count = ["working", "waiting"]
        .iter()
        .map(|state| row["threadCounts"][state].as_u64().unwrap_or(0))
        .sum::<u64>();
    Ok((0..count)
        .map(|_| json!({ "globalRef": "", "state": "working" }))
        .collect())
}

/// ", and stopped 2 running threads: …" after a forced resolve, nothing otherwise.
fn stopped_threads_suffix(stopped: &[Value]) -> String {
    if stopped.is_empty() {
        return String::new();
    }
    format!(
        ", and stopped {} running: {}",
        crate::coordinators::running_threads_count(stopped.len()),
        crate::coordinators::running_threads_names(stopped)
    )
}

/// `resolve` marks a thread done and closes its session (`--keep-open` only marks it done);
/// `reopen` resumes a closed thread's session, then puts it back in its coordinator's tree.
pub(super) fn set_resolved(parsed: &ParsedArgs, resolved: bool) -> CliResult<()> {
    let verb = if resolved { "resolve" } else { "reopen" };
    let reference = parsed.rest.first().cloned().ok_or_else(|| {
        CliError::Other(format!("Usage: ghostex coordinator {verb} <thread-ref>"))
    })?;
    let force = parsed.flags.truthy("force");
    if let Some(remote) = remote_ref(&reference, true) {
        let close_session = resolved && !parsed.flags.truthy("keepOpen");
        // Its computer closes the session itself, so ask it first which threads that would stop.
        let stopped_threads = match (&remote.flags, close_session) {
            (Some(flags), true) => {
                let running = remote_running_threads(&remote, flags)?;
                if !running.is_empty() && !force {
                    return Err(CliError::Other(format!(
                        "{reference} is a coordinator with {} running: {}. It was not marked done and its session was not closed, because closing it stops them. Wait for them, pass --keep-open to only mark it done, or --force to stop them too.",
                        crate::coordinators::running_threads_count(running.len()),
                        crate::coordinators::running_threads_names(&running)
                    )));
                }
                running
            }
            _ => Vec::new(),
        };
        let result = update_remote_thread(
            &remote.server_id,
            &remote.project_id,
            &remote.session_id,
            if resolved { "resolve" } else { "reopen" },
            resolved && !close_session,
        )?;
        let mut session = json!({ "projectId": remote.project_id, "sessionId": remote.session_id });
        if close_session {
            if let Some(map) = session.as_object_mut() {
                crate::ghostex_cli::wait::insert_close_source(
                    map,
                    &parsed.flags,
                    "cli.coordinatorResolve",
                );
            }
        }
        // Its own computer closes or wakes the session, as for a thread here; while it is away
        // only the link here changes.
        let session_result = match (&remote.flags, close_session, resolved) {
            (None, true, _) | (None, _, false) => Err(CliError::Other("away".into())),
            (Some(flags), true, _) => {
                call_gxserver_rpc("/api/killSession", &session, flags).map(|_| ())
            }
            (Some(flags), false, false) => {
                call_gxserver_rpc("/api/wakeSession", &session, flags).map(|_| ())
            }
            _ => Ok(()),
        };
        let away = remote.flags.is_none();
        if parsed.flags.truthy("json") {
            let mut result = result;
            result["computerConnected"] = json!(!away);
            if session_result.is_ok() {
                result["stoppedThreads"] = json!(stopped_threads);
            }
            print_json(&result);
        } else {
            match (resolved, close_session, away, &session_result) {
                (true, true, true, _) | (false, _, true, _) => println!(
                    "{} {reference} here. Its computer isn't connected (or its Agent access is off), so its session there was left as it is.",
                    if resolved { "Marked done" } else { "Reopened" }
                ),
                (true, true, false, Ok(())) => println!(
                    "Marked {reference} done and closed its session on its computer{}.",
                    stopped_threads_suffix(&stopped_threads)
                ),
                (true, true, false, Err(error)) => println!(
                    "Marked {reference} done; its session on its computer did not close: {error}"
                ),
                (true, false, _, _) => {
                    println!("Marked {reference} done; its session stays open on its computer.")
                }
                (false, _, false, _) => println!("Reopened {reference}."),
            }
        }
        return Ok(());
    }
    let (thread, flags) = resolve_thread_session(&reference, &server_flags(&parsed.flags))?;
    let global_ref = agents::text(&thread, "globalRef").to_string();
    let close_session = resolved && !parsed.flags.truthy("keepOpen");
    // gxserver wakes a thread it reopens and closes one it marks done
    // (server/src/server/coordinator_resolve.rs), the same for every client.
    let mut resolve_params = json!({
        "projectId": thread["projectId"],
        "sessionId": thread["sessionId"],
        "resolved": resolved,
        "keepOpen": !close_session,
        "force": force,
    });
    if let Some(caller) = std::env::var("GHOSTEX_GLOBAL_SESSION_REF")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        resolve_params[crate::session_close_log::CLOSED_BY_PARAM] = json!(caller);
    }
    let result = call_gxserver_rpc("/api/resolveCoordinatorThread", &resolve_params, &flags)
        .map_err(|error| match (resolved, &error) {
            (true, CliError::Rpc { response, .. })
                if response.get("error").and_then(Value::as_str) == Some("sessionNotClosed") =>
            {
                CliError::Other(format!(
                    "{error} Close it with ghostex agents close {global_ref}."
                ))
            }
            (true, CliError::Rpc { response, .. })
                if response.get("error").and_then(Value::as_str)
                    == Some("coordinatorThreadsRunning") =>
            {
                let message = response
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("It is a coordinator with running threads.");
                CliError::Other(format!("{global_ref} was not marked done. {message}"))
            }
            (true, _) => error,
            (false, _) => CliError::Other(format!("Could not reopen {global_ref}: {error}")),
        })?;
    let resumed = result["sessionResumed"].as_bool() == Some(true);
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if close_session {
        let stopped = result["stoppedThreads"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        println!(
            "Marked {global_ref} done and closed its session{}. `ghostex coordinator reopen {global_ref}` or a message resumes the same conversation.",
            stopped_threads_suffix(&stopped)
        );
    } else if resolved {
        println!("Marked {global_ref} done; its session stays open under its coordinator.");
    } else if result["sessionResuming"].as_bool() == Some(true) {
        println!("Reopened {global_ref}; its session is still starting and resumes on its own.");
    } else if resumed {
        println!("Reopened {global_ref} and resumed its session.");
    } else {
        println!("Reopened {global_ref}.");
    }
    Ok(())
}

/// `rename` gives one of the orchestrator's threads a new title through gxserver, which refuses
/// a thread the user renamed themselves (server/src/coordinators/rename.rs).
pub(super) fn rename(parsed: &ParsedArgs) -> CliResult<()> {
    let [reference, title] = parsed.rest.as_slice() else {
        return Err(CliError::Other(
            "Usage: ghostex coordinator rename <thread-ref> \"<title>\" [--coordinator <ref>] [--json]"
                .into(),
        ));
    };
    let (coordinator, _) = target_coordinator(parsed)?;
    let (thread, flags) = resolve_thread_session(reference, &server_flags(&parsed.flags))?;
    let global_ref = agents::text(&thread, "globalRef").to_string();
    let result = call_gxserver_rpc(
        "/api/renameCoordinatorThread",
        &json!({
            "coordinatorProjectId": coordinator["projectId"],
            "coordinatorSessionId": coordinator["sessionId"],
            "projectId": thread["projectId"],
            "sessionId": thread["sessionId"],
            "title": title,
        }),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if result["changed"] == json!(true) {
        println!(
            "Renamed {global_ref} from \"{}\" to \"{}\".",
            agents::text(&result, "previousTitle"),
            agents::text(&result, "title")
        );
    } else {
        println!("{global_ref} is already called \"{title}\".");
    }
    Ok(())
}

/// `stays` keeps one of the coordinator's threads on this computer when the user moves the
/// coordinator to another one with its workers (server/src/coordinators/stays_here.rs).
pub(super) fn stays(parsed: &ParsedArgs) -> CliResult<()> {
    let [reference] = parsed.rest.as_slice() else {
        return Err(CliError::Other(
            "Usage: ghostex coordinator stays <thread-ref> [--off] [--coordinator <ref>] [--json]\n\
             The thread stays on this computer when you move to another one with your workers."
                .into(),
        ));
    };
    let stays = !parsed.flags.truthy("off");
    let (coordinator, _) = target_coordinator(parsed)?;
    let (thread, flags) = resolve_thread_session(reference, &server_flags(&parsed.flags))?;
    let global_ref = agents::text(&thread, "globalRef").to_string();
    let result = call_gxserver_rpc(
        "/api/keepCoordinatorThreadHere",
        &json!({
            "coordinatorProjectId": coordinator["projectId"],
            "coordinatorSessionId": coordinator["sessionId"],
            "projectId": thread["projectId"],
            "sessionId": thread["sessionId"],
            "stays": stays,
        }),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if stays {
        println!("{global_ref} stays on this computer when you move to another one.");
    } else {
        println!("{global_ref} may move with you to another computer.");
    }
    Ok(())
}

/// `rename-self` is a thread renaming its own session when its orchestrator starts it on a task
/// its title does not describe; gxserver refuses it when the user renamed the thread
/// (server/src/coordinators/rename.rs).
pub(super) fn rename_self(parsed: &ParsedArgs) -> CliResult<()> {
    let [title] = parsed.rest.as_slice() else {
        return Err(CliError::Other(
            "Usage: ghostex coordinator rename-self \"<title>\" [--json]".into(),
        ));
    };
    let caller = agents::caller()?;
    let global_ref = agents::text(&caller, "globalRef").to_string();
    let flags = agents::inventory_flags(&server_flags(&parsed.flags), &global_ref)?;
    let result = call_gxserver_rpc(
        "/api/renameCoordinatorThread",
        &json!({
            "projectId": caller["projectId"],
            "sessionId": caller["sessionId"],
            "selfRename": true,
            "title": title,
        }),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if result["changed"] == json!(true) {
        println!(
            "Renamed this thread from \"{}\" to \"{}\".",
            agents::text(&result, "previousTitle"),
            agents::text(&result, "title")
        );
    } else {
        println!("This thread is already called \"{title}\".");
    }
    Ok(())
}

/// `note` is a thread sending its coordinator a short push/progress note right after a push
/// (`server/src/server/coordinator_runtime/thread_note_http.rs` `/api/sendCoordinatorThreadNote`).
pub(super) fn send_note(parsed: &ParsedArgs) -> CliResult<()> {
    let note = parsed.rest.join(" ");
    let note = note.trim();
    if note.is_empty() {
        return Err(CliError::Other(
            "Usage: ghostex coordinator note \"<commit> <one line>\" [--wake] [--json]".into(),
        ));
    }
    let caller = agents::caller()?;
    let global_ref = agents::text(&caller, "globalRef").to_string();
    let flags = agents::inventory_flags(&server_flags(&parsed.flags), &global_ref)?;
    let wake = parsed.flags.truthy("wake");
    let mut body = json!({
        "projectId": caller["projectId"],
        "sessionId": caller["sessionId"],
        "note": note,
    });
    if wake {
        body["wake"] = json!(true);
    }
    let result = call_gxserver_rpc("/api/sendCoordinatorThreadNote", &body, &flags)?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if result.get("silent").and_then(Value::as_bool) == Some(true) {
        println!(
            "Recorded note silently (updated In progress; coordinator will see it in digest): {}",
            agents::text(&result, "note")
        );
    } else if result.get("queued").and_then(Value::as_bool) == Some(true) {
        println!(
            "Queued for the coordinator (it is busy): {}",
            agents::text(&result, "note")
        );
    } else {
        println!(
            "Sent note to coordinator: {}",
            agents::text(&result, "note")
        );
    }
    Ok(())
}

/// `tell` is a worker's own message to its coordinator (coordinators/worker_words.rs).
pub(super) fn tell(parsed: &ParsedArgs) -> CliResult<()> {
    use crate::coordinators::WordKind;
    const USAGE: &str = "Usage: ghostex coordinator tell question|stuck|start|waiting|done \"<one or two sentences>\" [--for <30m|2h>] [--json]";
    let usage = || CliError::Other(USAGE.into());
    let (kind, words) = parsed.rest.split_first().ok_or_else(usage)?;
    let kind = WordKind::parse(kind).ok_or_else(usage)?;
    let text = words.join(" ");
    let text = text.trim();
    if text.is_empty() {
        return Err(usage());
    }
    let wait_ms = match flag_text(&parsed.flags, "for") {
        None => None,
        Some(_) if kind != WordKind::Waiting => {
            return Err(CliError::Other("--for goes with `tell waiting`.".into()))
        }
        Some(time) => Some(wait_length_ms(&time).ok_or_else(|| {
            CliError::Other("--for takes minutes or hours, such as 30m or 2h (12h at most).".into())
        })?),
    };
    let caller = agents::caller()?;
    let global_ref = agents::text(&caller, "globalRef").to_string();
    let flags = agents::inventory_flags(&server_flags(&parsed.flags), &global_ref)?;
    let mut body = json!({
        "projectId": caller["projectId"],
        "sessionId": caller["sessionId"],
        "note": text,
        "kind": kind.as_str(),
    });
    if kind.wakes() {
        body["wake"] = json!(true);
    }
    if let Some(wait_ms) = wait_ms {
        body["waitMs"] = json!(wait_ms);
    }
    let result = call_gxserver_rpc("/api/sendCoordinatorThreadNote", &body, &flags)?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if kind == WordKind::Waiting {
        println!("Noted under In progress. Nobody is woken; end your turn and carry on when it is there.");
    } else if result.get("waitsForComputer").and_then(Value::as_bool) == Some(true) {
        println!("Your coordinator can't take it right now. Ghostex keeps it for a day and sends it as soon as it can. End your turn; the answer comes to you as a message.");
    } else if result.get("queued").and_then(Value::as_bool) == Some(true) {
        println!("Your coordinator is busy and gets it right after. End your turn; the answer comes to you as a message.");
    } else {
        println!("Sent to your coordinator. End your turn if you need the answer to go on; it comes to you as a message.");
    }
    Ok(())
}

fn wait_length_ms(time: &str) -> Option<i64> {
    let time = time.trim();
    let minutes = match time.strip_suffix('h') {
        Some(hours) => hours.parse::<i64>().ok()?.checked_mul(60)?,
        None => time.strip_suffix('m')?.parse::<i64>().ok()?,
    };
    (minutes > 0)
        .then(|| minutes.checked_mul(60_000))
        .flatten()
        .filter(|ms| *ms <= crate::coordinators::MAX_WAIT_MS)
}

/// A read-only preview and a real launch must resolve the same manual overrides and shared picks.
pub(super) fn thread_pick(
    launch: &super::control::Launch,
    view: &Value,
    local_flags: &crate::ghostex_cli::args::Flags,
    target_flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<(Value, String)> {
    let parsed = &launch.parsed;
    let coordinator = &view["coordinator"];
    let work_pick =
        super::work_pick::resolve(parsed, view, local_flags, target_flags, &launch.pick)?;
    let given = |name: &str| flag_text(&parsed.flags, name);
    let agent_id = given("agent")
        .or_else(|| work_pick.as_ref().map(|pick| pick.agent.clone()))
        .unwrap_or_else(|| agents::text(coordinator, "agentId").to_string());
    let mut create = json!({"agentId":agent_id});
    // The pick's model and effort, unless the coordinator named another agent or its own.
    let picked = work_pick.as_ref().filter(|pick| pick.agent == agent_id);
    if let Some(model) = given("model")
        .or_else(|| picked.map(|pick| pick.model.clone()))
        .filter(|model| !model.is_empty())
    {
        create["agentModel"] = json!(model);
    }
    if let Some(effort) = given("effort")
        .or_else(|| {
            picked
                .filter(|pick| create["agentModel"] == pick.model)
                .map(|pick| pick.effort.clone())
        })
        .filter(|effort| !effort.is_empty())
    {
        create["agentEffort"] = json!(effort);
    }
    // What the thread may go on with once this has no room (coordinators/thread_models.rs).
    let mut models = if launch.named {
        json!({ "exact": if launch.named_model { "model" } else { "agent" } })
    } else {
        picked.map_or_else(|| json!({}), |pick| pick.models.clone())
    };
    models["now"] = json!({ "agent": agent_id, "model": create["agentModel"] });
    create[crate::coordinators::THREAD_MODELS_KEY] = models;
    Ok((
        create,
        picked
            .map(|p| p.note.clone())
            .unwrap_or_else(|| "Thread pick".into()),
    ))
}
