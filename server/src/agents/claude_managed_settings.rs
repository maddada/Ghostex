//! Claude launch settings shared by workers and coordinators.

use serde_json::{json, Map, Value};

use super::claude_idle_compaction::MANAGED_COMPACT_WINDOW;

/// CDXC:AgentProviders 2026-12-31 DECISION:
/// The token usage review asked to keep shell output short and let agents wait for a long command in one step.
pub(crate) fn write_into(settings: &mut Map<String, Value>) {
    settings.insert(
        "autoCompactWindow".to_string(),
        json!(MANAGED_COMPACT_WINDOW),
    );
    settings.insert("bashOutputMaxChars".to_string(), json!(12_000));
    let env = settings
        .entry("env".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(env) = env.as_object_mut() {
        env.insert("BASH_MAX_TIMEOUT_MS".to_string(), json!("1800000"));
    }
}

/// The usual terminal launch uses an inline settings object. A custom command that supplies a
/// settings file keeps that file because Claude uses only its last settings argument.
pub(crate) fn with_terminal_settings(command: String) -> String {
    super::home_secret_folders::with_claude_settings(&command, |settings| {
        write_into(settings);
        Some(())
    })
    .unwrap_or(command)
}
