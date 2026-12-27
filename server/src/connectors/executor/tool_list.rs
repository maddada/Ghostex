//! What Executor says of an app's tools: which only read, and what each does, from the list its
//! own app gives (`tools.executor.tools.list`). Ghostex asks for it itself; agents can't reach
//! that app.
//!
//! CDXC:Connectors 2026-12-26 DECISION:
//! User (Q3017): see whether Executor can tell Ghostex which tools only read, by its tools' own hints; if so, reading never asks. It can: an app lists each tool with `readOnly`, true for a `query` or for a remote MCP tool its server marks `readOnlyHint`. So those run without a card, as a server connection's do. A tool whose app itself declares approval still pauses in Executor and asks. When the list can't be read (a hosted sign-in without Executor's own app), nothing is known and calls follow the workspace's rules.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::super::agent::{asks_on_its_own, AppRef, ToolFacts};
use super::agent::{enter, rpc};
use super::cli::MANAGEMENT_SLUG;
use super::status::Snapshot;

/// How long a list stands. Short, since an app can be deployed again with other tools.
const FRESH_FOR: Duration = Duration::from_secs(60);
const LIST_WITHIN: Duration = Duration::from_secs(20);
/// Pages of one app's list Ghostex reads at most.
const MAX_PAGES: usize = 20;

#[derive(Clone, Copy)]
struct Tool {
    read_only: bool,
    asks_on_its_own: bool,
}

/// An app's tools by name; `None` when the list couldn't be read.
type Tools = Option<HashMap<String, Tool>>;

/// The last lists, by host and app id.
static LISTS: Mutex<Option<HashMap<(String, String), (Instant, Tools)>>> = Mutex::new(None);

fn lists() -> MutexGuard<'static, Option<HashMap<(String, String), (Instant, Tools)>>> {
    LISTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn page(snapshot: &Snapshot, app: &str, cursor: Option<&str>) -> Option<Value> {
    let mut query = json!({ "app": app });
    if let Some(cursor) = cursor {
        query["cursor"] = json!(cursor);
    }
    let result = rpc(
        snapshot,
        "tools/call",
        json!({ "name": "call", "arguments": { "calls": {
            "path": format!("tools.{MANAGEMENT_SLUG}.tools.list"),
            "input": { "query": query },
        } } }),
        LIST_WITHIN,
    )
    .ok()?;
    let answer = result.pointer("/structuredContent/execution/value")?;
    (answer.get("ok").and_then(Value::as_bool) == Some(true))
        .then(|| answer.get("value").cloned())?
}

fn read(snapshot: &Snapshot, app: &str) -> Tools {
    let _call = enter(snapshot).ok()?;
    let mut tools = HashMap::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let page = page(snapshot, app, cursor.as_deref())?;
        for tool in page.get("items").and_then(Value::as_array)? {
            let Some(name) = tool.get("name").and_then(Value::as_str) else {
                continue;
            };
            let flag = |pointer: &str| tool.pointer(pointer).and_then(Value::as_bool);
            let description = tool
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            tools.insert(
                name.to_string(),
                Tool {
                    read_only: flag("/readOnly") == Some(true),
                    // `destructiveHint` isn't used here: services mark ordinary edits with it (doop.design marks drawing), and an Executor app declares approval for what needs it.
                    asks_on_its_own: asks_on_its_own(name, description, false),
                },
            );
        }
        cursor = page.get("next").and_then(Value::as_str).map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    Some(tools)
}

fn tool(snapshot: &Snapshot, app: &str, name: &str) -> Option<Tool> {
    let (_, host) = snapshot.usable()?;
    let key = (host.unwrap_or_default().to_string(), app.to_string());
    let kept = lists()
        .get_or_insert_with(HashMap::new)
        .get(&key)
        .filter(|(at, _)| at.elapsed() < FRESH_FOR)
        .map(|(_, tools)| tools.as_ref().and_then(|tools| tools.get(name)).copied());
    if let Some(found) = kept {
        return found;
    }
    let tools = read(snapshot, app);
    let found = tools.as_ref().and_then(|tools| tools.get(name)).copied();
    lists()
        .get_or_insert_with(HashMap::new)
        .insert(key, (Instant::now(), tools));
    found
}

/// What Ghostex knows of `<slug>.<name>`. Blocking.
pub(super) fn facts(snapshot: &Snapshot, slug: &str, name: &str) -> ToolFacts {
    let mut facts = ToolFacts::unknown(format!("executor:{slug}.{name}"));
    let Some(app) = snapshot.app_by_slug(slug).filter(|app| !app.id.is_empty()) else {
        return facts;
    };
    if let Some(tool) = tool(snapshot, &app.id, name) {
        facts.read_only = tool.read_only;
        facts.app = (!tool.asks_on_its_own).then(|| AppRef {
            key: format!("executor:{}", app.id),
            name: app.name.clone(),
            prefix: format!("executor:{slug}."),
        });
    }
    facts
}

/// The apps Ghostex knows by address, for Settings.
pub(crate) fn known_apps() -> Vec<AppRef> {
    match super::status::snapshot().apps {
        Some(Ok(apps)) => apps
            .into_iter()
            .filter(|app| !app.id.is_empty())
            .map(|app| AppRef {
                key: format!("executor:{}", app.id),
                prefix: format!("executor:{}.", app.slug),
                name: app.name,
            })
            .collect(),
        _ => Vec::new(),
    }
}
