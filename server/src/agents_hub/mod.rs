//! Agents Hub: one computer's skills, instruction files, hooks and agent settings files for every
//! agent, read and changed here so the desktop, the web build and the phone show the same Hub.
//!
//! CDXC:AgentLauncher 2026-12-21 DECISION:
//! User picked design A, "One library" (Q2129), for the Agents Hub: one page in Connectors' shape
//! with Needs attention, Instructions, Skills, Built into your agents and More, and drill-in pages
//! instead of five tabs of raw files; the phone gets the same page. The list moved from the desktop
//! (`apps/desktop/src/app/helpers/agents_hub/catalog_builder.rs`) to gxserver so every client reads
//! one answer.
//! SEE-ALSO: apps/desktop/src/app/window/agents_hub/ (the desktop page), apps/mobile/app/src/agentsHub/
//! (the phone's), server/src/session_chat_skills.rs (the per-agent skill lists it shares with the
//! chat's `$` picker), packages/agent-sync/ (copies, links, backups).

mod add;
mod agents;
mod attention;
mod files;
mod fixes;
mod frontmatter;
mod hooks;
mod instructions;
mod model;
mod read;
mod rules_file_cut;
mod skill_actions;
mod skills;
mod switches;

use serde_json::{Map, Value};

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

type HubAction = fn(&GxserverPaths, &Map<String, Value>) -> Result<Value, DomainStateError>;

/// The Hub's routes and what each runs (all blocking: files, git, and the network for Add).
pub(crate) fn agents_hub_action(path: &str) -> Option<HubAction> {
    Some(match path {
        "/api/readAgentsHub" => read::read_agents_hub,
        "/api/readAgentsHubFile" => files::read_agents_hub_file,
        "/api/saveAgentsHubFile" => files::save_agents_hub_file,
        "/api/readAgentsHubSkill" => skill_actions::read_agents_hub_skill,
        "/api/setAgentsHubSkillMode" => skill_actions::set_agents_hub_skill_mode,
        "/api/removeAgentsHubSkill" => skill_actions::remove_agents_hub_skill,
        "/api/compareAgentsHubSkill" => skill_actions::compare_agents_hub_skill,
        "/api/useSharedAgentsHubSkill" => skill_actions::use_shared_agents_hub_skill,
        "/api/searchAgentsHubSkills" => add::search_agents_hub_skills,
        "/api/previewAgentsHubSkill" => add::preview_agents_hub_skill,
        "/api/addAgentsHubSkill" => add::add_agents_hub_skill,
        "/api/fixAgentsHubProblem" => fixes::fix_agents_hub_problem,
        _ => return None,
    })
}
