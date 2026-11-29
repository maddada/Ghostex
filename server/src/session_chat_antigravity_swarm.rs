//! CDXC:SessionStatus 2026-11-29 WHY:
//! Antigravity's swarm (agy 1.5: the lead's `swarm` tool, `/swarm` in its own screen) runs each worker as a conversation of its own, like a sub-agent, and adds a roster the sub-agent records lack. The chat's Subagents menu listed a worker only as "subagent · Swarm Worker (name)", kept showing one the lead had parked or stopped as working until its log went quiet, and never said what it was asked to do. agy writes all three beside the lead's step log, which is what this reads (the shapes are the ones the open source agent GUI the user compared Ghostex with reads; none was recorded here, since the user allowed no real agy run for it):
//!
//!     brain/<lead>/.system_generated/swarm/members.json
//!         {"members": {"<name>": {"conversation_id": "<worker>", "role": "worker",
//!          "desired_state": "…", "phase": "…", "wake_mode": "mentions"}}}
//!     brain/<worker>/.system_generated/messages/<id>.json
//!         {"sender": "<lead>", "content": "<task>", "sourceMetadata": {"tool": {"toolCall":
//!          {"id": "…", "name": "swarm", "argumentsJson": "{\"action\":\"add\", …}"}}}}
//!
//! A member whose `desired_state` or `phase` is `KILLED` was stopped; one with `wake_mode` `mentions` or `anything` is parked until it is woken, so neither is working. The member with role `coordinator` is the lead itself. The first message a worker got from the lead through its `swarm` or `invoke_subagent` call is its task.
//! agy's session database (`conversations/<id>.db`) is not read for this: since agy 1.5 it records a sub-agent's start in these files instead of an `INVOKE_SUBAGENT` step, and Native chats refuse an agy older than 1.5.1 (acp/startup_error.rs).
//! SEE-ALSO: server/src/session_chat_antigravity_fleet.rs (the roster and the helper cards these fill in).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use serde_json::Value;

use crate::session_chat_antigravity_mirror::is_safe_antigravity_session_id;

const MAX_ROSTER_BYTES: u64 = 1024 * 1024;
const MAX_MESSAGE_BYTES: u64 = 1024 * 1024;
const MAX_MESSAGE_FILES: usize = 256;
const MAX_MEMBERS: usize = 64;
/// How much of a task the roster row carries.
const TASK_CHARS: usize = 200;

/// One worker of the lead's swarm, from `swarm/members.json`.
pub(crate) struct SwarmMember {
    pub name: String,
    pub killed: bool,
    pub parked: bool,
}

fn read_json(path: &Path, limit: u64) -> Option<Value> {
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The swarm's workers by conversation id. `records` is the lead's `.system_generated` folder; no
/// roster there is no swarm.
pub(crate) fn swarm_members(records: &Path) -> HashMap<String, SwarmMember> {
    let mut members = HashMap::new();
    let Some(roster) = read_json(
        &records.join("swarm").join("members.json"),
        MAX_ROSTER_BYTES,
    ) else {
        return members;
    };
    let Some(listed) = roster.get("members").and_then(Value::as_object) else {
        return members;
    };
    for (name, member) in listed.iter().take(MAX_MEMBERS) {
        let Some(id) =
            text(member, "conversation_id").filter(|id| is_safe_antigravity_session_id(id))
        else {
            continue;
        };
        if text(member, "role") == Some("coordinator") {
            continue;
        }
        let name = name.trim().trim_start_matches('@');
        if name.is_empty() {
            continue;
        }
        let state = |key: &str| text(member, key) == Some("KILLED");
        members.insert(
            id.to_string(),
            SwarmMember {
                name: name.to_string(),
                killed: state("desired_state") || state("phase"),
                parked: matches!(text(member, "wake_mode"), Some("mentions" | "anything")),
            },
        );
    }
    members
}

/// The task text of a `swarm` (`action: "add"`) or `invoke_subagent` call's arguments: the one
/// prompt, or the swarm's brief when the call started several workers.
fn task_from_arguments(arguments: &str) -> Option<String> {
    let arguments: Value = serde_json::from_str(arguments).ok()?;
    if let Some(prompt) = text(&arguments, "Prompt") {
        return Some(prompt.to_string());
    }
    let tasks: Vec<&str> = arguments
        .get("tasks")
        .and_then(Value::as_array)
        .map(|tasks| tasks.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    match (text(&arguments, "brief"), tasks.as_slice()) {
        (Some(brief), _) => Some(brief.to_string()),
        (None, [only]) => Some(only.trim().to_string()).filter(|task| !task.is_empty()),
        _ => None,
    }
}

fn first_line(task: &str) -> Option<String> {
    let line = task.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(TASK_CHARS).collect())
}

/// What the lead asked a worker to do: the message its `swarm` or `invoke_subagent` call left in
/// the worker's inbox (`records` is the worker's `.system_generated` folder), as one line.
pub(crate) fn launch_task(records: &Path, lead_id: &str) -> Option<String> {
    let mut names: Vec<_> = fs::read_dir(records.join("messages"))
        .ok()?
        .flatten()
        .map(|entry| entry.file_name())
        .filter(|name| {
            name.to_str()
                .is_some_and(|name| name.ends_with(".json") && name != "read.json")
        })
        .take(MAX_MESSAGE_FILES + 1)
        .collect();
    if names.len() > MAX_MESSAGE_FILES {
        return None;
    }
    names.sort();
    names.iter().find_map(|name| {
        let message = read_json(&records.join("messages").join(name), MAX_MESSAGE_BYTES)?;
        if text(&message, "sender") != Some(lead_id) {
            return None;
        }
        let call = message.pointer("/sourceMetadata/tool/toolCall")?;
        if !matches!(text(call, "name"), Some("swarm" | "invoke_subagent")) {
            return None;
        }
        text(&message, "content")
            .map(str::to_string)
            .or_else(|| text(call, "argumentsJson").and_then(task_from_arguments))
            .as_deref()
            .and_then(first_line)
    })
}
