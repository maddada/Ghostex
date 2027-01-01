//! Coordinator-side panel operations. `set` and `undo` change the harmless switches at once
//! (coordinators/control_direct.rs decides which); only the owner's editor applies a proposal.
use super::command::{flag_text, target_coordinator};
use crate::ghostex_cli::{
    agents,
    args::{read_body_file, Flags, ParsedArgs},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};
use serde_json::{json, Value};
const ENDPOINT: &str = "/api/coordinatorControlPanel";

fn request(row: &Value, op: &str, parsed: &ParsedArgs) -> Value {
    json!({"projectId":row["projectId"],"sessionId":row["sessionId"],"op":op,"item":flag_text(&parsed.flags,"item"),"newThread":parsed.flags.truthy("newThread"),"revision":flag_text(&parsed.flags,"revision"),"rule":flag_text(&parsed.flags,"rule"),"computer":flag_text(&parsed.flags,"computer"),"light":parsed.flags.truthy("light"),"releaseInstall":parsed.flags.truthy("installRelease")})
}
pub(super) fn panel(raw_args: &[String], parsed: &ParsedArgs) -> CliResult<()> {
    let op = parsed.rest.first().map(String::as_str).unwrap_or("show");
    if op != "resolve" {
        crate::ghostex_cli::computers::refuse_other_computer(
            raw_args,
            &format!("ghostex coordinator panel {op}"),
        )?;
    }
    let (row, flags) = target_coordinator(parsed)?;
    if !matches!(
        op,
        "show" | "set" | "undo" | "changes" | "resolve" | "propose"
    ) {
        return Err(CliError::Other(
            "Use panel show, set, undo, changes, resolve or propose.".into(),
        ));
    }
    if matches!(op, "set" | "undo" | "changes") {
        return direct(&row, op, parsed, &flags);
    }
    if op == "resolve" {
        let view = super::command::read_view(&row, &flags)?;
        let (launch, _) = super::threads::resolve_launch(&row, &view, &flags, parsed)?;
        let (target, remote) = super::threads::thread_computer_flags(&launch.parsed, &flags)?;
        let (pick, reason) = super::threads::thread_pick(&launch, &view, &flags)?;
        agents::require_launchable_agent(
            agents::text(&pick, "agentId"),
            parsed.flags.truthy("allowHidden"),
            &target,
        )?;
        launch.check(&flags, remote.as_deref(), &target, &pick)?;
        print_json(
            &json!({"revision":launch.pick["revision"],"computer":launch.pick["computer"],"rule":launch.pick["rule"],"reason":reason,"selection":pick}),
        );
        return Ok(());
    }
    let mut body = request(&row, op, parsed);
    if op == "propose" {
        let path = flag_text(&parsed.flags, "bodyFile").ok_or_else(|| {
            CliError::Other("Provide a JSON patch with --body-file <file|->.".into())
        })?;
        let s = read_body_file(&path, "control panel proposal").map_err(CliError::Other)?;
        body["patch"] = serde_json::from_str(&s)
            .map_err(|e| CliError::Other(format!("Invalid proposal: {e}")))?;
    }
    let mut reply = call_gxserver_rpc(ENDPOINT, &body, &flags)?;
    if op == "show" && !parsed.flags.truthy("json") {
        reply = json!({
            "revision": reply["revision"],
            "cases": reply["draft"]["config"]["rules"],
            "fallback": reply["draft"]["config"]["fallback"],
            "sharedStandingRules": reply["draft"]["sharedStandingRules"],
            "standingRules": reply["draft"]["standingRules"],
            "hardGuards": reply["hardGuards"],
            "sharedWork": reply["shared"]["work"],
            "computers": reply["computers"],
            "settings": settings_summary(&reply["settings"]),
            "pending": reply["pending"]["id"],
        });
    }
    print_json(&reply);
    Ok(())
}

/// `{"work-items": "on (default)", ...}`: this is read before every launch, so it stays
/// short. `--json` has the defaults and who may change each one.
fn settings_summary(settings: &Value) -> Value {
    settings
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let value = agents::text(row, "value");
            let shown = if row["setHere"] == true || value == "default" {
                value.to_string()
            } else {
                format!("{value} (default)")
            };
            (agents::text(row, "name").to_string(), json!(shown))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

const SEE_IT: &str = "Control panel > Tools & checks > Recent changes";

/// `panel set <switch> <on|off|default>`, `panel undo [<number>]` and `panel changes`.
fn direct(row: &Value, op: &str, parsed: &ParsedArgs, flags: &Flags) -> CliResult<()> {
    let arg = |index: usize| parsed.rest.get(index).map(String::as_str);
    let mut body = json!({"projectId": row["projectId"], "sessionId": row["sessionId"], "op": op});
    match op {
        "set" => {
            // The value comes last, so a name may be typed with spaces.
            let words = parsed.rest.get(1..).unwrap_or_default();
            let Some((value, name)) = words.split_last().filter(|(_, name)| !name.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator panel set <switch> <on|off|default>. `panel show` lists the switches.".into(),
                ));
            };
            body["setting"] = json!(name.join(" "));
            body["value"] = json!(value);
        }
        "undo" => {
            if let Some(number) = arg(1) {
                body["number"] = json!(number.trim_start_matches('#').parse::<u64>().map_err(
                    |_| CliError::Other(
                        "Usage: ghostex coordinator panel undo [<number>]. `panel changes` lists the numbers.".into()
                    )
                )?);
            }
        }
        _ => {}
    }
    let reply = call_gxserver_rpc(ENDPOINT, &body, flags)?;
    if parsed.flags.truthy("json") {
        print_json(&reply);
        return Ok(());
    }
    if op == "changes" {
        let changes = reply["changes"].as_array().cloned().unwrap_or_default();
        if changes.is_empty() {
            println!("No direct changes yet.");
        }
        for change in changes {
            println!("{}", change_line(&change));
        }
        return Ok(());
    }
    let label = agents::text(&reply, "label");
    let value = agents::text(&reply, "value");
    if reply["changed"] != true {
        println!("{label} is already {value}. Nothing changed.");
    } else if op == "undo" {
        println!("Undone: {label} is {value} again.");
    } else {
        let was = agents::text(&reply, "was");
        println!("{label} is now {value} (was {was}).");
        if reply["by"] == "coordinator" {
            println!("Tell the user; they see it in {SEE_IT} and can undo it there.");
        }
        if reply["by"] == "you" || reply["undoIsTheUsers"] != true {
            println!(
                "To undo it: ghostex coordinator panel undo {}",
                reply["number"]
            );
        }
    }
    if reply["clearedProposal"] == true {
        println!("The proposal waiting for the same change was cleared.");
    }
    Ok(())
}

/// "3. Work items: on to off, by the coordinator, 2026-12-24T14:05:00.000Z (undone by the user)".
fn change_line(change: &Value) -> String {
    let who = |by: &str| {
        if by == "you" {
            "the user"
        } else {
            "the coordinator"
        }
    };
    let state = |on: &Value| if *on == true { "on" } else { "off" };
    let undone = agents::text(change, "undoneBy");
    let undone = if undone.is_empty() {
        String::new()
    } else {
        format!(" (undone by {})", who(undone))
    };
    format!(
        "{}. {}: {} to {}, by {}, {}{undone}",
        change["number"],
        agents::text(change, "label"),
        state(&change["wasOn"]),
        state(&change["isOn"]),
        who(agents::text(change, "by")),
        agents::text(change, "at"),
    )
}

/// Manages generic event-triggered standing rules for this coordinator (`ghostex coordinator rule`).
pub(super) fn rule(parsed: &ParsedArgs) -> CliResult<()> {
    let (row, flags) = target_coordinator(parsed)?;
    let op = parsed.rest.first().map(String::as_str).unwrap_or("list");
    let wants_json = parsed.flags.truthy("json");
    match op {
        "list" => {
            let reply = call_gxserver_rpc(
                ENDPOINT,
                &json!({
                    "projectId": row["projectId"],
                    "sessionId": row["sessionId"],
                    "op": "ruleList",
                }),
                &flags,
            )?;
            if wants_json {
                print_json(&reply);
                return Ok(());
            }
            let shared_rules = reply["sharedRules"].as_array().cloned().unwrap_or_default();
            let rules = reply["rules"].as_array().cloned().unwrap_or_default();
            if shared_rules.is_empty() && rules.is_empty() {
                println!("Standing rules: none. Add one with: ghostex coordinator rule add [--shared] --when <always|after-merge|after-done|after-approval|before-done|when-unowned> \"<rule>\"");
                return Ok(());
            }
            let print_rule = |r: &Value| {
                let id = r["id"].as_str().unwrap_or_default();
                let when = r["when"].as_str().unwrap_or("always");
                let text = r["text"].as_str().unwrap_or_default();
                let status = if r["confirmed"] == true {
                    "active".to_string()
                } else {
                    let tag = r["confirmTag"].as_str().unwrap_or_default();
                    if tag.is_empty() {
                        "pending, no confirmation card: add the same rule again to retry"
                            .to_string()
                    } else {
                        format!("pending confirmation ({tag})")
                    }
                };
                println!("  {id} [{when}] ({status}): {text}");
            };
            if !shared_rules.is_empty() {
                println!("Shared across this project:");
                for r in &shared_rules {
                    print_rule(r);
                }
            }
            if !rules.is_empty() {
                if !shared_rules.is_empty() {
                    println!("This coordinator:");
                }
                for r in &rules {
                    print_rule(r);
                }
            }
            Ok(())
        }
        "add" => {
            let when = flag_text(&parsed.flags, "when").unwrap_or_else(|| "always".to_string());
            let mut words: Vec<String> = parsed.rest.get(1..).unwrap_or_default().to_vec();
            let is_shared = match parsed.flags.0.get("shared") {
                Some(crate::ghostex_cli::args::FlagValue::Text(captured)) => {
                    words.insert(0, captured.clone());
                    true
                }
                _ => parsed.flags.truthy("shared"),
            };
            let text_arg = words.join(" ");
            let text_val = flag_text(&parsed.flags, "text").unwrap_or(text_arg);
            if text_val.trim().is_empty() {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator rule add [--shared] [--when <trigger>] \"<rule text>\"".into(),
                ));
            }
            let reply = call_gxserver_rpc(
                ENDPOINT,
                &json!({
                    "projectId": row["projectId"],
                    "sessionId": row["sessionId"],
                    "op": "ruleAdd",
                    "shared": is_shared,
                    "when": when,
                    "text": text_val.trim(),
                }),
                &flags,
            )?;
            if wants_json {
                print_json(&reply);
                return Ok(());
            }
            let id = reply["rule"]["id"].as_str().unwrap_or_default();
            let trigger = reply["rule"]["when"].as_str().unwrap_or("always");
            let scope = if reply["shared"] == true {
                " (shared across this project)"
            } else {
                ""
            };
            if reply["needsConfirm"] == true {
                let tag = reply["confirmTag"].as_str().unwrap_or_default();
                if tag.is_empty() {
                    let reason = reply["confirmError"].as_str().unwrap_or("unknown reason");
                    println!(
                        "Saved {id} [{trigger}]{scope} as pending, but its confirmation card could not be posted: {reason} The rule stays off. Fix that, then add the same rule again to retry."
                    );
                } else {
                    println!(
                        "Saved {id} [{trigger}]{scope} as pending confirmation ({tag}). It activates once the user clicks Confirm rule. If they write a note beside that, it stays off unless the note is a plain yes: add the rule again the way the note says."
                    );
                }
            } else {
                println!("Activated standing rule {id} [{trigger}]{scope}.");
            }
            Ok(())
        }
        "remove" | "delete" | "rm" => {
            let mut words: Vec<String> = parsed.rest.get(1..).unwrap_or_default().to_vec();
            let is_shared = match parsed.flags.0.get("shared") {
                Some(crate::ghostex_cli::args::FlagValue::Text(captured)) => {
                    words.insert(0, captured.clone());
                    true
                }
                _ => parsed.flags.truthy("shared"),
            };
            let selector = words
                .first()
                .cloned()
                .or_else(|| flag_text(&parsed.flags, "id"))
                .ok_or_else(|| {
                    CliError::Other(
                        "Usage: ghostex coordinator rule remove [--shared] <SR1|PSR1>".into(),
                    )
                })?;
            let reply = call_gxserver_rpc(
                ENDPOINT,
                &json!({
                    "projectId": row["projectId"],
                    "sessionId": row["sessionId"],
                    "op": "ruleRemove",
                    "shared": is_shared,
                    "id": selector,
                }),
                &flags,
            )?;
            if wants_json {
                print_json(&reply);
                return Ok(());
            }
            if reply["removed"].is_null() {
                println!("No standing rule matching \"{selector}\".");
            } else {
                let id = reply["removed"]["id"].as_str().unwrap_or(&selector);
                println!("Removed standing rule {id}.");
            }
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown rule subcommand: {other}. Use rule list, rule add, or rule remove."
        ))),
    }
}
pub(super) struct Launch {
    pub parsed: ParsedArgs,
    pub pick: Value,
    /// The caller named the agent or the model, so the case's own list doesn't count.
    pub named: bool,
    /// The caller named the model itself (`parsed` has the case's filled in).
    pub named_model: bool,
    request: Value,
}
impl Launch {
    pub fn resolve(row: &Value, flags: &Flags, parsed: &ParsedArgs) -> CliResult<Self> {
        let mut body = request(row, "resolve", parsed);
        let pick = call_gxserver_rpc(ENDPOINT, &body, flags)?;
        body["revision"] = pick["revision"].clone();
        let mut out = parsed.clone();
        let id = agents::text(&pick["computer"], "id");
        if id.is_empty() {
            return Err(CliError::Other(
                "The coordinator could not resolve a computer.".into(),
            ));
        }
        if pick["local"] == true {
            out.flags.0.remove("computer");
        } else {
            out.flags.insert_text("computer", id)
        }
        let agent = agents::text(&pick, "agent");
        let same_agent = flag_text(&parsed.flags, "agent").is_none_or(|v| v == agent);
        if !agent.is_empty() && same_agent {
            out.flags.insert_text("agent", agent);
            let model = agents::text(&pick, "model");
            if !model.is_empty() && flag_text(&parsed.flags, "model").is_none_or(|v| v == model) {
                out.flags.insert_text("model", model);
                let effort = agents::text(&pick, "effort");
                if !effort.is_empty() && flag_text(&parsed.flags, "effort").is_none() {
                    out.flags.insert_text("effort", effort)
                }
            }
        }
        Ok(Self {
            named: ["agent", "model"]
                .iter()
                .any(|name| flag_text(&parsed.flags, name).is_some()),
            named_model: flag_text(&parsed.flags, "model").is_some(),
            pick,
            parsed: out,
            request: body,
        })
    }
    /// The case (or `--computer`) names any free computer, which is still to be picked.
    pub fn auto(&self) -> bool {
        self.pick["auto"] == true
    }
    pub fn check(
        &self,
        flags: &Flags,
        remote: Option<&str>,
        target: &Flags,
        create: &Value,
    ) -> CliResult<()> {
        let id = agents::text(&self.pick["computer"], "id");
        if remote
            != if self.pick["local"] == true {
                None
            } else {
                Some(id)
            }
        {
            return Err(CliError::Other(
                "Computer identity changed. Read the panel again.".into(),
            ));
        }
        let model = agents::text(create, "agentModel");
        if !model.is_empty() {
            let choices = super::command::options_view(target)?;
            let agent = agents::text(create, "agentId");
            let m = choices["agents"]
                .as_array()
                .and_then(|rows| rows.iter().find(|a| a["agentId"] == agent))
                .and_then(|a| a["models"].as_array())
                .and_then(|rows| rows.iter().find(|m| m["value"] == model));
            let effort = agents::text(create, "agentEffort");
            if m.is_none_or(|m| {
                !effort.is_empty()
                    && !m["threadEfforts"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|e| e["value"] == effort))
            }) {
                return Err(CliError::Other(format!(
                    "{agent} {model} {effort} is not offered on {}. No substitute was started.",
                    self.pick["computer"]["name"]
                )));
            }
        }
        // Each RPC has a fresh requestId. Compare only the decision the server returned.
        let latest = call_gxserver_rpc(ENDPOINT, &self.request, flags)?;
        if [
            "revision", "rule", "agent", "model", "effort", "then", "computer", "local",
        ]
        .iter()
        .any(|key| latest[*key] != self.pick[*key])
        {
            return Err(CliError::Other(
                "The panel changed before launch. Read it again.".into(),
            ));
        }
        Ok(())
    }
}
