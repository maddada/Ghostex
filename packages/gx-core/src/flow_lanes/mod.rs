//! Ghostex Flow's strips: which project and chat is in which one, on every computer the user has.
//! The code calls them lanes, as Flow did up to 14.2.0.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User (Q135, "One strip per project"): "forget about the weird lane = no specific project folder thing and go ahead and just revert the sidebar in flow mode to work exactly like the one in classic mode, only difference being that for each project you have in sidebar that's 1 project in flow mode". So each project of the sidebar is one strip, and one that is on several computers is still one ("it has to be cross machine like we have for projects now", Q14). This supersedes Q18 of 2026-12-23, where projects dragged onto each other became one lane. What that saved (merged and made lanes, their names and places) stays saved for 14.2.0 and older and no longer counts ([`FlowDocument::for_strips`]).
//!
//! - `document.rs`: what is saved, and which lane a saved id means now.
//! - `edits.rs`, `plan.rs`: the edits, each worked out as the keys it changes and one plain sentence.
//! - `history.rs`: who changed what and when, and undoing it.
//! - `list.rs`, `build.rs`: the saved lanes and today's projects and chats, as the list a sidebar
//!   draws.
//! - `sidebar.rs`: the lanes of the picked Space; `groups.rs`: the sidebar group of a chat's own line.
//! - `project_groups.rs`: Ghostex Classic's Groups, which are no lanes; `own_lanes.rs`: a lane that is one
//!   chat's own.
//! - `holds.rs`, `plan_holds.rs`: what a Space holds for its chats (accounts, apps, browser
//!   sign-ins) and its edits; `apps.rs`: the ids of the apps; `space_of.rs`: which Space a chat is in.
//! - `agent/`: Flow, the agent that kept the lanes organized up to 14.2.0.
//! - `sync.rs`: the facts as settings sync's keys.
//! - `copies.rs`: which copies of one repository are one strip.
//! - `machines.rs`: that input from the per-machine lists the Unified sidebar already reads.

mod agent;
mod apps;
mod build;
pub(crate) mod classic;
mod copies;
mod document;
mod edits;
mod groups;
mod history;
mod holds;
mod keys;
mod list;
mod machines;
pub(crate) mod own_lanes;
mod phone;
mod plan;
mod plan_holds;
mod project_groups;
mod sidebar;
mod space_of;
mod sync;

pub use agent::{FlowFind, FlowFindAsk, FlowMemory, FlowSuggestedLane, FlowSuggestion};
pub use apps::{flow_app_id, flow_connected_apps};
pub use build::build_flow_list;
pub use copies::{flow_project_keys, FlowCopies};
pub use document::{FlowDocument, FlowSpaceRef};
pub use edits::{FlowChatMove, FlowEdit, FlowNames};
pub use groups::{flow_lane_group_id, flow_lane_of_group};
pub use history::{FlowApplied, FlowChange, FlowEditContext, FlowEditRecord, FlowEditor};
pub use holds::{FlowBrowser, FlowHeld, FlowHolds};
pub use keys::{
    flow_chat_ref, flow_project_key, flow_repo_keys, made_lane_id, project_lane_id,
    FlowProjectIdentity, FLOW_UNGROUPED,
};
pub use list::{
    FlowChat, FlowChatInput, FlowCopy, FlowInput, FlowLane, FlowLaneCounts, FlowLaneProject,
    FlowList, FlowNewChat, FlowNewChats, FlowProjectInput, FlowSpace,
};
pub use machines::{
    flow_input, flow_lane_projects, flow_list, flow_worktree_parent, FlowMachineInput, FlowView,
};
pub use phone::FlowPhoneLanes;
pub use project_groups::group_lane_id;
pub use sidebar::{flow_scope, flow_spaces, FlowScope, FlowSpaceTile};
pub use space_of::{FlowChatLine, FlowKeptSpace, FlowPlaces};
pub use sync::{flow_from_entries, flow_sync_edits, FLOW_SYNC_PREFIX};
