//! Which built-in agents a person who chose nothing is offered: the ones on this computer.
//!
//! CDXC:AgentLauncher 2026-12-27 DECISION:
//! User, picking from "A calmer Advanced" on the page that removed the levels: "Show only the agents you have. A new Ghostex has 14 turned on, 13 of them never used. They fill the model list and Settings." So a built-in agent nobody turned on or off counts as on only while its CLI is here: it shows up by itself once it is installed. One the user turned on stays, installed or not, with its way to install it. With none installed, Claude Code and Codex stay, so a new chat still has something to offer.

use std::path::Path;

use serde_json::Value;

/// The agents that stay when none is installed.
const ALWAYS_OFFERED: [&str; 2] = ["claude", "codex"];

/// Whether `row` (a launcher or roster row) is on only because it is so by default, and its CLI is
/// missing on this computer.
pub(crate) fn off_until_installed(row: &Value, projects: &[Value], home_dir: &Path) -> bool {
    let Some(agent_id) = row.get("agentId").and_then(Value::as_str) else {
        return false;
    };
    let (stored, _) = super::buttons::sidebar_agent_state_from_projects(projects);
    row.get("isDefault").and_then(Value::as_bool) == Some(true)
        && !stored.iter().any(|agent| agent.agent_id == agent_id)
        && crate::agents::launcher_row_cli_missing(row, home_dir)
}

/// Takes the agents that are not on this computer off a launcher list.
pub(crate) fn drop_missing_rows(rows: &mut Vec<Value>, projects: &[Value], home_dir: &Path) {
    let missing: Vec<bool> = rows
        .iter()
        .map(|row| off_until_installed(row, projects, home_dir))
        .collect();
    let none_left = missing.iter().all(|missing| *missing);
    let mut missing = missing.into_iter();
    rows.retain(|row| {
        !missing.next().unwrap_or(false)
            || (none_left
                && row
                    .get("agentId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| ALWAYS_OFFERED.contains(&id)))
    });
}
