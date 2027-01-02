//! `ghostex coordinator progress`: a Live page that says where the coordinator's work stands, made
//! by Ghostex from the work items and published into the Inbox. Run again it takes the last one's
//! place.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User: "user sometimes asks for update, can we send a live page to his inbox and the agent MUST say sending live page about progress now, and just snippet about the current progress at least? because right now it doesn't say anything and user is confused??" So a question like "how is it going" gets both at once: this page, and a short answer that says where things stand and that the page is there. Ghostex builds the page itself, so the answer waits for no thread and the coordinator writes none of it.

use std::fs;

use chrono::{DateTime, Local, Utc};
use serde_json::{json, Map, Value};

use super::command::target_coordinator;
use crate::ghostex_cli::{
    agents::text,
    args::ParsedArgs,
    rpc::{call_gxserver_rpc, gxserver_root, CliError, CliResult},
};

const PROGRESS_HELP: &str = "Usage: ghostex coordinator progress [--coordinator <ref>]

Publishes a Live page with where your work stands into the Inbox, made from your work items. Run
it when the user asks how it is going, then answer in the chat at once: where it stands in at most
four short lines, and that the page with the progress is in the Inbox.";

const FINISHED_FOR_HOURS: i64 = 24;
const NEXT_SHOWN: usize = 12;
const FINISHED_SHOWN: usize = 20;

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    if parsed.flags.truthy("help") || parsed.flags.truthy("h") {
        println!("{PROGRESS_HELP}");
        return Ok(());
    }
    let (coordinator, flags) = target_coordinator(parsed)?;
    let mut params = Map::new();
    params.insert("projectId".into(), coordinator["projectId"].clone());
    params.insert("sessionId".into(), coordinator["sessionId"].clone());
    params.insert("op".into(), json!("list"));
    params.insert("all".into(), json!(true));
    let work = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;
    let items: Vec<&Value> = work["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["kind"] == "item")
        .collect();
    let Some(page) = progress_page(text(&coordinator, "title"), &items, Utc::now()) else {
        println!("Nothing is being worked on and nothing finished in the last day, so there is no page to show. Say that in the chat.");
        return Ok(());
    };
    let folder = gxserver_root().join("progress-pages");
    let session: String = text(&coordinator, "sessionId")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let path = folder.join(format!("{session}.json"));
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(&path, page.to_string()))
        .map_err(|error| CliError::Other(format!("Could not write {}: {error}", path.display())))?;
    crate::ghostex_cli::show::show_shipped_page_in_inbox(&[path.to_string_lossy().into_owned()])?;
    println!("The page with the progress is in the Inbox, so don't put its card into your reply. Now answer the user in the chat, in at most four short lines: where it stands, what comes next, and that the page with the progress is in the Inbox.");
    Ok(())
}

/// The page's parts, or `None` when there is nothing to tell.
fn progress_page(coordinator: &str, items: &[&Value], now: DateTime<Utc>) -> Option<Value> {
    let with = |wanted: &[&str]| -> Vec<&Value> {
        (items.iter().copied())
            .filter(|item| wanted.contains(&text(item, "status")))
            .collect()
    };
    let yours = with(&["needs", "blocked"]);
    let running = with(&["moving", "idle"]);
    let waiting = with(&["waiting"]);
    let next: Vec<&Value> = with(&["later"])
        .into_iter()
        .filter(|item| text(item, "reason") == "next")
        .collect();
    let finished_at = |item: &Value| {
        ["finishedAt", "at"]
            .iter()
            .find_map(|key| DateTime::parse_from_rfc3339(text(item, key)).ok())
            .map(|at| at.with_timezone(&Utc))
    };
    let mut finished: Vec<(DateTime<Utc>, &Value)> = with(&["finished"])
        .into_iter()
        .filter_map(|item| Some((finished_at(item)?, item)))
        .filter(|(at, _)| now - *at < chrono::Duration::hours(FINISHED_FOR_HOURS))
        .collect();
    finished.sort_by_key(|(at, _)| std::cmp::Reverse(*at));

    let mut parts: Vec<Value> = Vec::new();
    if !yours.is_empty() {
        parts.push(json!({ "heading": "Waits for you" }));
        parts.push(json!({ "bullets": yours.iter().map(|item| line(item, &open_ask(item))).collect::<Vec<_>>() }));
        parts.push(json!({ "text": "You answer these in the Inbox." }));
    }
    if !running.is_empty() {
        parts.push(json!({ "heading": "Being worked on" }));
        for item in &running {
            parts.push(json!({ "subheading": words(text(item, "title")) }));
            let now_line = words(text(item, "now"));
            if !now_line.is_empty() {
                parts.push(json!({ "text": now_line }));
            } else if text(item, "status") == "idle" {
                parts.push(json!({ "text": "Nobody works on this right now." }));
            }
            let steps = checklist(item);
            if !steps.is_empty() {
                parts.push(json!({ "checklist": steps }));
            }
        }
    }
    if !waiting.is_empty() {
        parts.push(json!({ "heading": "Waits for something else" }));
        parts.push(json!({ "bullets": waiting.iter().map(|item| {
            let what = item["waits"][0]["label"].as_str().unwrap_or_default();
            let now_line = text(item, "now");
            line(item, if now_line.is_empty() { what } else { now_line })
        }).collect::<Vec<_>>() }));
    }
    if !finished.is_empty() {
        parts.push(json!({ "heading": "Finished in the last day" }));
        parts.push(
            json!({ "checklist": finished.iter().take(FINISHED_SHOWN).map(|(at, item)| json!({
            "text": words(text(item, "title")),
            "is": "done",
            "note": crate::clock_text::moment(&at.with_timezone(&Local), "{time}"),
        })).collect::<Vec<_>>() }),
        );
        parts.extend(more(finished.len(), FINISHED_SHOWN));
    }
    if !next.is_empty() {
        parts.push(json!({ "heading": "Comes next" }));
        parts.push(json!({ "bullets": next.iter().take(NEXT_SHOWN).map(|item| line(item, "")).collect::<Vec<_>>() }));
        parts.extend(more(next.len(), NEXT_SHOWN));
    }
    if parts.is_empty() {
        return None;
    }
    let name = match coordinator.trim() {
        "" => "Your work".to_string(),
        name => words(name),
    };
    let summary = [
        (running.len(), "being worked on"),
        (yours.len(), "waiting for you"),
        (finished.len(), "finished in the last day"),
    ]
    .iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| format!("{count} {what}"))
    .collect::<Vec<_>>()
    .join(", ");
    Some(json!({
        "title": format!("{name}: where it stands"),
        "area": "Progress",
        "summary": if summary.is_empty() { "Nothing is being worked on right now.".to_string() } else { format!("{summary}.") },
        "chips": [crate::clock_text::moment(&now.with_timezone(&Local), "%-d %B, {time}")],
        "parts": parts,
    }))
}

fn more(count: usize, shown: usize) -> Option<Value> {
    (count > shown).then(|| json!({ "text": format!("And {} more.", count - shown) }))
}

/// "**Title:** what about it".
fn line(item: &Value, about: &str) -> String {
    let title = words(text(item, "title"));
    match words(about).as_str() {
        "" => title,
        about => format!("**{title}:** {about}"),
    }
}

fn open_ask(item: &Value) -> String {
    (item["asks"].as_array().into_iter().flatten())
        .find(|ask| ask["open"] == true)
        .map(|ask| text(ask, "text"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| text(item, "now"))
        .to_string()
}

/// The item's steps, or what its smaller parts are when it has any.
fn checklist(item: &Value) -> Vec<Value> {
    let rows = |pointer: &str| {
        item.pointer(pointer)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let children = rows("/children/rows");
    if !children.is_empty() {
        return children
            .iter()
            .filter(|child| text(child, "status") != "dropped")
            .map(|child| {
                let is = match text(child, "status") {
                    "finished" => "done",
                    "moving" => "now",
                    _ => "",
                };
                step(text(child, "title"), is)
            })
            .collect();
    }
    let mut now_given = false;
    rows("/steps/rows")
        .iter()
        .map(|row| {
            let is = if row["done"] == true {
                "done"
            } else if std::mem::replace(&mut now_given, true) {
                ""
            } else {
                "now"
            };
            step(text(row, "text"), is)
        })
        .collect()
}

fn step(what: &str, is: &str) -> Value {
    let mut step = json!({ "text": words(what) });
    if !is.is_empty() {
        step["is"] = json!(is);
    }
    step
}

/// `text` on one line, without the marks a part would read as Markdown.
fn words(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['*', '`', '<', '>', '[', ']'], "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(items: Value) -> Option<Value> {
        let items: Vec<&Value> = items.as_array().expect("items").iter().collect();
        let now = DateTime::parse_from_rfc3339("2027-01-01T12:00:00Z").expect("a time");
        progress_page("Lake trip", &items, now.with_timezone(&Utc))
    }

    #[test]
    fn it_says_what_runs_what_waits_and_what_finished() {
        let page = page(json!([
            { "kind": "item", "status": "moving", "title": "Lake page", "now": "Painting the `water`",
              "steps": { "rows": [{ "text": "Shore", "done": true }, { "text": "Water", "done": false },
                                  { "text": "Boats", "done": false }] } },
            { "kind": "item", "status": "needs", "title": "Boats",
              "asks": [{ "text": "Red or blue?", "open": true }] },
            { "kind": "item", "status": "finished", "title": "Forest page", "at": "2027-01-01T09:00:00Z" },
            { "kind": "item", "status": "finished", "title": "Old page", "at": "2026-12-20T09:00:00Z" },
        ]))
        .expect("a page");
        assert_eq!(page["title"], "Lake trip: where it stands");
        assert_eq!(
            page["summary"],
            "1 being worked on, 1 waiting for you, 1 finished in the last day."
        );
        let said = page["parts"].to_string();
        assert!(said.contains("**Boats:** Red or blue?"), "{said}");
        assert!(said.contains("Painting the water"), "{said}");
        assert!(
            said.contains("Forest page") && !said.contains("Old page"),
            "{said}"
        );
        let steps = &page["parts"][6]["checklist"];
        assert_eq!(steps[0]["is"], "done");
        assert_eq!(steps[1]["is"], "now");
        assert_eq!(steps[2]["is"], Value::Null);
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("page.json");
        std::fs::write(&file, page.to_string()).expect("written");
        let built = crate::ghostex_cli::visual_page_build::page_of_parts(&file.to_string_lossy());
        assert!(built.is_ok_and(|page| page.is_some()));
    }

    #[test]
    fn with_nothing_to_tell_there_is_no_page() {
        assert!(page(json!([])).is_none());
    }
}
