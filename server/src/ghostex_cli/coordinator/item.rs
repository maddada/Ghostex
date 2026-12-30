//! `ghostex coordinator item`: the coordinator's work items (server/src/coordinators/work.rs). One
//! item per line of work; the coordinator says where it stands (`now`), records its steps, asks the
//! user (`ask`), says what it waits on (`wait`), and finishes or drops it. `list` prints them by
//! status, Needs you first, as the Work panel shows them.

use serde_json::{json, Map, Value};

use super::command::{flag_text, resolve_thread_session, server_flags, target_coordinator};
use crate::ghostex_cli::{
    agents,
    args::{Flags, ParsedArgs},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

const USAGE: &str = "Usage: ghostex work item [add|now|step|ask|wait|done|drop|list] … (see ghostex work --help; ghostex coordinator item is the same command)";

/// The statuses in the order `list` prints them, with their headings.
const HEADINGS: [(&str, &str); 7] = [
    ("needs", "Needs you"),
    ("blocked", "Blocked"),
    // In progress, never Moving (server/src/coordinators/work.rs `status_heading`).
    ("moving", "In progress"),
    // In progress that nobody is on (work.rs `derive`, turns.rs).
    ("idle", "Not being worked on"),
    ("waiting", "Waiting"),
    ("later", "Later"),
    ("finished", "Finished today"),
];

fn heading(status: &str) -> &'static str {
    HEADINGS
        .iter()
        .find(|(id, _)| *id == status)
        .map_or("Dropped", |(_, heading)| heading)
}

fn usage_error(message: &str) -> CliError {
    CliError::Other(format!("{message}\n{USAGE}"))
}

/// Every value of a repeatable flag (`--on W8 --on "Apple's review"`, `--thread=G1`): exactly the
/// word after each, so the item's line after them stays a positional word.
fn repeated(args: &[String], name: &str) -> Vec<String> {
    let flag = format!("--{name}");
    let inline = format!("--{name}=");
    let mut values = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix(&inline) {
            values.push(value.to_string());
        } else if *arg == flag {
            if let Some(value) = args.get(index + 1).filter(|value| !value.starts_with("--")) {
                values.push(value.clone());
                index += 1;
            }
        }
        index += 1;
    }
    values.retain(|value| !value.trim().is_empty());
    values
}

/// Whether `--<name>` appeared with no value after it (end of args or followed by another `--`
/// flag), stopping at `--`.
fn has_bare_flag(args: &[String], name: &str) -> bool {
    let flag = format!("--{name}");
    for (index, arg) in args.iter().enumerate() {
        if arg == "--" {
            break;
        }
        if *arg == flag
            && args
                .get(index + 1)
                .is_none_or(|next| next.starts_with("--"))
        {
            return true;
        }
    }
    false
}

/// Normalizes a `--detach <ref>` argument without failing on closed/deleted threads: bare session
/// IDs (`G9j3q`) and colon refs (`P2alb:G9j3q`, `S1u:P2alb:G9j3q`) go straight to gxserver; titles
/// try `thread_ids` and fall back to the raw string.
fn resolve_detach_ref(raw: &str, flags: &Flags) -> String {
    let trimmed = raw.trim();
    let looks_like_session_id = trimmed.starts_with(['G', 'g'])
        && trimmed.len() >= 2
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if trimmed.is_empty() || trimmed.contains(':') || looks_like_session_id {
        return trimmed.to_string();
    }
    if let Ok(resolved) = thread_ids(trimmed, flags) {
        let server = agents::text(&resolved, "serverId");
        let project = agents::text(&resolved, "projectId");
        let session = agents::text(&resolved, "sessionId");
        if !session.is_empty() {
            if !server.is_empty() && !project.is_empty() {
                return format!("{server}:{project}:{session}");
            }
            if !project.is_empty() {
                return format!("{project}:{session}");
            }
            return session.to_string();
        }
    }
    trimmed.to_string()
}

/// A switch such as `--done` or `--holds` that swallowed the text after it (`step W3 --done
/// "Rebuild"`): the switch is on and its text goes back to the positional words.
fn switch(parsed: &ParsedArgs, name: &str, words: &mut Vec<String>) -> bool {
    match parsed.flags.0.get(name) {
        Some(crate::ghostex_cli::args::FlagValue::Text(value)) => {
            words.push(value.clone());
            true
        }
        _ => parsed.flags.truthy(name),
    }
}

/// The thread a reference names, as `{serverId, projectId, sessionId}`; a thread on another
/// computer keeps that computer's id.
pub(super) fn thread_ids(reference: &str, flags: &Flags) -> CliResult<Value> {
    let trimmed = reference.trim();
    if crate::ghostex_cli::rpc::is_gxserver_global_session_ref(trimmed) {
        let mut parts = trimmed.splitn(3, ':');
        if let (Some(server), Some(project), Some(session)) =
            (parts.next(), parts.next(), parts.next())
        {
            if crate::ghostex_cli::rpc::local_gxserver_server_id().as_deref() != Some(server) {
                return Ok(
                    json!({ "serverId": server, "projectId": project, "sessionId": session }),
                );
            }
        }
    }
    let (thread, _) = resolve_thread_session(trimmed, &server_flags(flags))?;
    Ok(
        json!({ "serverId": "", "projectId": thread["projectId"], "sessionId": thread["sessionId"] }),
    )
}

pub(super) fn item(args: &[String], parsed: &ParsedArgs) -> CliResult<()> {
    let verb = parsed.rest.first().map(String::as_str).unwrap_or("list");
    let mut words: Vec<String> = parsed.rest.iter().skip(1).cloned().collect();
    if verb == "page" {
        return super::item_page::run_item_page(parsed, &words);
    }
    let (coordinator, flags) = target_coordinator(parsed)?;
    let mut params = Map::new();
    params.insert("projectId".into(), coordinator["projectId"].clone());
    params.insert("sessionId".into(), coordinator["sessionId"].clone());
    let threads = repeated(args, "thread")
        .iter()
        .map(|reference| thread_ids(reference, &parsed.flags))
        .collect::<CliResult<Vec<_>>>()?;
    if !threads.is_empty() {
        params.insert("threads".into(), json!(threads));
    }
    let links = repeated(args, "link");
    if links.len() > 1 {
        params.insert("links".into(), json!(links));
    } else if let Some(first) = links.first() {
        params.insert("link".into(), json!(first));
    }
    let from_refs = repeated(args, "from");
    if !from_refs.is_empty() {
        params.insert("from".into(), json!(from_refs));
    }
    for (key, flag) in [
        ("release", "release"),
        ("landed", "landed"),
        ("title", "title"),
        ("headline", "headline"),
        ("note", "note"),
        ("until", "until"),
        ("every", "every"),
        ("steps", "steps"),
        ("tag", "tag"),
        ("detail", "detail"),
        ("command", "command"),
        ("request", "request"),
        ("search", "search"),
        ("parent", "parent"),
        ("target", "target"),
        ("doneWhen", "doneWhen"),
        ("scope", "scope"),
    ] {
        if let Some(value) = flag_text(&parsed.flags, flag) {
            params.insert(key.into(), json!(value));
        }
    }
    // `--status` is a string work-item status on `item edit` (`--status parked`), while on
    // `item done` it is a boolean switch opting a `--landed none` finish into an unread Finished
    // card (Q1091/Q1093). Keep it out of `params["status"]` for `done` so `switch()` can recover
    // any positional summary that followed `--status`.
    if verb != "done" {
        if let Some(value) = flag_text(&parsed.flags, "status") {
            params.insert("status".into(), json!(value));
        }
    }
    if parsed.flags.truthy("untested") {
        params.insert("untested".into(), json!(true));
    } else if parsed.flags.truthy("tested") {
        params.insert("untested".into(), json!(false));
    }
    let json_out = switch(parsed, "json", &mut words);
    let all = switch(parsed, "all", &mut words);
    let check = switch(parsed, "check", &mut words);
    match verb {
        "requests" => {
            params.insert("op".into(), json!("requests"));
            params.insert("all".into(), json!(all));
            let res = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let rows = res["requests"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                if all {
                    println!("No recorded user requests yet.");
                } else {
                    println!("All recorded user requests are linked or skipped.");
                }
                return Ok(());
            }
            let label = if all {
                "User requests"
            } else {
                "Unlinked user requests"
            };
            println!("{label} ({}):", rows.len());
            for row in rows {
                let rref = agents::text(&row, "ref");
                let text = agents::text(&row, "text");
                let linked: Vec<&str> = row["linkedTo"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let skipped = agents::text(&row, "skippedReason");
                let suffix = if !linked.is_empty() {
                    format!("  [linked: {}]", linked.join(", "))
                } else if !skipped.is_empty() {
                    format!("  [skipped: {skipped}]")
                } else {
                    String::new()
                };
                println!("  {rref}  {text}{suffix}");
            }
            return Ok(());
        }
        "skip" => {
            let req_ref = words
                .first()
                .cloned()
                .ok_or_else(|| usage_error("skip needs a request reference (R12) and a reason."))?;
            let reason = words
                .get(1)
                .cloned()
                .ok_or_else(|| usage_error("skip needs a reason: item skip R12 \"<why>\"."))?;
            params.insert("op".into(), json!("skip"));
            params.insert("request".into(), json!(req_ref));
            params.insert("reason".into(), json!(reason));
            let res = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if json_out {
                print_json(&res);
            } else {
                println!(
                    "{} skipped ({}): {}",
                    agents::text(&res, "ref"),
                    agents::text(&res, "skippedReason"),
                    agents::text(&res, "text")
                );
            }
            return Ok(());
        }
        "ready" => {
            params.insert("op".into(), json!("ready"));
            let res = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if json_out {
                print_json(&res);
            } else {
                print_ready(&res);
            }
            return Ok(());
        }
        "search" => {
            let query = words.join(" ");
            if query.trim().is_empty() {
                return Err(usage_error("search needs words to look for."));
            }
            params.insert("op".into(), json!("search"));
            params.insert("search".into(), json!(query));
            let res = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if json_out {
                print_json(&res);
            } else {
                print_search(&res);
            }
            return Ok(());
        }
        "transfer" => {
            let all_open = switch(parsed, "allOpen", &mut words);
            let from_ref = words.first().cloned().ok_or_else(|| {
                usage_error(
                    "transfer needs the source coordinator ref: item transfer <from-ref> (--all-open | W1 W2 ...).",
                )
            })?;
            let (source, _) = resolve_thread_session(&from_ref, &server_flags(&parsed.flags))?;
            params.insert("op".into(), json!("transfer"));
            params.insert("fromProjectId".into(), source["projectId"].clone());
            params.insert("fromSessionId".into(), source["sessionId"].clone());
            if all_open {
                params.insert("allOpen".into(), json!(true));
            } else {
                let item_refs: Vec<String> = words.into_iter().skip(1).collect();
                if item_refs.is_empty() {
                    return Err(usage_error(
                        "Name the items to transfer (W1 W2 ...) or pass --all-open.",
                    ));
                }
                params.insert("items".into(), json!(item_refs));
            }
            let res = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let rows = res["transferred"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                println!(
                    "No matching items to transfer from {}.",
                    agents::text(&res, "from")
                );
            } else {
                println!(
                    "Transferred {} item(s) from {}:",
                    rows.len(),
                    agents::text(&res, "from")
                );
                for row in rows {
                    println!(
                        "  {} -> {}  {}",
                        agents::text(&row, "from"),
                        agents::text(&row, "to"),
                        agents::text(&row, "title")
                    );
                }
            }
            return Ok(());
        }
        "list" | "show" if params.contains_key("search") => {
            params.insert("op".into(), json!("search"));
            let res = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if json_out {
                print_json(&res);
            } else {
                print_search(&res);
            }
            return Ok(());
        }
        "list" | "show" if check => {
            params.insert("op".into(), json!("list"));
            params.insert("all".into(), json!(false));
            let work = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            let problems = turn_problems(&work);
            let playbook_notice = agents::text(&work, "playbookNotice");
            if json_out {
                print_json(&json!({
                    "ok": true,
                    "clear": problems.is_empty() && playbook_notice.is_empty(),
                    "playbookNotice": Some(playbook_notice).filter(|notice| !notice.is_empty()),
                    "problems": problems.iter().map(|problem| json!({
                        "ref": problem.reference,
                        "title": problem.title,
                        "kind": problem.kind,
                        "detail": problem.detail,
                        "fix": PROBLEM_KINDS
                            .iter()
                            .find(|(kind, ..)| *kind == problem.kind)
                            .map(|(_, _, _, fix)| fix.replace("W<n>", &problem.reference)),
                    })).collect::<Vec<_>>(),
                    "counts": work["counts"],
                }));
            } else {
                // Repeated at every turn's end until the coordinator re-reads (Q400).
                if !playbook_notice.is_empty() {
                    println!("{playbook_notice}");
                }
                print_check(&work, &problems);
            }
            return Ok(());
        }
        "list" | "show" => {
            let show_answers = switch(parsed, "answers", &mut words);
            let redact_json = !show_answers && is_agent_caller();
            params.insert("op".into(), json!("list"));
            params.insert("all".into(), json!(all || !words.is_empty()));
            let work = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if let Some(reference) = words.first() {
                let wanted = reference.trim().to_ascii_uppercase().replacen('B', "W", 1);
                let item = work["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|item| {
                        agents::text(item, "ref").eq_ignore_ascii_case(&wanted)
                            || agents::text(item, "ref") == reference.trim()
                    })
                    .ok_or_else(|| CliError::Other(format!("No item {reference}.")))?;
                if json_out {
                    if redact_json {
                        let mut redacted = item.clone();
                        redact_item_answers(&mut redacted);
                        print_json(&redacted);
                    } else {
                        print_json(item);
                    }
                } else {
                    print_item(item, true, show_answers);
                }
            } else if json_out {
                if redact_json {
                    let mut redacted = work.clone();
                    redact_work_answers(&mut redacted);
                    print_json(&redacted);
                } else {
                    print_json(&work);
                }
            } else {
                print_list(&work, all, show_answers);
            }
            return Ok(());
        }
        // `item delivered release v11.7.1`: an event happened (the release flow runs it), so the
        // items waiting on it come back to the coordinator to check and finish (work.rs).
        "delivered" => {
            let event = words.first().cloned().ok_or_else(|| {
                usage_error("delivered needs the event: release, ota, rebuild, cloud or pr (then its name, such as v11.7.1).")
            })?;
            params.insert("op".into(), json!("delivered"));
            params.insert("event".into(), json!(event));
            if let Some(name) = words.get(1) {
                params.insert("name".into(), json!(name));
            }
            let answer = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
            if json_out {
                print_json(&answer);
                return Ok(());
            }
            let name = agents::text(&answer, "name");
            println!(
                "Recorded: {}{}.",
                agents::text(&answer, "event"),
                if name.is_empty() {
                    String::new()
                } else {
                    format!(" {name}")
                }
            );
            let items = answer["items"].as_array().cloned().unwrap_or_default();
            let rebuilt = answer["rebuilt"].as_array().cloned().unwrap_or_default();
            if items.is_empty() && rebuilt.is_empty() {
                println!("No item of this coordinator was waiting on it.");
            }
            if !items.is_empty() {
                println!("Delivered now ({}):", items.len());
                for item in &items {
                    println!(
                        "  {}  {}",
                        agents::text(item, "ref"),
                        agents::text(item, "title")
                    );
                }
                println!("Check each is in what shipped and finish it: ghostex coordinator item done <W> \"<what was done>\" --landed app|release|phone.");
            }
            if !rebuilt.is_empty() {
                println!("Now in your app after rebuild ({}):", rebuilt.len());
                for item in &rebuilt {
                    println!(
                        "  {}  {}",
                        agents::text(item, "ref"),
                        agents::text(item, "title")
                    );
                }
            }
            return Ok(());
        }
        "add" => {
            let title = words
                .first()
                .cloned()
                .ok_or_else(|| usage_error("add needs a title."))?;
            params.insert("title".into(), json!(title));
            if let Some(line) = flag_text(&parsed.flags, "now") {
                params.insert("now".into(), json!(line));
            }
            if let Some(later) = flag_text(&parsed.flags, "later") {
                params.insert("status".into(), json!(later));
            } else if parsed.flags.truthy("later") {
                params.insert("status".into(), json!("later"));
            }
            if parsed.flags.truthy("reminder") {
                params.insert("reminder".into(), json!(true));
            }
        }
        "now" | "step" | "ask" | "wait" | "done" | "drop" | "restore" | "edit" | "link"
        | "scope" => {
            let done = switch(parsed, "done", &mut words);
            let holds = switch(parsed, "holds", &mut words);
            let chore = switch(parsed, "chore", &mut words);
            let multiple = switch(parsed, "multiple", &mut words);
            // The parser stores `--free-text` camel-cased (args.rs `to_camel_case`).
            let free_text = switch(parsed, "freeText", &mut words);
            let worker_can_omit = matches!(verb, "now" | "step" | "ask" | "wait" | "done")
                && std::env::var("GHOSTEX_COORDINATOR_ROLE")
                    .ok()
                    .is_some_and(|r| r.trim().eq_ignore_ascii_case("thread"));
            let first_is_item_ref = words.first().is_some_and(|w| {
                w.trim()
                    .strip_prefix(['W', 'w', 'B', 'b'])
                    .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
            });
            let (line, rest_idx) = if worker_can_omit && !first_is_item_ref {
                (words.first().cloned(), 0usize)
            } else {
                let reference = words
                    .first()
                    .cloned()
                    .ok_or_else(|| usage_error(&format!("{verb} needs an item (W7).")))?;
                params.insert("item".into(), json!(reference));
                (words.get(1).cloned(), 1usize)
            };
            match verb {
                "now" => {
                    params.insert(
                        "text".into(),
                        json!(line.ok_or_else(|| usage_error(
                            "now needs a line saying where it stands."
                        ))?),
                    );
                }
                "step" => {
                    let undone = switch(parsed, "undone", &mut words);
                    if params.contains_key("request") {
                        if undone {
                            params.insert("undone".into(), json!(true));
                            params.insert("done".into(), json!(false));
                        } else {
                            params.insert("done".into(), json!(true));
                        }
                    } else {
                        params.insert(
                            "text".into(),
                            json!(line.ok_or_else(|| usage_error(
                                "step needs the step's words (or --request R<n> --done)."
                            ))?),
                        );
                        params.insert("done".into(), json!(done));
                        params.insert("chore".into(), json!(chore));
                    }
                }
                "link" => {
                    if !params.contains_key("from") {
                        return Err(usage_error(
                            "link needs --from R<n> (or --from last), repeatable.",
                        ));
                    }
                }
                "ask" => {
                    // `ask W7 --done Q12` (the user did it) or `--withdraw Q12` settles an ask.
                    let settle = flag_text(&parsed.flags, "done")
                        .filter(|tag| tag.to_ascii_uppercase().starts_with('Q'))
                        .map(|tag| (tag, false))
                        .or_else(|| flag_text(&parsed.flags, "withdraw").map(|tag| (tag, true)));
                    if let Some((tag, withdraw)) = settle {
                        words.retain(|word| *word != tag);
                        params.insert("op".into(), json!("settle"));
                        params.insert("ask".into(), json!(tag));
                        params.insert("withdraw".into(), json!(withdraw));
                    } else {
                        params.insert(
                            "text".into(),
                            json!(words.get(rest_idx).cloned().ok_or_else(|| usage_error(
                                "ask needs what you ask the user, in their words."
                            ))?),
                        );
                        params.insert("holds".into(), json!(holds));
                        // `--multiple`: the user ticks any of the answers and sends them at once.
                        if multiple {
                            params.insert("multiple".into(), json!(true));
                        }
                        // `--free-text`: answered in the user's own words, so a description
                        // that reads like a list of choices is not refused for lacking answers.
                        if free_text {
                            params.insert("freeText".into(), json!(true));
                        }
                        // `--answer` repeated keeps each answer whole, commas and all.
                        let each = repeated(args, "answer");
                        if !each.is_empty() {
                            let recommended =
                                flag_text(&parsed.flags, "recommended").unwrap_or_default();
                            params.insert(
                                "answers".into(),
                                json!(crate::coordinators::mark_answer_list(&each, &recommended)),
                            );
                        } else if let Some(answers) = flag_text(&parsed.flags, "answers") {
                            let recommended =
                                flag_text(&parsed.flags, "recommended").unwrap_or_default();
                            params.insert(
                                "answers".into(),
                                json!(crate::coordinators::mark_answers(
                                    &answers,
                                    &recommended,
                                    params.contains_key("multiple"),
                                )
                                .map_err(|error| usage_error(&error))?),
                            );
                        } else if flag_text(&parsed.flags, "recommended").is_some() {
                            return Err(usage_error(
                                "--recommended names one of the answers: pass each choice as --answer \"<label>\" too.",
                            ));
                        }
                        // `--answer-detail "<label>=<text>"`, repeated: a short description per
                        // answer, shown behind an "i" on its button (gxserver checks the labels).
                        let details = repeated(args, "answer-detail");
                        if !details.is_empty() {
                            params.insert("answerDetails".into(), json!(details));
                        }
                    }
                }
                "wait" => {
                    let mut on = repeated(args, "on");
                    // Convenience flags `--on-cloud [<runId>]` and `--on-pr [<number>]` (WK-2)
                    // normalize to the same typed waits as `--on cloud[:<runId>]` / `--on pr[:<num>]`.
                    // If the token after `--on-cloud`/`--on-pr` is a prose wait note (contains
                    // spaces or isn't an ID/number), treat the flag as bare and keep the note.
                    let mut extra_note: Option<String> = None;
                    for (flag_name, prefix) in [("onCloud", "cloud"), ("onPr", "pr")] {
                        match parsed.flags.0.get(flag_name) {
                            Some(crate::ghostex_cli::args::FlagValue::Text(val)) => {
                                let trimmed = val.trim();
                                let is_target = if prefix == "pr" {
                                    let digits = trimmed.trim_start_matches('#');
                                    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
                                } else {
                                    !trimmed.is_empty()
                                        && !trimmed.chars().any(char::is_whitespace)
                                        && trimmed.bytes().all(|b| {
                                            b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
                                        })
                                };
                                if is_target {
                                    let norm = if prefix == "pr" {
                                        trimmed.trim_start_matches('#')
                                    } else {
                                        trimmed
                                    };
                                    on.push(format!("{prefix}:{norm}"));
                                } else {
                                    on.push(prefix.to_string());
                                    if !trimmed.is_empty() && extra_note.is_none() {
                                        extra_note = Some(trimmed.to_string());
                                    }
                                }
                            }
                            Some(_) => on.push(prefix.to_string()),
                            None => {}
                        }
                    }
                    let has_date = params.contains_key("until") || params.contains_key("every");
                    if on.is_empty() && !has_date {
                        return Err(usage_error(
                            "wait needs --on W12 (an item), --on Q12 (a question), --on cloud[:<runId>], --on pr[:<num>], --on release, --on ota, --on rebuild, or a due date (--until YYYY-MM-DD [--every 7d]).",
                        ));
                    }
                    if !on.is_empty() {
                        params.insert("on".into(), json!(on));
                    }
                    if let Some(line) = line.or(extra_note) {
                        params.insert("text".into(), json!(line));
                    }
                }
                "done" => {
                    let final_done = switch(parsed, "final", &mut words);
                    if final_done {
                        params.insert("final".into(), json!(true));
                    }
                    let force = switch(parsed, "force", &mut words);
                    if force {
                        params.insert("force".into(), json!(true));
                    }
                    let wake = switch(parsed, "wake", &mut words);
                    if wake {
                        params.insert("wake".into(), json!(true));
                    }
                    let no_status = switch(parsed, "noStatus", &mut words);
                    let post_status = switch(parsed, "status", &mut words);
                    if no_status && post_status {
                        return Err(usage_error(
                            "Pass either --status or --no-status, not both.",
                        ));
                    }
                    if no_status {
                        params.insert("noStatus".into(), json!(true));
                    }
                    if post_status {
                        params.insert("postStatus".into(), json!(true));
                    }
                    let no_page = switch(parsed, "noPage", &mut words);
                    if no_page {
                        params.insert("noPage".into(), json!(true));
                    }
                    let checkpoint = switch(parsed, "checkpoint", &mut words);
                    if checkpoint {
                        params.insert("checkpoint".into(), json!(true));
                    }
                    if let Some(what) = super::super::needs_you::review_flag(args)? {
                        params.insert("review".into(), json!(what));
                    }
                    if switch(parsed, "lookOnly", &mut words) {
                        params.insert("lookOnly".into(), json!(true));
                    }
                    // `--link-purpose "<purpose>=<Live page url>"`, repeated: links the page like
                    // `--link` and says what it is, so the Finished card's button names it
                    // (server/src/coordinators/link_purpose.rs).
                    let mut purposes = Vec::new();
                    for raw in repeated(args, "link-purpose") {
                        let (purpose, url) = crate::coordinators::parse_link_purpose_arg(&raw)
                            .map_err(|reason| usage_error(&reason))?;
                        let mut all: Vec<String> = params
                            .remove("links")
                            .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
                            .unwrap_or_default();
                        if let Some(Value::String(one)) = params.remove("link") {
                            all.insert(0, one);
                        }
                        if !all.iter().any(|existing| existing == &url) {
                            all.push(url.clone());
                        }
                        if all.len() > 1 {
                            params.insert("links".into(), json!(all));
                        } else if let Some(first) = all.first() {
                            params.insert("link".into(), json!(first));
                        }
                        purposes.push(json!({ "url": url, "purpose": purpose.as_str() }));
                    }
                    if !purposes.is_empty() {
                        params.insert("linkPurposes".into(), json!(purposes));
                    }
                    let line = words.get(rest_idx).cloned().or(line);
                    if let Some(line) = line {
                        params.insert("text".into(), json!(line));
                    }
                }
                "scope" => {
                    let keep_reviews = switch(parsed, "noRetireReviews", &mut words);
                    if keep_reviews {
                        params.insert("retireReviews".into(), json!(false));
                    }
                    let line = words.get(rest_idx).cloned().or(line);
                    if let Some(line) = line {
                        params.insert("text".into(), json!(line));
                    }
                }
                "edit" => {
                    if switch(parsed, "clearParent", &mut words) {
                        params.insert("clearParent".into(), json!(true));
                    }
                    if switch(parsed, "reminder", &mut words) {
                        params.insert("reminder".into(), json!(true));
                    }
                    let unlink_req = repeated(args, "unlink-request");
                    if !unlink_req.is_empty() {
                        params.insert("unlinkRequest".into(), json!(unlink_req));
                    }
                    let detach = repeated(args, "detach");
                    if !detach.is_empty() {
                        let resolved: Vec<String> = detach
                            .into_iter()
                            .map(|raw| resolve_detach_ref(&raw, &parsed.flags))
                            .collect();
                        params.insert("detach".into(), json!(resolved));
                    } else if has_bare_flag(args, "detach") {
                        params.insert("detachAll".into(), json!(true));
                    }
                }
                _ => {}
            }
        }
        other => return Err(usage_error(&format!("Unknown item command: {other}."))),
    }
    if !params.contains_key("op") {
        params.insert("op".into(), json!(verb));
    }
    let item = call_gxserver_rpc(
        "/api/coordinatorWork",
        &Value::Object(params.clone()),
        &flags,
    )?;
    if verb == "ask" && params.contains_key("text") {
        let words = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        if let Some(warning) =
            crate::coordinators::inside_words_warning(words("text"), words("detail"))
        {
            eprintln!("Warning: {warning}");
        }
    }
    if json_out {
        print_json(&item);
        return Ok(());
    }
    let name = agents::text(&item, "ref");
    match params.get("op").and_then(Value::as_str).unwrap_or(verb) {
        "add" => {
            println!("{name} added: {}", one_line(&item));
            if let Some(matches) = item["earlierMatches"].as_array().filter(|m| !m.is_empty()) {
                let labels: Vec<&str> = matches
                    .iter()
                    .filter_map(|m| m.get("label").and_then(Value::as_str))
                    .collect();
                if !labels.is_empty() {
                    println!("  Asked before: {}", labels.join("; "));
                }
            }
            let warning = agents::text(&item, "warning");
            if !warning.is_empty() {
                eprintln!("Warning: {warning}");
            }
        }
        "ask" => {
            // The same question was still open on the item (issue #971): its tag, not a new ask.
            let already = agents::text(&item, "alreadyOpen").to_string();
            let ask = item["asks"]
                .as_array()
                .and_then(|asks| {
                    if already.is_empty() {
                        asks.last()
                    } else {
                        asks.iter().find(|ask| agents::text(ask, "tag") == already)
                    }
                })
                .cloned()
                .unwrap_or(Value::Null);
            if !already.is_empty() {
                println!(
                    "{name} already asks this as {already} (still open), so it was not asked again: {}",
                    agents::text(&ask, "text")
                );
                println!("  {}", one_line(&item));
                return Ok(());
            }
            println!(
                "{name} asks {}: {}{}{}",
                agents::text(&ask, "tag"),
                agents::text(&ask, "text"),
                if ask["multiple"] == true {
                    " (pick any)"
                } else {
                    ""
                },
                if ask["holds"] == true {
                    " (holds the work up)"
                } else {
                    ""
                }
            );
            let detail = agents::text(&ask, "detail");
            if !detail.is_empty() {
                println!("  {detail}");
            }
            println!("  {}", one_line(&item));
        }
        "settle" => println!("{name}: ask settled. {}", one_line(&item)),
        "done" if item["alreadyDone"] == true => {
            let when = local_time(agents::text(&item, "finishedAt"));
            let landed = agents::text(&item, "landedLabel");
            let now_line = agents::text(&item, "now");
            println!(
                "{name} was already done on {when}{}{}",
                if landed.is_empty() {
                    String::new()
                } else {
                    format!(" ({landed})")
                },
                if now_line.is_empty() {
                    String::new()
                } else {
                    format!(": {now_line}")
                }
            );
        }
        "done" if !agents::text(&item, "rearmedUntil").is_empty() => {
            println!(
                "{name} occurrence done; next due {} (every {}). Pass --final to end the repeat.",
                agents::text(&item, "rearmedUntil"),
                agents::text(&item, "every")
            );
        }
        "drop" => {
            println!("{name} dropped. ghostex work item restore {name} brings it back.")
        }
        _ => {
            println!("{name} {}", one_line(&item));
            if params.get("op").and_then(Value::as_str) == Some("wait") {
                if let Some(waits) = params.get("on").and_then(Value::as_array) {
                    let pr_waits: Vec<&str> = waits
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|w| {
                            crate::coordinators::wait_event(w) == Some("pr")
                                || crate::coordinators::parse_targeted_external_wait(w)
                                    .is_some_and(|(kind, _, _)| kind == "pr")
                        })
                        .collect();
                    if !pr_waits.is_empty() {
                        println!(
                            "  Note: Ghostex does not poll GitHub PRs automatically; once a worker reports the PR/CI result, clear it with `ghostex coordinator item delivered pr <number>`."
                        );
                    }
                }
            }
            if agents::text(&item, "statusDelivery") == "held-midstep" {
                let held: Vec<&str> = item["heldFor"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                println!(
                    "  Inbox Finished held while remaining step(s) finish: {} (pass --checkpoint only if the user explicitly asked for a mid-way check-in).",
                    held.join(", ")
                );
            }
            if let Some(closed) = item["autoClosedLater"].as_array().filter(|a| !a.is_empty()) {
                let refs: Vec<String> = closed
                    .iter()
                    .filter_map(|r| {
                        Some(format!(
                            "{} ({})",
                            r.get("ref")?.as_str()?,
                            r.get("title")?.as_str()?
                        ))
                    })
                    .collect();
                if !refs.is_empty() {
                    println!("  Auto-closed covered Later item(s): {}", refs.join("; "));
                }
            }
            let warning = agents::text(&item, "warning");
            if !warning.is_empty() {
                eprintln!("Warning: {warning}");
            }
        }
    }
    Ok(())
}

/// An RFC 3339 time as this computer's local "2026-11-10 01:52".
fn local_time(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| at.to_string())
}

/// How long ago an RFC 3339 time was ("12m", "3h", "2d").
fn age(at: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    let minutes = chrono::Utc::now()
        .signed_duration_since(at)
        .num_minutes()
        .max(0);
    Some(match minutes {
        0 => "just now".to_string(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    })
}

/// The owner in words: You, Coordinator, a thread's title, what it waits on.
fn owner_words(item: &Value) -> String {
    let owner = &item["owner"];
    let label = agents::text(owner, "label");
    match agents::text(owner, "kind") {
        "thread" => format!("Thread {}", label),
        "item" => format!("waits on {} {label}", agents::text(owner, "ref")),
        "outside" if !label.is_empty() => format!("waits on {label}"),
        _ => label.to_string(),
    }
}

/// `iPhone voice calls · In progress · Coordinator · 3 of 4 steps · 1m`, then where it stands.
fn one_line(item: &Value) -> String {
    let mut parts = vec![
        agents::text(item, "title").to_string(),
        heading(agents::text(item, "status")).replace(" today", ""),
    ];
    let owner = owner_words(item);
    if !owner.is_empty() {
        parts.push(owner);
    }
    let landed = agents::text(item, "landedLabel");
    if !landed.is_empty() {
        parts.push(landed.to_string());
    }
    let total = item["steps"]["total"].as_u64().unwrap_or(0);
    if total > 0 {
        parts.push(format!(
            "{} of {}",
            item["steps"]["done"].as_u64().unwrap_or(0),
            ghostex_gx_protocol::plural(total, "step", "steps")
        ));
    }
    let mut line = parts.join(" · ");
    let now = agents::text(item, "now");
    if !now.is_empty() {
        line.push_str(&format!(": {now}"));
    }
    line
}

fn is_agent_caller() -> bool {
    [
        "GHOSTEX_GLOBAL_SESSION_REF",
        "GHOSTEX_SESSION_ID",
        "GHOSTEX_COORDINATOR_ROLE",
    ]
    .iter()
    .any(|key| {
        std::env::var(key)
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
    })
}

/// Whether `answered` is one of `ask`'s own choice labels (or a comma list of them for
/// `--multiple`), or one of Ghostex's built-in settlement labels on a choice-less task.
fn is_choice_answer(ask: &Value, answered: &str) -> bool {
    if answered.is_empty() {
        return true;
    }
    let labels: Vec<&str> = ask["answers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|choice| choice["label"].as_str())
        .filter(|label| !label.is_empty())
        .collect();
    if labels.contains(&answered) {
        return true;
    }
    if ask["multiple"] == true && !labels.is_empty() {
        let parts: Vec<&str> = answered
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        if !parts.is_empty() && parts.iter().all(|part| labels.contains(part)) {
            return true;
        }
    }
    labels.is_empty()
        && matches!(
            answered,
            "Done" | "Skipped" | "Answered in the chat" | "Sent a picture"
        )
}

fn redacted_answer_text(answered: &str) -> String {
    format!(
        "answered in the user's own words ({}; --answers shows them)",
        ghostex_gx_protocol::plural(answered.chars().count(), "character", "characters")
    )
}

fn redacted_note_text(note: &str) -> String {
    format!(
        "a note in the user's own words ({}; --answers shows it)",
        ghostex_gx_protocol::plural(note.chars().count(), "character", "characters")
    )
}

fn redacted_ask_tags(item: &Value) -> std::collections::HashMap<String, String> {
    let mut tags = std::collections::HashMap::new();
    for ask in item["asks"].as_array().into_iter().flatten() {
        if ask["open"] == true || ask["withdrawn"] == true {
            continue;
        }
        let answered = agents::text(ask, "answered");
        if !answered.is_empty() && !is_choice_answer(ask, answered) {
            let tag = agents::text(ask, "tag");
            if !tag.is_empty() {
                tags.insert(tag.to_string(), redacted_answer_text(answered));
            }
        }
    }
    tags
}

fn redacted_history_text(
    event: &Value,
    redacted_tags: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let words = agents::text(event, "text");
    if words.is_empty() {
        return None;
    }
    match agents::text(event, "kind") {
        "answer" => {
            let (tag, _) = words.split_once(": ")?;
            redacted_tags
                .get(tag)
                .map(|placeholder| format!("{tag}: {placeholder}"))
        }
        "reply" => Some(redacted_answer_text(words)),
        _ => None,
    }
}

fn redact_item_answers(item: &mut Value) {
    let redacted_tags = redacted_ask_tags(item);
    if let Some(asks) = item.get_mut("asks").and_then(Value::as_array_mut) {
        for ask in asks {
            if ask["open"] == true || ask["withdrawn"] == true {
                continue;
            }
            let answered = agents::text(ask, "answered").to_string();
            if !answered.is_empty() && !is_choice_answer(ask, &answered) {
                ask["answered"] = json!(redacted_answer_text(&answered));
            }
            let note = agents::text(ask, "answerNote").to_string();
            if !note.is_empty() {
                ask["answerNote"] = json!(redacted_note_text(&note));
            }
        }
    }
    if let Some(history) = item.get_mut("history").and_then(Value::as_array_mut) {
        for event in history {
            if let Some(replacement) = redacted_history_text(event, &redacted_tags) {
                event["text"] = json!(replacement);
            }
        }
    }
}

fn redact_work_answers(work: &mut Value) {
    if let Some(items) = work.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            redact_item_answers(item);
        }
    }
}

fn print_item(item: &Value, full: bool, show_answers: bool) {
    let mut head = format!(
        "  {}  {}",
        agents::text(item, "ref"),
        agents::text(item, "title")
    );
    let mut tags = Vec::new();
    let owner = owner_words(item);
    if !owner.is_empty() {
        tags.push(owner);
    }
    let total = item["steps"]["total"].as_u64().unwrap_or(0);
    if total > 0 {
        tags.push(format!(
            "{} of {}",
            item["steps"]["done"].as_u64().unwrap_or(0),
            ghostex_gx_protocol::plural(total, "step", "steps")
        ));
    }
    let reason = agents::text(item, "reason");
    if !reason.is_empty() {
        tags.push(match reason {
            "next" => "up next".to_string(),
            "held" => match agents::text(item, "release") {
                "" => "held".to_string(),
                release => format!("held for {release}"),
            },
            other => other.to_string(),
        });
    }
    let flag = agents::text(item, "flag");
    if !flag.is_empty() {
        tags.push(flag.to_string());
    }
    let landed = agents::text(item, "landedLabel");
    if !landed.is_empty() {
        tags.push(landed.to_string());
    }
    let asked_before = agents::text(item, "askedBefore");
    if !asked_before.is_empty() {
        tags.push(format!("asked before: {asked_before}"));
    }
    let req_total = item["requests"]["total"].as_u64().unwrap_or(0);
    if req_total > 0 {
        tags.push(format!(
            "{} of {}",
            item["requests"]["done"].as_u64().unwrap_or(0),
            ghostex_gx_protocol::plural(req_total, "ask", "asks")
        ));
    }
    let parent_ref = agents::text(item, "parent");
    if !parent_ref.is_empty() {
        let ptitle = agents::text(item, "parentTitle");
        if ptitle.is_empty() {
            tags.push(format!("in {parent_ref}"));
        } else {
            tags.push(format!("in {parent_ref} {ptitle}"));
        }
    }
    let child_total = item["children"]["total"].as_u64().unwrap_or(0);
    if child_total > 0 {
        tags.push(format!(
            "{} of {child_total} items done",
            item["children"]["done"].as_u64().unwrap_or(0)
        ));
    }
    if item["untested"] == true {
        tags.push("untested".to_string());
    }
    if let Some(age) = age(agents::text(item, "at")) {
        tags.push(age);
    }
    if !tags.is_empty() {
        head.push_str(&format!("  [{}]", tags.join(", ")));
    }
    println!("{head}");
    let now = agents::text(item, "now");
    if !now.is_empty() {
        println!("      {now}");
    }
    for req in item["requests"]["rows"].as_array().into_iter().flatten() {
        let rid = agents::text(req, "id");
        let mark = if req["done"] == true { "x" } else { " " };
        if rid.is_empty() {
            println!("      [{mark}] {}", agents::text(req, "text"));
        } else {
            println!("      [{mark}] {rid}: {}", agents::text(req, "text"));
        }
    }
    for child in item["children"]["rows"].as_array().into_iter().flatten() {
        println!(
            "      |- {} {} [{}]",
            agents::text(child, "ref"),
            agents::text(child, "title"),
            agents::text(child, "statusLabel")
        );
    }
    if let Some(links) = item["links"].as_array() {
        if full || links.len() > 1 {
            for link in links {
                let url = agents::text(link, "url");
                let label = agents::text(link, "label");
                if !url.is_empty() {
                    if !label.is_empty() && label != url {
                        println!("      link {label}: {url}");
                    } else {
                        println!("      link {url}");
                    }
                }
            }
        }
    }
    for ask in item["asks"].as_array().into_iter().flatten() {
        if ask["open"] != true && !full {
            continue;
        }
        let answers: Vec<String> = ask["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|choice| {
                let label = agents::text(choice, "label").to_string();
                if choice["recommended"] == true {
                    format!("{label}*")
                } else {
                    label
                }
            })
            .collect();
        let state = if ask["open"] == true {
            if ask["holds"] == true {
                "for you, holds it up".to_string()
            } else {
                "for you".to_string()
            }
        } else if ask["withdrawn"] == true {
            "withdrawn".to_string()
        } else {
            let answered = agents::text(ask, "answered");
            let state = if show_answers || is_choice_answer(ask, answered) {
                format!("answered: {answered}")
            } else {
                redacted_answer_text(answered)
            };
            match agents::text(ask, "answerNote") {
                "" => state,
                note if show_answers => format!("{state}; note: {note}"),
                note => format!("{state}, with {}", redacted_note_text(note)),
            }
        };
        println!(
            "      ? {} {}{}  ({state})",
            agents::text(ask, "tag"),
            agents::text(ask, "text"),
            match (answers.is_empty(), ask["multiple"] == true) {
                (true, _) => String::new(),
                (false, true) => format!(" [pick any: {}]", answers.join(" | ")),
                (false, false) => format!(" [{}]", answers.join(" | ")),
            }
        );
        let detail = agents::text(ask, "detail");
        if !detail.is_empty() {
            println!("        {detail}");
        }
    }
    for wait in item["waits"].as_array().into_iter().flatten() {
        let until = agents::text(wait, "until");
        let every = agents::text(wait, "every");
        let overdue = agents::text(wait, "overdue");
        println!(
            "      waits on {}{}{}{}{}",
            match agents::text(wait, "kind") {
                "item" | "ask"
                    if !agents::text(wait, "label").starts_with(agents::text(wait, "on")) =>
                    format!(
                        "{} {}",
                        agents::text(wait, "on"),
                        agents::text(wait, "label")
                    ),
                _ => agents::text(wait, "label").to_string(),
            },
            if until.is_empty() || agents::text(wait, "kind") == "date" {
                String::new()
            } else {
                format!(" (until {until})")
            },
            if every.is_empty() {
                String::new()
            } else {
                format!(" [every {every}]")
            },
            if overdue.is_empty() {
                String::new()
            } else {
                format!(" [{overdue}]")
            },
            if wait["open"] == true {
                String::new()
            } else if let Some(name) = wait["delivered"].as_str() {
                format!(
                    ": happened ({name}, {})",
                    local_time(agents::text(wait, "deliveredAt"))
                )
            } else {
                ": done".to_string()
            }
        );
    }
    let delivered = agents::text(item, "delivered");
    if !delivered.is_empty() {
        println!("      delivered ({delivered}): check it shipped and finish it");
    }
    let reopened = agents::text(item, "reopenedByThread");
    if !reopened.is_empty() {
        println!("      marked done, but thread active again: {reopened}");
    }
    let overdue = agents::text(item, "overdue");
    if !overdue.is_empty() {
        println!("      overdue: {overdue}");
    }
    let recheck = agents::text(item, "recheck");
    if !recheck.is_empty() {
        println!("      recheck: {recheck}");
    }
    let parked = agents::text(item, "parked");
    if !parked.is_empty() {
        println!("      parked: {parked}: start it, ask the user or drop it");
    }
    // Only the coordinator sees this: the user reads In progress and nothing to do.
    let quiet = agents::text(item, "quiet");
    if !quiet.is_empty() {
        println!("      thread quiet (heal it, the user is not told to act): {quiet}");
    }
    let dead = agents::text(item, "deadThread");
    if !dead.is_empty() {
        println!("      thread stopped: {dead} (dropped to Not being worked on)");
    }
    if item["kind"] == "item" {
        for thread in item["threads"].as_array().into_iter().flatten() {
            let state = agents::text(thread, "state");
            println!(
                "      thread {} {}{}",
                agents::text(thread, "sessionId"),
                agents::text(thread, "title"),
                if state.is_empty() {
                    String::new()
                } else {
                    format!(" ({state})")
                }
            );
        }
    }
    if full {
        let rows = item["steps"]["rows"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if !rows.is_empty() {
            println!("      Steps:");
            for step in rows {
                println!(
                    "        [{}] {}",
                    if step["done"] == true { "x" } else { " " },
                    agents::text(&step, "text")
                );
            }
        }
        let history = item["history"].as_array().cloned().unwrap_or_default();
        if !history.is_empty() {
            let redacted_tags = if show_answers {
                std::collections::HashMap::new()
            } else {
                redacted_ask_tags(item)
            };
            println!("      History:");
            for event in history {
                let words = if show_answers {
                    agents::text(&event, "text").to_string()
                } else {
                    redacted_history_text(&event, &redacted_tags)
                        .unwrap_or_else(|| agents::text(&event, "text").to_string())
                };
                println!(
                    "        {}  {}{}",
                    local_time(agents::text(&event, "at")),
                    agents::text(&event, "kind"),
                    if words.is_empty() {
                        String::new()
                    } else {
                        format!(": {words}")
                    }
                );
            }
        }
    }
}

fn print_ready(res: &Value) {
    let items = res["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!("Nothing unblocked waiting to move right now.");
        return;
    }
    println!("What can move now ({}):", items.len());
    for item in &items {
        let iref = agents::text(item, "ref");
        let title = agents::text(item, "title");
        let reason = agents::text(item, "readyReason");
        let parent = agents::text(item, "parent");
        let parent_suffix = if parent.is_empty() {
            String::new()
        } else {
            format!("  (part of {parent})")
        };
        println!("  {iref}  {title}  [{reason}]{parent_suffix}");
        if let Some(req) = item
            .pointer("/requests/rows")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
        {
            let text = agents::text(req, "text");
            if !text.is_empty() {
                println!("        asked: \"{text}\"");
            }
        }
        let now_line = agents::text(item, "now");
        if !now_line.is_empty() {
            println!("        now: {now_line}");
        }
    }
}

fn print_search(res: &Value) {
    let query = agents::text(res, "query");
    let live = res["items"].as_array().cloned().unwrap_or_default();
    let archived = res["archived"].as_array().cloned().unwrap_or_default();
    if live.is_empty() && archived.is_empty() {
        println!("No work items matched \"{query}\".");
        return;
    }
    if !live.is_empty() {
        println!("Current and recent ({}):", live.len());
        for item in &live {
            println!("  {}  {}", agents::text(item, "ref"), one_line(item));
        }
    }
    if !archived.is_empty() {
        println!("Archived ({}):", archived.len());
        for row in &archived {
            let summary = agents::text(row, "summary");
            let date = agents::text(row, "date");
            let landed = agents::text(row, "landed");
            let mut meta = Vec::new();
            if !date.is_empty() {
                meta.push(format!("done {date}"));
            }
            if !landed.is_empty() {
                meta.push(landed.to_string());
            }
            let suffix = if meta.is_empty() {
                String::new()
            } else {
                format!(" [{}]", meta.join(", "))
            };
            if summary.is_empty() {
                println!(
                    "  {}  {}{}",
                    agents::text(row, "ref"),
                    agents::text(row, "title"),
                    suffix
                );
            } else {
                println!(
                    "  {}  {}{}: {}",
                    agents::text(row, "ref"),
                    agents::text(row, "title"),
                    suffix,
                    summary
                );
            }
        }
    }
}

fn print_list(work: &Value, all: bool, show_answers: bool) {
    let items = work["items"].as_array().cloned().unwrap_or_default();
    let mut empty = true;
    for (status, _) in HEADINGS {
        // A task left for the user by a finished item is still theirs: it lists under Needs you,
        // as the Work panel shows it.
        let has_open_ask = |item: &&Value| {
            item["asks"]
                .as_array()
                .is_some_and(|asks| asks.iter().any(|ask| ask["open"] == true))
        };
        let listed: Vec<&Value> = items
            .iter()
            .filter(|item| {
                item["status"] == status
                    || (status == "needs" && item["status"] == "finished" && has_open_ask(item))
            })
            // Finished means today's, unless --all.
            .filter(|item| all || status != "finished" || item["today"] != false)
            .collect();
        if listed.is_empty() {
            continue;
        }
        empty = false;
        let title = if all && status == "finished" {
            "Finished"
        } else {
            heading(status)
        };
        if status == "finished" && !all {
            println!("{title} ({}): --all lists them", listed.len());
            continue;
        }
        println!("{title} ({})", listed.len());
        for item in listed {
            print_item(item, false, show_answers);
        }
    }
    if all {
        let dropped: Vec<&Value> = items
            .iter()
            .filter(|item| item["status"] == "dropped")
            .collect();
        if !dropped.is_empty() {
            empty = false;
            println!("Dropped ({})", dropped.len());
            for item in dropped {
                print_item(item, false, show_answers);
            }
        }
    }
    if empty {
        println!("No work items yet: ghostex work item add \"<line of work>\" starts one.");
    }
    let notice = agents::text(work, "idleNotice");
    if !notice.is_empty() {
        println!("\n{notice}");
    }
}

pub(super) use crate::coordinators::{
    short_work_title as short_title, turn_problems, WorkProblem as Problem,
    WORK_PROBLEM_KINDS as PROBLEM_KINDS,
};

/// `item list --check`: the problems by kind, each kind's fix once, or one line saying all is
/// clear with the counts.
fn print_check(work: &Value, problems: &[Problem]) {
    if problems.is_empty() {
        let count = |status: &str| work["counts"][status].as_u64().unwrap_or(0);
        let mut parts = vec![match count("moving") {
            0 => "nothing in progress".to_string(),
            moving => format!("{moving} in progress (each on a running thread)"),
        }];
        let all_needs_have_action = work["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["status"].as_str() == Some("needs"))
            .all(|row| {
                row["asks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|ask| ask["open"] == true)
                    || row["threads"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|t| t["state"].as_str() == Some("waiting"))
            });
        let needs_words = if all_needs_have_action {
            "need you (each has its ask)"
        } else {
            "need you"
        };
        for (status, words) in [
            ("waiting", "waiting (none due)"),
            ("needs", needs_words),
            ("blocked", "blocked on you"),
        ] {
            if count(status) > 0 {
                parts.push(format!("{} {words}", count(status)));
            }
        }
        println!("Turn check: all clear. {}.", parts.join(", "));
        return;
    }
    println!(
        "Turn check: {} to fix before you end your turn:",
        problems.len()
    );
    for (kind, heading, _, fix) in PROBLEM_KINDS {
        let group: Vec<&Problem> = problems
            .iter()
            .filter(|problem| problem.kind == kind)
            .collect();
        if group.is_empty() {
            continue;
        }
        println!("  {heading}:");
        for problem in &group {
            let detail = if problem.detail.is_empty() {
                String::new()
            } else {
                format!(" ({})", problem.detail)
            };
            println!(
                "    {} {}{detail}",
                problem.reference,
                short_title(&problem.title, 50)
            );
        }
        let fix = match group.as_slice() {
            [one] => fix.replace("W<n>", &one.reference),
            _ => fix.to_string(),
        };
        println!("    -> {fix}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_answers_stay_visible_and_typed_answers_are_redacted() {
        let single_choice = json!({
            "tag": "Q1",
            "open": false,
            "answers": [{ "label": "Yes" }, { "label": "No" }],
            "answered": "Yes",
        });
        assert!(is_choice_answer(&single_choice, "Yes"));
        assert!(!is_choice_answer(&single_choice, "custom typed reply"));

        let multi_choice = json!({
            "tag": "Q2",
            "open": false,
            "multiple": true,
            "answers": [{ "label": "macOS" }, { "label": "Linux" }, { "label": "Windows" }],
            "answered": "macOS, Linux",
        });
        assert!(is_choice_answer(&multi_choice, "macOS, Linux"));
        assert!(!is_choice_answer(&multi_choice, "macOS, custom note"));

        let task_done = json!({
            "tag": "Q3",
            "open": false,
            "answers": [],
            "answered": "Done",
        });
        assert!(is_choice_answer(&task_done, "Done"));
        assert!(!is_choice_answer(&task_done, "my-typed-value-123"));

        let mut item = json!({
            "ref": "W7",
            "asks": [
                single_choice,
                multi_choice,
                {
                    "tag": "Q4",
                    "open": false,
                    "answers": [{ "label": "Yes" }, { "label": "No" }],
                    "answered": "my typed free-text answer",
                },
            ],
            "history": [
                { "kind": "answer", "text": "Q1: Yes", "at": "2026-12-28T10:00:00Z" },
                { "kind": "answer", "text": "Q4: my typed free-text answer", "at": "2026-12-28T10:01:00Z" },
                { "kind": "reply", "text": "another typed reply", "at": "2026-12-28T10:02:00Z" },
            ],
        });
        redact_item_answers(&mut item);
        assert_eq!(item["asks"][0]["answered"], "Yes");
        assert_eq!(item["asks"][1]["answered"], "macOS, Linux");
        assert_eq!(
            item["asks"][2]["answered"],
            "answered in the user's own words (25 characters; --answers shows them)"
        );
        assert_eq!(item["history"][0]["text"], "Q1: Yes");
        assert_eq!(
            item["history"][1]["text"],
            "Q4: answered in the user's own words (25 characters; --answers shows them)"
        );
        assert_eq!(
            item["history"][2]["text"],
            "answered in the user's own words (19 characters; --answers shows them)"
        );
    }
}
