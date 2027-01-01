//! What agents get from the Executor CLI: Executor's own MCP tools (`skills`, `search`,
//! `describe`, `call`, `execute`) through the relay (`relay.rs`), in model mode, where a step that
//! needs approval pauses as `approval-required` and `resume` continues it. Ghostex answers those
//! itself after its card (crate::connectors::agent), so agents never get `resume`.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

use super::paths;
use super::relay;
use super::service::{self, InCall};
use super::status::{self, Snapshot};
use super::tool_list;
use crate::connectors::agent::ToolFacts;

/// What agents see in front of Executor's tool names, next to Composio's `COMPOSIO_*` ones.
pub(crate) const TOOL_PREFIX: &str = "executor_";
/// Executor ends a program after 5 minutes; a little longer so its own answer comes back.
const CALL_TIMEOUT: Duration = Duration::from_secs(6 * 60);
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
/// A paused program that keeps asking for input Ghostex can't collect is given up on after this.
const MAX_INPUT_CANCELS: usize = 20;
const APPROVAL_NOTE: &str = "Ghostex asks the user itself before a step that needs approval, so a call returns only once it finished or the user declined it.";
const PROGRAM_NOTE: &str = "Ghostex runs a program only when it names each app where it uses it, as tools.<app>.<tool>(…) or tools[\"<app>\"]…, and follows the workspace's rules for each.";
const NOT_READY: &str = "Check ghostex connectors executor status on the connectors hub. For local apps request setup --server-id <id> --local. Only use --hosted for executor.sh.";

/// Executor's MCP tools as agents get them, for the CLI version they were read from.
static TOOLS: Mutex<Option<(String, Vec<Value>)>> = Mutex::new(None);

/// One JSON-RPC request through the CLI's relay to its signed-in host.
pub(super) fn rpc(
    snapshot: &Snapshot,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let (found, host) = snapshot.usable().ok_or(NOT_READY)?;
    relay::request(&found.executable, host, method, params, timeout)
}

/// Holds the local Executor for one call, started first when it isn't running (service.rs).
/// Nothing to hold for a hosted one.
pub(super) fn enter(snapshot: &Snapshot) -> Result<Option<InCall>, String> {
    match snapshot.usable().ok_or(NOT_READY)? {
        (found, None) => service::enter(&found.executable).map(Some),
        _ => Ok(None),
    }
}

/// Whether agents get Executor's tools: the CLI is Executor 2, signed in, in model mode, or the
/// user picked This computer. Both are the computer's, so every workspace gets the same answer.
pub(crate) fn enabled() -> bool {
    status::snapshot().usable().is_some()
}

/// A description without what only Executor's own approval flow and feedback need.
fn agent_description(text: &str) -> String {
    let kept: String = text
        .split_inclusive(". ")
        .filter(|sentence| {
            let lower = sentence.to_ascii_lowercase();
            !lower.contains("resume") && !lower.contains("feedback")
        })
        .collect();
    format!("{} {APPROVAL_NOTE}", kept.trim())
}

/// The Executor tools agents get, and the only ones Ghostex forwards: `resume` stays Ghostex's,
/// and a tool a later Executor adds reaches agents only once Ghostex knows what it does.
pub(crate) const KNOWN_TOOLS: [&str; 5] = ["skills", "search", "describe", "call", "execute"];

fn agent_tool(tool: &Value) -> Option<Value> {
    let name = tool.get("name").and_then(Value::as_str)?;
    if !KNOWN_TOOLS.contains(&name) {
        return None;
    }
    let mut tool = tool.clone();
    let description = agent_description(
        tool.get("description")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let description = if name == "execute" {
        format!("{description} {PROGRAM_NOTE}")
    } else {
        description
    };
    tool["name"] = json!(format!("{TOOL_PREFIX}{name}"));
    tool["description"] = json!(description);
    Some(tool)
}

/// Executor's tools as agents get them: `executor_<name>`, [`KNOWN_TOOLS`] only. Read through the
/// relay once per CLI version.
pub(crate) fn agent_tools() -> Result<Vec<Value>, String> {
    let snapshot = status::snapshot();
    let (found, host) = snapshot.usable().ok_or(NOT_READY)?;
    let version = format!(
        "{}:{:?}",
        found.version.as_deref().unwrap_or_default(),
        host
    );
    if let Some((read_for, tools)) = TOOLS.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        if read_for == version {
            return Ok(tools);
        }
    }
    let _call = enter(&snapshot)?;
    let listed = rpc(&snapshot, "tools/list", json!({}), LIST_TIMEOUT)?;
    let tools: Vec<Value> = listed
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(agent_tool)
        .collect();
    if !tools.is_empty() {
        *TOOLS.lock().unwrap_or_else(|e| e.into_inner()) = Some((version, tools.clone()));
    }
    Ok(tools)
}

/// One more try at a list that failed; `true` once there is nothing left to try.
pub(crate) fn retry_list() -> bool {
    if !enabled() {
        return true;
    }
    let Ok(tools) = agent_tools() else {
        return false;
    };
    if !tools.is_empty() {
        status::notify_changed();
    }
    true
}

/// One call inside an agent's `executor_call`: what its tool is, a label for the card and its input.
pub(crate) struct PlannedCall {
    pub(crate) facts: ToolFacts,
    pub(crate) label: String,
    pub(crate) input: Value,
}

/// How a card names a tool: `send_email in Gmail (app app_1)`, with Executor's id for the app,
/// since rules follow an app's address and two apps can have taken it in turn.
fn tool_label(snapshot: &Snapshot, slug: &str, tool: Option<&str>) -> String {
    let app = snapshot.app_by_slug(slug);
    let name = app.map_or(slug, |app| app.name.as_str());
    let named = match app.map(|app| app.id.as_str()).filter(|id| !id.is_empty()) {
        Some(id) => format!("{name} (app {id})"),
        None => name.to_string(),
    };
    match tool {
        Some(tool) => format!("{tool} in {named}"),
        None => format!("any tool in {named}"),
    }
}

/// The calls an `executor_call` would make (`calls`: one `{ path, input }` or a non-empty array of
/// them, as Executor's `CallInput` takes), each read the way Executor reads its path. Anything
/// else is refused, so a call Ghostex couldn't read never runs.
///
/// CDXC:Connectors 2026-11-27 WHY:
/// The local Executor Ghostex used to run told it which tools only read; through the CLI's MCP relay no call says so (an undeclared mutation runs without pausing, tried on 2.0.0-beta.79). Executor's own app lists it per tool, so Ghostex asks that first (tool_list.rs); a tool it can't tell about counts as one that may change something and follows the workspace's rules.
pub(crate) fn plan_calls(arguments: &Value) -> Result<Vec<PlannedCall>, String> {
    let unreadable = || {
        "Ghostex can't read this call: give `calls` as one { path, input } or a list of them."
            .to_string()
    };
    let calls = match arguments.get("calls") {
        Some(Value::Array(items)) if !items.is_empty() => items.clone(),
        Some(item @ Value::Object(_)) => vec![item.clone()],
        _ => return Err(unreadable()),
    };
    let snapshot = status::snapshot();
    calls
        .iter()
        .map(|call| {
            let path = call
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(unreadable)?;
            let input = call.get("input").cloned().ok_or_else(unreadable)?;
            let (slug, tool) = paths::call_path(path)?;
            Ok(PlannedCall {
                facts: tool_list::facts(&snapshot, &slug, &tool),
                label: tool_label(&snapshot, &slug, Some(&tool)),
                input,
            })
        })
        .collect()
}

/// An agent's `executor_execute`: its code and what it reaches.
pub(crate) struct PlannedProgram {
    pub(crate) code: String,
    /// Each tool it calls directly.
    pub(crate) tools: Vec<ToolFacts>,
    /// Apps it may use any tool of.
    pub(crate) whole_apps: Vec<String>,
    /// Each tool or app it reaches, for the card.
    pub(crate) labels: Vec<String>,
}

/// Reads a program (`code`), or says why Ghostex won't run it: Executor's own app, or `tools`
/// reached in a way Ghostex can't check (connectors/executor/paths.rs).
pub(crate) fn plan_program(arguments: &Value) -> Result<PlannedProgram, String> {
    let code = arguments
        .get("code")
        .and_then(Value::as_str)
        .ok_or("Ghostex can't read this program: give its JavaScript as `code`.")?;
    let reach = paths::program_reach(code)?;
    let snapshot = status::snapshot();
    let mut program = PlannedProgram {
        code: code.to_string(),
        tools: Vec::new(),
        whole_apps: Vec::new(),
        labels: Vec::new(),
    };
    for (slug, tool) in &reach.apps {
        program
            .labels
            .push(tool_label(&snapshot, slug, tool.as_deref()));
        match tool {
            Some(tool) => program.tools.push(tool_list::facts(&snapshot, slug, tool)),
            None => program.whole_apps.push(slug.clone()),
        }
    }
    Ok(program)
}

/// Where an agent's Executor call stands.
pub(crate) enum Step {
    /// The MCP result to hand the agent.
    Done(Value),
    /// A step paused for the user's approval.
    Approval {
        request_id: String,
        /// `executor:<app>.<tool>`, for the workspace's rules.
        key: String,
        label: String,
        input: Value,
    },
}

/// A tool result's own outcome: `structuredContent`, else its first text block read as JSON.
fn outcome_of(result: &Value) -> Value {
    if let Some(structured) = result.get("structuredContent").filter(|v| v.is_object()) {
        return structured.clone();
    }
    result
        .get("content")
        .and_then(Value::as_array)
        .and_then(|content| content.first())
        .and_then(|block| block.get("text"))
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .unwrap_or(Value::Null)
}

fn resume_rpc(snapshot: &Snapshot, request_id: &str, response: Value) -> Result<Value, String> {
    rpc(
        snapshot,
        "tools/call",
        json!({ "name": "resume", "arguments": { "requestId": request_id, "response": response } }),
        CALL_TIMEOUT,
    )
}

/// Turns Executor's answer into a step. A tool that asks for input (a form) is cancelled, since
/// Ghostex can't collect it yet, and the program goes on without it.
fn settle(snapshot: &Snapshot, mut result: Value) -> Result<Step, String> {
    for _ in 0..MAX_INPUT_CANCELS {
        let outcome = outcome_of(&result);
        let request_id = outcome
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        match outcome.get("status").and_then(Value::as_str) {
            Some("approval-required") if !request_id.is_empty() => {
                let invocation = outcome.get("invocation").cloned().unwrap_or(Value::Null);
                let app_id = invocation
                    .get("app")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let tool = invocation
                    .get("tool")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let app = snapshot.app(app_id);
                let slug = app.map(|app| app.slug.as_str()).unwrap_or(app_id);
                let name = app.map(|app| app.name.as_str()).unwrap_or(slug);
                if snapshot.local {
                    service::note_pause(&request_id);
                }
                return Ok(Step::Approval {
                    key: format!("executor:{slug}.{tool}"),
                    label: format!("{tool} in {name}"),
                    input: invocation.get("input").cloned().unwrap_or(Value::Null),
                    request_id,
                });
            }
            Some("input-required") if !request_id.is_empty() => {
                result = resume_rpc(snapshot, &request_id, json!({ "action": "cancel" }))?;
            }
            // A pause that ended before its answer came: Executor's answer also lists every open
            // request of the sign-in, which is not the agent's to see.
            Some("unavailable") => {
                let reason = outcome
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("ended");
                return Ok(Step::Done(json!({
                    "content": [{ "type": "text", "text": format!(
                        "Executor's approval ended before the answer reached it ({reason}), so that step didn't run. Earlier steps may already have made changes: check with a read before trying again, and don't rerun it on your own."
                    ) }],
                    "isError": true,
                })));
            }
            _ => return Ok(Step::Done(flatten_audio_content(result))),
        }
    }
    Err(
        "Executor kept asking for input Ghostex can't collect, so the call was stopped."
            .to_string(),
    )
}

/// CDXC:Connectors 2026-12-28 DECISION:
/// User (Q3355, "Add the two small extras too"): flatten raw audio blocks in Executor connector
/// results, matching `servers/tools.rs` and `composio/tools.rs`. Raw MCP `audio` blocks (and
/// `audio/*` binary `resource` blobs) returned by an Executor app stay in Codex's thread history
/// and break every later message under plans or models that reject audio input; text, images,
/// non-audio resources, and `structuredContent` stay untouched.
///
/// The sound itself is kept as a file here and named after the word (`[audio](/path)`), which the
/// chat plays and the agent can use (session_chat_sounds.rs).
pub(crate) fn flatten_audio_content(mut result: Value) -> Value {
    let Some(blocks) = result.get_mut("content").and_then(Value::as_array_mut) else {
        return result;
    };
    for block in blocks {
        if is_raw_audio_content_block(block) {
            *block = json!({
                "type": "text",
                "text": crate::session_chat_sounds::kept_sound_words(block),
            });
        }
    }
    result
}

fn is_raw_audio_content_block(block: &Value) -> bool {
    let Some(kind) = block.get("type").and_then(Value::as_str) else {
        return false;
    };
    if kind.eq_ignore_ascii_case("audio") || kind.eq_ignore_ascii_case("input_audio") {
        return true;
    }
    if kind.eq_ignore_ascii_case("resource") {
        if let Some(resource) = block.get("resource").and_then(Value::as_object) {
            let is_audio_mime = resource
                .get("mimeType")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|mime| mime.to_ascii_lowercase().starts_with("audio/"));
            let has_blob = resource
                .get("blob")
                .and_then(Value::as_str)
                .is_some_and(|blob| !blob.is_empty());
            if is_audio_mime && has_blob {
                return true;
            }
        }
    }
    false
}

/// Calls one of Executor's MCP tools for an agent (`tool` without the `executor_` prefix).
pub(crate) fn call(tool: &str, arguments: &Value) -> Result<Step, String> {
    if !KNOWN_TOOLS.contains(&tool) {
        return Err(format!(
            "Executor has no tool Ghostex gives agents named {tool}."
        ));
    }
    let snapshot = status::snapshot();
    let _call = enter(&snapshot)?;
    let result = rpc(
        &snapshot,
        "tools/call",
        json!({ "name": tool, "arguments": arguments }),
        CALL_TIMEOUT,
    )?;
    settle(&snapshot, result)
}

/// Answers a paused step: approve or decline it.
pub(crate) fn resume(request_id: &str, approve: bool) -> Result<Step, String> {
    let snapshot = status::snapshot();
    let response = if approve {
        json!({ "action": "accept", "content": {} })
    } else {
        json!({ "action": "decline" })
    };
    let _call = match snapshot.usable().ok_or(NOT_READY)? {
        (found, None) => Some(service::enter_to_resume(&found.executable)?),
        _ => None,
    };
    let result = resume_rpc(&snapshot, request_id, response)?;
    if snapshot.local {
        service::forget_pause(request_id);
    }
    settle(&snapshot, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatten_audio_content_replaces_audio_blocks_and_preserves_other_content() {
        let raw = json!({
            "content": [
                { "type": "text", "text": "Transcript ready." },
                { "type": "audio", "data": "UklGRiQAAABXQVZF", "mimeType": "audio/wav" },
                { "type": "input_audio", "data": "SUQzAw==", "mimeType": "audio/mpeg" },
                { "type": "image", "data": "iVBORw0KGgo=", "mimeType": "image/png" },
                {
                    "type": "resource",
                    "resource": {
                        "uri": "file:///voice-note.mp3",
                        "mimeType": "audio/mpeg",
                        "blob": "SUQzAw=="
                    }
                },
                {
                    "type": "resource",
                    "resource": {
                        "uri": "file:///voice-note.txt",
                        "mimeType": "audio/wav",
                        "text": "Plain transcript text"
                    }
                },
                {
                    "type": "resource",
                    "resource": {
                        "uri": "file:///report.json",
                        "mimeType": "application/json",
                        "blob": "e30="
                    }
                }
            ],
            "structuredContent": { "ok": true, "durationSec": 42 },
            "isError": false
        });

        let flattened = flatten_audio_content(raw);
        let content = flattened["content"].as_array().expect("content array");
        assert_eq!(content.len(), 7);
        assert_eq!(
            content[0],
            json!({ "type": "text", "text": "Transcript ready." })
        );
        // The first one holds a real sound's head, so it is kept and named by its file.
        let kept = content[1]["text"].as_str().unwrap_or_default();
        assert!(
            kept.starts_with("[audio](") && kept.ends_with(".wav)"),
            "{kept}"
        );
        assert_eq!(content[2], json!({ "type": "text", "text": "[audio]" }));
        assert_eq!(content[3]["type"], "image");
        assert_eq!(content[3]["data"], "iVBORw0KGgo=");
        assert_eq!(content[4], json!({ "type": "text", "text": "[audio]" }));
        assert_eq!(content[5]["type"], "resource");
        assert_eq!(content[5]["resource"]["text"], "Plain transcript text");
        assert_eq!(content[6]["type"], "resource");
        assert_eq!(content[6]["resource"]["mimeType"], "application/json");
        assert_eq!(
            flattened["structuredContent"],
            json!({ "ok": true, "durationSec": 42 })
        );
        assert_eq!(flattened["isError"], false);

        // Idempotent when called on both hub and caller sides.
        assert_eq!(flatten_audio_content(flattened.clone()), flattened);
    }
}
