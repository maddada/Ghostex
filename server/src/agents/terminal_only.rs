//! The agents that only run in a terminal (Copilot, Amp, Droid and the like): no launcher offers
//! them while agents in the terminal are hidden (CDXC:Experience 2026-12-27 in
//! packages/settings-catalog/src/agents_in_terminal.rs). Their open chats keep working, and
//! `ghostex create-agent` still starts one.

use serde_json::{Map, Value};

/// Whether a launcher or roster row (`agentId`, `icon`, `command`) is an agent without a native
/// chat. A custom agent counts as the agent its command or logo is. Claude (cloud) has a chat of
/// its own.
pub(crate) fn row_is_terminal_only(row: &Value) -> bool {
    let Some(agent_id) = row.get("agentId").and_then(Value::as_str) else {
        return false;
    };
    if agent_id == crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID {
        return false;
    }
    let native = |family: &str| crate::acp::canonical_native_family(family).is_some();
    if native(agent_id) {
        return false;
    }
    let config: Map<String, Value> = ["command", "icon"]
        .into_iter()
        .filter_map(|key| Some((key.to_string(), row.get(key)?.clone())))
        .collect();
    !super::resume_agent_family_id(Some(agent_id.to_string()), &config, &Map::new())
        .as_deref()
        .is_some_and(native)
}

/// Takes the agents that only run in a terminal off a launcher list while they are hidden.
pub(crate) fn drop_hidden_rows(rows: &mut Vec<Value>, settings: &Map<String, Value>) {
    if !ghostex_settings_catalog::agents_in_terminal::shown(settings) {
        rows.retain(|row| !row_is_terminal_only(row));
    }
}
