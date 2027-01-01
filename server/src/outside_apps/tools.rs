//! The tools an app gets, by the level the user gave it, and running them.
//!
//! An app never gets a tool to approve, answer for the user, change settings, open files or a
//! terminal, or close a chat: there is none in this list, whatever the level.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::door::Runtime;
use super::service::now_ms;
use super::store::{Level, OutsideApp};
use super::{act, elsewhere, events, look, send};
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

fn computer() -> Value {
    string("Another computer of the user: its id from list_computers. Left out, it is this one.")
}

pub(super) fn chat() -> Value {
    string("The chat's id from list_chats or search_chats.")
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "list_computers",
        title: "List computers",
        level: Level::Look,
        description: "The user's computers this app may use: this one and, when the user allowed it, others. Name one in `computer` to list what is there; ids from another computer lead back to it by themselves.",
        takes: Vec::new,
    },
    Tool {
        name: "list_projects",
        title: "List projects",
        level: Level::Look,
        description: "The projects this app may see on a computer of the user: id and name.",
        takes: || vec![("computer", computer(), false)],
    },
    Tool {
        name: "list_chats",
        title: "List chats",
        level: Level::Look,
        description: "The open chats with their agents: id, title, project, agent, state (working, waiting on a question or an approval, idle, sleeping) and what waits for the user there. Those that wait for the user come first.",
        takes: || {
            let waiting = json!({ "type": "boolean", "description": "Only chats where something waits for the user." });
            vec![
                ("project", project(), false),
                ("only_waiting", waiting, false),
                ("computer", computer(), false),
            ]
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
        name: "wait_for_chat",
        title: "Wait for a chat",
        level: Level::Look,
        description: "Waits until the agent is done with the message you sent, or something waits for the user there, and says how the chat and your message stand then. When `over` is false it isn't done yet: call this again. Name the message; with only the chat, it is about your newest message there, or how the chat stands.",
        takes: || {
            let seconds = json!({ "type": "integer", "minimum": 1, "maximum": 40, "description": "How long to wait at most, 40 when left out." });
            let message = string("The message's id, as send_message, answer_question or start_chat gave it.");
            vec![("message", message, false), ("chat", chat(), false), ("seconds", seconds, false)]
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
                ("computer", computer(), false),
            ]
        },
    },
    Tool {
        name: "list_inbox",
        title: "List what waits for the user",
        level: Level::Look,
        description: "What the agents wait for from the user: questions with their answers to pick from, approvals and to-dos, by chat.",
        takes: || vec![("project", project(), false), ("computer", computer(), false)],
    },
    Tool {
        name: "list_automations",
        title: "List automations",
        level: Level::Look,
        description: "The prompts Ghostex runs on a schedule: name, project, when they run and whether they are on.",
        takes: || vec![("project", project(), false), ("computer", computer(), false)],
    },
    Tool {
        name: "send_message",
        title: "Send a message",
        level: Level::Send,
        description: "Writes a message in a chat. The agent sees that it comes from this app and not from the user, so it is no approval of anything. It may wait until the chat is free or the user allowed it: check_message says how it stands.",
        takes: || vec![("chat", chat(), true), ("text", string("The message."), true)],
    },
    Tool {
        name: "answer_question",
        title: "Answer a question",
        level: Level::Send,
        description: "Gives an agent an answer to its question from list_inbox, in this app's own name. It doesn't count as the user's answer, and approvals, secrets and what a coordinator asks can't be answered.",
        takes: || {
            let question = string("The question's id from list_inbox.");
            vec![
                ("chat", chat(), true),
                ("question", question, true),
                ("answer", string("The answer."), true),
            ]
        },
    },
    Tool {
        name: "check_message",
        title: "Check a message",
        level: Level::Send,
        description: "Says whether a message was sent, still waits (and for what) or won't be sent.",
        takes: || {
            let message = string("The message's id, as send_message, answer_question or start_chat gave it.");
            vec![("message", message, true)]
        },
    },
    Tool {
        name: "stop_chat",
        title: "Stop a chat's agent",
        level: Level::Send,
        description: "Stops what the agent of a chat is doing right now. The chat stays open.",
        takes: || vec![("chat", chat(), true)],
    },
    Tool {
        name: "start_chat",
        title: "Start a chat",
        level: Level::Start,
        description: "Starts a new chat with a coding agent in a project and gives it its first message. The agent asks the user before it changes or runs anything.",
        takes: || {
            let agent = string("The agent, such as Claude Code or Codex. Left out, it is the one the user starts new chats with.");
            vec![
                ("project", string("The project's id from list_projects."), true),
                ("text", string("What the agent should do."), true),
                ("agent", agent, false),
                ("title", string("A short name for the chat."), false),
            ]
        },
    },
];

pub(super) fn level_of(name: &str) -> Option<Level> {
    let tool = TOOLS.iter().find(|tool| tool.name == name)?;
    Some(tool.level)
}

pub(super) fn title_of(name: &str) -> Option<&'static str> {
    let tool = TOOLS.iter().find(|tool| tool.name == name)?;
    Some(tool.title)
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

/// The app as it is now: the user may have switched it off, signed it out, removed it or lowered it
/// since the request came in.
pub(super) fn still_in(
    runtime: &Runtime,
    app_id: &str,
    needs: Level,
) -> Result<OutsideApp, String> {
    let app = runtime.store.read(|apps| {
        let app = apps.app(app_id);
        app.filter(|app| apps.on && app.enabled && app.is_signed_in(now_ms()))
            .cloned()
    });
    // Or one that came over another computer of the user, unless the user stopped it here. It has
    // no tokens here: its own computer looks at those.
    let app = app.or_else(|| {
        runtime
            .visits
            .app(app_id)
            .filter(|_| !is_stopped(runtime, app_id))
    });
    app.filter(|app| app.level >= needs)
        .ok_or_else(|| "The user doesn't let this app do that any more.".to_string())
}

fn is_stopped(runtime: &Runtime, visitor: &str) -> bool {
    let Some((server_id, app_id)) = visitor.split_once('/') else {
        return false;
    };
    let store = &runtime.store;
    store.read(|apps| apps.is_stopped(server_id, app_id))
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
    let (there, arguments) = elsewhere::target(state.metadata.server_id.as_str(), &app, arguments)?;
    if let Some(there) = there {
        let needs = level_of(name).ok_or("Unknown tool")?;
        return elsewhere::run(state, &app, there, needs, name, arguments).await;
    }
    let arguments = &arguments;
    // It waits far longer than it looks.
    if name == "wait_for_chat" {
        return events::wait_for_chat(state, &app, arguments).await;
    }
    match name {
        "send_message" => act::send_message(state, &app, arguments).await,
        "answer_question" => act::answer_question(state, &app, arguments).await,
        "stop_chat" => act::stop_chat(state, &app, arguments).await,
        "start_chat" => act::start_chat(state, &app, arguments).await,
        "check_message" => {
            let message = look::text(arguments, "message").unwrap_or_default();
            send::check(state, &app, message)
        }
        _ => look_in(state, &app.id, name, arguments).await,
    }
}

/// What a tool reads for the app as it is when its turn comes, and only if the user took nothing
/// away until it was read.
async fn look_in(
    state: &Arc<AppState>,
    app_id: &str,
    name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    let runtime = &state.outside_apps.runtime;
    // One look at a time for each app. One that takes too long keeps its turn until it is done.
    let turn = runtime.turn_to_look(app_id).lock_owned().await;
    let app = still_in(runtime, app_id, Level::Look)?;
    let seen = app.projects.clone();
    #[cfg(test)]
    runtime.begins_to_read();
    let read = read(state, app, turn, name, arguments).await;
    let now = still_in(runtime, app_id, Level::Look)?;
    if seen.is_more_than(&now.projects) {
        return Err("What this app may see has just changed. Try again.".into());
    }
    read
}

async fn read(
    state: &Arc<AppState>,
    app: OutsideApp,
    turn: tokio::sync::OwnedMutexGuard<()>,
    name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    match name {
        "read_chat" => return look::read_chat(state, app, arguments).await,
        "list_inbox" => return look::list_inbox(state, app, arguments).await,
        _ => {}
    }
    let (state, name, arguments) = (state.clone(), name.to_string(), arguments.clone());
    tokio::task::spawn_blocking(move || {
        let _turn = turn;
        match name.as_str() {
            "list_computers" => Ok(elsewhere::list_computers(&state, &app)),
            "list_projects" => look::list_projects(&state, &app),
            "list_chats" => look::list_chats(&state, &app, &arguments),
            "search_chats" => look::search_chats(&state, &app, &arguments),
            "list_automations" => look::list_automations(&state, &app, &arguments),
            _ => Err("Unknown tool".into()),
        }
    })
    .await
    .unwrap_or_else(|_| Err("Something went wrong in Ghostex. Try again.".into()))
}
