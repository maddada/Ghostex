//! What the sidebar remembers about how the user left the list of lanes: which of them are open, and
//! the computers it lists. It stays on this client, like Ghostex Classic's folds.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::list::FlowList;

/// The client-storage key, in the same table as the Unified sidebar's.
pub const FLOW_SIDEBAR_STATE_KEY: &str = "ghostex.sidebar.flow.v1";

/// What folds in the list besides its headings and threads, which fold as they do in Ghostex
/// Classic (`SidebarUiState::collapse`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FlowFold {
    Lane(String),
    Ungrouped,
    GhostexAi,
}

/// How [`FlowSidebarState::toggled`] names Ungrouped.
const UNGROUPED: &str = "ungrouped";
const GHOSTEX_AI: &str = "ghostexAi";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowSidebarState {
    /// `None` until the list first shows.
    pub open_lanes: Option<BTreeSet<String>>,
    /// Has [`UNGROUPED`] while that is folded, and [`GHOSTEX_AI`].
    pub toggled: BTreeSet<String>,
    /// The lanes Collapse All folded last, which is what opens again.
    pub folded_together: BTreeSet<String>,
    /// The computers whose chats are listed (Classic has a tab for each); empty lists them all.
    pub computers: BTreeSet<String>,
    /// The lanes the list has shown; `None` in what a version before 2026-12-24 saved.
    pub seen_lanes: Option<BTreeSet<String>>,
    /// This run began with such a save, which can't say which lanes it had shown.
    #[serde(skip)]
    from_before: bool,
}

impl FlowSidebarState {
    /// Nothing saved, or something unreadable, starts over.
    pub fn parse(raw: Option<&str>) -> Self {
        raw.and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// A lane that shows for the first time is open when something in it runs or waits, and folded
    /// otherwise, because someone coming from Classic starts with a lane per project. Returns
    /// whether anything changed.
    ///
    /// CDXC:Islands 2026-12-24 WHY:
    /// This held only for the first run with Flow. Someone who had been in Flow before then got everything that turned up later folded: the lanes of Groups and of Spaces shown from another workspace, whose pinned coordinators Classic had in plain sight. A save from before knows no seen lanes, so there only a Group's lane, which is newer than those saves, counts as new; the others may be folded because the user folded them.
    pub fn start(&mut self, list: &FlowList) -> bool {
        if self.seen_lanes.is_none() {
            self.from_before = self.open_lanes.is_some();
        }
        let from_before = self.from_before;
        let seen = self.seen_lanes.get_or_insert_with(BTreeSet::new);
        let open = self.open_lanes.get_or_insert_with(BTreeSet::new);
        let mut changed = false;
        for lane in list.lanes() {
            if !seen.insert(lane.id.clone()) {
                continue;
            }
            changed = true;
            let is_new = lane.group || !from_before;
            if is_new && super::sidebar::lane_status(lane).any() {
                open.insert(lane.id.clone());
            }
        }
        changed
    }

    pub fn is_open(&self, fold: &FlowFold) -> bool {
        match fold {
            FlowFold::Lane(id) => self
                .open_lanes
                .as_ref()
                .is_some_and(|open| open.contains(id)),
            FlowFold::Ungrouped => !self.toggled.contains(UNGROUPED),
            FlowFold::GhostexAi => !self.toggled.contains(GHOSTEX_AI),
        }
    }

    /// Opens or folds it; whether that changed anything.
    pub fn set_open(&mut self, fold: &FlowFold, open: bool) -> bool {
        if self.is_open(fold) == open {
            return false;
        }
        let (set, name) = match fold {
            FlowFold::Lane(id) => (
                self.open_lanes.get_or_insert_with(BTreeSet::new),
                id.clone(),
            ),
            FlowFold::Ungrouped => (&mut self.toggled, UNGROUPED.to_string()),
            FlowFold::GhostexAi => (&mut self.toggled, GHOSTEX_AI.to_string()),
        };
        if !set.remove(&name) {
            set.insert(name);
        }
        true
    }

    /// Lists only the chats of this computer and of the others picked, or no longer.
    pub fn toggle_computer(&mut self, computer: &str) {
        if !self.computers.remove(computer) {
            self.computers.insert(computer.to_string());
        }
    }

    /// Collapse All: what of `lanes` it folds, or opens when all of them are folded, and whether it
    /// opens them.
    pub fn fold_all<'a>(&self, lanes: impl Iterator<Item = &'a str>) -> (Vec<String>, bool) {
        let open = self.open_lanes.as_ref();
        let is_open = |lane: &str| open.is_some_and(|open| open.contains(lane));
        let lanes: Vec<&str> = lanes.collect();
        let own = |lanes: Vec<&str>| lanes.into_iter().map(str::to_string).collect();
        if lanes.iter().any(|lane| is_open(lane)) {
            return (
                own(lanes.into_iter().filter(|lane| is_open(lane)).collect()),
                false,
            );
        }
        let known = |lane: &&str| self.folded_together.contains(*lane);
        match lanes.iter().any(known) {
            true => (
                own(lanes.into_iter().filter(|lane| known(&lane)).collect()),
                true,
            ),
            false => (own(lanes), true),
        }
    }
}
