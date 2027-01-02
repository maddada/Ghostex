//! `ghostex coordinator setup`: the setup every coordinator shares, kept by gxserver
//! (coordinators/settings.rs) and changed by the user in Settings > Coordinators. `show` prints it,
//! `threads`, `carry-on` and `low-usage` change it when the user asks (agent_controls.rs), `case` gives
//! a case of this coordinator's Control panel its models, `welcome` prints a new coordinator's first
//! reply line, and `explain` shows the How coordinators work page Ghostex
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
        "threads" | "low-usage" | "carry-on" => {
            crate::ghostex_cli::agent_controls::thread_setup(verb, &parsed)
        }
        "case" => {
            let (row, flags) = super::command::target_coordinator(&parsed)?;
            crate::ghostex_cli::agent_controls::case_setup(&row, &parsed, &flags)
        }
        "kind" => {
            // Only `--here` is about one coordinator.
            let (row, mut flags) = if parsed.flags.truthy("here") {
                super::command::target_coordinator(&parsed)?
            } else {
                (Value::Null, server_flags(&parsed.flags))
            };
            flags.insert_bool("json", parsed.flags.truthy("json"));
            crate::ghostex_cli::agent_controls::kind_setup(&row, &parsed, &flags)
        }
        // Removed on 2026-12-24 (thread_account.rs); an agent's older notes may still name it.
        "weekly-cap" => Err(CliError::Other(
            "Ghostex has no weekly cap any more. start-thread picks the account with the most room left.".into(),
        )),
        "page" | "save" | "copy" | "suggest" => Err(CliError::Other(MOVED.into())),
        other => Err(CliError::Other(format!(
            "Unknown setup command: {other}. Use show, threads, kind, carry-on, case, low-usage, welcome or explain (ghostex coordinator setup --help)."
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

/// [`read_settings`] as they count for one coordinator, with what its Control panel has instead.
pub(super) fn read_settings_for(flags: &Flags, coordinator: &Value) -> CliResult<Value> {
    let params = json!({ "coordinator": {
        "projectId": coordinator["projectId"],
        "sessionId": coordinator["sessionId"],
    } });
    call_gxserver_rpc("/api/readCoordinatorSettings", &params, flags)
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

/// The models of a kind of work (its key in the setup), in the order they are used.
pub(super) fn models_of(setup: &Value, key: &str) -> Vec<Value> {
    std::iter::once(&setup["work"][key])
        .chain(setup["then"][key].as_array().into_iter().flatten())
        .filter(|pick| !agents::text(pick, "agent").is_empty())
        .cloned()
        .collect()
}

/// The kinds of work a setup has; a gxserver from before own kinds only knows the three fixed ones.
fn kinds_of(setup: &Value) -> Vec<Value> {
    if let Some(kinds) = setup["allKinds"].as_array() {
        return kinds.clone();
    }
    ["large", "hard", "simple"]
        .iter()
        .zip(crate::coordinators::kinds::FIXED_NAMES)
        .map(|(key, name)| json!({ "id": key, "name": name, "models": models_of(setup, key) }))
        .collect()
}

/// "Simple work: Claude · Opus 5.6 · Low (start-thread --work simple)", with what else a kind says.
fn kind_line(kind: &Value) -> String {
    let models: Vec<String> = kind["models"]
        .as_array()
        .into_iter()
        .flatten()
        .map(pick_words)
        .collect();
    let most_left = kind["mostLeft"] == true;
    let name = agents::text(kind, "name");
    let word = match agents::text(kind, "id") {
        "hard" => "focused".to_string(),
        id @ ("large" | "simple") => id.to_string(),
        _ => crate::ghostex_cli::rpc::shell_quote(name),
    };
    let mut line = format!(
        "{name}: {} (start-thread --work {word})",
        models.join(if most_left { ", " } else { ", then " })
    );
    let when = agents::text(kind, "when");
    if !when.is_empty() {
        line.push_str(&format!("\n    For: {when}"));
    }
    if kind["otherProvider"] == true {
        line.push_str("\n    Another provider than the one that did the work.");
    }
    if most_left {
        line.push_str("\n    The one with most left to use before its reset starts.");
    }
    if kind["only"] == true {
        line.push_str("\n    Only in this coordinator.");
    }
    line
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
    // As it counts for the coordinator that asks, with what its Control panel has instead.
    let (settings, own) = match super::command::target_coordinator(parsed) {
        Ok((row, flags)) => (read_settings_for(&flags, &row)?, true),
        Err(_) => (read_settings(&server_flags(&parsed.flags))?, false),
    };
    let setup = &settings["setup"];
    if parsed.flags.truthy("json") {
        print_json(&json!({ "setup": setup, "computers": settings["computers"] }));
        return Ok(());
    }
    println!(
        "{} (`setup threads`, `setup kind` and `setup low-usage` ask the user first):",
        if own {
            "What new threads use here (Settings > Coordinators, with what this coordinator's Control panel changes)"
        } else {
            "The shared setup (Settings > Coordinators)"
        }
    );
    let kinds = kinds_of(setup);
    for kind in &kinds {
        println!("  {}", kind_line(kind));
    }
    if kinds.iter().any(|kind| {
        kind["models"]
            .as_array()
            .is_some_and(|models| models.len() > 1)
    }) {
        println!(
            "  Each list uses the first model with room unless it starts with the one with most left to use. A thread whose model runs out while it works {}.",
            if setup["carryOn"] == false {
                "waits, and its card offers the next one"
            } else {
                "goes on with the next one by itself"
            }
        );
    }
    println!("  When usage runs low: {}.", low_words(setup));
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
        "  The user is away after {} minutes without input, or 2 after less than a minute of use. Kept free: {} GB of memory, {} GB of storage.",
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
