//! `ghostex gbots main-computer …`: the computer every GBot lives on, and moving GBots there
//! (server/src/gbots/main_computer/).

use std::io::IsTerminal;

use ghostex_gx_core::settings_sync::preview_marks;
use serde_json::{json, Value};

use crate::ghostex_cli::{
    args::Flags,
    computer_code::ask_yes_no,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

/// The main computer verbs' lines in `ghostex gbots --help`.
pub(crate) const MAIN_HELP: &str =
    "  ghostex gbots main-computer [--json]           Your main computer, where every GBot lives
                                                 and runs, and the GBots on your other computers
  ghostex gbots main-computer --use <computer> [--yes]
                                                 Pick the main computer (Settings > Sync's pick,
                                                 for every computer and phone). Shows which
                                                 settings change there and asks; --yes doesn't ask
  ghostex gbots main-computer move [--from <computer>] [--bots <name,name>]
                                                 Move GBots to the main computer (all of them
                                                 unless --bots names some); each finishes its
                                                 reply first, and an off computer is waited for
  ghostex gbots main-computer cancel             Stop the move
";

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A computer of the answer's list by name (case-blind) or server id.
fn computer_id(status: &Value, wanted: &str) -> CliResult<String> {
    status["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|computer| {
            text(computer, "serverId") == wanted || text(computer, "name").eq_ignore_ascii_case(wanted)
        })
        .map(|computer| text(computer, "serverId").to_string())
        .ok_or_else(|| {
            CliError::Other(format!(
                "There is no computer called {wanted}. Run `ghostex gbots main-computer` to see them."
            ))
        })
}

/// The ids of the GBots `names` lists (comma-separated), as the computer they live on knows them.
fn bot_ids(status: &Value, names: &str, flags: &Flags) -> CliResult<Vec<String>> {
    let _ = status;
    let list = call_gxserver_rpc("/api/gbots", &json!({ "op": "list" }), flags)?;
    names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            list["bots"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|bot| {
                    text(bot, "name").eq_ignore_ascii_case(name) || text(bot, "botId") == name
                })
                .map(|bot| text(bot, "botId").to_string())
                .ok_or_else(|| CliError::Other(format!("There is no GBot called {name} here.")))
        })
        .collect()
}

/// Which settings change on which computer when the main computer of `answer`
/// (`/api/previewSettingsSync`) is picked; `None` when none does.
fn what_changes(answer: &Value) -> Option<String> {
    let list = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    let main = text(&answer["main"], "name");
    let mut lines = Vec::new();
    if answer["main"]["known"] != json!(true) {
        lines.push(format!(
            "What changes isn't known: {main} has an older Ghostex or hasn't been on lately."
        ));
    }
    for category in list(answer, "categories") {
        let label = text(&category, "label");
        if category["merged"] == json!(true) {
            lines.push(format!(
                "{label}: what your computers have is put together. Where two differ, {main}'s is used."
            ));
        }
        for computer in list(&category, "computers") {
            let name = text(&computer, "name");
            if computer["known"] != json!(true) {
                lines.push(format!("{label} on {name}: not known yet."));
            }
            for change in list(&computer, "changes") {
                lines.push(format!(
                    "{label} on {name}: {} changes from {} to {}.",
                    text(&change, "title"),
                    text(&change, "from"),
                    text(&change, "to")
                ));
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    lines.push(
        "Each computer keeps a copy of its own first, and Go back in Settings > Sync brings it back."
            .to_string(),
    );
    Some(lines.join("\n"))
}

pub(crate) fn run_main(rest: &[String], flags: &Flags) -> CliResult<()> {
    let status = call_gxserver_rpc("/api/gbots", &json!({ "op": "main" }), flags)?;
    let answer = match rest.get(1).map(String::as_str) {
        None if flags.string_value("use").is_some() => {
            let wanted = flags.string_value("use").unwrap_or_default();
            let server_id = computer_id(&status, wanted)?;
            let mut pick = json!({ "op": "mainPick", "serverId": server_id });
            let mut answer = call_gxserver_rpc(
                "/api/previewSettingsSync",
                &json!({ "mainServerId": server_id }),
                flags,
            )?;
            let is_main = text(&status["main"], "serverId") == server_id;
            let mut asked = 0;
            loop {
                if let Some(changes) = what_changes(&answer).filter(|_| !is_main) {
                    if !flags.contains("yes") {
                        // With --json only the answer goes to stdout.
                        eprintln!("{changes}");
                        if !std::io::stdin().is_terminal() || flags.contains("json") {
                            return Err(CliError::Other(
                                "Nothing was changed. Add --yes to pick it.".to_string(),
                            ));
                        }
                        if !ask_yes_no(&format!(
                            "Make {} your main computer? [y/N] ",
                            text(&answer["main"], "name")
                        )) {
                            println!("Nothing was changed.");
                            return Ok(());
                        }
                    }
                }
                // The yes counts for the list that was shown.
                pick["seen"] = json!(preview_marks(&answer, |_| true));
                let mut picked = call_gxserver_rpc("/api/gbots", &pick, flags)?;
                if !picked["lookAgain"].is_object() {
                    break picked;
                }
                asked += 1;
                if asked == 3 {
                    return Err(CliError::Other(
                        "What changes is different each time, so nothing was changed. Try again in a moment."
                            .to_string(),
                    ));
                }
                eprintln!("Something changed meanwhile. This is what changes now:");
                answer = picked["lookAgain"].take();
            }
        }
        None => status,
        Some("move") => {
            let mut params = json!({ "op": "mainMove" });
            if let Some(from) = flags.string_value("from") {
                params["from"] = json!(computer_id(&status, from)?);
            }
            if let Some(names) = flags.string_value("bots") {
                params["bots"] = json!(bot_ids(&status, names, flags)?);
            }
            call_gxserver_rpc("/api/gbots", &params, flags)?
        }
        Some("cancel") => {
            call_gxserver_rpc("/api/gbots", &json!({ "op": "mainMoveCancel" }), flags)?
        }
        Some(other) => {
            return Err(CliError::Other(format!(
                "Unknown main-computer verb {other}: use move or cancel, or --use <computer>."
            )))
        }
    };
    if flags.contains("json") {
        print_json(&answer);
        return Ok(());
    }
    match answer["main"].as_object() {
        Some(main) => println!(
            "Main computer: {}{}{}.",
            main.get("name").and_then(Value::as_str).unwrap_or_default(),
            if main.get("thisComputer") == Some(&json!(true)) {
                " (this computer)"
            } else {
                ""
            },
            if main.get("implicit") == Some(&json!(true)) {
                ", your only computer"
            } else {
                ""
            },
        ),
        None => println!(
            "No main computer yet. Pick one: ghostex gbots main-computer --use <computer>."
        ),
    }
    for computer in answer["computers"].as_array().into_iter().flatten() {
        let bots = match computer["bots"].as_u64() {
            Some(count) => format!("{count} GBot{}", if count == 1 { "" } else { "s" }),
            None => "not connected".to_string(),
        };
        println!("  {}: {bots}", text(computer, "name"));
    }
    if let Some(job) = answer["move"].as_object() {
        println!(
            "Moving GBots from {} ({}):",
            job.get("fromName")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            job.get("state").and_then(Value::as_str).unwrap_or_default()
        );
        for bot in job
            .get("progress")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            println!("  {}: {}", text(bot, "name"), text(bot, "state"));
        }
        if let Some(message) = job.get("message").and_then(Value::as_str) {
            println!("  {message}");
        }
    }
    for away in answer["away"].as_array().into_iter().flatten() {
        println!(
            "{} GBot(s) live on {}: move them with `ghostex gbots main-computer move --from \"{}\"`.",
            away["bots"].as_u64().unwrap_or_default(),
            text(away, "name"),
            text(away, "name")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_names_every_setting_it_changes() {
        let answer = |changes: Value, known: bool| {
            json!({
                "main": { "name": "Atlas", "known": true },
                "categories": [{
                    "label": "Sounds",
                    "computers": [{ "name": "Laptop", "known": known, "changes": changes }],
                }],
            })
        };
        assert_eq!(what_changes(&answer(json!([]), true)), None);
        let change = json!([{ "title": "Sound volume", "from": "100", "to": "40" }]);
        let says = what_changes(&answer(change, true)).unwrap();
        assert!(
            says.starts_with("Sounds on Laptop: Sound volume changes from 100 to 40.\n"),
            "{says}"
        );
        let says = what_changes(&answer(json!([]), false)).unwrap();
        assert!(
            says.starts_with("Sounds on Laptop: not known yet.\n"),
            "{says}"
        );
    }
}
