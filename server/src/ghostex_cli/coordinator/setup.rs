//! `ghostex coordinator setup`: the setup every coordinator shares, kept by gxserver
//! (coordinators/settings.rs) and changed by the user in Settings > Coordinators. `show` prints it,
//! `weekly-cap` sets the weekly cap when the user states one in words, `welcome` prints a new
//! coordinator's first reply line, and `explain` shows the How coordinators work page Ghostex
//! ships.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q401 to Q405): the setup interview is gone. Its choices live in Settings > Coordinators, one setup for every coordinator; a new coordinator does no setup steps (one line naming the models, then the user's request); How coordinators work is a link on that page; the feature ideas step is dropped. `page`, `save`, `copy` and `suggest` stay as verbs only to tell a coordinator with an older playbook where the setup went. Supersedes the 2026-11-26 interview decisions.
//! SEE-ALSO: server/src/coordinators/settings.rs (the shared setup), server/src/coordinators/setup_lineup.rs (the lineup).

use serde_json::{json, Value};

use super::command::server_flags;
use crate::coordinators::COORDINATOR_FLOW_PAGE_HTML;
use crate::ghostex_cli::{
    agents,
    args::{parse_args, Flags, ParsedArgs},
    output::print_json,
    rpc::{call_gxserver_rpc, gxserver_root, CliError, CliResult},
};

/// What the verbs of the retired interview answer.
const MOVED: &str = "The coordinator setup is in Settings > Coordinators now: one setup every coordinator shares, which the user changes there (`ghostex settings open --tab coordinators` opens it for them); when they ask you to change which model threads use, `ghostex coordinator setup threads` asks them for a tap. There is no interview, no copy and no feature ideas step. `ghostex coordinator setup show` prints what threads use; for what this coordinator alone should do differently, save a memory note once the user says so.";

pub(super) fn setup(args: &[String]) -> CliResult<()> {
    let verb = args.first().map(String::as_str).unwrap_or("show");
    let rest = args.get(1..).unwrap_or_default();
    let parsed = parse_args(rest);
    match verb {
        "show" => show(&parsed),
        "explain" => explain(rest),
        "welcome" => welcome(&parsed),
        "threads" | "low-usage" => crate::ghostex_cli::agent_controls::thread_setup(verb, &parsed),
        "weekly-cap" => super::thread_account::weekly_cap_command(&parsed),
        "page" | "save" | "copy" | "suggest" => Err(CliError::Other(MOVED.into())),
        other => Err(CliError::Other(format!(
            "Unknown setup command: {other}. Use show, threads, low-usage, welcome, weekly-cap or explain (ghostex coordinator setup --help)."
        ))),
    }
}

/// The shared setup and what the page offers (`/api/readCoordinatorSettings`).
pub(super) fn read_settings(flags: &Flags) -> CliResult<Value> {
    call_gxserver_rpc("/api/readCoordinatorSettings", &json!({}), flags).map_err(|error| {
        CliError::Other(format!(
            "{error} This needs the Ghostex that has Settings > Coordinators on the computer that runs this coordinator."
        ))
    })
}

/// "Claude · Opus 5.5 · High".
pub(super) fn pick_words(pick: &Value) -> String {
    let mut parts = vec![agents::text(pick, "agentLabel").to_string()];
    let model = agents::text(pick, "modelLabel");
    parts.push(if model.is_empty() {
        "its own model".to_string()
    } else {
        model.to_string()
    });
    let effort = agents::text(pick, "effortLabel");
    if !effort.is_empty() {
        parts.push(effort.to_string());
    }
    parts.join(" · ")
}

/// The words for a When usage runs low choice.
fn low_words(setup: &Value) -> String {
    let other = agents::text(&setup["lowUsage"], "otherAgentLabel");
    match agents::text(&setup["lowUsage"], "choice") {
        "switch" => format!(
            "switch new threads to {}, its main model by kind of work",
            if other.is_empty() {
                "another agent"
            } else {
                other
            }
        ),
        "stay" => "stay on the same agent; new threads wait for the reset".to_string(),
        _ => "ask the user before switching agent".to_string(),
    }
}

/// `show [--json]`: the setup every coordinator's threads use.
fn show(parsed: &ParsedArgs) -> CliResult<()> {
    let flags = server_flags(&parsed.flags);
    let settings = read_settings(&flags)?;
    let setup = &settings["setup"];
    if parsed.flags.truthy("json") {
        print_json(&json!({ "setup": setup, "computers": settings["computers"] }));
        return Ok(());
    }
    println!("The shared setup (Settings > Coordinators; `setup threads` and `setup low-usage` ask the user first):");
    for (key, flag, words) in [
        ("large", "large", "Large work"),
        ("hard", "focused", "Focused work"),
        ("simple", "simple", "Simple work"),
    ] {
        println!(
            "  {words}: {} (start-thread --work {flag})",
            pick_words(&setup["work"][key])
        );
    }
    println!("  When usage runs low: {}.", low_words(setup));
    match setup["weeklyCap"].as_f64() {
        Some(cap) => println!(
            "  Weekly cap: start-thread never picks an account at or over {}% of its weekly window.",
            cap.round()
        ),
        None => println!("  Weekly cap: none."),
    }
    let allowed: Vec<&str> = settings["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|computer| computer["allowed"] == true)
        .filter_map(|computer| computer["name"].as_str())
        .collect();
    // A gxserver older than the rules only knows on and off.
    let rule_words =
        |rule: &str| crate::free_computers::rules::Rule::from_word(rule).map(|rule| rule.label());
    let ruled: Vec<String> = settings["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|computer| {
            let rule = rule_words(computer["rule"].as_str()?)?;
            Some(format!("{}: {rule}", computer["name"].as_str()?))
        })
        .collect();
    if ruled.is_empty() {
        println!("  Computers threads may run on: {}.", allowed.join(", "));
        return Ok(());
    }
    println!("  When agents may start work: {}.", ruled.join(", "));
    println!(
        "  The user is away after {} minutes without input. Kept free: {} GB of memory, {} GB of storage.",
        settings["awayAfterMinutes"], settings["keepFree"]["memoryGb"], settings["keepFree"]["storageGb"]
    );
    println!("  ghostex computers shows which are free now.");
    Ok(())
}

/// `welcome`: a new coordinator's first reply line, written from the shared setup.
fn welcome(parsed: &ParsedArgs) -> CliResult<()> {
    let settings = read_settings(&server_flags(&parsed.flags))?;
    println!(
        "Start your first reply with these lines, word for word, then do what the user asked:"
    );
    println!();
    println!("{}", agents::text(&settings["setup"], "firstReplyLine"));
    Ok(())
}

/// `explain [--json] [--browser]`: shows the How coordinators work page Ghostex ships in this
/// chat, the way `ghostex show` does (only when the user asks for it: Settings > Coordinators
/// links it, and it is never pushed into Needs you on its own).
fn explain(args: &[String]) -> CliResult<()> {
    let path = crate::coordinators::coordinator_flow_page_file(&gxserver_root());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            CliError::Other(format!("Could not make {}: {error}", parent.display()))
        })?;
    }
    if std::fs::read_to_string(&path).ok().as_deref() != Some(COORDINATOR_FLOW_PAGE_HTML) {
        std::fs::write(&path, COORDINATOR_FLOW_PAGE_HTML).map_err(|error| {
            CliError::Other(format!("Could not write {}: {error}", path.display()))
        })?;
    }
    let mut show_args = vec![path.to_string_lossy().into_owned()];
    show_args.extend(args.iter().cloned());
    crate::ghostex_cli::show::show_shipped_page(&show_args)
}
