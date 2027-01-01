//! How a chat shows its kept commands: as the background work every chat already has a pill, a
//! menu and a stop for, also while the agent sleeps.

use std::hash::{Hash, Hasher};

use serde_json::{json, Map, Value};

use super::store::of_session;

/// The kind of activity the Background pill is drawn from.
const BACKGROUND: &str =
    crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_SHELLS_RUNNING;

fn time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The chat's running kept commands as background tasks, the oldest first.
pub(crate) fn tasks_of(project_id: &str, session_id: &str) -> Vec<Value> {
    of_session(project_id, session_id)
        .iter()
        .filter(|kept| kept.runner.is_some() && kept.stop.is_none())
        .map(|kept| {
            json!({
                "id": kept.id,
                "kind": "shell",
                "title": kept.reason,
                "status": "running",
                "stoppable": true,
                "startedAt": time(kept.started_at_ms),
            })
        })
        .collect()
}

/// Adds them to a chat frame or read. What the agent does right now keeps its place: they are in
/// the Session details then, and here again when the turn is over.
pub(crate) fn insert_into_frame(
    frame: &mut Map<String, Value>,
    project_id: &str,
    session_id: &str,
) {
    let tasks = tasks_of(project_id, session_id);
    if tasks.is_empty() {
        return;
    }
    let count = tasks.len();
    let activity = frame.entry("terminalActivity").or_insert_with(|| {
        json!({
            "kind": BACKGROUND,
            "label": "Running in the background",
            "detectedAt": tasks[0]["startedAt"],
        })
    });
    if !activity.is_object() {
        return;
    }
    if !activity["background"].is_object() {
        activity["background"] = json!({ "count": 0, "tasks": [] });
    }
    let Some(background) = activity["background"].as_object_mut() else {
        return;
    };
    let others = background.get("count").and_then(Value::as_u64).unwrap_or(0);
    background.insert("count".to_string(), json!(others + count as u64));
    background.insert("stoppable".to_string(), Value::Bool(true));
    background.remove("stopUnsupportedReason");
    if let Some(listed) = background
        .entry("tasks")
        .or_insert_with(|| json!([]))
        .as_array_mut()
    {
        listed.splice(0..0, tasks);
    }
}

/// Adds them to the Session details of an agent whose running commands are listed there.
pub(crate) fn add_to_details(details: &mut Value, project_id: &str, session_id: &str) {
    if let Some(running) = details
        .pointer_mut("/background/running")
        .and_then(Value::as_array_mut)
    {
        running.extend(tasks_of(project_id, session_id));
    }
}

/// Moves when the list does, for a client that waits for the next change.
pub(crate) fn identity(project_id: &str, session_id: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for task in tasks_of(project_id, session_id) {
        task["id"].as_str().hash(&mut hasher);
    }
    hasher.finish()
}
