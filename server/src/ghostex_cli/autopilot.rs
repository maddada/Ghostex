//! `ghostex autopilot`: turn Autopilot on and off, read what it did, and take a project or a
//! session out of it (`/api/autopilot`, server/src/server/autopilot_http.rs).

use serde_json::{json, Value};

use super::args::Flags;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};

const HELP: &str =
    "Usage: ghostex autopilot [status|on|off|log|project|session|read-only-plan|flagged-removals|gh-commands|limit-resets|checkup|allowed-folders] [--json]

Autopilot keeps sessions going while you are away: it carries on a session that stopped while its
background job finished or mid-task, interrupts and carries on one stuck on a hung command, reloads
one that stays frozen, moves one at a usage limit to an account with room, and restarts one whose
terminal ended. Every decision is logged. The choices are in Settings > Autopilot; GitHub commands,
allowed folders and read-only threads are in Settings > Agent Permissions.

  ghostex autopilot                        Whether it is on, what it covers, and what it did
  ghostex autopilot on | off               Turn it on or off for everything it covers. Only
                                           you turn it on, or put a project or a session in:
                                           an agent's call is refused. Off and out are open
  ghostex autopilot log [--last <n>]       Its newest decisions (20 by default)
  ghostex autopilot project <project-id> on|off
                                           Put a project (and its worktrees) in or out
  ghostex autopilot session <project-id> <session-id> on|off
                                           Put one session in or out
  ghostex autopilot read-only-plan on|off  Let read-only threads leave plan mode (off by
                                           default): approve their plan and their edits like
                                           any session's, instead of keeping them planning
  ghostex autopilot flagged-removals leave|supervisor
                                           Removals Claude flags as dangerous: leave them for
                                           you (the default), or approve one only after the
                                           supervisor checks it (it may decline it and tell
                                           the agent to do it another way)
  ghostex autopilot gh-commands allow-all|supervisor|hold-risky
                                           GitHub (gh) commands that change something, on
                                           All but limits: approve them (the default); have
                                           the supervisor check each one first; or hold the
                                           ones that are hard to undo or touch access
                                           (deleting, a repository's settings, secrets,
                                           variables, keys, signing out). Only you make it
                                           let more through: an agent's call is refused.
                                           Merging, creating pull requests and comments,
                                           releases and running workflows have their own
                                           hard limits
  ghostex autopilot limit-resets on|off    Use a Claude limit reset when a session Autopilot
                                           covers waits on its account's limit and no other
                                           account has room (off by default). Only you can
                                           turn it on, outside a Ghostex session: an agent's
                                           call is refused. Each use is in the activity log
                                           and the bell
  ghostex autopilot checkup off|10|20|30|60
                                           Supervisor check-up: every so many minutes Ghostex
                                           looks for sessions that seem stuck in ways its rules
                                           don't settle, and wakes the supervisor only when it
                                           finds one (every 10 minutes by default)
  ghostex autopilot allowed-folders [list | add <folder> | remove <folder>]
                                           Folders outside the project where Autopilot may
                                           change and delete files while the hard limits on
                                           changes and deletes outside the project hold (for
                                           build tools' temporary folders). Never / or your
                                           home folder; keys, logins and settings stay
                                           protected inside them. Only you add one: an
                                           agent's call is refused. Removing is open
  ghostex autopilot decide <project-id> <session-id> --answer <pick> [--answer ...]
                         | --message <text> | --reload | --leave <note> | --fine <note>
                         | --ask <question> --choice <answer> --choice <answer>
                           [--choice ...] --recommended <answer>
                         | --check <id> (--approve | --decline <what to do instead>)
                                           The supervisor's decision for one session: answer
                                           its open questions (one --answer per question, in
                                           order), tell it how to carry on, reload it on its own
                                           conversation, leave a card that waits for you to
                                           you, or say it needs nothing (it isn't looked at
                                           again until it changes). --ask hands over what only
                                           you can decide: to the thread's coordinator, else as
                                           one card in your Inbox under that chat's name. Only
                                           the supervisor and you can use it. --approve and
                                           --decline answer a card Autopilot handed the
                                           supervisor to check (a removal Claude flagged as
                                           dangerous, a GitHub command);
                                           --check names that card, with the id its wake
                                           file gives";

fn call(params: Value) -> CliResult<Value> {
    call_gxserver_rpc("/api/autopilot", &params, &Flags::default())
}

fn on_off(word: Option<&String>) -> CliResult<bool> {
    match word.map(String::as_str) {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err(CliError::Other("Say on or off.".to_string())),
    }
}

pub(crate) fn autopilot_command(args: &[String]) -> CliResult<()> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help" | "help"))
    {
        println!("{HELP}");
        return Ok(());
    }
    let json_out = args.iter().any(|arg| arg == "--json");
    if args.first().map(String::as_str) == Some("decide") {
        return decide(args, json_out);
    }
    if args.first().map(String::as_str) == Some("checkup") {
        let minutes = match args.get(1).map(String::as_str) {
            Some("off") | Some("0") => 0,
            Some(value) => value
                .trim_end_matches('m')
                .parse::<u64>()
                .ok()
                .filter(|minutes| crate::autopilot::CHECKUP_MINUTES.contains(minutes))
                .ok_or_else(|| CliError::Other("Say off, 10, 20, 30 or 60.".to_string()))?,
            None => return Err(CliError::Other("Say off, 10, 20, 30 or 60.".to_string())),
        };
        // Turning the check-up on is the user's, like every verb that lets Autopilot do more
        // (the refusal below, for an agent in a session pane that dropped its token).
        let holds_session_token = std::env::var(crate::security::SESSION_TOKEN_ENV)
            .is_ok_and(|token| token.starts_with(crate::security::SESSION_TOKEN_PREFIX));
        if minutes > 0
            && !holds_session_token
            && crate::agent_hooks::caller_ancestry().in_session_pane
        {
            return Err(CliError::Other("This runs inside a Ghostex session but without its session token (GHOSTEX_SESSION_TOKEN), so it would run as the user. Only the user turns this on: in Settings > Autopilot, on their phone, or in their own terminal outside Ghostex.".into()));
        }
        let answer = call(json!({
            "op": "set",
            "patch": { "checkupMinutes": minutes },
            "limit": 0,
        }))?;
        if json_out {
            super::output::print_json(&answer);
        } else {
            println!("{}", checkup_words(&answer["config"]));
        }
        return Ok(());
    }
    let words: Vec<&String> = args.iter().filter(|arg| !arg.starts_with("--")).collect();
    let last = args
        .iter()
        .position(|arg| arg == "--last")
        .and_then(|at| args.get(at + 1))
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(20);
    let words: Vec<&String> = words
        .into_iter()
        .filter(|word| word.parse::<u64>().map_or(true, |n| n != last))
        .collect();
    // CDXC:Security 2026-11-21 (server/src/server/autopilot_http.rs `is_user`): without its
    // session's `gxs_` token the CLI uses the token file, which gxserver takes as you. Under a
    // Ghostex session pane that is an agent that dropped its token, so turning on the reset switch,
    // or Autopilot itself, is refused here as clear-command refuses it (clear_command.rs). So is
    // every other verb that lets Autopilot do more (`read-only-plan on`, `flagged-removals
    // supervisor`) or cover more (`project … on`, `session … on`; CDXC:Autopilot 2026-11-30,
    // `COVER_ONLY_YOU`), the same set /api/autopilot keeps for the user.
    let word = |at: usize| words.get(at).map(|word| word.as_str());
    let turns_on = matches!(
        (word(0), word(1)),
        (Some("on"), _)
            | (Some("limit-resets"), Some("on"))
            | (Some("read-only-plan"), Some("on"))
            | (Some("flagged-removals"), Some("supervisor"))
            // (Each may let more through than the choice before it.)
            | (Some("gh-commands"), Some("allow-all" | "supervisor" | "hold-risky"))
            | (Some("allowed-folders"), Some("add"))
    ) || (word(0) == Some("project") && word(2) == Some("on"))
        || (word(0) == Some("session") && word(3) == Some("on"));
    let holds_session_token = std::env::var(crate::security::SESSION_TOKEN_ENV)
        .is_ok_and(|token| token.starts_with(crate::security::SESSION_TOKEN_PREFIX));
    if turns_on && !holds_session_token && crate::agent_hooks::caller_ancestry().in_session_pane {
        return Err(CliError::Other("This runs inside a Ghostex session but without its session token (GHOSTEX_SESSION_TOKEN), so it would run as the user. Only the user turns this on: in Settings > Autopilot, on their phone, or in their own terminal outside Ghostex.".into()));
    }
    let answer = match words.first().map(|word| word.as_str()) {
        None | Some("status") => call(json!({ "op": "read", "limit": 5 }))?,
        Some("on") | Some("off") => call(json!({
            "op": "set",
            "patch": { "enabled": words[0] == "on" },
            "limit": 5,
        }))?,
        Some("log") => call(json!({ "op": "read", "limit": last }))?,
        Some("read-only-plan") => call(json!({
            "op": "set",
            "patch": { "readOnlyLeavePlan": on_off(words.get(1).copied())? },
            "limit": 5,
        }))?,
        Some("flagged-removals") => call(json!({
            "op": "set",
            "patch": { "flaggedRemovals": match words.get(1).map(|word| word.as_str()) {
                Some("leave") => "leaveForMe",
                Some("supervisor") => "askSupervisor",
                _ => return Err(CliError::Other("Say leave or supervisor.".to_string())),
            } },
            "limit": 5,
        }))?,
        Some("gh-commands") => call(json!({
            "op": "set",
            "patch": { "ghCommands": match words.get(1).map(|word| word.as_str()) {
                Some("allow-all") => "allowAll",
                Some("supervisor") => "checkSupervisor",
                Some("hold-risky") => "holdRisky",
                _ => {
                    return Err(CliError::Other(
                        "Say allow-all, supervisor or hold-risky.".to_string(),
                    ))
                }
            } },
            "limit": 5,
        }))?,
        Some("limit-resets") => call(json!({
            "op": "set",
            "patch": { "useLimitResets": on_off(words.get(1).copied())? },
            "limit": 5,
        }))?,
        Some("allowed-folders") => {
            let current = call(json!({ "op": "read", "limit": 0 }))?;
            let mut folders: Vec<String> = current["config"]["allowedFolders"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|folder| folder.as_str().map(str::to_string))
                .collect();
            let folder = || {
                let raw = words.get(2).map(|word| word.as_str()).unwrap_or_default();
                crate::autopilot::allowed_folder(raw).ok_or_else(|| {
                    CliError::Other(format!(
                        "\"{raw}\" can't be an allowed folder: give a full path (or one starting with ~) that is not / or your home folder."
                    ))
                })
            };
            let next = match words.get(1).map(|word| word.as_str()) {
                None | Some("list") => None,
                Some("add") => {
                    let folder = folder()?;
                    if folders.len() >= crate::autopilot::MAX_ALLOWED_FOLDERS {
                        return Err(CliError::Other(format!(
                            "The list holds {} folders at most.",
                            crate::autopilot::MAX_ALLOWED_FOLDERS
                        )));
                    }
                    (!folders.contains(&folder)).then(|| {
                        folders.push(folder);
                        folders.clone()
                    })
                }
                Some("remove") => {
                    let folder = folder()?;
                    let before = folders.len();
                    folders.retain(|kept| kept != &folder);
                    (folders.len() != before).then(|| folders.clone())
                }
                Some(_) => {
                    return Err(CliError::Other(
                        "Say list, add <folder> or remove <folder>.".to_string(),
                    ))
                }
            };
            let answer = match next {
                Some(next) => call(json!({
                    "op": "set",
                    "patch": { "allowedFolders": next },
                    "limit": 0,
                }))?,
                None => current,
            };
            if json_out {
                super::output::print_json(&answer);
            } else {
                let kept = answer["config"]["allowedFolders"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if kept.is_empty() {
                    println!("No allowed folders: Autopilot's limits on changes and deletes outside the project cover every folder.");
                } else {
                    println!(
                        "Allowed folders (changes and deletes there count as inside the project):"
                    );
                    for folder in kept {
                        println!("  {}", folder.as_str().unwrap_or_default());
                    }
                }
            }
            return Ok(());
        }
        Some("project") => {
            let project_id = words
                .get(1)
                .ok_or_else(|| CliError::Other("Name the project id.".to_string()))?;
            call(json!({
                "op": "setProject",
                "projectId": project_id,
                "on": on_off(words.get(2).copied())?,
                "limit": 5,
            }))?
        }
        Some("session") => {
            let (Some(project_id), Some(session_id)) = (words.get(1), words.get(2)) else {
                return Err(CliError::Other(
                    "Name the project id and the session id.".to_string(),
                ));
            };
            call(json!({
                "op": "setSession",
                "projectId": project_id,
                "sessionId": session_id,
                "on": on_off(words.get(3).copied())?,
                "limit": 5,
            }))?
        }
        Some(other) => {
            return Err(CliError::Other(format!(
                "Unknown autopilot command \"{other}\".\n\n{HELP}"
            )))
        }
    };
    if json_out {
        super::output::print_json(&answer);
        return Ok(());
    }
    let config = &answer["config"];
    let on = config["enabled"].as_bool() == Some(true);
    if words.first().map(|word| word.as_str()) != Some("log") {
        println!(
            "Autopilot is {}{}.",
            if on { "on" } else { "off" },
            if on {
                format!(
                    " ({}, sweeping every {}, {} covered)",
                    match config["scope"].as_str() {
                        Some("projects") => "projects you picked",
                        Some("sessions") => "sessions you picked",
                        _ => "every session",
                    },
                    ghostex_gx_protocol::plural(
                        config["sweepSeconds"].as_u64().unwrap_or(0),
                        "second",
                        "seconds"
                    ),
                    ghostex_gx_protocol::plural(
                        answer["watching"]["covered"].as_u64().unwrap_or(0),
                        "session",
                        "sessions"
                    )
                )
            } else {
                String::new()
            }
        );
        if config["readOnlyLeavePlan"].as_bool() == Some(true) {
            println!("Read-only threads may leave plan mode.");
        }
        match config["flaggedRemovals"].as_str() {
            Some("askSupervisor") => println!("Removals Claude flags as dangerous: approved only after the supervisor checks them."),
            Some(_) => println!("Removals Claude flags as dangerous: left for you."),
            None => {}
        }
        match config["ghCommands"].as_str() {
            Some("checkSupervisor") => {
                println!("GitHub commands: approved only after the supervisor checks them.")
            }
            Some("holdRisky") => println!(
                "GitHub commands: the ones that are hard to undo or touch access are held."
            ),
            _ => {}
        }
        if config["useLimitResets"].as_bool() == Some(true) {
            println!("A Claude account at its limit uses one of its limit resets.");
        }
        if on {
            println!("{}", checkup_words(config));
        }
        let summary = &answer["summary"];
        println!(
            "Since it went on: {}, {} kept moving, {} left for you, {} failed.",
            ghostex_gx_protocol::plural(
                summary["actions"].as_u64().unwrap_or(0),
                "action",
                "actions"
            ),
            ghostex_gx_protocol::plural(
                summary["keptMoving"].as_u64().unwrap_or(0),
                "session",
                "sessions"
            ),
            summary["parkedCount"],
            summary["failed"]
        );
    }
    for entry in answer["log"].as_array().into_iter().flatten() {
        println!(
            "{}  {} ({})\n    Saw: {}\n    Did: {}",
            entry["at"].as_str().unwrap_or_default(),
            entry["title"].as_str().unwrap_or_default(),
            entry["project"].as_str().unwrap_or_default(),
            entry["saw"].as_str().unwrap_or_default(),
            entry["did"].as_str().unwrap_or_default(),
        );
    }
    Ok(())
}

/// The check-up setting in a line.
fn checkup_words(config: &Value) -> String {
    match config["checkupMinutes"].as_u64() {
        Some(0) => "Supervisor check-up: off.".to_string(),
        Some(60) => "Supervisor check-up: every hour.".to_string(),
        Some(minutes) => format!(
            "Supervisor check-up: every {}.",
            ghostex_gx_protocol::plural(minutes, "minute", "minutes")
        ),
        None => "Supervisor check-up: needs a newer Ghostex.".to_string(),
    }
}

/// `ghostex autopilot decide <project-id> <session-id> --answer … | --message … | --reload |
/// --leave … | --fine …`.
fn decide(args: &[String], json_out: bool) -> CliResult<()> {
    let mut positional = Vec::new();
    let mut answers = Vec::new();
    let mut message = None;
    let mut leave = None;
    let mut fine = None;
    let mut ask = None;
    let mut choices = Vec::new();
    let mut recommended = None;
    let mut reload = false;
    let mut approve = false;
    let mut decline = None;
    let mut check = None;
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        let value = |rest: &mut std::iter::Skip<std::slice::Iter<'_, String>>| {
            rest.next()
                .cloned()
                .ok_or_else(|| CliError::Other(format!("{arg} needs a value.")))
        };
        match arg.as_str() {
            "--answer" => answers.push(value(&mut rest)?),
            "--message" => message = Some(value(&mut rest)?),
            "--leave" => leave = Some(value(&mut rest)?),
            "--fine" => fine = Some(value(&mut rest)?),
            "--ask" => ask = Some(value(&mut rest)?),
            "--choice" => choices.push(value(&mut rest)?),
            "--recommended" => recommended = Some(value(&mut rest)?),
            "--reload" => reload = true,
            "--approve" => approve = true,
            "--decline" => decline = Some(value(&mut rest)?),
            "--check" => check = Some(value(&mut rest)?),
            "--json" => {}
            other => positional.push(other.to_string()),
        }
    }
    let [project_id, session_id] = positional.as_slice() else {
        return Err(CliError::Other(format!(
            "Name the project id and the session id.\n\n{HELP}"
        )));
    };
    let answer = call(json!({
        "op": "decide",
        "projectId": project_id,
        "sessionId": session_id,
        "answers": answers,
        "message": message,
        "leave": leave,
        "fine": fine,
        "ask": ask,
        "choices": choices,
        "recommended": recommended,
        "reload": reload,
        "approve": approve,
        "decline": decline,
        "check": check,
    }))?;
    if json_out {
        super::output::print_json(&answer);
    } else {
        println!("{}", answer["did"].as_str().unwrap_or("Done."));
    }
    Ok(())
}
