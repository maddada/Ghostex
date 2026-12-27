//! The commands for what agents may change in Ghostex for the user (agent_controls/ in gxserver):
//! `ghostex changes`, `features`, `notifications`, `open-page`, `spaces` and `phones`, and the
//! `computers`, `projects`, `agents` and `coordinator setup` verbs that go the same way.
//! gxserver decides what waits for the user's Approve; the call then waits like any other.

use serde_json::{json, Value};

use super::args::{parse_args, Flags, ParsedArgs};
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

/// Makes one change and says what it did.
fn change(mut body: Value, flags: &Flags) -> CliResult<()> {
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
        .map(|time| time.format("%-d %b %H:%M").to_string())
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
    let ParsedArgs { flags, rest, .. } = parse_args(args);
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
    let ParsedArgs { flags, rest, .. } = parse_args(args);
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
    let ParsedArgs { flags, rest, .. } = parse_args(args);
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
    let parsed = parse_args(args);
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
    let ParsedArgs { flags, rest, .. } = parse_args(args);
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
    let flags = parse_args(args).flags;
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
    let ParsedArgs { flags, rest, .. } = parse_args(args);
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

/// A project's id by its id or its name, closed ones included.
fn project_id(name: &str, flags: &Flags) -> CliResult<String> {
    let name = name.trim();
    let answer = call_gxserver_rpc("/api/listProjects", &json!({ "slim": true }), flags)?;
    let projects = answer["projects"].as_array().cloned().unwrap_or_default();
    if let Some(found) = projects
        .iter()
        .find(|project| text(project, "projectId") == name)
    {
        return Ok(text(found, "projectId").to_string());
    }
    let named: Vec<&Value> = projects
        .iter()
        .filter(|project| project["visibility"] != "hidden")
        .filter(|project| text(project, "name").eq_ignore_ascii_case(name))
        .collect();
    match named.as_slice() {
        [one] => Ok(text(one, "projectId").to_string()),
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

/// `projects close <project>|--unused-for <days> [--dry-run]` and `projects reopen <project>`.
pub(super) fn projects(verb: &str, args: &[String]) -> CliResult<()> {
    let ParsedArgs { flags, rest, .. } = parse_args(args);
    let on = verb == "reopen";
    if let Some(before) = day_flag(&flags, "unusedFor")?.filter(|_| !on && rest.is_empty()) {
        let answer = ask(
            json!({ "op": "unusedProjects", "beforeMs": before }),
            &flags,
        )?;
        let rows = answer["projects"].as_array().cloned().unwrap_or_default();
        let dry_run = flags.truthy("dryRun");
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
            "ghostex projects reopen <project>"
        } else {
            "ghostex projects close <project> | --unused-for <30d|4w> [--dry-run]"
        }));
    }
    let id = project_id(&rest.join(" "), &flags)?;
    change(
        json!({ "control": "projectOpen", "projectId": id, "on": on }),
        &flags,
    )
}

/// `agents default <agent> …` and `agents show|hide <agent>`.
pub(super) fn agents(verb: &str, args: &[String]) -> CliResult<()> {
    let ParsedArgs { flags, rest, .. } = parse_args(args);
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

/// `coordinator setup threads <large|focused|simple> …` and `setup low-usage <switch|ask|wait>`.
pub(super) fn thread_setup(verb: &str, parsed: &ParsedArgs) -> CliResult<()> {
    let first = parsed.rest.first().map(String::as_str).unwrap_or_default();
    let mut body = if verb == "threads" {
        if !matches!(first, "large" | "focused" | "simple") {
            return Err(usage("ghostex coordinator setup threads <large|focused|simple> [--agent <agent>] [--model <model>] [--effort <effort>]"));
        }
        json!({ "control": "threadModel", "work": first })
    } else {
        if !matches!(first, "switch" | "ask" | "wait") {
            return Err(usage(
                "ghostex coordinator setup low-usage <switch|ask|wait> [--agent <agent>]",
            ));
        }
        json!({ "control": "lowUsage", "choice": first })
    };
    for key in ["agent", "model", "effort"] {
        if let Some(value) = parsed.flags.string_value(key) {
            body[key] = json!(value);
        }
    }
    change(body, &parsed.flags)
}

#[cfg(test)]
mod tests {
    use super::{day_start_ms, version};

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
}
