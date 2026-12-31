//! Claude launch settings shared by workers and coordinators.

use serde_json::{json, Map, Value};

use super::claude_idle_compaction::MANAGED_COMPACT_WINDOW;

/// Sets the automatic compaction window for Claude managed by a coordinator or lead.
pub(crate) fn write_into(settings: &mut Map<String, Value>) {
    settings.insert(
        "autoCompactWindow".to_string(),
        json!(MANAGED_COMPACT_WINDOW),
    );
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
