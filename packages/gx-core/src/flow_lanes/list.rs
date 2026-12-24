//! The list a sidebar draws: per Space its lanes, each with its coordinator and chats, then the
//! chats without a lane. `build.rs` works it out.

use std::collections::HashMap;
use std::sync::Arc;

use crate::sidebar_view::SessionRow;
use crate::unified_sidebar::UnifiedStatus;

use super::document::FlowSpaceRef;
use super::edits::{FlowChatMove, FlowEdit, FlowNames};

/// A project of one computer, in the order Ghostex Classic lists it (this computer's first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowProjectInput {
    /// [`super::flow_project_key`]; a worktree has its parent's. `None` when its chats belong to no
    /// project (No project, Ghostex AI, a GBot).
    pub key: Option<String>,
    pub server_id: String,
    pub project_id: String,
    pub label: String,
    /// The Space its computer files it in.
    pub space: Option<FlowSpaceRef>,
}

/// A chat Ghostex Classic lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowChatInput {
    /// [`super::flow_chat_ref`].
    pub id: String,
    /// Its project's index in [`FlowInput::projects`].
    pub project: usize,
    /// The coordinator (or lead) it is a thread of.
    pub parent: Option<String>,
    pub title: String,
    /// What its row shows; a coordinator's thread only what waits on the user alone.
    pub status: Option<UnifiedStatus>,
    pub coordinator: bool,
    /// Its project's main coordinator.
    pub main_coordinator: bool,
    /// When it last came back to the user.
    pub last_used_ms: i64,
    /// Parked or snoozed.
    pub resting: bool,
    /// The one the user is in.
    pub focused: bool,
    /// Nothing was sent in it yet.
    pub empty: bool,
    /// The rail has a button for it, so only a lane someone put it in lists it.
    pub on_rail: bool,
    /// The lane it was made in ([`FlowNewChat`]).
    pub made_in: Option<String>,
    /// The row a sidebar draws; a client without one (the CLI) leaves it out.
    pub row: Option<Arc<SessionRow>>,
}

/// A chat this client has just made that nothing was typed in yet. It shows where it was made, and
/// that is saved only once it is used, so one that is left empty leaves nothing behind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowNewChat {
    /// The lane it was made in, or [`super::FLOW_UNGROUPED`]; `None` is its project's.
    pub lane: Option<String>,
    /// Its first message makes it the lane's coordinator.
    pub leads: bool,
}

/// Those chats by [`super::flow_chat_ref`].
pub type FlowNewChats = HashMap<String, FlowNewChat>;

/// Today's projects, chats and Spaces of every computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowInput {
    /// In the order the Space row draws them.
    pub spaces: Vec<FlowSpaceRef>,
    pub projects: Vec<FlowProjectInput>,
    pub chats: Vec<FlowChatInput>,
    /// When a snoozed chat wakes, so the list must be worked out again.
    pub deadline_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowList {
    /// Every Space in order, also one without lanes; the lanes in no Space last, under an empty id,
    /// when there are any.
    pub spaces: Vec<FlowSpace>,
    /// Chats without a lane that run or wait for the user, the pinned ones and then the last one
    /// back first. One nothing was sent in yet waits for its first message, so a new chat is here
    /// and not in the fold below.
    ///
    /// CDXC:Islands 2026-12-23 DECISION:
    /// User (Q15): "split ungrouped into 2, recent and more chats", where Recent holds the ones their pick A showed (running or waiting for you) and More chats all the others.
    pub recent: Vec<FlowChat>,
    pub more: Vec<FlowChat>,
    /// Chats without a lane that are not listed under Ungrouped: the rail has a button for them.
    pub on_rail: Vec<FlowChat>,
    /// This computer's chat with Flow, which stands on top of the list instead of under Ungrouped.
    pub flow: Option<FlowChat>,
    /// The ones before it, the last one used first.
    pub flow_earlier: Vec<FlowChat>,
    pub deadline_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowSpace {
    pub space: FlowSpaceRef,
    pub lanes: Vec<FlowLane>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowLane {
    pub id: String,
    pub name: String,
    /// Someone named it; otherwise it has its project's name.
    pub named: bool,
    /// Made from nothing rather than out of a project.
    pub made: bool,
    pub projects: Vec<FlowLaneProject>,
    /// The chat the lane's row is.
    pub coordinator: Option<FlowChat>,
    /// The user picked that chat.
    pub coordinator_picked: bool,
    /// Every other chat, the last one back first, other coordinators among them.
    pub chats: Vec<FlowChat>,
    pub counts: FlowLaneCounts,
    pub last_used_ms: i64,
    /// Someone gave it its place among the lanes of its Space.
    pub placed: bool,
    /// The user hid it. It stays in the list with its chats, and only what shows the list leaves
    /// it out ([`super::FlowScope`]).
    pub hidden: bool,
}

/// What an open lane lists beside its coordinator, each part under a heading of its own.
pub(super) struct FlowLaneParts<'a> {
    /// The coordinator's own threads.
    pub(super) threads: Vec<&'a FlowChat>,
    /// The pinned chats, a pinned thread of the coordinator among them.
    pub(super) pinned: Vec<&'a FlowChat>,
    pub(super) chats: Vec<&'a FlowChat>,
}

impl FlowLane {
    pub(super) fn parts(&self) -> FlowLaneParts<'_> {
        let own = self.coordinator.iter().flat_map(|chat| &chat.threads);
        let (mut pinned, threads): (Vec<_>, Vec<_>) = own.partition(|chat| chat.is_pinned());
        let (others, chats): (Vec<_>, Vec<_>) =
            self.chats.iter().partition(|chat| chat.is_pinned());
        pinned.extend(others);
        pinned.sort_by_key(|chat| chat.order());
        FlowLaneParts {
            threads,
            pinned,
            chats,
        }
    }

    /// How many chats it holds. The threads of a coordinator go with it, as in its row's fold.
    pub(super) fn chat_count(&self) -> usize {
        self.coordinator.iter().len() + self.chats.len()
    }
}

/// One project of a lane, and its copy on each computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowLaneProject {
    pub key: String,
    pub label: String,
    pub copies: Vec<FlowCopy>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowCopy {
    pub server_id: String,
    pub project_id: String,
}

/// How many of a lane's chats show each status, its coordinator among them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlowLaneCounts {
    pub approval: usize,
    pub question: usize,
    pub failed: usize,
    pub working: usize,
    pub waiting: usize,
    pub done: usize,
}

impl FlowLaneCounts {
    pub(super) fn add(&mut self, chat: &FlowChat) {
        match chat.status {
            Some(UnifiedStatus::Approval) => self.approval += 1,
            Some(UnifiedStatus::Question) => self.question += 1,
            Some(UnifiedStatus::Failed) => self.failed += 1,
            Some(UnifiedStatus::Working) => self.working += 1,
            Some(UnifiedStatus::Waiting) => self.waiting += 1,
            Some(UnifiedStatus::Done) => self.done += 1,
            None => {}
        }
        for thread in &chat.threads {
            self.add(thread);
        }
    }

    /// The one status a lane shows: what waits for the user first, then what runs.
    pub fn status(&self) -> Option<UnifiedStatus> {
        [
            (self.approval, UnifiedStatus::Approval),
            (self.question, UnifiedStatus::Question),
            (self.failed, UnifiedStatus::Failed),
            (self.done, UnifiedStatus::Done),
            (self.working, UnifiedStatus::Working),
            (self.waiting, UnifiedStatus::Waiting),
        ]
        .into_iter()
        .find_map(|(count, status)| (count > 0).then_some(status))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowChat {
    pub id: String,
    pub title: String,
    pub project_key: Option<String>,
    /// Someone put it where it is; otherwise it follows its project (or its coordinator).
    pub by_hand: bool,
    /// The lane it is in when nobody placed it, or `ungrouped`.
    pub home: String,
    pub status: Option<UnifiedStatus>,
    pub is_coordinator: bool,
    pub last_used_ms: i64,
    /// Its place among all chats as Ghostex Classic lists them, which the pinned ones keep.
    pub place: usize,
    pub resting: bool,
    pub focused: bool,
    pub row: Option<Arc<SessionRow>>,
    /// The threads it started that are in the same place.
    pub threads: Vec<FlowChat>,
}

impl FlowChat {
    /// Pinned, and not put away.
    pub(super) fn is_pinned(&self) -> bool {
        !self.resting && self.row.as_deref().is_some_and(|row| row.is_pinned)
    }

    /// Something is typed in it that was not sent.
    pub(super) fn has_draft(&self) -> bool {
        let row = self.row.as_deref().filter(|_| !self.resting);
        row.is_some_and(|row| row.has_composer_draft)
            || self.threads.iter().any(|thread| thread.has_draft())
    }

    /// The order of chats beside each other: pinned ones as Classic has them, then the last one
    /// used first, the ones put away under the rest.
    pub(super) fn order(&self) -> (u8, i64) {
        match (self.is_pinned(), self.resting) {
            (true, _) => (0, self.place as i64),
            (_, false) => (1, -self.last_used_ms),
            (_, true) => (2, -self.last_used_ms),
        }
    }
}

impl FlowList {
    pub fn lanes(&self) -> impl Iterator<Item = &FlowLane> {
        self.spaces.iter().flat_map(|space| space.lanes.iter())
    }

    /// The lanes the user has not hidden.
    pub(super) fn shown_lanes(&self) -> impl Iterator<Item = &FlowLane> {
        self.lanes().filter(|lane| !lane.hidden)
    }

    pub fn lane(&self, id: &str) -> Option<&FlowLane> {
        self.lanes().find(|lane| lane.id == id)
    }

    /// Every chat and the lane it is in, threads included, also those the rail has a button for.
    /// The ones with Flow are not among them ([`FlowList::flow_chats`]).
    pub fn chats(&self) -> Vec<(Option<&FlowLane>, &FlowChat)> {
        fn add<'a>(
            out: &mut Vec<(Option<&'a FlowLane>, &'a FlowChat)>,
            lane: Option<&'a FlowLane>,
            chat: &'a FlowChat,
        ) {
            out.push((lane, chat));
            for thread in &chat.threads {
                add(out, lane, thread);
            }
        }
        let mut out = Vec::new();
        for lane in self.lanes() {
            for chat in lane.coordinator.iter().chain(&lane.chats) {
                add(&mut out, Some(lane), chat);
            }
        }
        for chat in self.recent.iter().chain(&self.more).chain(&self.on_rail) {
            add(&mut out, None, chat);
        }
        out
    }

    /// The edit for a lane dropped above (or below) another of its Space.
    pub fn place_lane(&self, lane: &str, target: &str, below: bool) -> Option<FlowEdit> {
        let space = self
            .spaces
            .iter()
            .find(|space| space.lanes.iter().any(|known| known.id == target))?;
        if lane == target {
            return None;
        }
        let mut order: Vec<&FlowLane> = space
            .lanes
            .iter()
            .filter(|known| known.id != lane)
            .collect();
        let at = order.iter().position(|known| known.id == target)? + usize::from(below);
        order.insert(at, self.lane(lane)?);
        // Lanes below the drop that never had a place keep following Classic's order.
        let last = order
            .iter()
            .rposition(|known| known.placed)
            .map_or(at, |placed| placed.max(at));
        Some(FlowEdit::Place {
            lane: lane.to_string(),
            order: order[..=last]
                .iter()
                .map(|known| known.id.clone())
                .collect(),
        })
    }

    /// The edit that puts chats in a lane, or out in Ungrouped for `None`.
    pub fn put_chats(&self, chats: &[String], lane: Option<&str>) -> FlowEdit {
        let all = self.chats();
        FlowEdit::PutChats {
            lane: lane.map(str::to_string),
            chats: chats
                .iter()
                .map(|id| FlowChatMove {
                    chat: id.clone(),
                    home: all
                        .iter()
                        .find(|(_, chat)| chat.id == *id)
                        .map(|(_, chat)| chat.home.clone()),
                })
                .collect(),
        }
    }

    /// What this list calls everything `edits` name, for the sentence gxserver writes.
    pub fn names(&self, edits: &[FlowEdit]) -> FlowNames {
        let mut lanes: Vec<&String> = Vec::new();
        let mut chats: Vec<&String> = Vec::new();
        let mut projects: Vec<&String> = Vec::new();
        for edit in edits {
            match edit {
                // These come with the names they need.
                FlowEdit::New { .. }
                | FlowEdit::SpaceAccount { .. }
                | FlowEdit::SpaceConnector { .. }
                | FlowEdit::SpaceEveryConnector { .. }
                | FlowEdit::ConnectedInSpace { .. }
                | FlowEdit::SpaceBrowser { .. } => {}
                FlowEdit::Rename { lane, .. }
                | FlowEdit::Delete { lane }
                | FlowEdit::Split { lane }
                | FlowEdit::Hide { lane }
                | FlowEdit::Unhide { lane }
                | FlowEdit::Space { lane, .. } => lanes.push(lane),
                FlowEdit::Merge { lane, into } => lanes.extend([lane, into]),
                FlowEdit::Place { lane, order } => {
                    lanes.push(lane);
                    let above = order.iter().position(|id| id == lane).unwrap_or_default();
                    lanes.extend(above.checked_sub(1).and_then(|index| order.get(index)));
                }
                FlowEdit::PutProjects {
                    lane,
                    projects: put,
                } => {
                    lanes.push(lane);
                    projects.extend(put.iter().take(1));
                }
                FlowEdit::TakeProjects { projects: taken } => projects.extend(taken.iter().take(1)),
                FlowEdit::PutChats { lane, chats: put } => {
                    lanes.extend(lane);
                    chats.extend(put.iter().take(1).map(|moved| &moved.chat));
                }
                FlowEdit::FollowProject { chats: put } => chats.extend(put.iter().take(1)),
                FlowEdit::Coordinator { lane, chat } => {
                    lanes.push(lane);
                    chats.extend(chat);
                }
            }
        }
        let mut names = FlowNames::new();
        for id in lanes {
            if let Some(lane) = self.lane(id) {
                names.insert(id.clone(), lane.name.clone());
            }
        }
        for id in projects {
            let known = self
                .lanes()
                .flat_map(|lane| &lane.projects)
                .find(|project| project.key == *id);
            if let Some(project) = known {
                names.insert(id.clone(), project.label.clone());
            }
        }
        if !chats.is_empty() {
            for (_, chat) in self.chats() {
                if chats.contains(&&chat.id) {
                    names.insert(chat.id.clone(), chat.title.clone());
                }
            }
        }
        names
    }
}
