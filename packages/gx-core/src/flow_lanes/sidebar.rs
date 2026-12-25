//! Which lanes Ghostex Flow's sidebar lists: the ones of the Space the user picked. `groups.rs` has
//! them as groups of the sidebar's list.

use crate::keys::MachineId;
use crate::presentation_store::PresentationStore;
use crate::sidebar_view::active_projects::row_keeps_active;
use crate::sidebar_view::{
    FoldedStatus, SidebarInputs, SpacesState, HOME_SPACE_ID, OTHER_SPACE_ID,
};
use crate::unified_sidebar::{picked_space_scope, space_row_spaces};

use super::document::FlowSpaceRef;
use super::list::{FlowChat, FlowLane, FlowList, FlowSpace};

/// The lanes the Space row has picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowScope {
    /// Indexes into [`FlowList::spaces`]; `None` shows every lane (Spaces are off).
    spaces: Option<Vec<usize>>,
    /// Only lanes with something going on: the Active projects tile.
    active: bool,
    /// Show Hidden is on: the lanes the user hid are listed too.
    hidden: bool,
    /// Another Space than Home is picked, so what Home has is not listed.
    away_from_home: bool,
    /// Home is picked, which has no lanes.
    home: bool,
    /// The Space a new lane goes in.
    pub space: Option<FlowSpaceRef>,
}

impl FlowScope {
    /// Whether `lane` is one of the picked Space's that show.
    pub fn has(&self, list: &FlowList, lane: &str) -> bool {
        self.all(list).any(|known| known.id == lane)
    }

    /// Whether the picked Space has `lane`, hidden or not. The Active projects tile has every lane,
    /// so opening a chat while it is picked never switches the Space (as in Classic).
    pub fn holds(&self, list: &FlowList, lane: &str) -> bool {
        self.picked(list).any(|known| known.id == lane)
    }

    /// Whether the chats without a lane show: at Home, and where no Space is picked.
    pub fn has_home(&self) -> bool {
        !self.away_from_home
    }

    /// Whether Home is picked.
    pub fn is_home(&self) -> bool {
        self.home
    }

    /// Whether only what has something going on shows.
    pub(super) fn only_active(&self) -> bool {
        self.active
    }

    /// Whether what is picked has no lane that shows.
    pub fn is_empty(&self, list: &FlowList) -> bool {
        self.all(list).next().is_none()
    }

    /// Whether there are Spaces to pick from.
    pub fn has_space_row(&self) -> bool {
        self.spaces.is_some() || self.active
    }

    /// What a scroll position belongs to.
    pub(super) fn key(&self) -> String {
        match (&self.space, self.active) {
            _ if self.home => "flow|home".to_string(),
            (_, true) => "flow|active".to_string(),
            (Some(space), _) => format!("flow|{}", space.id),
            (None, _) => "flow|".to_string(),
        }
    }

    /// The lanes that show, in the sidebar's order.
    pub fn lanes<'a>(
        &'a self,
        list: &'a FlowList,
        now_ms: u64,
    ) -> impl Iterator<Item = &'a FlowLane> {
        self.all(list)
            .filter(move |lane| !self.active || lane_is_active(lane, now_ms))
    }

    /// The lanes of the picked Space that show, whether anything goes on in them or not.
    pub(super) fn all<'a>(&'a self, list: &'a FlowList) -> impl Iterator<Item = &'a FlowLane> {
        self.picked(list).filter(|lane| self.hidden || !lane.hidden)
    }

    fn picked<'a>(&'a self, list: &'a FlowList) -> impl Iterator<Item = &'a FlowLane> {
        list.spaces
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                self.spaces
                    .as_ref()
                    .is_none_or(|shown| shown.contains(index))
            })
            .flat_map(|(_, space)| &space.lanes)
    }
}

/// What the Space row has picked, over the lanes of `list`. A Space no tile stands for (another
/// computer's, while each computer has its own row) shows under Other, so no lane is ever out of
/// reach.
pub fn flow_scope(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    list: &FlowList,
) -> FlowScope {
    let hidden = list_inputs.ui.show_hidden;
    let Some(scope) = picked_space_scope(store, list_inputs) else {
        return FlowScope {
            hidden,
            ..FlowScope::default()
        };
    };
    if scope.is_active_projects() {
        return FlowScope {
            active: true,
            hidden,
            ..FlowScope::default()
        };
    }
    let row = space_row_spaces(store, list_inputs, &scope.machine).unwrap_or_default();
    if scope.space_id == HOME_SPACE_ID {
        let first = row.order.iter().find_map(|id| row.spaces.get(id));
        return FlowScope {
            spaces: Some(Vec::new()),
            hidden,
            home: true,
            space: first.map(|space| FlowSpaceRef {
                id: space.space_id.clone(),
                name: space.name.clone(),
            }),
            ..FlowScope::default()
        };
    }
    let (spaces, space) = if scope.space_id == OTHER_SPACE_ID {
        let outside = |space: &FlowSpace| tile_of(&row, &space.space).is_none();
        (indexes(list, outside), None)
    } else {
        let picked = |space: &FlowSpace| tile_of(&row, &space.space) == Some(&scope.space_id);
        let space = FlowSpaceRef {
            id: scope.space_id.clone(),
            name: scope.label.clone(),
        };
        (indexes(list, picked), Some(space))
    };
    FlowScope {
        spaces: Some(spaces),
        active: false,
        hidden,
        away_from_home: true,
        home: false,
        space,
    }
}

/// The tile of the Space row to pick so `lane` shows, or a chat without one, when it doesn't now.
pub fn flow_space_to_show(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    list: &FlowList,
    lane: Option<&str>,
) -> Option<(MachineId, String)> {
    let scope = picked_space_scope(store, list_inputs)?;
    let picked = flow_scope(store, list_inputs, list);
    let Some(lane) = lane else {
        let home = (scope.machine, HOME_SPACE_ID.to_string());
        return (!picked.has_home()).then_some(home);
    };
    if picked.holds(list, lane) {
        return None;
    }
    let space = list
        .spaces
        .iter()
        .find(|space| space.lanes.iter().any(|known| known.id == lane))?;
    let row = space_row_spaces(store, list_inputs, &scope.machine)?;
    let tile = tile_of(&row, &space.space).map_or(OTHER_SPACE_ID, String::as_str);
    Some((scope.machine, tile.to_string()))
}

/// A Space a lane can move to.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowSpaceTile {
    pub space: FlowSpaceRef,
    pub icon: String,
}

/// The Spaces a lane can move to, in the Space row's order; empty while Spaces are off.
pub fn flow_spaces(store: &PresentationStore, list_inputs: &SidebarInputs) -> Vec<FlowSpaceTile> {
    let Some(scope) = picked_space_scope(store, list_inputs) else {
        return Vec::new();
    };
    let row = space_row_spaces(store, list_inputs, &scope.machine).unwrap_or_default();
    row.order
        .iter()
        .filter(|id| *id != OTHER_SPACE_ID)
        .filter_map(|id| row.spaces.get(id))
        .map(|space| FlowSpaceTile {
            space: FlowSpaceRef {
                id: space.space_id.clone(),
                name: space.name.clone(),
            },
            icon: space.own_look().0.to_string(),
        })
        .collect()
}

fn indexes(list: &FlowList, shown: impl Fn(&FlowSpace) -> bool) -> Vec<usize> {
    list.spaces
        .iter()
        .enumerate()
        .filter(|(_, space)| shown(space))
        .map(|(index, _)| index)
        .collect()
}

/// The tile that stands for `space`: its own, or the one with its name.
pub(super) fn tile_of<'a>(row: &'a SpacesState, space: &FlowSpaceRef) -> Option<&'a String> {
    let mut shown = row.order.iter().filter_map(|id| row.spaces.get(id));
    if let Some(known) = shown.clone().find(|known| known.space_id == space.id) {
        return Some(&known.space_id);
    }
    let name = space.name.trim();
    shown
        .find(|known| !name.is_empty() && known.name.trim().eq_ignore_ascii_case(name))
        .map(|known| &known.space_id)
}

/// Where the user is while that is no chat, so the chat they were in before is not marked. A web
/// page has a row only while it stands alone.
#[derive(Clone, Debug, PartialEq)]
pub enum FlowMark {
    /// On one of the pages with a row, which says so itself.
    Page,
    /// On a page in this lane.
    Lane(String),
    /// On a page beside this chat without a lane (its `sidebar_session_id`).
    Chat(String),
}

/// The dots of a lane, one at most: the most urgent state of every chat in it.
pub(super) fn lane_status(lane: &FlowLane) -> FoldedStatus {
    status_of(lane.coordinator.iter().chain(&lane.chats))
}

/// Whether what a chat does shows on its lane and Space: not while it is put away, nor what a
/// computer that is out of reach said last.
fn counts(chat: &FlowChat) -> bool {
    !chat.resting && !chat.is_out_of_reach()
}

pub(super) fn status_of<'a>(chats: impl Iterator<Item = &'a FlowChat>) -> FoldedStatus {
    fn add(all: &mut FoldedStatus, chat: &FlowChat) {
        if let Some(row) = chat.row.as_deref().filter(|_| counts(chat)) {
            let mut own = FoldedStatus::default();
            if row.is_worker() {
                own.approval = row.needs_user_only;
                own.working = row.worker_is_working();
            } else {
                own.add(row);
            }
            all.approval |= own.approval;
            all.question |= own.question;
            all.attention |= own.attention;
            all.working |= own.working;
            all.background_work |= own.background_work;
        }
        for thread in &chat.threads {
            add(all, thread);
        }
    }
    let mut all = FoldedStatus::default();
    for chat in chats {
        add(&mut all, chat);
    }
    most_urgent(all)
}

/// What waits for the user first, then what runs.
fn most_urgent(all: FoldedStatus) -> FoldedStatus {
    let mut one = FoldedStatus::default();
    if all.approval {
        one.approval = true;
    } else if all.question {
        one.question = true;
    } else if all.attention {
        one.attention = true;
    } else if all.working {
        one.working = true;
    } else {
        one.background_work = all.background_work;
    }
    one
}

fn lane_is_active(lane: &FlowLane, now_ms: u64) -> bool {
    let mut chats = lane.coordinator.iter().chain(&lane.chats);
    chats.any(|chat| chat_is_active(chat, now_ms))
}

/// Whether something goes on in `chat` or in what it started.
pub(super) fn chat_is_active(chat: &FlowChat, now_ms: u64) -> bool {
    let row = chat.row.as_deref();
    chat.focused
        || row.is_some_and(|row| row_keeps_active(row, now_ms).0)
        || chat
            .threads
            .iter()
            .any(|thread| chat_is_active(thread, now_ms))
}
