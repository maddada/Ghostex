//! `ghostex gbots main-computer …`: the computer every GBot lives on, and moving GBots there
//! (server/src/gbots/main_computer/).

use serde_json::{json, Value};

use crate::ghostex_cli::{
    args::Flags,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

/// The main computer verbs' lines in `ghostex gbots --help`.
pub(crate) const MAIN_HELP: &str =
    "  ghostex gbots main-computer [--json]           Your main computer, where every GBot lives
                                                 and runs, and the GBots on your other computers
  ghostex gbots main-computer --use <computer>   Pick the main computer (Settings > Sync's pick,
                                                 for every computer and phone)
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

pub(crate) fn run_main(rest: &[String], flags: &Flags) -> CliResult<()> {
    let status = call_gxserver_rpc("/api/gbots", &json!({ "op": "main" }), flags)?;
    let answer = match rest.get(1).map(String::as_str) {
        None if flags.string_value("use").is_some() => {
            let wanted = flags.string_value("use").unwrap_or_default();
            let server_id = computer_id(&status, wanted)?;
            call_gxserver_rpc(
                "/api/gbots",
                &json!({ "op": "mainPick", "serverId": server_id }),
                flags,
            )?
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
