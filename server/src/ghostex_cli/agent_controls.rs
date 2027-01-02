//! The commands for what agents may change in Ghostex for the user (agent_controls/ in gxserver):
//! `ghostex changes`, `features`, `notifications`, `open-page`, `spaces` and `phones`, and the
//! `computers`, `projects`, `agents` and `coordinator setup` verbs that go the same way.
//! gxserver decides what waits for the user's Approve; the call then waits like any other.

use serde_json::{json, Value};

use super::args::{parse_args, FlagValue, Flags, ParsedArgs};
use super::output::print_json;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};
use crate::agent_controls::AGENT_CONTROLS_ENDPOINT;

fn usage(text: &str) -> CliError {
    CliError::Other(format!("Usage: {text}"))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn ask(body: Value, flags: &Flags) -> CliResult<Value> {
    call_gxserver_rpc(AGENT_CONTROLS_ENDPOINT, &body, flags)
}

const DRY_RUN_UNSUPPORTED: &str =
    "--dry-run isn't available for this command; nothing was changed.";

/// Pulls `--dry-run` out before `parse_args` so `--dry-run <project>` does not swallow `<project>`
/// as the flag's value. Stops at `--`.
fn take_dry_run(args: &[String]) -> (bool, Vec<String>) {
    let mut dry_run = false;
    let mut kept = Vec::with_capacity(args.len());
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            kept.push(arg.clone());
            kept.extend(iter.cloned());
            break;
        }
        if arg == "--dry-run" {
            dry_run = true;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--dry-run=") {
            dry_run = !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "false" | "0" | "no"
            );
            continue;
        }
        kept.push(arg.clone());
    }
    (dry_run, kept)
}

fn flag_is_dry_run(flags: &Flags) -> bool {
    match flags.get("dryRun") {
        None => false,
        Some(FlagValue::Bool(value)) => *value,
        Some(FlagValue::Text(value)) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "false" | "0" | "no"
        ),
    }
}

fn refuse_dry_run(dry_run: bool) -> CliResult<()> {
    if dry_run {
        return Err(CliError::Other(DRY_RUN_UNSUPPORTED.to_string()));
    }
    Ok(())
}

fn parse_without_dry_run(args: &[String]) -> CliResult<ParsedArgs> {
    let (dry_run, rest) = take_dry_run(args);
    refuse_dry_run(dry_run)?;
    Ok(parse_args(&rest))
}

/// Makes one change and says what it did.
fn change(mut body: Value, flags: &Flags) -> CliResult<()> {
    refuse_dry_run(flag_is_dry_run(flags))?;
    body["op"] = json!("change");
    let answer = ask(body, flags)?;
    if flags.truthy("json") {
        print_json(&answer);
    } else if answer["changed"] != true {
        println!("Nothing changed: it is already that way.");
    } else {
        println!("{}.", text(&answer, "title"));
        if let Some(id) = answer["id"].as_i64() {
            println!("To undo it: ghostex changes undo {id}");
        }
    }
    Ok(())
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// "today", "yesterday", "30d", "4w" or "2026-12-01", as the start of that day here.
fn day_start_ms(word: &str) -> Option<i64> {
    use chrono::{Duration, Local, NaiveDate, TimeZone};
    let word = word.trim().to_lowercase();
    let today = Local::now().date_naive();
    let back = |days: i64| today.checked_sub_signed(Duration::try_days(days)?);
    let number = |suffix: char| word.strip_suffix(suffix)?.parse::<i64>().ok();
    let day = match word.as_str() {
        "today" => Some(today),
        "yesterday" => back(1),
        _ => number('d')
            .and_then(back)
            .or_else(|| number('w').and_then(|weeks| back(weeks.checked_mul(7)?)))
            .or_else(|| NaiveDate::parse_from_str(&word, "%Y-%m-%d").ok()),
    }?;
    Local
        .from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|time| time.timestamp_millis())
}

fn when(ms: &Value) -> String {
    use chrono::{Local, TimeZone};
    ms.as_i64()
        .and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map(|time| crate::clock_text::moment(&time, "%-d %b {time}"))
        .unwrap_or_default()
}

const DAY_WORDS: &str =
    "today, yesterday, a number of days or weeks (30d, 4w) or a date (2026-12-01)";

fn day_flag(flags: &Flags, key: &str) -> CliResult<Option<i64>> {
    let word = match flags.string_value(key) {
        Some(word) => word,
        // The flag without a day must not pass for no flag at all.
        None if flags.truthy(key) => "",
        None => return Ok(None),
    };
    day_start_ms(word)
        .map(Some)
        .ok_or_else(|| CliError::Other(format!("Say {DAY_WORDS}.")))
}

/// `changes [--since <day>] [--json]` and `changes undo <number>`.
pub(super) fn changes(args: &[String]) -> CliResult<()> {
    let ParsedArgs { flags, rest, .. } = parse_without_dry_run(args)?;
    match rest.first().map(String::as_str) {
        None | Some("list") => {
            let since = day_flag(&flags, "since")?.unwrap_or(0);
            let answer = ask(json!({ "op": "changes", "sinceMs": since }), &flags)?;
            if flags.truthy("json") {
                print_json(&answer);
                return Ok(());
            }
            let rows = answer["changes"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                println!("Agents changed nothing in Ghostex.");
            }
            for row in &rows {
                let detail = match text(row, "detail") {
                    "" => String::new(),
                    detail => format!(" ({detail})"),
                };
                let state = if !row["undoneAtMs"].is_null() {
                    format!("  undone by {}", text(row, "undoneBy"))
                } else if row["canUndo"] == true {
                    String::new()
                } else {
                    "  can't be undone".to_string()
                };
                println!(
                    "{}. {}  {}{detail}, by {}{state}",
                    row["id"],
                    when(&row["atMs"]),
                    text(row, "title"),
                    text(row, "who")
                );
            }
            if rows.iter().any(|row| row["canUndo"] == true) {
                println!("\nTo undo one: ghostex changes undo <number>");
            }
            Ok(())
        }
        Some("undo") => {
            let id = rest
                .get(1)
                .and_then(|word| word.trim_start_matches('#').parse::<i64>().ok())
                .ok_or_else(|| usage("ghostex changes undo <number>"))?;
            let answer = ask(json!({ "op": "undo", "id": id }), &flags)?;
            if flags.truthy("json") {
                print_json(&answer);
            } else {
                println!("Undone: {}.", text(&answer["undone"], "title"));
            }
            Ok(())
        }
        Some(_) => Err(usage("ghostex changes [--since <day>] | undo <number>")),
    }
}

/// `features [--json]` and `features on|off <name>`.
pub(super) fn features(args: &[String]) -> CliResult<()> {
    let ParsedArgs { flags, rest, .. } = parse_without_dry_run(args)?;
    match rest.first().map(String::as_str) {
        None | Some("list") => {
            let answer = ask(json!({ "op": "features" }), &flags)?;
            if flags.truthy("json") {
                print_json(&answer);
                return Ok(());
            }
            for row in answer["features"].as_array().into_iter().flatten() {
                println!(
                    "{:<4} {}{}{}",
                    if row["on"] == true { "on" } else { "off" },
                    text(row, "title"),
                    if row["installed"] == true {
                        " (installed extension)"
                    } else {
                        ""
                    },
                    if row["userOnly"] == true {
                        " (only the user switches it)"
                    } else {
                        ""
                    },
                );
            }
            println!("\nghostex features on <name> asks the user first; off is right away.");
            Ok(())
        }
        Some(way @ ("on" | "off")) if rest.len() > 1 => change(
            json!({ "control": "feature", "name": rest[1..].join(" "), "on": way == "on" }),
            &flags,
        ),
        Some(_) => Err(usage("ghostex features [--json] | on <name> | off <name>")),
    }
}

/// `notifications clear [--before <day>]`.
pub(super) fn notifications(args: &[String]) -> CliResult<()> {
    let ParsedArgs { flags, rest, .. } = parse_without_dry_run(args)?;
    if rest.first().map(String::as_str) != Some("clear") {
        return Err(usage(&format!(
            "ghostex notifications clear [--before <day>]. A day is {DAY_WORDS}; without one, everything finished until now is cleared"
        )));
    }
    let before = day_flag(&flags, "before")?.unwrap_or_else(now_ms);
    let answer = ask(json!({ "op": "clearFinished", "beforeMs": before }), &flags)?;
    if flags.truthy("json") {
        print_json(&answer);
        return Ok(());
    }
    println!(
        "Cleared {} finished notifications and {} Inbox reports. Questions, approvals, suggestions and Live pages stay.",
        answer["notifications"], answer["reports"]
    );
    Ok(())
}

/// `open-page <page>`: shows the user an Open button for a page of the app.
pub(super) fn open_page(args: &[String]) -> CliResult<()> {
    use ghostex_gx_core::{app_page_ready, APP_PAGES};
    let parsed = parse_without_dry_run(args)?;
    let wanted = parsed.rest.join("-").to_lowercase();
    let Some((page, title)) = APP_PAGES
        .iter()
        .find(|(id, _)| *id == wanted && app_page_ready(id))
    else {
        let names: Vec<&str> = APP_PAGES
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| app_page_ready(id))
            .collect();
        return Err(usage(&format!(
            "ghostex open-page <{}>. For Settings use ghostex settings open, for the docs ghostex docs open",
            names.join("|")
        )));
    };
    let mut payload = json!({ "page": page });
    let flags = &parsed.flags;
    let mut server = flags.clone();
    if *page == "control-panel" {
        // Its own computer asks, whose chat the app then opens.
        let (coordinator, owner) = super::coordinator::target_coordinator(&parsed)?;
        server = owner;
        payload["projectId"] = coordinator["projectId"].clone();
        payload["sessionId"] = coordinator["sessionId"].clone();
    }
    let answer = super::actions::send_gxserver_cli_action("openPage", &payload, &server)?;
    let opened = answer["toastShown"] == true || answer["ok"] == true;
    if flags.truthy("json") {
        print_json(&answer);
    } else if answer["toastShown"] == true {
        println!("The user sees an Open button for {title}.");
    } else if opened {
        println!("Opened {title}.");
    }
    if !opened {
        return Err(CliError::Other(
            answer["error"]
                .as_str()
                .unwrap_or("That page could not be opened.")
                .to_string(),
        ));
    }
    Ok(())
}

/// `spaces`, `spaces create|rename|delete` and `spaces add|remove`.
pub(super) fn spaces(args: &[String]) -> CliResult<()> {
    const USAGE: &str = "ghostex spaces [--json] | create <name> | rename <name> <new name> | delete <name> | add <project> --space <name> | remove <project> --space <name>";
    let ParsedArgs { flags, rest, .. } = parse_without_dry_run(args)?;
    let word = |index: usize| {
        rest.get(index)
            .filter(|word| !word.trim().is_empty())
            .cloned()
            .ok_or_else(|| usage(USAGE))
    };
    let mut body = json!({ "control": "space" });
    match rest.first().map(String::as_str) {
        None | Some("list") => {
            let answer = ask(json!({ "op": "spaces" }), &flags)?;
            let document = &answer["sidebarSpaces"];
            if flags.truthy("json") {
                print_json(document);
                return Ok(());
            }
            let order = document["order"].as_array().cloned().unwrap_or_default();
            if order.is_empty() {
                println!("No Spaces.");
            }
            for id in order.iter().filter_map(Value::as_str) {
                let space = &document["spaces"][id];
                let count = space["memberProjectIds"].as_array().map_or(0, Vec::len);
                let projects = if count == 1 { "project" } else { "projects" };
                println!("{} ({count} {projects})", text(space, "name"));
            }
            return Ok(());
        }
        Some(action @ ("create" | "delete")) => {
            word(1)?;
            body["action"] = json!(action);
            body["name"] = json!(rest[1..].join(" "));
        }
        Some("rename") if rest.len() == 3 => {
            body["action"] = json!("rename");
            body["name"] = json!(word(1)?);
            body["to"] = json!(word(2)?);
        }
        Some(action @ ("add" | "remove")) => {
            body["action"] = json!(action);
            body["name"] = json!(flags.string_value("space").ok_or_else(|| usage(USAGE))?);
            body["projectId"] = json!(project_id(&rest[1..].join(" "), &flags)?);
        }
        Some(_) => return Err(usage(USAGE)),
    }
    change(body, &flags)
}

fn version(text: &str) -> Vec<u64> {
    text.trim_start_matches('v')
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// The newest phone app its owner can install: the App Store's, or the Android download's, which
/// comes with every release. `None` when it can't be asked.
fn newest_phone_app(os: &str) -> Option<String> {
    let read = |url: &str| -> Option<Value> {
        ureq::get(url)
            .header("User-Agent", "Ghostex")
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(6)))
            .build()
            .call()
            .ok()?
            .body_mut()
            .read_json()
            .ok()
    };
    let found = if os == "ios" {
        read("https://itunes.apple.com/lookup?id=6771707394")?["results"][0]["version"].take()
    } else {
        read("https://api.github.com/repos/maddada/Ghostex/releases/latest")?["tag_name"].take()
    };
    found
        .as_str()
        .map(|text| text.trim_start_matches('v').to_string())
}

/// `phones [--json]`: the phone app versions heard since Ghostex started here.
pub(super) fn phones(args: &[String]) -> CliResult<()> {
    let flags = parse_without_dry_run(args)?.flags;
    let mut answer = ask(json!({ "op": "phones" }), &flags)?;
    for phone in answer["phones"].as_array_mut().into_iter().flatten() {
        if let Some(newest) = newest_phone_app(text(phone, "os")) {
            phone["upToDate"] = json!(version(text(phone, "appVersion")) >= version(&newest));
            phone["latestVersion"] = json!(newest);
        }
    }
    if flags.truthy("json") {
        print_json(&answer);
        return Ok(());
    }
    let phones = answer["phones"].as_array().cloned().unwrap_or_default();
    println!(
        "Ghostex on this computer: {}",
        text(&answer, "computerVersion")
    );
    if phones.is_empty() {
        println!("No phone has connected since Ghostex last started here. Open Ghostex on the phone, then run this again.");
        return Ok(());
    }
    for phone in &phones {
        let name = match text(phone, "os") {
            "ios" => "iPhone or iPad",
            _ => "Android phone",
        };
        println!(
            "{name}: {}{}, last connected {}",
            text(phone, "appVersion"),
            match phone["latestVersion"].as_str() {
                Some(latest) if phone["upToDate"] == false => format!(" (newest is {latest})"),
                Some(_) => " (up to date)".to_string(),
                None => String::new(),
            },
            when(&phone["seenAt"])
        );
    }
    println!("Installing an update stays a tap on the phone.");
    Ok(())
}

/// `computers wake|reconnect <name>`, `computers rename <name>` and `computers icon [<icon>]`.
pub(super) fn computers(verb: &str, args: &[String]) -> CliResult<()> {
    let ParsedArgs { flags, rest, .. } = parse_without_dry_run(args)?;
    let name = rest.join(" ");
    match verb {
        "wake" | "reconnect" => {
            if name.is_empty() {
                return Err(usage(&format!("ghostex computers {verb} <name>")));
            }
            let answer = ask(json!({ "op": verb, "computer": name }), &flags)?;
            if flags.truthy("json") {
                print_json(&answer);
                return Ok(());
            }
            let computer = text(&answer, "computer");
            if answer["already"] == true {
                println!("{computer} is already connected.");
            } else if verb == "wake" {
                println!("Sent {computer} a wake-up. It can take a minute, and it works only on the same network with waking over the network turned on there. `ghostex computers` shows when it is back.");
            } else {
                println!(
                    "Connecting to {computer} again. `ghostex computers` shows when it is back."
                );
            }
            Ok(())
        }
        "rename" => {
            if name.is_empty() && !flags.truthy("default") {
                return Err(usage(
                    "ghostex computers rename <new name for this computer> | --default",
                ));
            }
            change(json!({ "control": "computerName", "name": name }), &flags)
        }
        _ => {
            if name.is_empty() {
                let icons: Vec<&str> = ghostex_gx_core::computer_icons::COMPUTER_ICONS
                    .iter()
                    .map(|icon| icon.id)
                    .collect();
                println!("Icons: {}, default", icons.join(", "));
                return Ok(());
            }
            change(json!({ "control": "computerIcon", "icon": name }), &flags)
        }
    }
}

/// A project by its id or its name, closed ones included.
fn find_project(name: &str, flags: &Flags) -> CliResult<Value> {
    let name = name.trim();
    let answer = call_gxserver_rpc("/api/listProjects", &json!({ "slim": true }), flags)?;
    let projects = answer["projects"].as_array().cloned().unwrap_or_default();
    if let Some(found) = projects
        .iter()
        .find(|project| text(project, "projectId") == name)
    {
        return Ok(found.clone());
    }
    let named: Vec<&Value> = projects
        .iter()
        .filter(|project| project["visibility"] != "hidden")
        .filter(|project| text(project, "name").eq_ignore_ascii_case(name))
        .collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(CliError::Other(format!(
            "No project is called \"{name}\". `ghostex projects --all` lists them."
        ))),
        several => Err(CliError::Other(format!(
            "Several projects are called \"{name}\". Use an id: {}.",
            several
                .iter()
                .map(|project| format!(
                    "{} ({})",
                    text(project, "projectId"),
                    text(project, "path")
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// A project's id by its id or its name, closed ones included.
fn project_id(name: &str, flags: &Flags) -> CliResult<String> {
    Ok(text(&find_project(name, flags)?, "projectId").to_string())
}

fn project_closed(project: &Value) -> bool {
    let flag = &project["isRecentProject"];
    flag.as_bool() == Some(true) || flag.as_i64() == Some(1)
}

fn project_dry_run_outcome(project: &Value, on: bool) -> (Value, String) {
    let id = text(project, "projectId");
    let name = match text(project, "name") {
        "" => id,
        name => name,
    };
    let is_closed = project_closed(project);
    let would_change = if on { is_closed } else { !is_closed };
    let projects = if would_change {
        vec![json!({ "projectId": id, "name": name })]
    } else {
        Vec::new()
    };
    let payload = json!({
        "dryRun": true,
        "changed": would_change,
        "projects": projects,
    });
    let line = if !would_change {
        "Nothing would change: it is already that way.".to_string()
    } else if on {
        format!("Would put {name} back in the sidebar.")
    } else {
        format!("Would close {name}.")
    };
    (payload, line)
}

/// `projects close <project>|--unused-for <days> [--dry-run]` and `projects reopen <project> [--dry-run]`.
pub(super) fn projects(verb: &str, args: &[String]) -> CliResult<()> {
    let (dry_run, cleaned) = take_dry_run(args);
    let ParsedArgs { flags, rest, .. } = parse_args(&cleaned);
    let on = verb == "reopen";
    if let Some(before) = day_flag(&flags, "unusedFor")?.filter(|_| !on && rest.is_empty()) {
        let answer = ask(
            json!({ "op": "unusedProjects", "beforeMs": before }),
            &flags,
        )?;
        let rows = answer["projects"].as_array().cloned().unwrap_or_default();
        if flags.truthy("json") {
            let mut closed = Vec::new();
            for mut row in rows {
                if !dry_run {
                    row["change"] = ask(
                        json!({ "op": "change", "control": "projectOpen", "projectId": row["projectId"], "on": false }),
                        &flags,
                    )?;
                }
                closed.push(row);
            }
            print_json(&json!({ "dryRun": dry_run, "projects": closed }));
            return Ok(());
        }
        if rows.is_empty() {
            println!("Every project was used since then, is pinned or has a chat running.");
        }
        for row in &rows {
            let line = format!(
                "{} (last used {})",
                text(row, "name"),
                when(&row["lastUsedMs"])
            );
            if dry_run {
                println!("Would close {line}");
                continue;
            }
            ask(
                json!({ "op": "change", "control": "projectOpen", "projectId": row["projectId"], "on": false }),
                &flags,
            )?;
            println!("Closed {line}");
        }
        if !rows.is_empty() && !dry_run {
            println!("They are in Recent Projects. To undo one: ghostex changes undo <number>");
        }
        return Ok(());
    }
    if rest.is_empty() {
        return Err(usage(if on {
            "ghostex projects reopen <project> [--dry-run]"
        } else {
            "ghostex projects close <project> [--dry-run] | --unused-for <30d|4w> [--dry-run]"
        }));
    }
    let project = find_project(&rest.join(" "), &flags)?;
    if dry_run {
        let (payload, line) = project_dry_run_outcome(&project, on);
        if flags.truthy("json") {
            print_json(&payload);
        } else {
            println!("{line}");
        }
        return Ok(());
    }
    let id = text(&project, "projectId").to_string();
    change(
        json!({ "control": "projectOpen", "projectId": id, "on": on }),
        &flags,
    )
}

/// `agents default <agent> …` and `agents show|hide <agent>`.
pub(super) fn agents(verb: &str, args: &[String]) -> CliResult<()> {
    let ParsedArgs { flags, rest, .. } = parse_without_dry_run(args)?;
    let name = rest.join(" ");
    if name.is_empty() {
        return Err(usage(if verb == "default" {
            "ghostex agents default <agent> [--model <model>] [--effort <effort>] | --reset"
        } else {
            "ghostex agents show|hide <agent>"
        }));
    }
    if verb != "default" {
        return change(
            json!({ "control": "agentShown", "agent": name, "on": verb == "show" }),
            &flags,
        );
    }
    let mut body =
        json!({ "control": "agentDefault", "agent": name, "reset": flags.truthy("reset") });
    for key in ["model", "effort"] {
        if let Some(value) = flags.string_value(key) {
            body[key] = json!(value);
        }
    }
    change(body, &flags)
}

/// `coordinator setup case <number|default> --models "…"`: the models of one case of `row`'s Control
/// panel.
pub(super) fn case_setup(row: &Value, parsed: &ParsedArgs, flags: &Flags) -> CliResult<()> {
    refuse_dry_run(flag_is_dry_run(&parsed.flags))?;
    let case = parsed.rest.first().map(String::as_str).unwrap_or_default();
    let models = parsed.flags.string_value("models").unwrap_or_default();
    if case.is_empty() || models.trim().is_empty() {
        return Err(usage("ghostex coordinator setup case <number|default> --models \"<agent> <model> <effort>, <agent> <model> <effort>\""));
    }
    change(
        json!({
            "control": "caseModels",
            "case": case,
            "models": models,
            "projectId": row["projectId"],
            "sessionId": row["sessionId"],
        }),
        flags,
    )
}

/// `coordinator setup kind "<name>" …` and `setup kind remove|use-settings "<name>"`: a kind of work
/// in Settings, or with `--here` only in `row`'s Control panel.
pub(super) fn kind_setup(row: &Value, parsed: &ParsedArgs, flags: &Flags) -> CliResult<()> {
    refuse_dry_run(flag_is_dry_run(&parsed.flags))?;
    let first = parsed.rest.first().map(String::as_str).unwrap_or_default();
    let (what, name) = match first {
        "remove" | "use-settings" => (first, parsed.rest[1..].join(" ")),
        _ => ("", parsed.rest.join(" ")),
    };
    if name.trim().is_empty() {
        return Err(usage(KIND_USAGE));
    }
    let mut body = json!({
        "control": "workKind",
        "name": name,
        "what": if what == "use-settings" { "useSettings" } else { what },
        "here": parsed.flags.truthy("here"),
        "projectId": row["projectId"],
        "sessionId": row["sessionId"],
    });
    for key in ["models", "when", "rename", "start", "computer"] {
        if let Some(value) = parsed.flags.string_value(key) {
            body[key] = json!(value);
        }
    }
    if parsed.flags.string_value("otherProvider").is_some() || parsed.flags.truthy("otherProvider")
    {
        body["otherProvider"] = match parsed.flags.string_value("otherProvider") {
            Some("off") => json!(false),
            Some("on") | None => json!(true),
            Some(_) => return Err(usage(KIND_USAGE)),
        };
    }
    change(body, flags)
}

const KIND_USAGE: &str = "ghostex coordinator setup kind \"<name>\" [--models \"<agent> <model> <effort>, <agent> <model> <effort>\"] [--when \"<when it counts>\"] [--rename \"<new name>\"] [--other-provider on|off] [--start first|most-left] [--computer <name|any|default>] [--here], or: setup kind remove|use-settings \"<name>\" [--here]";

/// `coordinator setup threads <large|focused|simple|an own kind> …`, `setup carry-on <on|off>` and `setup
/// low-usage <switch|ask|wait>`.
pub(super) fn thread_setup(verb: &str, parsed: &ParsedArgs) -> CliResult<()> {
    refuse_dry_run(flag_is_dry_run(&parsed.flags))?;
    let first = parsed.rest.first().map(String::as_str).unwrap_or_default();
    let mut body = if verb == "threads" {
        if first.is_empty() {
            return Err(usage("ghostex coordinator setup threads <large|focused|simple|\"own kind\"> [--agent <agent>] [--model <model>] [--effort <effort>], or --models \"<agent> <model> <effort>, <agent> <model> <effort>\" for a list"));
        }
        json!({ "control": "threadModel", "work": parsed.rest.join(" ") })
    } else if verb == "carry-on" {
        if !matches!(first, "on" | "off") {
            return Err(usage("ghostex coordinator setup carry-on <on|off>"));
        }
        json!({ "control": "carryOn", "on": first == "on" })
    } else {
        if !matches!(first, "switch" | "ask" | "wait") {
            return Err(usage(
                "ghostex coordinator setup low-usage <switch|ask|wait> [--agent <agent>]",
            ));
        }
        json!({ "control": "lowUsage", "choice": first })
    };
    for key in ["agent", "model", "effort", "models"] {
        if let Some(value) = parsed.flags.string_value(key) {
            body[key] = json!(value);
        }
    }
    change(body, &parsed.flags)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use serde_json::{json, Value};

    use super::{
        agents, change, changes, computers, day_start_ms, features, notifications, open_page,
        phones, project_dry_run_outcome, projects, spaces, take_dry_run, thread_setup, version,
        DRY_RUN_UNSUPPORTED,
    };
    use crate::ghostex_cli::args::{parse_args, Flags};

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_string()).collect()
    }

    fn read_http_request(stream: &mut TcpStream) -> (String, Value) {
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
            return (String::new(), Value::Null);
        }
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .to_string();
        let mut content_length: usize = 0;
        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).unwrap_or(0);
            if read == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
        }
        let body = if content_length > 0 {
            let mut body_bytes = vec![0u8; content_length];
            let _ = reader.read_exact(&mut body_bytes);
            serde_json::from_slice::<Value>(&body_bytes).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        (path, body)
    }

    struct MockRpcServer {
        url: String,
        requests: Arc<Mutex<Vec<(String, Value)>>>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockRpcServer {
        fn start(list_projects: Value) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind mock rpc");
            let addr = listener.local_addr().expect("local addr");
            let requests = Arc::new(Mutex::new(Vec::new()));
            let recorded = Arc::clone(&requests);
            let handle = thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { break };
                    let (path, body) = read_http_request(&mut stream);
                    if path == "/__stop" {
                        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
                        break;
                    }
                    recorded.lock().expect("lock").push((path.clone(), body));
                    let response = if path == "/api/listProjects" {
                        list_projects.clone()
                    } else {
                        json!({ "ok": true })
                    };
                    let bytes = serde_json::to_vec(&response).expect("json");
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&bytes);
                }
            });
            Self {
                url: format!("http://{addr}"),
                requests,
                handle: Some(handle),
            }
        }

        fn recorded(&self) -> Vec<(String, Value)> {
            self.requests.lock().expect("lock").clone()
        }
    }

    impl Drop for MockRpcServer {
        fn drop(&mut self) {
            if let Ok(mut stream) =
                std::net::TcpStream::connect(self.url.trim_start_matches("http://"))
            {
                let _ = stream.write_all(b"GET /__stop HTTP/1.1\r\nHost: localhost\r\n\r\n");
            }
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    #[test]
    fn a_newer_phone_app_counts_as_newer() {
        assert!(version("14.0.0") < version("v14.1.0"));
        assert!(version("14.10.0") > version("14.9.2"));
    }

    #[test]
    fn days_read_as_the_start_of_that_day() {
        let today = day_start_ms("today").unwrap();
        assert_eq!(day_start_ms("0d"), Some(today));
        assert!(day_start_ms("yesterday").unwrap() < today);
        assert_eq!(day_start_ms("4w"), day_start_ms("28d"));
        assert!(day_start_ms("2026-12-01").is_some());
        assert_eq!(day_start_ms("soon"), None);
        assert_eq!(day_start_ms("99999999999999d"), None);
    }

    #[test]
    fn take_dry_run_keeps_positional_argument_and_respects_double_dash() {
        assert_eq!(
            take_dry_run(&strings(&["--dry-run", "P1"])),
            (true, strings(&["P1"]))
        );
        assert_eq!(
            take_dry_run(&strings(&["P1", "--dry-run"])),
            (true, strings(&["P1"]))
        );
        assert_eq!(
            take_dry_run(&strings(&["--dry-run=false", "P1"])),
            (false, strings(&["P1"]))
        );
        assert_eq!(
            take_dry_run(&strings(&["--dry-run=", "P1"])),
            (true, strings(&["P1"]))
        );
        assert_eq!(
            take_dry_run(&strings(&["--", "--dry-run"])),
            (false, strings(&["--", "--dry-run"]))
        );
    }

    #[test]
    fn project_dry_run_outcome_covers_open_and_closed_states() {
        let open = json!({ "projectId": "P1", "name": "Alpha", "isRecentProject": false });
        let closed = json!({ "projectId": "P2", "name": "Beta", "isRecentProject": true });

        let (payload, line) = project_dry_run_outcome(&open, false);
        assert_eq!(line, "Would close Alpha.");
        assert_eq!(
            payload,
            json!({
                "dryRun": true,
                "changed": true,
                "projects": [{ "projectId": "P1", "name": "Alpha" }]
            })
        );

        let (payload, line) = project_dry_run_outcome(&closed, false);
        assert_eq!(line, "Nothing would change: it is already that way.");
        assert_eq!(
            payload,
            json!({ "dryRun": true, "changed": false, "projects": [] })
        );

        let (payload, line) = project_dry_run_outcome(&closed, true);
        assert_eq!(line, "Would put Beta back in the sidebar.");
        assert_eq!(
            payload,
            json!({
                "dryRun": true,
                "changed": true,
                "projects": [{ "projectId": "P2", "name": "Beta" }]
            })
        );

        let (payload, line) = project_dry_run_outcome(&open, true);
        assert_eq!(line, "Nothing would change: it is already that way.");
        assert_eq!(
            payload,
            json!({ "dryRun": true, "changed": false, "projects": [] })
        );
    }

    #[test]
    fn projects_dry_run_never_sends_change_and_unknown_project_still_errors() {
        let server = MockRpcServer::start(json!({
            "ok": true,
            "result": {
                "projects": [
                    { "projectId": "P1", "name": "Alpha", "path": "/tmp/alpha", "isRecentProject": false },
                    { "projectId": "P2", "name": "Beta", "path": "/tmp/beta", "isRecentProject": true },
                ]
            }
        }));
        let url = server.url.as_str();

        projects(
            "close",
            &strings(&["P1", "--dry-run", "--server", url, "--token", "t"]),
        )
        .expect("close open dry-run");
        projects(
            "close",
            &strings(&[
                "--dry-run",
                "Alpha",
                "--json",
                "--server",
                url,
                "--token",
                "t",
            ]),
        )
        .expect("close dry-run before name");
        projects(
            "reopen",
            &strings(&["P2", "--dry-run", "--server", url, "--token", "t"]),
        )
        .expect("reopen closed dry-run");
        projects(
            "reopen",
            &strings(&["--dry-run", "P1", "--server", url, "--token", "t"]),
        )
        .expect("reopen already-open dry-run");

        let err = projects(
            "close",
            &strings(&["Missing", "--dry-run", "--server", url, "--token", "t"]),
        )
        .expect_err("unknown project should error");
        assert!(err.to_string().contains("No project is called"));

        let recorded = server.recorded();
        assert_eq!(recorded.len(), 5);
        assert!(recorded.iter().all(|(path, _)| path == "/api/listProjects"));
    }

    #[test]
    fn other_agent_control_commands_refuse_dry_run_without_sending_requests() {
        let server = MockRpcServer::start(json!({ "ok": true, "result": { "projects": [] } }));
        let url = server.url.as_str();

        let results = [
            changes(&strings(&[
                "undo",
                "1",
                "--dry-run",
                "--server",
                url,
                "--token",
                "t",
            ])),
            features(&strings(&[
                "off",
                "Actions",
                "--dry-run",
                "--server",
                url,
                "--token",
                "t",
            ])),
            notifications(&strings(&[
                "clear",
                "--dry-run",
                "--server",
                url,
                "--token",
                "t",
            ])),
            open_page(&strings(&[
                "usage",
                "--dry-run",
                "--server",
                url,
                "--token",
                "t",
            ])),
            spaces(&strings(&[
                "create",
                "Work",
                "--dry-run",
                "--server",
                url,
                "--token",
                "t",
            ])),
            phones(&strings(&["--dry-run", "--server", url, "--token", "t"])),
            computers(
                "rename",
                &strings(&["Studio", "--dry-run", "--server", url, "--token", "t"]),
            ),
            computers(
                "wake",
                &strings(&["Studio", "--dry-run", "--server", url, "--token", "t"]),
            ),
            agents(
                "hide",
                &strings(&["codex", "--dry-run", "--server", url, "--token", "t"]),
            ),
            thread_setup(
                "threads",
                &parse_args(&strings(&[
                    "simple",
                    "--dry-run",
                    "--server",
                    url,
                    "--token",
                    "t",
                ])),
            ),
            thread_setup(
                "low-usage",
                &parse_args(&strings(&[
                    "--dry-run",
                    "wait",
                    "--server",
                    url,
                    "--token",
                    "t",
                ])),
            ),
        ];

        for result in results {
            let err = result.expect_err("command should refuse --dry-run");
            assert_eq!(err.to_string(), DRY_RUN_UNSUPPORTED);
        }

        let mut flags = Flags::default();
        flags.insert_bool("dryRun", true);
        let err = change(json!({ "control": "computerName", "name": "X" }), &flags)
            .expect_err("change() should refuse dryRun flag");
        assert_eq!(err.to_string(), DRY_RUN_UNSUPPORTED);

        assert!(
            server.recorded().is_empty(),
            "no RPC should be sent when --dry-run is refused: {:?}",
            server.recorded()
        );
    }
}
