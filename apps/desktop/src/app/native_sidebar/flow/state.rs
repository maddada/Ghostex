//! What Ghostex Flow keeps between frames about its part of the sidebar.

use std::cell::RefCell;
use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{
    FLOW_UNGROUPED_GROUP, FlowSuggestion, FlowTile, flow_lane_group_id,
};

use super::agent_row::AgentRow;
use super::merge_card::MergeCard;
use super::new_lane::NewLaneBox;
use super::space_panel::{AddedFor, SpacePanel};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::menus::MenuOwner;
use crate::app::native_sidebar::status::TileCounts;

/// What the sidebar shows around the lanes, as gx_store/flow_sidebar.rs last worked it out.
#[derive(Clone, PartialEq)]
pub(crate) struct FlowView {
    /// The tiles of the Space row, when that picks what the list holds.
    pub(crate) spaces: Option<Vec<FlowTile>>,
    /// The chat with Flow, above the list.
    pub(crate) agent: Option<AgentRow>,
    /// The merges Flow suggests, for the card under the list.
    pub(crate) suggestions: Vec<FlowSuggestion>,
}

impl FlowView {
    /// What a Space's tile counts, and whether it has the open chat.
    pub(crate) fn space_tile(&self, space: &str) -> Option<(TileCounts, bool)> {
        let tiles = self.spaces.as_ref()?;
        let Some(tile) = tiles.iter().find(|tile| tile.id == space) else {
            return Some(Default::default());
        };
        let counts = TileCounts {
            approval: tile.counts.approval_count,
            failed: tile.counts.failed_count,
            question: tile.counts.question_count,
            attention: tile.counts.attention_count,
            working: tile.counts.working_count,
            background_work: tile.counts.background_work_count,
        };
        Some((counts, tile.holds_focus))
    }
}

/// What a toast beside the list knows a lane by.
pub(crate) fn lane_row_id(lane: &str) -> String {
    flow_lane_group_id(lane)
}

/// How a web page's row id starts.
const PAGE_ROW: &str = "flow-page:";

pub(super) fn page_row_id(page: &str) -> String {
    format!("{PAGE_ROW}{page}")
}

pub(crate) fn ungrouped_row_id() -> String {
    FLOW_UNGROUPED_GROUP.to_string()
}

#[derive(Default)]
pub(crate) struct FlowListState {
    /// `None` until the lanes are read, and while the window shows Classic.
    pub(crate) view: Option<Arc<FlowView>>,
    /// Escape while a row is dragged.
    pub(super) escape: Option<gpui::Subscription>,
    pub(crate) new_lane: Option<NewLaneBox>,
    /// Where the top row drew New lane's button.
    pub(in crate::app::native_sidebar) new_lane_button: MenuOwner,
    pub(crate) space_panel: Option<SpacePanel>,
    pub(super) connecting: Option<AddedFor>,
    pub(super) adding: Option<AddedFor>,
    pub(super) merge_card: RefCell<MergeCard>,
}

impl FlowListState {
    /// Nothing is dragged any more.
    pub(crate) fn drag_ended(&mut self) {
        self.escape = None;
    }
}

impl GhostexGpuiApp {
    /// Whether the lanes are what the sidebar lists: this window shows Flow, and the rail has put
    /// no list of its own (the Hermes bots, the GBots, Autopilot, an extension's) in their place.
    ///
    /// CDXC:Islands 2026-12-24 WHY:
    /// The rail's buttons do in Flow what they do in Classic: the list they stand for takes the place of the lanes, with Classic's own header and rows, and the same button, the Flow button or opening a lane's chat brings the lanes back. The islands stay as they are meanwhile, so everything about them goes on from Flow's list whatever the sidebar shows.
    pub(crate) fn flow_lanes_listed(&self) -> bool {
        if !self.islands_on() {
            return false;
        }
        // Until the list on its way out has faded, it is the one that is drawn.
        let leaving = self.native_sidebar.space_gesture.exiting_snapshot();
        let snapshot = leaving.or(self.native_sidebar.snapshot.as_ref());
        if snapshot.is_some_and(|snapshot| snapshot.lists_a_rail_list()) {
            return false;
        }
        self.gx_store_sidebar_mode().extension_id().is_none()
            || self.native_extension_sidebar_view().active.is_none()
    }
}
