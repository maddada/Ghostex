use serde_json::{json, Value};

use super::{
    acknowledge_threads, board, handoff, import, item, playbook, setup, sleep_threads,
    status as status_parts, threads, upgrade, usage_room,
};
use crate::coordinators::{
    coordinator_launcher_family as agent_family,
    default_coordinator_launcher as default_coordinator_agent,
};
use crate::ghostex_cli::{
    agents,
    args::{parse_args, Flags, ParsedArgs},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
    selector, sessions,
};

/// CDXC:Coordinators 2026-10-28 DECISION:
/// User: "alias orchestrator to coordinator here. make coordinator the real one" (after "rename Orchestrator to Coordinator instead everywhere in the app"). `ghostex coordinator` (and `--coordinator <ref>`) is the documented name: help, usage, errors, briefs and skills say it. `ghostex orchestrator` and `--orchestrator` still run exactly the same code, because running agents, saved briefs and playbook copies use them. Internal names (JSON fields, routes, settings keys, saved data) keep whichever name they had. Supersedes the 2026-10-10 rename to Orchestrator.
/// CDXC:Coordinators 2026-09-30 WHY:
/// One verb family for everything a coordinator (or a user steering one) does, so the coordinator's playbook can name exact commands and `ghostex coordinator --help` is the one page to read. Messaging and reading threads stay on the existing `ghostex agents send` and `read-session-chat`, which already carry the sender header and reply reference.
pub(crate) fn run(args: &[String]) -> CliResult<()> {
    let wants_all_help = args.iter().any(|arg| arg == "--all");
    // Let `item page --help` / `-h` / `help` reach `item_page::run_item_page`'s dedicated `PAGE_HELP`.
    let is_item_page_help = !wants_all_help
        && matches!(args.first().map(String::as_str), Some("item" | "items"))
        && args.get(1).map(String::as_str) == Some("page")
        && (args.iter().any(|arg| arg == "-h" || arg == "--help")
            || args.get(2).map(String::as_str) == Some("help"));
    let wants_help = !is_item_page_help
        && (args.is_empty()
            || args
                .iter()
                .any(|arg| arg == "-h" || arg == "--help" || arg == "help"));
    if wants_help {
        let full = include_str!("help.txt");
        if wants_all_help {
            print!("{full}");
        } else if let Some((idx, raw_command)) = args.iter().enumerate().find(|(_, arg)| {
            !matches!(arg.as_str(), "help" | "-h" | "--help") && !arg.starts_with('-')
        }) {
            let command = match raw_command.as_str() {
                "items" => "item",
                "pages" => "page",
                other => other,
            };
            let sub = args
                .get(idx + 1)
                .map(String::as_str)
                .filter(|arg| !matches!(*arg, "help" | "-h" | "--help") && !arg.starts_with('-'));
            let lines = sub
                .map(|sub| usage_lines(full, &format!("  ghostex coordinator {command} {sub}")))
                .filter(|lines| !lines.is_empty())
                .unwrap_or_else(|| usage_lines(full, &format!("  ghostex coordinator {command}")));
            for line in lines {
                println!("{line}");
            }
            if command == "remember" {
                println!(
                    "\nSave only rules specific to this project or this user. A rule that should apply to every v2 coordinator is a product fix: hand it to a thread to update the playbook instead of saving it in memory."
                );
            }
            println!("\nFull reference: ghostex coordinator --help --all.");
        } else {
            println!("ghostex coordinator: manage a coordinator and its threads.\n  create | promote | upgrade | handoff | make-main | options | list | status | inbox | answer | suggest | start-thread\n  link | unlink | rename | rename-self | stays | note | tell | resolve | reopen | import | withdraw\n  item | board | page | rule | remember | forget | set-goal | set-instructions\n  guide | playbook | set-playbook | next-tag | setup | panel\n  <verb> --help shows its usage; --help --all shows the full reference.");
        }
        return Ok(());
    }
    let command = args[0].as_str();
    let rest = &args[1..];
    if !matches!(
        command,
        "list"
            | "create"
            | "promote"
            | "make-main"
            | "status"
            | "thread"
            | "start-thread"
            | "upgrade"
            | "handoff"
            | "panel"
    ) && !(command == "setup" && rest.first().is_some_and(|verb| verb == "kind"))
    {
        crate::ghostex_cli::computers::refuse_other_computer(
            rest,
            &format!("ghostex coordinator {command}"),
        )?;
    } else if command != "panel" {
        // Ensure a bare `--computer` without a value never falls back to this computer.
        crate::ghostex_cli::computers::explicit_computer_arg(rest)?;
    }
    let parsed = parse_args(rest);
    match command {
        "guide" => playbook::guide(&parsed),
        "create" => create(&parsed),
        "promote" => promote(&parsed),
        "make-main" => make_main(&parsed),
        "options" => options(&parsed),
        "list" => list(rest, &parsed),
        "status" => status(&parsed),
        "inbox" => inbox(&parsed),
        "answer" => answer(&parsed),
        "suggest" => suggest(&parsed),
        "thread" => status_parts::thread_brief(&parsed, parsed.rest.first().map(String::as_str)),
        "next-tag" => next_tag(&parsed),
        "progress" => super::progress_page::run(&parsed),
        "start-thread" => threads::start_thread(rest, &parsed),
        "link" => threads::link(&parsed),
        "unlink" => threads::unlink(&parsed),
        "rename" => threads::rename(&parsed),
        "rename-self" => threads::rename_self(&parsed),
        "stays" => threads::stays(&parsed),
        "note" => threads::send_note(&parsed),
        "tell" => threads::tell(&parsed),
        "resolve" | "reopen" => threads::set_resolved(&parsed, command == "resolve"),
        "import" => import::run(&parsed),
        "handoff" => handoff::run(&parsed),
        "upgrade" => upgrade::run(&parsed),
        "withdraw" => withdraw(&parsed),
        "sleep-inactive-threads" => sleep_threads::sleep_inactive_threads(&parsed),
        "acknowledge-threads" => acknowledge_threads::acknowledge_threads(&parsed),
        "item" | "items" => item::item(rest, &parsed),
        "board" => board::board(&parsed),
        "page" | "pages" => super::coming_pages::page(&parsed),
        "remember" | "forget" | "set-goal" | "set-instructions" => update(command, &parsed),
        "edit" => edit(&parsed),
        "playbook" => playbook::show(&parsed),
        "set-playbook" => playbook::set(&parsed),
        "panel" => super::control::panel(rest, &parsed),
        "rule" | "rules" => super::control::rule(&parsed),
        "setup" => setup::setup(rest),
        other => Err(CliError::Other(format!(
            "Unknown coordinator command: {other}. See ghostex coordinator --help."
        ))),
    }
}

fn usage_lines<'a>(full: &'a str, prefix: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut copying = false;
    for line in full.lines().skip_while(|line| *line != "USAGE").skip(1) {
        if !line.starts_with(' ') && !line.is_empty() {
            break;
        }
        if line.starts_with("  ghostex ") {
            copying = line.starts_with(prefix)
                && line[prefix.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| c.is_whitespace());
        }
        if copying && !line.is_empty() {
            out.push(line);
        }
    }
    out
}

pub(super) fn flag_text(flags: &Flags, key: &str) -> Option<String> {
    flags
        .string_value(key)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// `--body-file <path|->` or the `text_key` flag's text.
///
/// CDXC:Coordinators 2026-11-19 WHY: an empty `-` is refused, not passed on: `set-instructions
/// --body-file -` with a forgotten heredoc (or `--set-overrides`) would otherwise save nothing over
/// the coordinator's instructions or the project's overrides.
/// `unchanged` says in the refusal what did not happen ("nothing was changed").
pub(super) fn text_or_file(
    parsed: &ParsedArgs,
    text_key: &str,
    unchanged: &str,
) -> CliResult<Option<String>> {
    if let Some(path) = flag_text(&parsed.flags, "bodyFile") {
        let text =
            crate::ghostex_cli::args::read_body_file(&path, "text").map_err(CliError::Other)?;
        if path == "-" && text.trim().is_empty() {
            return Err(CliError::Other(format!(
                "--body-file - got no text on standard input, so {unchanged}. Put the text in a heredoc (<<'EOF' ... EOF) or a file."
            )));
        }
        return Ok(Some(text));
    }
    Ok(flag_text(&parsed.flags, text_key))
}

/// The session a `--coordinator <ref>` (or `--thread` style positional) names, from the list.
pub(super) fn resolve_session(reference: &str, flags: &Flags) -> CliResult<(Value, Flags)> {
    let flags = agents::inventory_flags(flags, reference)?;
    if let Some(row) = selector::find_open_by_global_ref(reference, &flags) {
        return Ok((row, flags));
    }
    let rows = sessions::fetch_session_list(&flags, false)?;
    let row = selector::resolve_one_listed_session(reference, &rows, &flags)?;
    Ok((row, flags))
}

/// A thread by reference, closed sessions included, for `resolve` and `reopen`.
pub(super) fn resolve_thread_session(reference: &str, flags: &Flags) -> CliResult<(Value, Flags)> {
    let flags = agents::inventory_flags(flags, reference)?;
    let row = selector::resolve_live_or_closed_session(reference, &flags)?;
    Ok((row, flags))
}

/// The coordinator a command acts on: `--coordinator <ref>` (or the alias `--orchestrator <ref>`),
/// else the calling session.
pub(crate) fn target_coordinator(parsed: &ParsedArgs) -> CliResult<(Value, Flags)> {
    let base = server_flags(&parsed.flags);
    // `--session` is `ghostex work`'s name for it: work items are any session's (work.rs).
    match flag_text(&parsed.flags, "coordinator")
        .or_else(|| flag_text(&parsed.flags, "orchestrator"))
        .or_else(|| flag_text(&parsed.flags, "session"))
    {
        Some(reference) => resolve_session(&reference, &base),
        None => {
            let caller = agents::caller().map_err(|error| match error {
                CliError::Connection(_) => error,
                error => CliError::Other(format!(
                    "{error} Outside an agent session, pass --session <ref> (or --coordinator <ref>)."
                )),
            })?;
            let flags = agents::inventory_flags(&base, agents::text(&caller, "globalRef"))?;
            Ok((caller, flags))
        }
    }
}

/// Only the flags the RPC layer reads (the server choice); command flags stay out of it.
pub(super) fn server_flags(flags: &Flags) -> Flags {
    let mut result = Flags::default();
    if let Some(server) = flags.string_value("server") {
        result.insert_text("server", server);
    }
    result
}

pub(super) fn read_view(session: &Value, flags: &Flags) -> CliResult<Value> {
    read_view_with_options(session, flags, false, false)
}

pub(super) fn read_view_with_options(
    session: &Value,
    flags: &Flags,
    include_resolved: bool,
    first_reply: bool,
) -> CliResult<Value> {
    let mut params = json!({
        "projectId": session["projectId"],
        "sessionId": session["sessionId"],
    });
    if include_resolved {
        params["includeResolved"] = json!(true);
    }
    if first_reply {
        params["firstReply"] = json!(true);
    }
    call_gxserver_rpc("/api/readCoordinator", &params, flags)
}

fn create(parsed: &ParsedArgs) -> CliResult<()> {
    let result = create_coordinator(parsed)?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        let reference = agents::text(&result, "globalRef");
        println!(
            "Created coordinator \"{}\" ({reference}).",
            agents::text(&result, "title")
        );
        if agents::text(&result, "firstMessage") == "waiting" {
            println!("Its first message waits in its agent's input box: change the model and effort there if you like, then press Start on the card in its chat (or Enter in its terminal). A message you send it starts it too.");
        }
        println!("Talk to it in Ghostex, or send it work with: ghostex agents send {reference} \"<request>\"");
    }
    Ok(())
}

/// Creates a coordinator (`create`, and `agents send --main-coordinator --if-none create` when the
/// project has none) and answers what `create --json` prints. `--computer <name>` creates it on
/// that connected computer.
pub(crate) fn create_coordinator(parsed: &ParsedArgs) -> CliResult<Value> {
    create_coordinator_from(parsed, None)
}

/// `create_coordinator`, with `via` when its task is the user's own message sent with `agents send
/// --as-user` (gxserver labels it "Sent via Grok Bot" or "Sent from the terminal" only from the
/// token file; session_chat_send/sender_mark.rs `label_coordinator_first_request`).
pub(crate) fn create_coordinator_from(parsed: &ParsedArgs, via: Option<&str>) -> CliResult<Value> {
    let mut base = server_flags(&parsed.flags);
    if let Some(computer) = flag_text(&parsed.flags, "computer") {
        base.insert_text("computer", &computer);
    }
    let caller = agents::caller().ok();
    // `--path <folder>`: gxserver adds the folder as a project and creates the coordinator there
    // (gbots/project.rs `add_create_project_path`).
    let folder = flag_text(&parsed.flags, "path")
        .filter(|_| flag_text(&parsed.flags, "projectId").is_none());
    let project_id = match flag_text(&parsed.flags, "projectId") {
        Some(project_id) => project_id,
        None if folder.is_some() => String::new(),
        None => caller
            .as_ref()
            .map(|caller| agents::text(caller, "projectId").to_string())
            .filter(|project| !project.is_empty())
            .ok_or_else(|| {
                CliError::Other(
                    "Pass --project-id <id> (ghostex sessions --json lists project ids).".into(),
                )
            })?,
    };
    let flags = match (flag_text(&parsed.flags, "projectId"), caller.as_ref()) {
        (None, Some(caller)) => agents::inventory_flags(&base, agents::text(caller, "globalRef"))?,
        _ => base,
    };
    let hud = call_gxserver_rpc("/api/readSidebarHud", &json!({}), &flags)?;
    let mut agent_rows = hud["agents"].as_array().cloned().unwrap_or_default();
    let agent_id = match flag_text(&parsed.flags, "agent") {
        Some(agent) => {
            let row = agents::require_launchable_agent(
                &agent,
                parsed.flags.truthy("allowHidden"),
                &flags,
            )?;
            // A hidden agent allowed by --allow-hidden comes from the Agents roster.
            if row.is_object()
                && !agent_rows
                    .iter()
                    .any(|row| agents::text(row, "agentId") == agent)
            {
                agent_rows.push(row);
            }
            agent
        }
        None => default_coordinator_agent(&agent_rows).ok_or_else(|| {
            CliError::Other(format!(
                "No {} agent is configured. Pass --agent <agent-id> from ghostex agents types.",
                crate::coordinators::coordinator_agent_families_text()
            ))
        })?,
    };
    let task = flag_text(&parsed.flags, "task").unwrap_or_default();
    let named = flag_text(&parsed.flags, "title");
    let title = named.clone().unwrap_or_else(|| "Coordinator".to_string());
    let family = agent_rows
        .iter()
        .find(|row| agents::text(row, "agentId") == agent_id)
        .and_then(agent_family);
    if family == Some("zcode") && flag_text(&parsed.flags, "effort").is_some() {
        return Err(CliError::Other(
            "ZCode agents take no effort choice; drop --effort.".into(),
        ));
    }
    let mut create =
        crate::coordinators::coordinator_create_params(crate::coordinators::CoordinatorLaunch {
            agent_rows: &agent_rows,
            project_id: &project_id,
            agent_id: &agent_id,
            title: named,
            goal: flag_text(&parsed.flags, "goal").unwrap_or_default(),
            task: task.clone(),
            model: flag_text(&parsed.flags, "model"),
            effort: flag_text(&parsed.flags, "effort"),
        });
    // The saved command is not echoed back: gxserver reads it from Settings itself, as for
    // `start-thread` (`launch_settings_for`, GitHub #723). Echoed, the create guard took the
    // user's own `--add-dir`, `--settings` or leading variable for an agent passing them, and
    // refused a coordinator created from an agent's session with 403 (security re-review of
    // PR #880).
    if let Some(settings) = create
        .get_mut("launchSettings")
        .and_then(Value::as_object_mut)
    {
        settings.remove("agentCommand");
    }
    if let Some(folder) = &folder {
        create["projectPath"] = json!(folder);
    }
    if let (Some(via), false) = (via, task.trim().is_empty()) {
        create["coordinator"]["via"] = json!(via);
    }
    // Its first message waits in the agent's box for Start unless `--start` sends it at once
    // (CDXC:Coordinators 2026-11-18 in server/src/session_chat_first_message.rs). An older gxserver
    // ignores the field and sends it at once.
    let hold = !parsed.flags.truthy("start");
    create["coordinator"]["holdFirstMessage"] = json!(hold);
    let created = call_gxserver_rpc("/api/createAgentSession", &create, &flags)?;
    let session = created
        .get("session")
        .cloned()
        .ok_or_else(|| CliError::Other("Create response has no session.".into()))?;
    let reference = agents::text(&session, "globalRef").to_string();
    call_gxserver_rpc(
        "/api/startSessionProvider",
        &json!({"globalRef": reference, "projectId": session["projectId"], "sessionId": session["sessionId"]}),
        &flags,
    )
    .map_err(|error| {
        CliError::Other(format!(
            "Created coordinator {reference}, but its agent did not start: {error}. Open it in Ghostex to retry; do not create another."
        ))
    })?;
    let mut result = json!({
        "ok": true,
        "status": "created",
        "globalRef": reference,
        "title": title,
        "session": agents::summary(&session),
    });
    // gxserver queued the first message (the skill line, then the task) before it answered, or
    // typed it into the agent's box to wait for Start.
    result["firstMessage"] = json!(if hold { "waiting" } else { "queued" });
    if !task.is_empty() {
        result["taskStatus"] = json!(if hold { "waiting" } else { "queued" });
    }
    let role_error = agents::text(&created, "coordinatorRoleError").to_string();
    if !role_error.is_empty() {
        result["roleError"] = json!(role_error);
        eprintln!(
            "Its coordinator skill or first message could not be set up ({role_error}). Send it: ghostex agents send {reference} \"{}\"",
            crate::coordinators::coordinator_skill_line(family.unwrap_or_default())
        );
    }
    Ok(result)
}

/// The flags `promote` resolves its session with: `--server`, and `--computer <name>` so a short
/// ref (`G7kuo`, a title) names a session on that connected computer.
///
/// CDXC:Coordinators 2026-11-07 FIX: `--computer` was dropped here (`server_flags` keeps only
/// `--server`), so `ghostex coordinator promote <ref> --computer <name>` looked the ref up on this
/// computer and failed unless it was a full global ref. A Discord reporter could promote a remote
/// computer's session only by hand-typing that global ref; the user promised the desktop command
/// too ("I'll add that command too looks like it's not showing in ui"). The other computer's
/// gxserver promotes it and installs the orchestrator skill there (`promote_coordinator` in
/// server/src/server/coordinator_runtime/, reached through the connected-computer relay).
fn promote_flags(parsed: &ParsedArgs) -> CliResult<Flags> {
    let mut flags = server_flags(&parsed.flags);
    let Some(computer) = flag_text(&parsed.flags, "computer") else {
        return Ok(flags);
    };
    if parsed.rest.is_empty() {
        return Err(CliError::Other(
            "--computer needs the session to promote: ghostex coordinator promote <session-ref> --computer <name>.".to_string(),
        ));
    }
    flags.insert_text("computer", &computer);
    Ok(flags)
}

/// `promote [<session-ref>]`: makes an existing session of a supported agent (the calling session when
/// no ref is given) a coordinator without restarting or interrupting it; see
/// `promote_session_to_coordinator` in server/src/coordinators/promote.rs.
fn promote(parsed: &ParsedArgs) -> CliResult<()> {
    let base = promote_flags(parsed)?;
    let (session, flags) = match parsed.rest.first().map(String::as_str) {
        Some(reference) => resolve_session(reference, &base)?,
        None => {
            let caller = agents::caller().map_err(|error| {
                CliError::Other(format!(
                    "{error} Outside an agent session, pass the session to promote: ghostex coordinator promote <session-ref>."
                ))
            })?;
            let flags = agents::inventory_flags(&base, agents::text(&caller, "globalRef"))?;
            (caller, flags)
        }
    };
    let mut params = json!({
        "projectId": session["projectId"],
        "sessionId": session["sessionId"],
    });
    if let Some(goal) = flag_text(&parsed.flags, "goal") {
        params["goal"] = json!(goal);
    }
    let result = call_gxserver_rpc("/api/promoteCoordinator", &params, &flags)?;
    if parsed.flags.truthy("json") {
        print_json(&result);
        return Ok(());
    }
    let reference = agents::text(&result, "globalRef");
    println!(
        "\"{}\" ({reference}) is now a coordinator. Its running turn was not interrupted.",
        agents::text(&result, "title")
    );
    if result["playbookQueued"].as_bool() == Some(true) {
        println!("The coordinator skill is installed and the message to read it was sent now; a busy agent takes it at its next input boundary.");
    } else {
        println!(
            "Its coordinator skill or message could not be set up ({}). Send it with: ghostex agents send {reference} \"Run ghostex coordinator guide and follow it from now on.\"",
            agents::text(&result, "playbookError")
        );
    }
    println!("Sessions it started earlier are not its threads yet; adopt each with: ghostex coordinator link <session-ref> --coordinator {reference}");
    Ok(())
}

/// `make-main <session-ref> [--computer <name>]`: makes that coordinator its project's main
/// coordinator, taking the label from the one that had it (right-click > Make main
/// coordinator on the desktop, and the phone's long-press item, which runs this verb). See
/// server/src/coordinators/main_coordinator.rs.
fn make_main(parsed: &ParsedArgs) -> CliResult<()> {
    let base = promote_flags(parsed)?;
    let reference = parsed.rest.first().ok_or_else(|| {
        CliError::Other(
            "Usage: ghostex coordinator make-main <session-ref> [--computer <name>].".into(),
        )
    })?;
    let (session, flags) = resolve_session(reference, &base)?;
    let mut params =
        json!({ "projectId": session["projectId"], "sessionId": session["sessionId"] });
    // The pick made last leads a project that is on several computers, also when that computer's
    // clock is behind. Later than every project's does no harm, and the ids of a coordinator on
    // another computer name no project here.
    let picked = joined_mains(&Flags::default());
    let last = picked
        .iter()
        .filter_map(|project| project["pickedAt"].as_str())
        .max();
    if let Some(at) = last {
        params["pickedAfter"] = json!(at);
    }
    let result = call_gxserver_rpc("/api/setMainCoordinator", &params, &flags)
    .map_err(|error| {
        CliError::Other(format!(
            "{error} (A computer whose Ghostex is older than main coordinators needs an update first.)"
        ))
    })?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        println!(
            "\"{}\" ({}) is now the main coordinator of its project{}",
            agents::text(&session, "title"),
            agents::text(&result, "globalRef"),
            if result["pickedAt"].is_string() {
                "."
            } else {
                " on its computer. Ghostex there needs an update (15.1 or newer) before it can lead a project that is on several computers."
            }
        );
    }
    Ok(())
}

/// What a New Coordinator form offers: every launcher (Claude first, in launcher order), each with its model lineup from the catalog gxserver serves, the model it starts on, and
/// the efforts each model accepts.
///
/// CDXC:Coordinators 2026-10-03 WHY:
/// The phone's New Coordinator form reads its choices here instead of parsing the model catalog itself, so its lineup is the one gxserver serves and its defaults are the ones `create` applies (Opus 5.5 for Claude, High effort, the orchestrator levels only, and the locked skill line each agent's first message starts with).
/// SEE-ALSO: apps/desktop/src/app/gx_store/create/coordinator.rs (the desktop dialog's lineup), apps/mobile/app/src/screens/sessions-screen/NewCoordinatorSheet.tsx (the phone's form).
fn options(parsed: &ParsedArgs) -> CliResult<()> {
    let result = options_view(&server_flags(&parsed.flags))?;
    let agents = result["agents"].as_array().cloned().unwrap_or_default();
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        for agent in &agents {
            let models: Vec<&str> = agent["models"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|model| model["value"].as_str())
                .collect();
            println!(
                "{} ({}): {}",
                agents::text(agent, "name"),
                agents::text(agent, "agentId"),
                models.join(", ")
            );
        }
    }
    Ok(())
}

/// What `options --json` prints: each agent a coordinator can run on, its models and their
/// efforts (gxserver's coordinators/setup_options.rs builds it; Settings > Coordinators offers the
/// same lineup).
pub(super) fn options_view(flags: &Flags) -> CliResult<Value> {
    let hud = call_gxserver_rpc("/api/readSidebarHud", &json!({}), flags)?;
    let paths = crate::paths::get_gxserver_paths(None);
    Ok(crate::coordinators::coordinator_options_from_hud(
        &hud, &paths,
    ))
}

/// `{ icon }` of a launcher from `/api/readSidebarHud` for `start-thread`.
///
/// CDXC:Coordinators 2026-11-24 WHY:
/// GitHub #723 (user picked honor-saved, Q4752): echoing the saved `command` into
/// `launchSettings.agentCommand` made `guard_create_session_params` (`server/src/acp/approval/`)
/// refuse `start-thread` with 403 whenever the user's saved agent command in Settings > Agents
/// included accept-all flags (even with `--read-only`). Leaving `agentCommand` out lets gxserver
/// resolve the user's saved command from Settings itself (including `project_with_global_agent_list`
/// for custom agents and `--read-only` flag stripping), while any agent caller passing accept-all
/// flags in `agentCommand` directly stays refused with 403.
pub(super) fn launch_settings_for(rows: &[Value], agent_id: &str) -> Value {
    let mut settings = crate::coordinators::launcher_launch_settings(rows, agent_id);
    if let Some(map) = settings.as_object_mut() {
        map.remove("agentCommand");
    }
    settings
}

/// Every project of this computer with its one main coordinator, on whichever computer it is
/// (coordinators/joined_main.rs). Empty from a gxserver that can't say.
fn joined_mains(flags: &Flags) -> Vec<Value> {
    call_gxserver_rpc(crate::coordinators::JOINED_MAIN_ENDPOINT, &json!({}), flags)
        .ok()
        .and_then(|answer| answer["projects"].as_array().cloned())
        .unwrap_or_default()
}

/// Leaves `isMainCoordinator` only on the coordinators that lead their whole project, and names the
/// one that does on those that lead just this computer's part.
fn mark_joined_mains(listed: &mut Value, joined: &[Value]) {
    let rows = listed["coordinators"].as_array_mut();
    for row in rows.into_iter().flatten() {
        if row["isMainCoordinator"] != json!(true) {
            continue;
        }
        let main = joined
            .iter()
            .find(|project| project["projectId"] == row["projectId"])
            .map(|project| &project["main"]);
        if let Some(main) = main.filter(|main| main["globalRef"] != row["globalRef"]) {
            row["isMainCoordinator"] = json!(false);
            row["mainCoordinator"] = main.clone();
        }
    }
}

fn list(raw_args: &[String], parsed: &ParsedArgs) -> CliResult<()> {
    let mut allowed = vec!["json", "all", "projectId"];
    allowed.extend_from_slice(crate::ghostex_cli::args::RPC_GLOBAL_FLAGS);
    crate::ghostex_cli::args::reject_unknown_flags(
        &parsed.flags,
        "ghostex coordinator list",
        &allowed,
    )?;
    if !parsed.rest.is_empty() {
        return Err(CliError::Other(format!(
            "ghostex coordinator list does not accept positional arguments (got \"{}\").",
            parsed.rest[0]
        )));
    }
    let wanted_computer = crate::ghostex_cli::computers::explicit_computer_arg(raw_args)?;
    let flags = server_flags(&parsed.flags);
    if wanted_computer.is_some()
        && flags
            .string_value("server")
            .is_some_and(|server| server != "local")
    {
        return Err(CliError::Other(
            "Use --computer or --server, not both.".to_string(),
        ));
    }
    let include_all = parsed.flags.truthy("all");
    let mut params = json!({});
    if let Some(project_id) = flag_text(&parsed.flags, "projectId") {
        params["projectId"] = json!(project_id);
    }
    if include_all {
        params["includeAll"] = json!(true);
    }
    let remote = match wanted_computer.as_deref() {
        Some(wanted) => {
            let local = crate::ghostex_cli::rpc::resolve_local_gxserver_target()?;
            crate::ghostex_cli::computers::resolve_computer_target(&local, wanted)?
        }
        None => None,
    };
    let result = match &remote {
        Some((computer, target)) => {
            let mut rpc_flags = Flags::default();
            if let Some(timeout) = parsed.flags.string_value("timeout") {
                rpc_flags.insert_text("timeout", timeout);
            }
            if parsed.flags.truthy("noWait") {
                rpc_flags.insert_bool("noWait", true);
            }
            let mut answer = crate::ghostex_cli::rpc::request_gxserver_rpc(
                target,
                "/api/listCoordinators",
                &params,
                &rpc_flags,
            )
            .map_err(|error| match &error {
                CliError::Rpc { response, .. }
                    if matches!(
                        response.get("error").and_then(Value::as_str),
                        Some("notFound" | "notTakenOverLink")
                    ) =>
                {
                    CliError::Other(format!(
                        "Update Ghostex on {} to list its coordinators from another computer.",
                        computer.name
                    ))
                }
                _ => error,
            })?;
            if let Some(map) = answer.as_object_mut() {
                map.insert(
                    "computer".to_string(),
                    json!({
                        "name": computer.name,
                        "serverId": computer.server_id,
                    }),
                );
            }
            answer
        }
        None => {
            let mut answer = call_gxserver_rpc("/api/listCoordinators", &params, &flags)?;
            mark_joined_mains(&mut answer, &joined_mains(&flags));
            answer
        }
    };
    if parsed.flags.truthy("json") {
        print_json(&result);
        return Ok(());
    }
    let remote_label = remote
        .as_ref()
        .map(|(computer, _)| format!("{} ({})", computer.name, computer.server_id));
    let rows = result["coordinators"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let hidden = result["hiddenStoppedCount"].as_u64().unwrap_or(0);
    if rows.is_empty() {
        if let Some(label) = &remote_label {
            if hidden > 0 {
                println!(
                    "No active coordinators on {label} ({hidden} stopped empty coordinator(s) hidden; pass --all to show them)."
                );
            } else {
                println!("No coordinators on {label}.");
            }
        } else if hidden > 0 {
            println!("No active coordinators ({hidden} stopped empty coordinator(s) hidden; pass --all to show them).");
        } else {
            println!(
                "No coordinators. Create one with: ghostex coordinator create --title \"<name>\""
            );
        }
        return Ok(());
    }
    if let Some(label) = &remote_label {
        println!("Coordinators on {label}:");
    }
    for row in rows {
        let counts = row["threadCounts"]
            .as_object()
            .map(|counts| {
                counts
                    .iter()
                    .map(|(state, count)| format!("{count} {state}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "no threads".to_string());
        // Its project's main coordinator: the one agents contact by default.
        let main = if row["isMainCoordinator"] == json!(true) {
            "\tmain".to_string()
        } else if row["mainCoordinator"].is_object() {
            format!(
                "\tits project's main one is \"{}\" ({})",
                agents::text(&row["mainCoordinator"], "title"),
                agents::text(&row["mainCoordinator"], "globalRef")
            )
        } else {
            String::new()
        };
        println!(
            "{}\t{}\t{}{main}",
            agents::text(&row, "globalRef"),
            agents::text(&row, "title"),
            counts
        );
    }
    if hidden > 0 && !include_all {
        println!(
            "({hidden} stopped empty coordinator{} hidden; pass --all to show them)",
            if hidden == 1 { "" } else { "s" }
        );
    }
    Ok(())
}

/// The session whose question tags `session` counts in: its coordinator's for a thread (whose
/// questions the coordinator shows and the user answers there), its own otherwise.
pub(crate) fn asking_conversation(session: Value, flags: &Flags) -> Value {
    let view = call_gxserver_rpc(
        "/api/readCoordinator",
        &json!({
            "projectId": session["projectId"],
            "sessionId": session["sessionId"],
            "detailsOnly": true,
        }),
        flags,
    );
    match view {
        Ok(view) if !agents::text(&view["coordinator"], "sessionId").is_empty() => {
            view["coordinator"].clone()
        }
        _ => session,
    }
}

/// `next-tag`: the next free question tag, one past the highest the coordinator's chat or its work
/// items used (server/src/session_chat_open_questions/asked_tags.rs `read_question_tags`), so a coordinator
/// that lost count (a context compaction) never reuses one (issue #579).
///
/// CDXC:Coordinators 2026-11-22 WHY: briefs tell threads to take question tags from `next-tag`,
/// but run in a thread it read the thread's own chat and answered Q1 (Q4388 was next). Without
/// `--coordinator`, a thread now gets its coordinator's next tag: `readCoordinator` on a thread's
/// key answers with its coordinator (endpoint.rs `resolve_coordinator`); any other session keeps
/// its own.
///
/// CDXC:Coordinators 2026-11-25 WHY: two callers that asked at once got the same tag (a thread's
/// Live page and its coordinator's `item ask` both took Q4846, and the page's answer settled the
/// ask). `reserve` makes gxserver take the tag it prints, so the next call gets the one after.
fn next_tag(parsed: &ParsedArgs) -> CliResult<()> {
    let (coordinator, flags) = target_coordinator(parsed)?;
    let named = ["coordinator", "orchestrator", "session"]
        .iter()
        .any(|key| flag_text(&parsed.flags, key).is_some());
    let coordinator = if named {
        coordinator
    } else {
        asking_conversation(coordinator, &flags)
    };
    let tags = call_gxserver_rpc(
        "/api/readSessionChatQuestionTags",
        &json!({
            "projectId": coordinator["projectId"],
            "sessionId": coordinator["sessionId"],
            "reserve": true,
        }),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&tags);
    } else {
        println!("{}", agents::text(&tags, "next"));
    }
    Ok(())
}

/// CDXC:GrokBot 2026-11-19 WHY: Grok Bot runs `ghostex` in a plain shell outside any session,
/// where "the calling coordinator" means nothing. `--project-id <id>` (with `--computer <name>`
/// for another computer's) reads that project's main coordinator, alongside `--coordinator <ref>`.
/// CDXC:GrokBot 2026-11-20 WHY: status only reads, so outside a session it needs no flag when
/// there is one choice: the only main coordinator (on `--computer`, when given). With several, it
/// names each one's exact command instead of guessing.
/// Answers whether it picked the only main coordinator because none was named.
fn status_target(parsed: &ParsedArgs) -> CliResult<(Value, Flags, bool)> {
    let named_ref = flag_text(&parsed.flags, "coordinator")
        .or_else(|| flag_text(&parsed.flags, "orchestrator"))
        .or_else(|| flag_text(&parsed.flags, "session"));
    // A named coordinator, or the calling session, wins as before; `--project-id` picks the main
    // coordinator only when neither is there. When `--computer` is given, never silently fall back
    // to the calling session on this computer.
    let outside_session = |error: &CliError| matches!(error, CliError::Other(message) if message.starts_with("Cannot identify the caller"));
    let mut base = server_flags(&parsed.flags);
    let wanted_computer = flag_text(&parsed.flags, "computer");
    if let Some(computer) = &wanted_computer {
        base.insert_text("computer", computer);
    }
    let project_id = if let Some(reference) = &named_ref {
        let (session, flags) = resolve_session(reference, &base)?;
        return Ok((session, flags, false));
    } else if wanted_computer.is_some() {
        match flag_text(&parsed.flags, "projectId") {
            Some(project_id) => project_id,
            None => {
                let (session, flags) = only_main_coordinator(&base)?;
                return Ok((session, flags, true));
            }
        }
    } else {
        match target_coordinator(parsed) {
            Ok((session, flags)) => return Ok((session, flags, false)),
            Err(error) if !outside_session(&error) => return Err(error),
            Err(_) => match flag_text(&parsed.flags, "projectId") {
                Some(project_id) => project_id,
                None => {
                    let (session, flags) = only_main_coordinator(&base)?;
                    return Ok((session, flags, true));
                }
            },
        }
    };
    // Of a project on several computers, the one that can be read now; `--computer` names one.
    if flag_text(&parsed.flags, "computer").is_none() {
        let joined = joined_mains(&base)
            .into_iter()
            .find(|project| project["projectId"] == json!(project_id));
        if let Some(project) = joined {
            let main = agents::text(&project["writeTo"], "globalRef");
            let (session, flags) = resolve_session(main, &base)?;
            return Ok((session, flags, false));
        }
    }
    let listed = call_gxserver_rpc(
        "/api/listCoordinators",
        &json!({ "projectId": project_id }),
        &base,
    )?;
    let rows = listed["coordinators"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let Some(main) = rows
        .iter()
        .find(|row| row["isMainCoordinator"] == json!(true))
    else {
        let names = rows
            .iter()
            .map(|row| {
                format!(
                    "{} ({})",
                    agents::text(row, "title"),
                    agents::text(row, "globalRef")
                )
            })
            .collect::<Vec<_>>();
        return Err(CliError::Other(if names.is_empty() {
            format!("Project {project_id} has no coordinator.")
        } else {
            format!(
                "Project {project_id} has no main coordinator. Pass --coordinator <ref> for one of: {}.",
                names.join(", ")
            )
        }));
    };
    let (session, flags) = resolve_session(agents::text(main, "globalRef"), &base)?;
    Ok((session, flags, false))
}

/// `coordinator status` outside a session with no coordinator named: the only main coordinator, or
/// an error naming the command for each.
fn only_main_coordinator(base: &Flags) -> CliResult<(Value, Flags)> {
    let listed = call_gxserver_rpc("/api/listCoordinators", &json!({}), base)?;
    let mains = listed["coordinators"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| row["isMainCoordinator"] == json!(true))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    match mains.as_slice() {
        [main] => resolve_session(agents::text(main, "globalRef"), base),
        [] => Err(CliError::Other("Outside an agent session, name the coordinator: no project has a main coordinator, so pass --coordinator <ref> (ghostex coordinator list --json lists them).".into())),
        _ => Err(CliError::Other(format!(
            "Outside an agent session, name the coordinator: {} projects have a main coordinator. Run one of: {}. (--coordinator <ref> reads any coordinator; ghostex projects --json names the projects.)",
            mains.len(),
            mains
                .iter()
                .map(|main| format!(
                    "ghostex coordinator status --project-id {} ({})",
                    agents::text(main, "projectId"),
                    agents::text(main, "title")
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ))),
    }
}

/// CDXC:GrokBot 2026-11-20 WHY (Fable's review of 4e4dbf7c6): a command that lost its session got
/// the only main coordinator's status without a word, so the answer says on its first line (and in
/// `picked` with `--json`) that it picked that one. The "You have not read your playbook yet" notice
/// is the coordinator's own instruction; another reader (Grok Bot, a thread, your terminal) could
/// follow it, so it goes only to that coordinator.
///
/// CDXC:Coordinators 2026-11-22 DECISION: a plain `status` prints the compact snapshot (the user
/// picked A on the context-bloat page); `status threads|memory|usage` and `status thread <ref>`
/// print one part, `--full` (or `--all`) today's whole output, `--json` the complete view
/// (status.rs).
fn status(parsed: &ParsedArgs) -> CliResult<()> {
    let mut rest = parsed.rest.clone();
    let all_threads = match parsed.flags.0.get("allThreads") {
        Some(crate::ghostex_cli::args::FlagValue::Text(captured)) => {
            rest.insert(0, captured.clone());
            true
        }
        _ => parsed.flags.truthy("allThreads"),
    };
    let part = rest.first().map(String::as_str);
    if matches!(part, Some("thread")) {
        return status_parts::thread_brief(parsed, rest.get(1).map(String::as_str));
    }
    if let Some(other) = part.filter(|part| !matches!(*part, "threads" | "memory" | "usage")) {
        return Err(CliError::Other(format!(
            "Unknown status part: {other}. Parts: threads [--sleeping|--all], thread <ref>, memory, usage; --full prints everything."
        )));
    }
    let (session, flags, picked) = status_target(parsed)?;
    let reader = crate::ghostex_cli::agents::identity::agent_caller()
        .ok()
        .flatten();
    let own = reader.as_ref().is_some_and(|reader| {
        agents::text(reader, "globalRef") == agents::text(&session, "globalRef")
    });
    let include_resolved = all_threads || parsed.flags.truthy("all") || parsed.flags.truthy("full");
    // WK-3: single `/api/readCoordinator` RPC combining `includeResolved` and `firstReply`.
    let mut view = read_view_with_options(&session, &flags, include_resolved, own)?;
    // Re-check `own` against the resolved coordinator ref (in case `session` was a worker thread).
    let own = reader.is_some_and(|reader| {
        agents::text(&reader, "globalRef") == agents::text(&view["coordinator"], "globalRef")
    });
    if !own {
        if let Some(obj) = view.as_object_mut() {
            obj.remove("firstReplyLine");
        }
    }
    view["usageRoom"] = usage_room::read(&view, &flags);
    let picked = picked.then(|| {
        format!(
            "No coordinator named, so this is the only main coordinator: {} ({}).",
            agents::text(&session, "title"),
            agents::text(&session, "globalRef")
        )
    });
    if !agents::text(&view, "playbookNotice").is_empty() {
        if !own {
            if let Some(view) = view.as_object_mut() {
                view.remove("playbookNotice");
            }
        }
    }
    if parsed.flags.truthy("json") {
        if let Some(picked) = &picked {
            view["picked"] = json!(picked);
        }
        print_json(&view);
        return Ok(());
    }
    if let Some(picked) = &picked {
        println!("{picked}");
    }
    match part {
        Some("threads") => status_parts::print_threads(&view, parsed),
        Some("memory") => status_parts::print_memory(&view),
        Some("usage") => usage_room::print(&view["usageRoom"]),
        _ if parsed.flags.truthy("full") || parsed.flags.truthy("all") => {
            print_status(&view, parsed.flags.truthy("all"))
        }
        _ => status_parts::print_compact(&view, &flags),
    }
    Ok(())
}

fn first_line(text: &str, max: usize) -> String {
    crate::coordinators::report_headline(text, max)
}

pub(super) fn print_status(view: &Value, all: bool) {
    let coordinator = &view["coordinator"];
    let notice = agents::text(view, "playbookNotice");
    if !notice.is_empty() {
        println!("{notice}");
    }
    let network = agents::text(view, "networkNotice");
    if !network.is_empty() {
        println!("{network}");
    }
    let work = agents::text(view, "workNotice");
    if !work.is_empty() {
        println!("{work}");
    }
    println!(
        "Coordinator: {} ({})",
        agents::text(coordinator, "title"),
        agents::text(coordinator, "globalRef")
    );
    let version = agents::text(coordinator, "version");
    if !version.is_empty() {
        println!("Version: Coordinator {version}");
    }
    if !view["usageRoom"].is_null() {
        usage_room::print(&view["usageRoom"]);
    }
    let goal = agents::text(coordinator, "goal");
    println!("Goal: {}", if goal.is_empty() { "(not set)" } else { goal });
    let instructions = agents::text(coordinator, "instructions");
    if instructions.is_empty() {
        println!("Standing instructions: (none)");
    } else {
        println!("Standing instructions:");
        for line in instructions.lines() {
            println!("  {line}");
        }
    }
    let shared_rules = coordinator["sharedStandingRules"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let rules = coordinator["standingRules"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !shared_rules.is_empty() {
        println!("Shared standing rules (project, {}):", shared_rules.len());
        for rule in &shared_rules {
            let id = agents::text(rule, "id");
            let when = agents::text(rule, "when");
            let text = agents::text(rule, "text");
            let state = if rule["confirmed"] == true {
                "active"
            } else {
                "pending confirm"
            };
            println!("  {id} [{when}, {state}]: {text}");
        }
    }
    if !rules.is_empty() {
        println!("Standing rules ({}):", rules.len());
        for rule in &rules {
            let id = agents::text(rule, "id");
            let when = agents::text(rule, "when");
            let text = agents::text(rule, "text");
            let state = if rule["confirmed"] == true {
                "active"
            } else {
                "pending confirm"
            };
            println!("  {id} [{when}, {state}]: {text}");
        }
    }
    let shared_memory = coordinator["sharedMemory"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !shared_memory.is_empty() {
        println!("Shared project memory:");
        for (index, note) in shared_memory.iter().enumerate() {
            let mut suffix = String::new();
            let until = agents::text(note, "until");
            let for_release = agents::text(note, "forRelease");
            if !until.is_empty() {
                suffix.push_str(&format!(
                    " [{}]",
                    crate::coordinators::format_memory_until_badge(until)
                ));
            }
            if !for_release.is_empty() {
                suffix.push_str(&format!(" [for release {for_release}]"));
            }
            let id = match agents::text(note, "id") {
                "" => format!("PM{}", index + 1),
                id => id.to_string(),
            };
            println!("  {id}. {}{suffix}", agents::text(note, "text"));
        }
    }
    let memory = coordinator["memory"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if memory.is_empty() {
        println!("Memory: (no notes)");
    } else {
        println!("Memory:");
        for (index, note) in memory.iter().enumerate() {
            let mut suffix = String::new();
            let until = agents::text(note, "until");
            let for_release = agents::text(note, "forRelease");
            if !until.is_empty() {
                suffix.push_str(&format!(
                    " [{}]",
                    crate::coordinators::format_memory_until_badge(until)
                ));
            }
            if !for_release.is_empty() {
                suffix.push_str(&format!(" [for release {for_release}]"));
            }
            let id = match agents::text(note, "id") {
                "" => format!("M{}", index + 1),
                id => id.to_string(),
            };
            println!("  {id}. {}{suffix}", agents::text(note, "text"));
        }
    }
    let threads = view["threads"].as_array().cloned().unwrap_or_default();
    if threads.is_empty() {
        println!("Threads: none yet. Start one with: ghostex coordinator start-thread --title \"<title>\" --task \"<brief>\"");
        return;
    }
    println!("Threads:");
    for (state, heading) in [
        ("waiting", "Waiting on you"),
        ("finished", "Finished"),
        ("working", "Working"),
        ("sleeping", "Sleeping"),
        ("unreachable", "On a computer that isn't connected"),
        ("closed", "Closed"),
        ("done", "Done"),
    ] {
        let group = threads
            .iter()
            .filter(|thread| agents::text(thread, "state") == state)
            .collect::<Vec<_>>();
        if group.is_empty() {
            continue;
        }
        if state == "done" && !all {
            println!(
                "  Done: {} (ghostex coordinator status --all lists them)",
                group.len()
            );
            continue;
        }
        println!("  {heading}:");
        for thread in group {
            let title = agents::text(thread, "title");
            let mut line = format!(
                "    - {} [{}]",
                if title.is_empty() {
                    "(untitled)"
                } else {
                    title
                },
                agents::text(thread, "globalRef")
            );
            let branch = agents::text(thread, "branch");
            if !branch.is_empty() {
                line.push_str(&format!(" branch {branch}"));
            }
            println!("{line}");
            let waiting_for = agents::text(thread, "waitingFor");
            if !waiting_for.is_empty() {
                println!("      waiting for: {}", first_line(waiting_for, 160));
            }
            let last_note = agents::text(thread, "lastNote");
            if !last_note.is_empty() {
                let ago = time_ago(agents::text(thread, "lastNoteAt"))
                    .map(|ago| format!(" ({ago})"))
                    .unwrap_or_default();
                println!("      last push{ago}: {}", first_line(last_note, 160));
            }
            let report = agents::text(thread, "lastReport");
            if !report.is_empty() && state != "waiting" {
                println!("      last report: {}", first_line(report, 160));
            } else if report.is_empty() && state == "working" {
                println!(
                    "      task: {}",
                    first_line(agents::text(thread, "task"), 160)
                );
            }
            if state == "working" {
                let clock = [
                    ("working since", "workingStartedAt"),
                    ("last output", "lastOutputAt"),
                ]
                .iter()
                .filter_map(|(label, key)| {
                    time_ago(agents::text(thread, key)).map(|ago| format!("{label} {ago}"))
                })
                .collect::<Vec<_>>();
                if !clock.is_empty() {
                    println!("      {}", clock.join(", "));
                }
                if thread["stalled"].as_bool() == Some(true) {
                    let quiet = time_ago(agents::text(thread, "quietSince"))
                        .map(|ago| format!(" (quiet since {ago})"))
                        .unwrap_or_default();
                    let label = if thread["stuck"].as_bool() == Some(true) {
                        "not moving, even after Ghostex nudged it"
                    } else {
                        "no new output"
                    };
                    println!(
                        "      {label}{quiet}: heal it (ghostex read-text {})",
                        agents::text(thread, "globalRef")
                    );
                }
            }
        }
    }
}

/// "12m ago" for an RFC 3339 time, as `coordinator status` prints a working thread's clock.
fn time_ago(at: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    let minutes = chrono::Utc::now()
        .signed_duration_since(at)
        .num_minutes()
        .max(0);
    Some(match minutes {
        0 => "under a minute ago".to_string(),
        1..=119 => format!("{minutes}m ago"),
        _ => format!("{}h {}m ago", minutes / 60, minutes % 60),
    })
}

/// `edit`: the goal, the instructions and the whole memory list in one call, the way the Goal &
/// Instructions and Memory editors on the computer and the phone save. `--goal=` and
/// `--instructions=` take an empty value to clear; `--notes-json=<JSON array of strings>` replaces
/// every note (notes kept keep their date).
fn edit(parsed: &ParsedArgs) -> CliResult<()> {
    let (session, flags) = target_coordinator(parsed)?;
    let mut params = json!({
        "projectId": session["projectId"],
        "sessionId": session["sessionId"],
    });
    for key in ["goal", "instructions"] {
        if let Some(value) = parsed.flags.string_value(key) {
            params[key] = json!(value);
        }
    }
    if let Some(notes) = parsed.flags.string_value("notesJson") {
        let notes: Vec<String> = serde_json::from_str(notes)
            .map_err(|_| CliError::Other("--notes-json takes a JSON array of strings.".into()))?;
        params["memory"] = json!(notes);
    }
    if params.as_object().map_or(0, |params| params.len()) == 2 {
        return Err(CliError::Other(
            "Usage: ghostex coordinator edit [--goal=<text>] [--instructions=<text>] [--notes-json=<json>]".into(),
        ));
    }
    let view = call_gxserver_rpc("/api/updateCoordinator", &params, &flags)?;
    if parsed.flags.truthy("json") {
        print_json(&view);
    } else {
        println!("Coordinator updated. Threads started from now on receive the change.");
    }
    Ok(())
}

fn update(command: &str, parsed: &ParsedArgs) -> CliResult<()> {
    let (session, flags) = target_coordinator(parsed)?;
    let mut words = parsed.rest.clone();
    // `parse_args` treats `--shared <text>` as a flag-with-value; reclaim any captured positional
    // text when `--shared` is passed as a boolean switch before the note/selector (MEM-1).
    let is_shared = match parsed.flags.0.get("shared") {
        Some(crate::ghostex_cli::args::FlagValue::Text(captured)) => {
            words.insert(0, captured.clone());
            true
        }
        _ => parsed.flags.truthy("shared"),
    };
    let value = words.join(" ");
    let mut params = json!({
        "projectId": session["projectId"],
        "sessionId": session["sessionId"],
    });
    match command {
        "remember" => {
            if value.trim().is_empty() {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator remember [--shared] [--replaces <M1|n[,m]>] [--until <YYYY-MM-DD|RFC3339>] [--for-release <ver>] \"<one line>\""
                        .into(),
                ));
            }
            params["remember"] = json!(value);
            if is_shared {
                params["shared"] = json!(true);
            }
            if let Some(replaces) =
                flag_text(&parsed.flags, "replaces").or_else(|| flag_text(&parsed.flags, "replace"))
            {
                params["replaces"] = json!(replaces);
            }
            if let Some(until) = flag_text(&parsed.flags, "until") {
                params["until"] = json!(until);
            }
            if let Some(for_release) = flag_text(&parsed.flags, "forRelease")
                .or_else(|| flag_text(&parsed.flags, "for-release"))
            {
                params["forRelease"] = json!(for_release);
            }
        }
        "forget" => {
            let sel = value.trim();
            if sel.is_empty() {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator forget [--shared] <M1|PM1|number> (IDs come from ghostex coordinator status memory).".into(),
                ));
            }
            if is_shared || sel.to_ascii_uppercase().starts_with("PM") {
                params["shared"] = json!(true);
            }
            if let Some(number) = sel.parse::<u64>().ok().filter(|n| *n > 0) {
                params["forget"] = json!(number);
            } else {
                params["forget"] = json!(sel);
            }
        }
        "set-goal" => params["goal"] = json!(value),
        _ => {
            let text = match text_or_file(parsed, "text", "nothing was changed")? {
                Some(text) => text,
                None => value,
            };
            params["instructions"] = json!(text);
        }
    }
    let view = call_gxserver_rpc("/api/updateCoordinator", &params, &flags)?;
    if parsed.flags.truthy("json") {
        print_json(&view);
        return Ok(());
    }
    match command {
        // A GBot's chat: the note went into its bot's memory (server/src/gbots/memory/ops.rs).
        "remember" if view["gbotsMemory"].is_object() => {
            let added = &view["gbotsMemory"];
            if added["added"].as_bool() == Some(false) {
                println!("{}", added["message"].as_str().unwrap_or("Already kept."));
            } else {
                println!(
                    "Kept in your memory (MEMORY.md), which every chat of yours reads. Next time use `ghostex gbots memory add`."
                );
            }
        }
        "remember" => {
            let shared_saved = view["shared"] == true;
            let number = view["savedNoteNumber"]
                .as_u64()
                .map(|n| n as usize)
                .unwrap_or_else(|| {
                    let key = if shared_saved { "sharedMemory" } else { "memory" };
                    view["coordinator"][key]
                        .as_array()
                        .map(Vec::len)
                        .unwrap_or(0)
                });
            let note_label = match agents::text(&view, "savedNoteId") {
                "" => format!("note {number}"),
                id => format!("note {id}"),
            };
            let scope_label = if shared_saved {
                " (shared across this project)"
            } else {
                ""
            };
            let replaced = view["replacedNotes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if replaced.is_empty() {
                println!(
                    "Saved as {note_label}{scope_label}. Include it in a thread's brief when the thread needs it."
                );
            } else {
                let old_lines: Vec<String> = replaced
                    .iter()
                    .map(|row| {
                        let id = match agents::text(row, "id") {
                            "" => format!("note {}", row["number"].as_u64().unwrap_or(0)),
                            id => format!("note {id}"),
                        };
                        format!("{id} (\"{}\")", agents::text(row, "text"))
                    })
                    .collect();
                println!(
                    "Replaced {} with {note_label}{scope_label}.",
                    old_lines.join(", ")
                );
            }
            let overlapping = view["overlappingNotes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if !overlapping.is_empty() {
                println!("Existing notes look related:");
                for row in &overlapping {
                    let id = match agents::text(row, "id") {
                        "" => format!("{}", row["number"].as_u64().unwrap_or(0)),
                        id => id.to_string(),
                    };
                    println!("  {id}. {}", agents::text(row, "text"));
                }
                let first_sel = match agents::text(&overlapping[0], "id") {
                    "" => overlapping[0]["number"].as_u64().unwrap_or(1).to_string(),
                    id => id.to_string(),
                };
                let shared_flag = if shared_saved { " --shared" } else { "" };
                println!(
                    "If this supersedes an older note, remove it now: `ghostex coordinator forget{shared_flag} {first_sel}` (or next time pass `--replaces {first_sel}`)."
                );
            }
            let bloat = agents::text(&view, "bloatWarning");
            if !bloat.is_empty() {
                println!("{bloat}");
            }
            let rel_hint = agents::text(&view, "releaseHint");
            if !rel_hint.is_empty() {
                println!("{rel_hint}");
            }
            let rule_hint = agents::text(&view, "standingRuleHint");
            if !rule_hint.is_empty() {
                println!("{rule_hint}");
            }
        }
        "forget" => {
            let removed = &view["removedNote"];
            let id = agents::text(removed, "id");
            let text = agents::text(removed, "text");
            if !id.is_empty() && !text.is_empty() {
                println!("Removed {id}: {text}");
            } else if !text.is_empty() {
                println!("Removed note: {text}");
            } else {
                println!("Note removed.");
            }
        }
        "set-goal" => println!("Goal updated."),
        _ => println!("Standing instructions updated. They reach new threads in their brief, and running threads with your next message to each."),
    }
    Ok(())
}

/// `ghostex coordinator answer "<subject>: <short answer>" --detail "<markdown>" [--link <url|label=url>]
/// [--details "<markdown>"] [--availability "<pill>"] [--coordinator <ref>] [--json]`:
/// posts an unread direct answer card in Inbox > Finished without needing a work item
/// (CDXC:Coordinators 2026-12-18, Q1125 `direct-answer-card`; CDXC:Coordinators 2026-12-22, R480
/// subject-first title and one-topic standing rule).
fn answer(parsed: &ParsedArgs) -> CliResult<()> {
    let raw_title = parsed.rest.join(" ").trim().to_string();
    let title = if raw_title.is_empty() {
        flag_text(&parsed.flags, "title").ok_or_else(|| {
            CliError::Other(
                "Usage: ghostex coordinator answer \"<subject>: <short answer>\" --detail \"<markdown>\" [--link <url|label=url>] [--json]\nStart the title with the subject you are replying to (e.g. \"Fewer rail icons: keep fixed icons still\"), cover one topic, and make it stand on its own without chat."
                    .into(),
            )
        })?
    } else {
        raw_title
    };
    let (coordinator, flags) = target_coordinator(parsed)?;
    let mut params = serde_json::Map::new();
    params.insert("projectId".into(), coordinator["projectId"].clone());
    params.insert("sessionId".into(), coordinator["sessionId"].clone());
    params.insert("op".into(), json!("status"));
    params.insert("title".into(), json!(title));
    for key in ["detail", "details", "link", "availability"] {
        if let Some(value) = flag_text(&parsed.flags, key) {
            params.insert(key.into(), json!(value));
        }
    }
    if parsed.flags.truthy("checkpoint") {
        params.insert("checkpoint".into(), json!(true));
    }
    if let Some(what) = flag_text(&parsed.flags, "review") {
        let what = crate::session_needs_you::review_what_to_check(Some(&json!(what)))
            .map_err(|error| CliError::Other(error.to_string()))?;
        params.insert("review".into(), json!(what));
    }
    if parsed.flags.truthy("lookOnly") || parsed.flags.truthy("look-only") {
        params.insert("lookOnly".into(), json!(true));
    }
    let picture_warning = ["title", "detail", "details"]
        .iter()
        .filter_map(|key| params.get(*key).and_then(Value::as_str))
        .find_map(crate::coordinators::image_path_warning);
    let reply = call_gxserver_rpc(
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
        &Value::Object(params),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&reply);
    } else if reply["heldMidstep"] == true {
        // Same wording as `needs-you status` (needs_you.rs `print_answer`): no card was made.
        println!(
            "Updated In progress silently (\"{}\"): held out of Inbox > Finished while {}. Pass --checkpoint only if the user explicitly asked for a mid-task check-in.",
            agents::text(&reply, "title"),
            agents::text(&reply, "reason"),
        );
    } else {
        println!(
            "{} posted to Inbox > {}: \"{}\".",
            agents::text(&reply, "id"),
            if reply["review"] == true || reply["awaitsPullRequest"] == true {
                "Review"
            } else {
                "Finished"
            },
            agents::text(&reply, "title"),
        );
    }
    if let Some(warning) = picture_warning {
        eprintln!("{warning}");
    }
    Ok(())
}

/// `ghostex coordinator suggest "<title>" --priority <P0..P3> [--type <type>] [--detail "<why>"] [--json]`: posts a
/// silent row under Suggestions in the coordinator's Inbox (never pings).
fn suggest(parsed: &ParsedArgs) -> CliResult<()> {
    let mut params = serde_json::Map::new();
    crate::ghostex_cli::needs_you::suggestion_params(parsed, &mut params)?;
    let (coordinator, flags) = target_coordinator(parsed)?;
    params.insert("projectId".into(), coordinator["projectId"].clone());
    params.insert("sessionId".into(), coordinator["sessionId"].clone());
    let answer = call_gxserver_rpc(
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
        &Value::Object(params),
        &flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&answer);
        return Ok(());
    }
    crate::ghostex_cli::needs_you::print_suggestion(&answer)
}

/// `ghostex coordinator withdraw <Q12 | Q12-Q19 | page-id | url | file.html>... [--coordinator <ref>] [--json]`:
/// withdraws any open question (work-item ask, Needs you to-do, imported inline form, chat form,
/// or published/imported Live page question) and/or retires Live pages held by the coordinator.
fn withdraw(parsed: &ParsedArgs) -> CliResult<()> {
    if parsed.rest.is_empty() {
        return Err(CliError::Other(
            "Usage: ghostex coordinator withdraw <Q12 | Q12-Q19 | page-id | url | file.html>... [--coordinator <ref>] [--json]"
                .to_string(),
        ));
    }
    let mut page_refs: Vec<String> = Vec::new();
    let mut tag_refs: Vec<String> = Vec::new();
    for token in &parsed.rest {
        if crate::ghostex_cli::page::looks_like_page_ref(token) {
            page_refs.push(token.clone());
        } else {
            tag_refs.push(token.clone());
        }
    }
    if page_refs.is_empty() {
        let (coordinator, flags) = target_coordinator(parsed)?;
        let pid = coordinator["projectId"].as_str().unwrap_or_default();
        let sid = coordinator["sessionId"].as_str().unwrap_or_default();
        return crate::ghostex_cli::question::run_withdraw_tags(
            pid,
            sid,
            &tag_refs,
            &flags,
            parsed.flags.truthy("json"),
        );
    }
    if tag_refs.is_empty() {
        return crate::ghostex_cli::page::retire_pages_with_flags(&page_refs, &parsed.flags);
    }
    let (coordinator, flags) = target_coordinator(parsed)?;
    let pid = coordinator["projectId"].as_str().unwrap_or_default();
    let sid = coordinator["sessionId"].as_str().unwrap_or_default();
    let q_answer = call_gxserver_rpc(
        crate::chat_item_quotes::CHAT_QUESTIONS_ENDPOINT,
        &json!({
            "projectId": pid,
            "sessionId": sid,
            "op": "withdraw",
            "refs": tag_refs,
        }),
        &flags,
    )?;
    let p_params = json!({ "pageIds": page_refs });
    let p_target =
        crate::ghostex_cli::rpc::resolve_gxserver_server_target(&parsed.flags, &p_params)?;
    let p_answer = crate::ghostex_cli::rpc::request_gxserver_rpc(
        &p_target,
        crate::visual_pages::RETIRE_VISUAL_PAGES_ENDPOINT,
        &p_params,
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&json!({ "questions": q_answer, "pages": p_answer }));
        return Ok(());
    }
    crate::ghostex_cli::question::print_withdraw_result(&q_answer);
    for page in p_answer["retired"].as_array().into_iter().flatten() {
        let title = page["title"].as_str().unwrap_or("Live page");
        let id = page["id"].as_str().unwrap_or_default();
        let via = if page["viaCoordinator"] == true {
            " (via coordinator)"
        } else {
            ""
        };
        println!("Retired {title} ({id}){via}: it no longer waits on the reader.");
    }
    if let Some(forbidden) = p_answer["forbidden"]
        .as_array()
        .filter(|arr| !arr.is_empty())
    {
        let reasons: Vec<String> = forbidden
            .iter()
            .map(|row| {
                format!(
                    "{}: {}",
                    row["id"].as_str().unwrap_or_default(),
                    row["reason"].as_str().unwrap_or("forbidden")
                )
            })
            .collect();
        return Err(CliError::Other(reasons.join("\n")));
    }
    if let Some(missing) = p_answer["notFound"]
        .as_array()
        .filter(|arr| !arr.is_empty())
    {
        let names: Vec<&str> = missing.iter().filter_map(Value::as_str).collect();
        return Err(CliError::Other(format!(
            "No such page on this computer: {}",
            names.join(", ")
        )));
    }
    Ok(())
}

/// `ghostex coordinator inbox [--json]`: shows the four zero-chat Inbox buckets for a coordinator:
/// Being built, Statuses (including `Suggestion:` notes and status Live pages), Blocked, and Pings.
fn inbox(parsed: &ParsedArgs) -> CliResult<()> {
    let (coordinator, flags) = target_coordinator(parsed)?;
    let chat_state = call_gxserver_rpc(
        "/api/readSessionChat",
        &json!({
            "projectId": coordinator["projectId"],
            "sessionId": coordinator["sessionId"],
            "omitPictures": true,
        }),
        &flags,
    )?;
    let panel = &chat_state["coordinatorThreads"];
    let needs_you = call_gxserver_rpc(
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
        &json!({
            "projectId": coordinator["projectId"],
            "sessionId": coordinator["sessionId"],
            "op": "list",
        }),
        &flags,
    )?;
    let being_built = panel["work"]["beingBuilt"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let status_notes = needs_you["statuses"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let pages = needs_you["pages"].as_array().cloned().unwrap_or_default();
    let status_pages: Vec<Value> = pages
        .iter()
        .filter(|p| p["awaitsSeen"] == true || p["questions"].as_u64() == Some(0))
        .cloned()
        .collect();
    let ping_pages: Vec<Value> = pages
        .iter()
        .filter(|p| p["awaitsSeen"] != true && p["questions"].as_u64().unwrap_or(0) > 0)
        .cloned()
        .collect();
    let asks = needs_you["asks"].as_array().cloned().unwrap_or_default();
    let blocked: Vec<Value> = asks
        .iter()
        .filter(|a| a["holds"] == true)
        .cloned()
        .collect();
    let open_asks: Vec<Value> = asks
        .iter()
        .filter(|a| a["holds"] != true)
        .cloned()
        .collect();
    let todos = needs_you["items"].as_array().cloned().unwrap_or_default();
    let forms = needs_you["forms"].as_array().cloned().unwrap_or_default();
    let approvals = panel["approvals"].as_array().cloned().unwrap_or_default();
    let relayed_waits = panel["relayedWaits"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut statuses_combined = Vec::new();
    for s in &status_notes {
        statuses_combined.push(s.clone());
    }
    for p in &status_pages {
        let mut row = json!({
            "id": p["id"],
            "title": p["title"],
            "page": true,
            "kind": "page",
        });
        if let Some(from) = p.get("fromThread").filter(|v| v.is_object()) {
            let thread_title = agents::text(from, "title");
            if !thread_title.is_empty() {
                row["thread"] = json!(thread_title);
            }
            row["fromThread"] = from.clone();
        }
        statuses_combined.push(row);
    }
    let mut pings_combined = Vec::new();
    pings_combined.extend(open_asks.iter().cloned());
    pings_combined.extend(todos.iter().cloned());
    pings_combined.extend(ping_pages.iter().cloned());
    pings_combined.extend(forms.iter().cloned());
    pings_combined.extend(approvals.iter().cloned());
    pings_combined.extend(relayed_waits.iter().cloned());

    let summary = json!({
        "coordinator": coordinator["globalRef"],
        "counts": {
            "beingBuilt": being_built.len(),
            "statuses": statuses_combined.len(),
            "blocked": blocked.len(),
            "pings": pings_combined.len(),
        },
        "beingBuilt": being_built,
        "statuses": statuses_combined,
        "blocked": blocked,
        "pings": pings_combined,
    });
    if parsed.flags.truthy("json") {
        print_json(&summary);
        return Ok(());
    }
    println!(
        "Inbox: {} in progress · {} statuses · {} blocked · {} pings",
        being_built.len(),
        statuses_combined.len(),
        blocked.len(),
        pings_combined.len(),
    );
    if !being_built.is_empty() {
        println!("\nIn progress ({}):", being_built.len());
        for entry in &being_built {
            let kind = entry["kind"].as_str().unwrap_or("page");
            let state = entry["state"].as_str().unwrap_or("building");
            let now_text = entry["ask"].as_str().unwrap_or_default();
            let suffix = if now_text.is_empty() {
                String::new()
            } else {
                format!(" - {now_text}")
            };
            println!(
                "  [{kind}/{state}] {}{suffix}",
                agents::text(entry, "title")
            );
        }
    }
    if !statuses_combined.is_empty() {
        println!("\nStatuses ({}):", statuses_combined.len());
        for s in &statuses_combined {
            let id = agents::text(s, "id");
            let short: String = id.chars().take(8).collect();
            let thread = agents::text(s, "thread");
            let who = if thread.is_empty() {
                String::new()
            } else {
                format!(" ({thread})")
            };
            println!("  {short} {}{who}", agents::text(s, "title"));
        }
    }
    if !blocked.is_empty() {
        println!("\nBlocked ({}):", blocked.len());
        for b in &blocked {
            println!(
                "  {} {} {}",
                agents::text(b, "tag"),
                agents::text(b, "item"),
                agents::text(b, "title")
            );
        }
    }
    if !pings_combined.is_empty() {
        println!("\nPings ({}):", pings_combined.len());
        for p in &pings_combined {
            let tag = agents::text(p, "tag");
            let id = agents::text(p, "id");
            let label = if !tag.is_empty() {
                tag.to_string()
            } else {
                id.chars().take(8).collect()
            };
            println!("  {label} {}", agents::text(p, "title"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod promote_flags_tests {
    use super::promote_flags;
    use crate::ghostex_cli::args::parse_args;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn computer_reaches_the_session_lookup() {
        let parsed = parse_args(&args(&["G7kuo", "--computer", "Mac mini"]));
        let flags = promote_flags(&parsed).unwrap();
        assert_eq!(flags.text("computer").as_deref(), Some("Mac mini"));
    }

    #[test]
    fn without_computer_only_server_is_kept() {
        let parsed = parse_args(&args(&["G7kuo", "--server", "local", "--goal", "Ship"]));
        let flags = promote_flags(&parsed).unwrap();
        assert_eq!(flags.text("server").as_deref(), Some("local"));
        assert!(!flags.contains("computer"));
        assert!(!flags.contains("goal"));
    }

    #[test]
    fn computer_without_a_session_ref_is_refused() {
        let parsed = parse_args(&args(&["--computer", "Mac mini"]));
        assert!(promote_flags(&parsed).is_err());
    }

    #[test]
    fn coordinator_subcommands_refuse_other_computer_and_list_rejects_unknown_flags() {
        for sub in ["guide", "options", "board", "inbox", "setup"] {
            let err = super::run(&args(&[sub, "--computer", "NoSuchComputer"]))
                .unwrap_err()
                .to_string();
            assert!(err.contains("only runs on this computer"), "{sub}: {err}");
        }
        let err = super::run(&args(&["panel", "show", "--computer", "NoSuchComputer"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("only runs on this computer"), "{err}");

        let err = super::run(&args(&["list", "--bogus"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("Unknown flag --bogus"), "{err}");

        let err = super::run(&args(&["list", "--computer"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("--computer requires"), "{err}");
    }
}
