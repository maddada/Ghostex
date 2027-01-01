//! Native GPUI Agents Hub: one library of what agents read (instructions, skills, hooks,
//! subagents and commands, settings files) and Sharing between agents (Agent Sync), drawn from
//! gxserver's answers so the phone and the web build show the same thing.
//!
//! CDXC:AgentLauncher 2026-12-21 DECISION:
//! User picked "One library" (Q2129, "Which Agents Hub should I build?") over the tabbed Hub: one page with no tabs that opens on the project you're in, what people change most (instructions and skills) first, and the rest under More. It replaces the 2026-09-28 port's five tabs (Skills, MDs, Hooks, Configs & MCPs, Agent Sync) and their Cmd/Ctrl+1..5; Agent Sync stays whole as Sharing between agents. Home's order is in library_home.rs. Since 2026-12-28 a strip of icons beside it switches between the parts (library_columns.rs).
//! SEE-ALSO: server/src/agents_hub/ (the list and every change it makes), apps/desktop/src/app/agents_hub_modal_lifecycle.rs (open, commands, answers), apps/mobile/app/src/screens/settings/ (the phone's Agents Hub), apps/desktop/src/bin/native_modal_demo/agents_hub.rs (standalone preview).
//!
//! The module depends only on gpui, gpui-component, serde and the modal kit, so the preview
//! binary can include it with `#[path]`.
mod editor;
mod library_actions;
mod library_columns;
mod library_dialogs;
mod library_file;
mod library_home;
mod library_more;
mod library_parts;
mod library_read;
mod library_rules_file;
mod library_skill;
mod library_ui;
mod model;
mod palette;
mod plan_sheet;
mod sync_agent;
mod sync_model;
mod sync_overview;
mod sync_tab;
mod widgets;
mod window;

pub(crate) use model::AgentsHubTab;
/// The views and dialogs the preview binary opens directly.
#[allow(unused_imports)]
pub(crate) use model::{HubFileTarget, HubView};
pub(crate) use sync_model::{SyncApplyResult, SyncPlan, SyncReport};
pub(crate) use window::{
    AGENTS_HUB_MODAL_HEIGHT, AGENTS_HUB_MODAL_WIDTH, AgentsHubModalCommand, AgentsHubModalConfig,
    AgentsHubModalHost, GpuiAgentsHubModalWindow,
};
#[allow(unused_imports)]
pub(crate) use window::{AddStep, HubDialog};
