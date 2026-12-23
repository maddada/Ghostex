use super::identity::text;
use crate::ghostex_cli::{
    args::Flags,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};
use serde_json::{json, Value};

/// The launcher row of `agent_id` (the Agents roster's row for a hidden one; `Null` from a gxserver
/// without the roster), or the refusal.
/// CDXC:AgentLauncher 2026-10-14 DECISION:
/// User: `ghostex create-agent`, and every other CLI path that starts an agent by id (`run-agent`, `agents create`, `orchestrator start-thread`, `board start-work --agent`), refuses an agent that is turned off in Settings › Agents unless `--allow-hidden` is passed, with a message that names the agent and lists the visible ones to use instead. A test agent ran `create-agent claude`; that built-in was turned off and its command was the user's own wrapper bound to an account with no saved login, so the session never started and sat in the sidebar as an untitled "Claude Session".
pub(crate) fn require_launchable_agent(
    agent_id: &str,
    allow_hidden: bool,
    flags: &Flags,
) -> CliResult<Value> {
    let hud = call_gxserver_rpc(
        "/api/readSidebarHud",
        &json!({ "includeAgentRoster": true }),
        flags,
    )?;
    let visible = hud["agents"].as_array().cloned().unwrap_or_default();
    if let Some(row) = visible.iter().find(|row| text(row, "agentId") == agent_id) {
        return Ok(row.clone());
    }
    // An agent saved with `ghostex acp-agents add` is not a sidebar row; it starts by its id.
    if let Some(saved) = crate::acp::local_command::find(agent_id) {
        return Ok(json!({
            "agentId": crate::acp::local_command::family_for_id(&saved.id),
            "name": saved.name,
            "icon": "acp",
        }));
    }
    let choices = visible
        .iter()
        .map(|row| format!("{} ({})", text(row, "agentId"), text(row, "name")))
        .collect::<Vec<_>>()
        .join(", ");
    // Cursor CLI is no longer offered, `--allow-hidden` or not (agents/retired.rs).
    if crate::agents::retired::retired_for_new_chats(agent_id) {
        return Err(CliError::Other(format!(
            "{} Use a visible agent: {choices}.",
            crate::agents::retired::NEW_SESSION_REFUSED
        )));
    }
    // A gxserver older than the Agents roster cannot tell a hidden agent from an unknown one.
    let Some(roster) = hud.get("agentRoster").and_then(Value::as_array) else {
        return if allow_hidden {
            Ok(Value::Null)
        } else {
            Err(CliError::Other(format!(
                "Unknown or hidden agent type: {agent_id}. Use a visible agent: {choices}. Pass --allow-hidden to start a hidden one anyway."
            )))
        };
    };
    match roster.iter().find(|row| text(row, "agentId") == agent_id) {
        Some(row) if allow_hidden => Ok(row.clone()),
        Some(row) => Err(CliError::Other(format!(
            "Agent \"{agent_id}\" ({}) is turned off in Settings > Agents, so it was not started. Use a visible agent instead: {choices}. Pass --allow-hidden to start it anyway.",
            text(row, "name")
        ))),
        None => Err(CliError::Other(format!(
            "Unknown agent type: {agent_id}. Use a visible agent: {choices}."
        ))),
    }
}

/// `require_launchable_agent` for a computer Ghostex picks itself: the agent must be installed and
/// signed in there too. A computer on an older Ghostex says neither, and passes.
pub(crate) fn require_startable_agent(
    agent_id: &str,
    allow_hidden: bool,
    flags: &Flags,
) -> CliResult<Value> {
    let row = require_launchable_agent(agent_id, allow_hidden, flags)?;
    for (mark, why) in [
        ("cliMissing", "isn't installed"),
        ("signedOut", "is signed out"),
    ] {
        if row[mark] == true {
            return Err(CliError::Other(format!(
                "{} {why} there",
                text(&row, "name")
            )));
        }
    }
    Ok(row)
}
