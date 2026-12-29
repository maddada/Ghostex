//! The tools an app gets, by the level the user gave it, and running them.
//!
//! An app never gets a tool to approve, answer for the user, change settings, open files or a
//! terminal, or close a chat: there is none in this list, whatever the level.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::door::Runtime;
use super::look;
use super::service::now_ms;
use super::store::{Level, OutsideApp};
use crate::server::AppState;

const WITHIN: Duration = Duration::from_secs(45);

struct Tool {
    name: &'static str,
    title: &'static str,
    level: Level,
    description: &'static str,
    /// Property, its schema, and whether it has to be there.
    takes: fn() -> Vec<(&'static str, Value, bool)>,
}

fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn count(description: &str, max: usize) -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": max, "description": description })
}

fn project() -> Value {
    string("Only this project: its id from list_projects.")
}

pub(super) fn chat() -> Value {
    string("The chat's id from list_chats or search_chats.")
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "list_projects",
        title: "List projects",
        level: Level::Look,
        description: "The projects this app may see on the user's computer: id and name.",
        takes: Vec::new,
    },
    Tool {
        name: "list_chats",
        title: "List chats",
        level: Level::Look,
        description: "The open chats with their agents: id, title, project, agent, state (working, waiting on a question or an approval, idle, sleeping) and what waits for the user there. Those that wait for the user come first.",
        takes: || {
            let waiting = json!({ "type": "boolean", "description": "Only chats where something waits for the user." });
            vec![("project", project(), false), ("only_waiting", waiting, false)]
        },
    },
    Tool {
        name: "read_chat",
        title: "Read a chat",
        level: Level::Look,
        description: "The latest messages of a chat, oldest first, without tool calls. A long message keeps its end.",
        takes: || {
            let how_many = count("How many messages, 10 when left out.", look::MESSAGES_MAX);
            vec![("chat", chat(), true), ("count", how_many, false)]
        },
    },
    Tool {
        name: "search_chats",
        title: "Search chats",
        level: Level::Look,
        description: "Finds chats, open and closed, by the words said in them.",
        takes: || {
            let how_many = count("How many results, 10 when left out.", look::FOUND_MAX);
            vec![
                ("query", string("The words to look for."), true),
                ("project", project(), false),
                ("count", how_many, false),
            ]
        },
    },
    Tool {
        name: "list_automations",
        title: "List automations",
        level: Level::Look,
        description: "The prompts Ghostex runs on a schedule: name, project, when they run and whether they are on.",
        takes: || vec![("project", project(), false)],
    },
];

pub(super) fn level_of(name: &str) -> Option<Level> {
    let tool = TOOLS.iter().find(|tool| tool.name == name)?;
    Some(tool.level)
}

/// The tools of a level, always in the same order.
pub(super) fn definitions(level: Level) -> Vec<Value> {
    let own = TOOLS.iter().filter(|tool| tool.level <= level);
    own.map(definition).collect()
}

fn definition(tool: &Tool) -> Value {
    let takes = (tool.takes)();
    let required: Vec<&str> = takes
        .iter()
        .filter(|(.., must)| *must)
        .map(|t| t.0)
        .collect();
    let properties: serde_json::Map<String, Value> = takes
        .iter()
        .map(|(name, schema, _)| (name.to_string(), schema.clone()))
        .collect();
    let looks = tool.level == Level::Look;
    json!({
        "name": tool.name,
        "title": tool.title,
        "description": tool.description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "title": tool.title,
            "readOnlyHint": looks,
            // A chat an app writes to can do anything its agent may.
            "destructiveHint": !looks,
            "idempotentHint": looks,
            "openWorldHint": !looks,
        },
    })
}

/// The app as it is now: the user may have switched it off, removed it or lowered it since the
/// request came in.
pub(super) fn still_in(
    runtime: &Runtime,
    app_id: &str,
    needs: Level,
) -> Result<OutsideApp, String> {
    let app = runtime.store.read(|apps| {
        let app = apps.app(app_id).filter(|app| apps.on && app.enabled);
        app.cloned()
    });
    app.filter(|app| app.level >= needs)
        .ok_or_else(|| "The user doesn't let this app do that any more.".to_string())
}

pub(super) async fn run(
    runtime: &Runtime,
    app_id: &str,
    name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    let state = runtime.state().ok_or("Ghostex is stopping. Try again.")?;
    let needs = level_of(name).ok_or("Unknown tool")?;
    let app = still_in(runtime, app_id, needs)?;
    let due = runtime.store.note_used(app_id, now_ms());
    let done = tokio::time::timeout(WITHIN, dispatch(&state, app, name, arguments))
        .await
        .unwrap_or_else(|_| Err("This took too long. Try again.".into()));
    if due {
        let state = state.clone();
        let save = move || state.outside_apps.runtime.store.save_used();
        let _ = tokio::task::spawn_blocking(save).await;
    }
    done
}

async fn dispatch(
    state: &Arc<AppState>,
    app: OutsideApp,
    name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    if name == "read_chat" {
        return look::read_chat(state, app, arguments).await;
    }
    let (state, name, arguments) = (state.clone(), name.to_string(), arguments.clone());
    tokio::task::spawn_blocking(move || match name.as_str() {
        "list_projects" => look::list_projects(&state, &app),
        "list_chats" => look::list_chats(&state, &app, &arguments),
        "search_chats" => look::search_chats(&state, &app, &arguments),
        "list_automations" => look::list_automations(&state, &app, &arguments),
        _ => Err("Unknown tool".into()),
    })
    .await
    .unwrap_or_else(|_| Err("Something went wrong in Ghostex. Try again.".into()))
}
