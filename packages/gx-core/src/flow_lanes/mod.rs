//! Ghostex Flow's lanes: which project and chat is in which lane, on every computer the user has.
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! User (Q18, called "the final say about this UX"): "the best way to group is every single project becomes a lane to start then i can drag projects on top of other projects to merge their chats and make them into a lane", and (Q14) "it has to be cross machine like we have for projects now". So a project nobody touched is its own lane and nothing is saved for it; only what the user (or an agent for them) changed is saved, one small fact per key, and those keys sync like the Spaces do.
//!
//! - `document.rs`: what is saved, and which lane a saved id means now.
//! - `edits.rs`, `plan.rs`: the edits, each worked out as the keys it changes and one plain sentence.
//! - `history.rs`: who changed what and when, and undoing it.
//! - `list.rs`, `build.rs`: the saved lanes and today's projects and chats, as the list a sidebar
//!   draws.
//! - `sidebar.rs`, `folds.rs`: the lanes of the picked Space, and which of them the user left open;
//!   `groups.rs`: those lanes as groups of the one sidebar list; `lane_tooltip.rs`: what a lane says
//!   on resting the pointer on it.
//! - `project_groups.rs`: Ghostex Classic's Groups, which are no lanes; `own_lanes.rs`: a lane that is one
//!   chat's own; `open_project.rs`: a new lane becoming a project's.
//! - `holds.rs`, `plan_holds.rs`: what a Space holds for its chats (accounts, apps, browser
//!   sign-ins) and its edits; `apps.rs`: the ids of the apps; `space_of.rs`: which Space a chat is in.
//! - `suggest.rs`: what a new lane could take along.
//! - `agent/`: Flow, the agent that keeps the lanes organized.
//! - `sync.rs`: the facts as settings sync's keys.
//! - `machines.rs`: that input from the per-machine lists the Unified sidebar already reads.

mod agent;
mod apps;
mod build;
pub(crate) mod classic;
mod document;
mod edits;
mod folds;
mod groups;
mod history;
mod holds;
mod keys;
mod lane_tile;
mod lane_tooltip;
mod list;
mod machines;
mod open_project;
pub(crate) mod own_lanes;
mod plan;
mod plan_holds;
mod project_groups;
mod sidebar;
mod space_of;
mod suggest;
mod sync;
mod tiles;

pub use agent::{
    FlowFiled, FlowFiling, FlowFilingAsk, FlowFind, FlowFindAsk, FlowMemory, FlowMergeAsk,
    FlowNewcomer, FlowSuggestedLane, FlowSuggester, FlowSuggestion, FLOW_LOOKS,
};
pub use apps::{flow_app_id, flow_connected_apps};
pub use build::build_flow_list;
pub use document::{FlowDocument, FlowSpaceRef};
pub use edits::{FlowChatMove, FlowEdit, FlowNames};
pub use folds::{FlowFold, FlowSidebarState, FLOW_SIDEBAR_STATE_KEY};
pub use groups::{
    flow_groups, flow_lane_group_id, flow_lane_of_group, FLOW_GHOSTEX_AI_GROUP,
    FLOW_UNGROUPED_GROUP,
};
pub use history::{FlowApplied, FlowChange, FlowEditContext, FlowEditRecord, FlowEditor};
pub use holds::{FlowBrowser, FlowHeld, FlowHolds};
pub use keys::{
    flow_chat_ref, flow_project_key, flow_repo_keys, made_lane_id, made_lane_token,
    project_lane_id, FlowProjectIdentity, FLOW_UNGROUPED,
};
pub use lane_tile::LaneTile;
pub use lane_tooltip::flow_lane_tooltip;
pub use list::{
    FlowChat, FlowChatInput, FlowCopy, FlowInput, FlowLane, FlowLaneCounts, FlowLaneProject,
    FlowList, FlowNewChat, FlowNewChats, FlowProjectInput, FlowSpace,
};
pub use machines::{flow_input, flow_lane_groups, flow_lane_projects, flow_list, FlowMachineInput};
pub use open_project::FlowOpened;
pub use project_groups::group_lane_id;
pub use sidebar::{
    flow_scope, flow_space_to_show, flow_spaces, FlowMark, FlowScope, FlowSpaceTile,
};
pub use space_of::{FlowChatLine, FlowPlaces};
pub use suggest::{flow_offers, flow_words, flow_words_fit, FlowOffer, FlowOfferOf};
pub use sync::{flow_from_entries, flow_sync_edits, FLOW_SYNC_PREFIX};
pub use tiles::{flow_tiles, FlowTile};
