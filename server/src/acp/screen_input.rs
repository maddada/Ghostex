//! Tells gxserver when a Native agent's tool starts and ends moving the pointer or pressing keys
//! on this computer, so its input doesn't read as the user's (free_computers/presence.rs).
//!
//! CDXC:FreeComputers 2026-12-23 WHY:
//! Agents in the terminal report their tools through hooks; a Native agent has none ("Not needed"),
//! so its host says the same thing from the agent's own stream. Only tools that drive the screen
//! are reported, with the time the host saw them, off the reader thread. A gxserver older than this
//! action answers 400 and the notice is dropped.
//! SEE-ALSO: server/src/pi_chat_channel.rs (the `screenInput` action), each driver's stream reader
//! (the calls of [`watch`]).

use std::collections::HashSet;
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use super::host::{now_ms, GxserverEndpoint};
use crate::free_computers::drives_this_computer;

struct Notice {
    /// What the notice says, a `/api/agentChatChannel` action.
    action: &'static str,
    id: String,
    began: bool,
    at: i64,
}

struct Reporter {
    send: mpsc::Sender<Notice>,
    /// Tools reported as started whose end has not come yet.
    open: HashSet<String>,
    /// The use of OpenCode Browse was reported (achievements/): once is enough.
    told_own_browser: bool,
}

static REPORTER: OnceLock<Mutex<Reporter>> = OnceLock::new();

/// Remembers this host's gxserver endpoint (one session per `acp-host` process).
pub(super) fn install(endpoint: &GxserverEndpoint) {
    REPORTER.get_or_init(|| {
        let endpoint = endpoint.clone();
        let (send, notices) = mpsc::channel::<Notice>();
        thread::spawn(move || {
            while let Ok(notice) = notices.recv() {
                let mut params = json!({
                    "action": notice.action,
                    "sessionRef": endpoint.session_ref,
                    "toolUseId": notice.id,
                    "began": notice.began,
                    "at": notice.at,
                });
                if let Some(secret) = endpoint.channel_secret.as_deref() {
                    params["channelSecret"] = json!(secret);
                }
                let body = json!({
                    "requestId": format!("acp-screen-input-{}", now_ms()),
                    "params": params,
                });
                let _ = endpoint.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
            }
        });
        Mutex::new(Reporter {
            send,
            open: HashSet::new(),
            told_own_browser: false,
        })
    });
}

/// One message of the agent's stream, whichever agent it is.
pub(super) fn watch(message: &Value) {
    let Some(reporter) = REPORTER.get() else {
        return;
    };
    each_call(message, &mut |id, call| {
        let mut reporter = reporter.lock().unwrap_or_else(|p| p.into_inner());
        let began = match call {
            Some((tool, input)) => {
                if !reporter.told_own_browser && crate::achievements::is_own_browser_tool(tool) {
                    reporter.told_own_browser = true;
                    let _ = reporter.send.send(Notice {
                        action: "ownBrowser",
                        id: id.to_string(),
                        began: true,
                        at: now_ms(),
                    });
                }
                if !drives_this_computer(tool, input) || !reporter.open.insert(id.to_string()) {
                    return;
                }
                true
            }
            None => {
                if !reporter.open.remove(id) {
                    return;
                }
                false
            }
        };
        let _ = reporter.send.send(Notice {
            action: "screenInput",
            id: id.to_string(),
            began,
            at: now_ms(),
        });
    });
}

/// Every tool call in a message: `Some((tool, input))` when it starts, `None` when it ends.
fn each_call(message: &Value, found: &mut dyn FnMut(&str, Option<(&str, Option<&Value>)>)) {
    let text = |value: &'_ Value, key: &str| -> String {
        value[key].as_str().unwrap_or_default().to_string()
    };
    // Codex, Muse: an item starts and completes.
    let method = message["method"].as_str().unwrap_or_default();
    if let Some(item) = message
        .pointer("/params/item")
        .filter(|item| item.is_object())
    {
        let id = item["id"].as_str().or(item["itemId"].as_str());
        let Some(id) = id else { return };
        if method.ends_with("/completed") {
            found(id, None);
        } else if item["type"] == "commandExecution" {
            found(id, Some(("shell", Some(item))));
        } else if item["type"] == "mcpToolCall" || item["kind"] == "toolCall" {
            let tool = format!("{} {}", text(item, "server"), text(item, "tool"));
            let args = item["args"]
                .as_str()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
            found(id, Some((&tool, args.as_ref().or(item.get("arguments")))));
        }
        return;
    }
    // ACP: a tool call and its updates.
    if let Some(update) = message.pointer("/params/update") {
        if !matches!(
            update["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            return;
        }
        let Some(id) = update["toolCallId"].as_str() else {
            return;
        };
        if matches!(
            update["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        ) {
            found(id, None);
        } else {
            let tool = format!("{} {}", text(update, "title"), text(update, "name"));
            found(id, Some((tool.trim(), update.get("rawInput"))));
        }
        return;
    }
    let data = &message["data"];
    match message["type"].as_str().unwrap_or_default() {
        // Claude: a message's own tool calls, and the results that come back as the user's.
        "assistant" | "user" => {
            for block in message
                .pointer("/message/content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if block["type"] == "tool_use" {
                    if let Some(id) = block["id"].as_str() {
                        let tool = text(block, "name");
                        found(id, Some((&tool, block.get("input"))));
                    }
                } else if block["type"] == "tool_result" {
                    if let Some(id) = block["tool_use_id"].as_str() {
                        found(id, None);
                    }
                }
            }
        }
        // Pi and OMP.
        "tool_execution_start" => {
            if let Some(id) = message["toolCallId"].as_str() {
                let tool = text(message, "toolName");
                found(id, Some((&tool, message.get("args"))));
            }
        }
        "tool_execution_end" => {
            if let Some(id) = message["toolCallId"].as_str() {
                found(id, None);
            }
        }
        // OpenCode names a tool when its input begins and gives the input when it runs.
        "session.tool.input.started" | "session.tool.called" => {
            if let Some(id) = data["id"].as_str() {
                let tool = text(data, "name");
                found(id, Some((&tool, data.get("input"))));
            }
        }
        "session.tool.success" | "session.tool.failed" => {
            if let Some(id) = data["id"].as_str() {
                found(id, None);
            }
        }
        _ => {}
    }
}
