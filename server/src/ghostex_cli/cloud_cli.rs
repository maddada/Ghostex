//! `ghostex cloud`: Cloud Boxes from the command line. The work happens in gxserver
//! (`/api/cloudBoxes`, server/src/cloud_boxes/), the same calls Settings, the new-chat tray and
//! the phone make; every verb takes `--json` for the contract's JSON.

use std::time::{Duration, Instant};

use crate::ghostex_cli::{
    args::{parse_args, Flags, ParsedArgs},
    output::print_json,
    rpc::{self, call_gxserver_rpc, CliError, CliResult},
};
use ghostex_gx_protocol::cloud_box::{setting_keys, CLOUD_BOXES_ROUTE};
use serde_json::{json, Map, Value};

const HELP: &str =
    "Run agent sessions on Cloud Boxes (Instabox, Boat, Agent 37, or the Local Docker provider).

USAGE
  ghostex cloud providers [--json]
  ghostex cloud connect <instabox|boat|agent37> [--key-stdin | --key <api-key>] [--email <email>] [--no-browser]
                        [--for \"<what the key is for>\"] [--json]
  ghostex cloud disconnect <provider> [--json]
  ghostex cloud sizes [--provider <provider>] [--json]
  ghostex cloud list [--project <project-id>] [--all] [--json]
  ghostex cloud show <box-id> [--json]
  ghostex cloud create --project <project-id> [--snapshot <id|name>] [--provider <provider>]
                       [--size <2x4>] [--blank] [--idempotency-key <key>] [--why \"<reason>\"]
                       [--wait] [--json]
  ghostex cloud resume <box-id> [--why \"<reason>\"] [--wait] [--json]
  ghostex cloud stop <box-id> [--json]
  ghostex cloud delete <box-id> [--force] [--json]
  ghostex cloud connect-info <box-id> --json
  ghostex cloud attach <box-id> <project-id> <session-id>
  ghostex cloud snapshots [--project <project-id>] [--json]
  ghostex cloud snapshot save <box-id> [--name <name>] [--default | --replace-default] [--json]
  ghostex cloud snapshot default <snapshot-id> [--json]
  ghostex cloud snapshot delete <snapshot-id> [--json]
  ghostex cloud project <project-id> [--json]
  ghostex cloud spend [--refresh] [--json]
  ghostex cloud cap <dollars>|off
  ghostex cloud purpose <provider> \"<what its key is for>\"

  ghostex cloud run -- <command>     one heavy command of this project on a box, while you work here
  ghostex cloud look | runs | drop | keep-here | limit | projects | guide     (ghostex cloud run --help)

  A box is a machine at your provider running Ghostex, where an agent works on its
  own branch. create returns at once with the box starting; --wait waits until it
  runs (or fails). Sending a message to a stopped box's session wakes it; resume
  does the same by hand. A box you start this way counts toward the daily limit until it
  stops; past the limit, or when its price isn't known, the user gets a card first and the
  command waits for it (--why puts your reason on the card). delete refuses a box with unpushed work unless --force.
  cap sets the monthly spending cap: at 80% Ghostex warns, at 100% it refuses new
  boxes, and running boxes keep running. attach makes this terminal the session's
  terminal on a running box (the ids are the box's own, as `ghostex cloud show` lists
  them); it does not wake a stopped box. An Instabox box for chats has one fixed size
  (4x8), so create refuses any other --size there. sizes shows what every size costs an hour, spend
  what each box cost today and in the last 7 days. --for keeps the user's words for what they added
  the key for, so agents know; purpose changes them later.

EXAMPLES
  ghostex cloud connect instabox
  ghostex cloud connect boat --key-stdin < boat.key
  ghostex cloud connect agent37 --key-stdin < agent37.key
  ghostex cloud create --project P1 --wait
  ghostex cloud list
";

const WAIT_LIMIT: Duration = Duration::from_secs(600);

pub(crate) fn run(args: &[String]) -> CliResult<()> {
    if args
        .first()
        .is_some_and(|verb| super::cloud_runs::is_verb(verb))
    {
        return super::cloud_runs::run(args);
    }
    let parsed = parse_args(args);
    let mut flags = parsed.flags.clone();
    if flags.contains("help") || flags.contains("h") || parsed.rest.is_empty() {
        print!("{HELP}");
        return Ok(());
    }
    // Creating a local box may pull an image; resume and delete run commands on the box.
    if !flags.contains("timeout") && !flags.contains("timeoutMs") {
        flags.insert_text("timeout", "120000");
    }
    let json_output = flags.contains("json");
    let rest = &parsed.rest;
    // What starts a box starts none when a word of it isn't known.
    match rest[0].as_str() {
        "create" => check_words(
            "cloud create",
            &parsed,
            1,
            &[
                "project",
                "projectId",
                "snapshot",
                "provider",
                "size",
                "blank",
                "idempotencyKey",
                "why",
                "wait",
                "json",
            ],
        )?,
        "resume" => check_words("cloud resume", &parsed, 2, &["why", "wait", "json"])?,
        _ => {}
    }
    let arg = |index: usize, what: &str| -> CliResult<String> {
        rest.get(index).cloned().ok_or_else(|| {
            CliError::Other(format!("ghostex cloud {} needs {what}.\n\n{HELP}", rest[0]))
        })
    };
    let request = |action: &str, mut params: Map<String, Value>| -> CliResult<Value> {
        params.insert("action".to_string(), json!(action));
        call_gxserver_rpc(CLOUD_BOXES_ROUTE, &Value::Object(params), &flags)
    };
    let mut params = Map::new();
    let result = match rest[0].as_str() {
        "providers" => {
            let result = request("providers", params)?;
            if !json_output {
                print_providers(&result);
                return Ok(());
            }
            result
        }
        "connect" => {
            params.insert("provider".into(), json!(arg(1, "a provider")?));
            let key = if flags.contains("keyStdin") {
                use std::io::IsTerminal;
                if flags.contains("tokenStdin")
                    || flags.contains("key")
                    || std::io::stdin().is_terminal()
                {
                    return Err(CliError::Other(
                        "Pipe a key into --key-stdin without --key or --token-stdin.".into(),
                    ));
                }
                let mut input = String::new();
                std::io::stdin()
                    .read_line(&mut input)
                    .map_err(|_| CliError::Other("Couldn't read the API key.".into()))?;
                if input.trim().is_empty() {
                    return Err(CliError::Other("The API key is empty.".into()));
                }
                Some(input.trim().to_string())
            } else {
                flags.string_value("key").map(str::to_owned)
            };
            if let Some(key) = key {
                params.insert("key".into(), json!(key));
                params.insert("method".into(), json!("key"));
            }
            if let Some(email) = flags.string_value("email") {
                params.insert("email".into(), json!(email));
            }
            if flags.contains("noBrowser") {
                params.insert("openBrowser".into(), json!(false));
            }
            let mut result = request("connect", params)?;
            while result["state"] == "connecting" {
                if !json_output {
                    if let Some(url) = result["authUrl"].as_str() {
                        eprintln!("Finish signing in at {url}");
                    }
                    if let Some(code) = result["userCode"].as_str() {
                        eprintln!("Type this code there: {code}");
                    }
                }
                std::thread::sleep(Duration::from_secs(2));
                let mut status = Map::new();
                status.insert("provider".into(), result["provider"].clone());
                status.insert("connectId".into(), result["connectId"].clone());
                result = request("connectStatus", status)?;
            }
            // A sign-in that failed leaves the key that was there, and what it is for.
            let purpose = flags
                .string_value("for")
                .filter(|_| result["state"] == "connected");
            if let Some(purpose) = purpose {
                let mut params = Map::new();
                params.insert("provider".into(), json!(arg(1, "a provider")?));
                params.insert("purpose".into(), json!(purpose));
                request("runPurpose", params)?;
            }
            result
        }
        "disconnect" => {
            params.insert("provider".into(), json!(arg(1, "a provider")?));
            request("disconnect", params)?
        }
        "sizes" => {
            if let Some(provider) = flags.string_value("provider") {
                params.insert("provider".into(), json!(provider));
            }
            let result = request("sizes", params)?;
            if !json_output {
                print_prices(&result);
                return Ok(());
            }
            result
        }
        "list" | "ls" => {
            if let Some(project) = flags.string_value("project") {
                params.insert("projectId".into(), json!(project));
            }
            if flags.contains("all") {
                params.insert("includeDeleted".into(), json!(true));
            }
            let result = request("list", params)?;
            if !json_output {
                print_boxes(&result);
                return Ok(());
            }
            result
        }
        "show" | "get" => {
            params.insert("boxId".into(), json!(arg(1, "a box id")?));
            request("get", params)?
        }
        "create" => {
            let project = flags
                .string_value("project")
                .or_else(|| flags.string_value("projectId"))
                .ok_or_else(|| {
                    CliError::Other(format!(
                        "ghostex cloud create needs --project <project-id>.\n\n{HELP}"
                    ))
                })?;
            params.insert("projectId".into(), json!(project));
            for (flag, key) in [
                ("snapshot", "snapshotId"),
                ("provider", "provider"),
                ("size", "size"),
                ("idempotencyKey", "idempotencyKey"),
            ] {
                if let Some(value) = flags.string_value(flag) {
                    params.insert(key.into(), json!(value));
                }
            }
            if flags.contains("blank") {
                params.insert("blank".into(), json!(true));
            }
            if let Some(why) = flags.string_value("why") {
                params.insert("why".into(), json!(why));
            }
            let result = request("create", params)?;
            maybe_wait(result, &flags, &request)?
        }
        "resume" => {
            params.insert("boxId".into(), json!(arg(1, "a box id")?));
            if let Some(why) = flags.string_value("why") {
                params.insert("why".into(), json!(why));
            }
            let result = request("resume", params)?;
            maybe_wait(result, &flags, &request)?
        }
        "stop" => {
            params.insert("boxId".into(), json!(arg(1, "a box id")?));
            request("stop", params)?
        }
        "delete" | "rm" => {
            params.insert("boxId".into(), json!(arg(1, "a box id")?));
            if flags.contains("force") {
                params.insert("force".into(), json!(true));
            }
            request("delete", params)?
        }
        "attach" => {
            return super::cloud_attach::attach(
                &arg(1, "a box id")?,
                &arg(2, "the session's project id on the box")?,
                &arg(3, "the session id on the box")?,
                &flags,
            );
        }
        "connect-info" => {
            params.insert("boxId".into(), json!(arg(1, "a box id")?));
            request("connectInfo", params)?
        }
        "snapshots" => {
            if let Some(project) = flags.string_value("project") {
                params.insert("projectId".into(), json!(project));
            }
            request("snapshots", params)?
        }
        "snapshot" => match rest.get(1).map(String::as_str) {
            Some("save") => {
                params.insert("boxId".into(), json!(arg(2, "a box id")?));
                if let Some(name) = flags.string_value("name") {
                    params.insert("name".into(), json!(name));
                }
                if flags.contains("default") {
                    params.insert("makeDefault".into(), json!(true));
                }
                if flags.contains("replaceDefault") {
                    params.insert("replaceDefault".into(), json!(true));
                }
                request("saveSnapshot", params)?
            }
            Some("default") => {
                params.insert("snapshotId".into(), json!(arg(2, "a snapshot id")?));
                request("setDefaultSnapshot", params)?
            }
            Some("delete") => {
                params.insert("snapshotId".into(), json!(arg(2, "a snapshot id")?));
                request("deleteSnapshot", params)?
            }
            _ => {
                return Err(CliError::Other(format!(
                    "ghostex cloud snapshot needs save, default or delete.\n\n{HELP}"
                )))
            }
        },
        "project" => {
            params.insert("projectId".into(), json!(arg(1, "a project id")?));
            request("projectSettings", params)?
        }
        "spend" => {
            if flags.contains("refresh") {
                params.insert("refresh".into(), json!(true));
            }
            let mut result = request("spend", params)?;
            let costs = request("costs", Map::new())?;
            if !json_output {
                print_spend(&result);
                print_costs(&costs);
                return Ok(());
            }
            result["lastDays"] = costs;
            result
        }
        "cap" => {
            let value = arg(1, "a dollar amount or off")?;
            // The setting's 0 means off (packages/settings-catalog pages/cloud_boxes.rs).
            let value = if value == "off" {
                "0".to_string()
            } else {
                value
            };
            return crate::ghostex_cli::settings::settings_command(&[
                "set".to_string(),
                setting_keys::MONTHLY_CAP_USD.to_string(),
                value,
            ]);
        }
        other => {
            return Err(CliError::Other(format!(
                "Unknown cloud command: {other}\n\n{HELP}"
            )));
        }
    };
    if json_output {
        print_json(&result);
    } else if let Some(cloud_box) = result.get("box") {
        print_box_line(cloud_box);
        if result["reused"] == true {
            println!("(an existing box matched the idempotency key; nothing new was made)");
        }
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&result).unwrap_or_default()
        );
    }
    Ok(())
}

/// Refuses more than `words` plain words and flags that aren't in `known`. The flags that say which
/// gxserver to ask go everywhere.
pub(super) fn check_words(
    verb: &str,
    parsed: &ParsedArgs,
    words: usize,
    known: &[&str],
) -> CliResult<()> {
    let odd = parsed.rest.get(words).cloned().or_else(|| {
        let everywhere = |name: &str| rpc::TARGET_FLAGS.contains(&name);
        let flag = |name: &&String| !known.contains(&name.as_str()) && !everywhere(name);
        parsed
            .flags
            .0
            .keys()
            .find(flag)
            .map(|name| format!("--{name}"))
    });
    match odd {
        None => Ok(()),
        Some(odd) => Err(CliError::Other(format!(
            "`ghostex {verb}` doesn't know {odd}, so nothing was done. `ghostex cloud --help` and `ghostex cloud run --help` show what it takes."
        ))),
    }
}

/// With `--wait`, polls `get` until the box runs or fails.
fn maybe_wait(
    result: Value,
    flags: &Flags,
    request: &dyn Fn(&str, Map<String, Value>) -> CliResult<Value>,
) -> CliResult<Value> {
    if !flags.contains("wait") {
        return Ok(result);
    }
    let box_id = result["box"]["boxId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let started = Instant::now();
    let mut current = result;
    loop {
        let state = current["box"]["state"].as_str().unwrap_or_default();
        if matches!(state, "running" | "idle") {
            return Ok(current);
        }
        if state == "failed" {
            let why = current["box"]["stateDetail"]
                .as_str()
                .unwrap_or("the box failed to start");
            return Err(CliError::Other(format!("Box {box_id} failed: {why}")));
        }
        if started.elapsed() > WAIT_LIMIT {
            return Err(CliError::Other(format!(
                "Box {box_id} is still {state} after {} seconds.",
                WAIT_LIMIT.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_secs(1));
        let mut params = Map::new();
        params.insert("boxId".into(), json!(box_id));
        current = request("get", params)?;
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("-")
}

fn print_providers(result: &Value) {
    println!("PROVIDER\tSTATE\tAVAILABLE\tACCOUNT\tNOTE");
    for provider in result["providers"].as_array().into_iter().flatten() {
        println!(
            "{}\t{}\t{}\t{}\t{}",
            text(provider, "id"),
            text(provider, "state"),
            if provider["available"] == true {
                "yes"
            } else {
                "no"
            },
            text(provider, "accountLabel"),
            provider["unavailableReason"]
                .as_str()
                .or(provider["error"].as_str())
                .unwrap_or(""),
        );
    }
}

fn print_box_line(cloud_box: &Value) {
    println!(
        "{}\t{}\t{}\t{}\t{}",
        text(cloud_box, "boxId"),
        text(cloud_box, "name"),
        text(cloud_box, "provider"),
        text(cloud_box, "state"),
        cloud_box["stateDetail"].as_str().unwrap_or(""),
    );
}

fn print_boxes(result: &Value) {
    let boxes = result["boxes"].as_array().cloned().unwrap_or_default();
    if boxes.is_empty() {
        println!("No boxes.");
        return;
    }
    println!("BOX\tNAME\tPROVIDER\tSTATE\tPROJECT\tCOST");
    for cloud_box in boxes {
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}",
            text(&cloud_box, "boxId"),
            text(&cloud_box, "name"),
            text(&cloud_box, "provider"),
            text(&cloud_box, "state"),
            text(&cloud_box, "homeProjectId"),
            cloud_box["costTotalUsd"]
                .as_f64()
                .map(|usd| format!("${usd:.2}"))
                .unwrap_or_else(|| "-".into()),
        );
    }
}

/// Every size's price per hour, per service.
fn print_prices(result: &Value) {
    for prices in result["prices"].as_array().into_iter().flatten() {
        println!(
            "{} (prices on {}, {})",
            text(prices, "provider"),
            text(prices, "asOf"),
            text(prices, "url")
        );
        println!("SIZE\tCPU AND MEMORY\tPER HOUR\tNOTE");
        for size in prices["sizes"].as_array().into_iter().flatten() {
            let uses = match size["heavyWork"].as_u64() {
                Some(1) => Some("builds and tests".to_string()),
                Some(_) => Some("builds and tests, when the bigger one can't be had".to_string()),
                None => None,
            };
            let needs = size["needs"]
                .as_str()
                .map(|plan| format!("needs its {plan}"));
            let note = uses.into_iter().chain(needs).collect::<Vec<_>>().join(", ");
            println!(
                "{}\t{}\t${:.4}\t{note}",
                text(size, "id"),
                text(size, "label"),
                size["usdPerHour"].as_f64().unwrap_or_default(),
            );
        }
        println!("{} {}\n", text(prices, "plan"), text(prices, "free"));
    }
}

/// What each box cost today and in the last seven days.
fn print_costs(costs: &Value) {
    let boxes = costs["boxes"].as_array().cloned().unwrap_or_default();
    let usd = |value: &Value, about: bool| match value.as_f64() {
        Some(usd) if usd > 0.0 && usd < 0.005 => "<$0.01".to_string(),
        Some(usd) => format!("{}${usd:.2}", if about { "≈" } else { "" }),
        None => "-".to_string(),
    };
    println!(
        "Your boxes: {} today · {} in the last 7 days",
        usd(&costs["todayUsd"], false),
        usd(&costs["weekUsd"], false)
    );
    for other in costs["others"].as_array().into_iter().flatten() {
        if other["weekUsd"].as_f64().unwrap_or(0.0) >= 0.005 {
            println!(
                "Not made by Ghostex ({}): {} today (UTC) · {} in the last 7 days",
                text(other, "provider"),
                usd(&other["todayUsd"], false),
                usd(&other["weekUsd"], false)
            );
        }
    }
    if boxes.is_empty() {
        return;
    }
    println!("\nBOX\tPROVIDER\tSIZE\tPROJECT\tTODAY\t7 DAYS\tHOURS\tMADE");
    let mut about = false;
    let mut utc = false;
    for one in &boxes {
        let own = matches!(one["from"].as_str(), Some("hours" | "ghostex"));
        about |= own;
        utc |= one["provider"] == "agent37" && one["from"] == "service";
        let made = one["createdMs"]
            .as_i64()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|at| {
                at.with_timezone(&chrono::Local)
                    .format("%d %b %H:%M")
                    .to_string()
            });
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}{}",
            text(one, "name"),
            text(one, "provider"),
            text(one, "size"),
            text(one, "project"),
            usd(&one["todayUsd"], own),
            usd(&one["weekUsd"], own),
            one["weekHours"]
                .as_f64()
                .map_or_else(|| "-".to_string(), |hours| format!("{hours:.1}")),
            made.as_deref().unwrap_or("-"),
            if one["deleted"] == true {
                " (deleted)"
            } else {
                ""
            }
        );
    }
    if about {
        println!("\n≈ is the hours a box was awake at the list price: Instabox gives hours per box, not dollars, and other services can be a few hours behind.");
    }
    if utc {
        println!("\nAgent 37 counts its days in UTC.");
    }
}

fn print_spend(result: &Value) {
    let lines: Vec<String> = result["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| {
            format!(
                "{} ${:.2}{}",
                text(line, "provider"),
                line["usd"].as_f64().unwrap_or_default(),
                line["todayUsd"]
                    .as_f64()
                    .map(|usd| format!(" (${usd:.2} today UTC)"))
                    .unwrap_or_default()
            )
        })
        .collect();
    let total = result["totalUsd"].as_f64().unwrap_or_default();
    match result["capUsd"].as_f64() {
        Some(cap) => println!(
            "This month ({}): {} · total ${total:.2} of ${cap:.2} cap ({})",
            text(result, "month"),
            lines.join(" · "),
            text(result, "state")
        ),
        None => println!(
            "This month ({}): {} · total ${total:.2} (no cap)",
            text(result, "month"),
            lines.join(" · ")
        ),
    }
}
