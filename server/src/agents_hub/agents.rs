//! The agents the Hub shows: every agent in Agent Sync's table whose folder exists on this
//! computer and whose skills the chat's `$` picker knows how to read, under the chat's ids.

use std::collections::HashSet;
use std::path::Path;

use ghostex_agent_sync::{agent_catalog, AgentKind, AgentSpec};

use super::model::HubAgent;
use crate::session_chat_skills::{normalize_agent_id, provider_skill_roots};

/// The chat's id for an Agent Sync id (`claude-code` → `claude`, `hermes-agent` → `hermes`).
pub(crate) fn chat_agent_id(sync_id: &str) -> String {
    match sync_id {
        "hermes-agent" => "hermes".to_string(),
        other => normalize_agent_id(other),
    }
}

/// The short name the Hub uses for an agent.
fn short_name(spec: &AgentSpec) -> String {
    match spec.id.as_str() {
        "claude-code" => "Claude".to_string(),
        "hermes-agent" => "Hermes".to_string(),
        "github-copilot" => "Copilot".to_string(),
        "antigravity" | "antigravity-cli" => "Antigravity".to_string(),
        _ => spec.display_name.clone(),
    }
}

/// Agents with a per-skill off switch of their own.
pub(crate) fn can_turn_off(agent_id: &str) -> bool {
    matches!(agent_id, "claude" | "codex")
}

/// The installed agents, Claude and Codex first, then in Agent Sync's order.
pub(crate) fn installed_agents(home: &Path) -> Vec<(HubAgent, AgentSpec)> {
    let mut seen = HashSet::new();
    let mut agents: Vec<(HubAgent, AgentSpec)> = agent_catalog(home)
        .into_iter()
        .filter(|spec| spec.kind == AgentKind::Agent && spec.root.is_dir())
        .filter_map(|spec| {
            let id = chat_agent_id(&spec.id);
            if provider_skill_roots(&id).is_empty() || !seen.insert(id.clone()) {
                return None;
            }
            let agent = HubAgent {
                can_turn_off: can_turn_off(&id),
                id,
                sync_id: spec.id.clone(),
                name: short_name(&spec),
                icon: spec.icon.clone(),
            };
            Some((agent, spec))
        })
        .collect();
    let rank = |id: &str| match id {
        "claude" => 0,
        "codex" => 1,
        _ => 2,
    };
    agents.sort_by_key(|(agent, _)| rank(&agent.id));
    agents
}
