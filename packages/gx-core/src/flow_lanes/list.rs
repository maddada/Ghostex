//! The list a sidebar draws: per Space its lanes, each with its coordinator and chats, then the
//! chats without a lane. `build.rs` works it out.

use std::collections::HashMap;
use std::sync::Arc;

use crate::settings_sync::is_gbot_key;
use crate::sidebar_view::SessionRow;
use crate::unified_sidebar::UnifiedStatus;

use super::document::FlowSpaceRef;
use super::edits::{FlowChatMove, FlowEdit, FlowNames};
use super::keys::founder_of;

/// A project of one computer, this computer's first and each one's in its own order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowProjectInput {
    /// [`super::flow_project_key`]; a worktree has its parent's. `None` when its chats belong to no
    /// project (No project, Ghostex AI).
    pub key: Option<String>,
    pub server_id: String,
    pub project_id: String,
    pub label: String,
    /// The Space its computer files it in.
    pub space: Option<FlowSpaceRef>,
    /// What the Group its computer has it in is called among the lanes (`project_groups.rs`).
    pub group: Option<String>,
    /// Its place from top to bottom in the sidebar, whichever computer has it.
    pub order: usize,
    /// The sidebar does not list it: the user hid it, or it has no chats.
    pub hidden: bool,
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
    /// It only reports to `parent` and stays in its own project's lane wherever that one is.
    pub linked: bool,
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
    /// A computer's Ghostex AI, which has its own row in Home unless someone put it in a lane.
    pub ghostex_ai: bool,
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
    /// Home first when a GBot stands there, then every Space in order, also one without lanes; the
    /// lanes in no Space last, under an empty id, when there are any.
    pub spaces: Vec<FlowSpace>,
    /// Chats without a lane that run or wait for the user, the pinned ones and then the last one
    /// back first, and all the others. One nothing was sent in yet waits for its first message, so
    /// a new chat is among the first.
    ///
    /// CDXC:Islands 2026-12-24 DECISION:
    /// User ticked "Home hides your chats": the sidebar lists them all together, under the headings Ghostex Classic has. This supersedes their Q15 of 2026-12-23, "split ungrouped into 2, recent and more chats"; `ghostex lanes` still prints the two apart.
    pub recent: Vec<FlowChat>,
    pub more: Vec<FlowChat>,
    /// Each computer's Ghostex AI, listed over the other chats without a lane.
    pub ghostex_ai: Vec<FlowChat>,
    /// This computer's chat with Flow, which stands on top of the list.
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
    /// It is one chat's own (`own_lanes.rs`): that chat is its coordinator.
    pub own: bool,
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
    /// The user hid it, or none of its projects is listed. It stays in the list with its chats, and
    /// only what shows the list leaves it out ([`super::FlowScope`]).
    pub hidden: bool,
}

impl FlowLane {
    /// Whether it is the lane that `chat` has for itself.
    pub fn is_own_of(&self, chat: &str) -> bool {
        let lead = self.coordinator.as_ref();
        self.own && lead.is_some_and(|lead| lead.id == chat)
    }

    /// Whether it is a GBot's, or one of its chats'. It takes no accounts and no sign-ins from the
    /// Space it stands in.
    pub fn is_gbots(&self) -> bool {
        self.gbot().is_some()
    }

    /// The key of the GBot it is of.
    fn gbot(&self) -> Option<&str> {
        let first = self.projects.first().map(|project| project.key.as_str());
        let of = first.or_else(|| self.coordinator.as_ref()?.project_key.as_deref());
        of.filter(|key| is_gbot_key(key))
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

    /// Every chat and the lane it is in, threads included.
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
        for chat in self.recent.iter().chain(&self.more).chain(&self.ghostex_ai) {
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
        // The chats' own lanes under the one that moves stay where they are drawn.
        let before = space.lanes.iter().position(|known| known.id == lane);
        let left = before.map_or(&[][..], |before| &space.lanes[before + 1..]);
        let left = left.iter().take_while(|known| known.own).last();
        let left = left.and_then(|left| order.iter().position(|known| known.id == left.id));
        Some(place_edit(lane, &order, at.max(left.unwrap_or(0))))
    }

    /// The edits that give `chat` a lane of its own above (or below) `target`, a lane of the Space
    /// that shows, or under the lane it came from without one. `lane` is an id for it
    /// ([`super::made_lane_id`]).
    pub fn own_lane(
        &self,
        chat: &str,
        lane: String,
        target: Option<(&str, bool)>,
    ) -> Option<Vec<FlowEdit>> {
        let all = self.chats();
        let (now, found) = all.iter().find(|(_, known)| known.id == *chat)?;
        let has_own = now.filter(|now| now.is_own_of(chat));
        let space_of = |id: &str| {
            let has = |space: &&FlowSpace| space.lanes.iter().any(|known| known.id == id);
            self.spaces.iter().find(has)
        };
        let lane = has_own.map_or(lane, |own| own.id.clone());
        let at = |space: Option<&FlowSpace>| space.map(|space| space.space.id.clone());
        // Its own lane is in the Space of the one it came from until it is taken to another.
        let from = at(space_of(has_own.map_or(&found.home, |own| &own.id)));
        let to = target.and_then(|(target, _)| space_of(target));
        let mut edits = vec![FlowEdit::Own {
            chat: chat.to_string(),
            lane: Some(lane.clone()),
            space: to
                .filter(|to| Some(&to.space.id) != from.as_ref())
                .map(|to| to.space.clone()),
        }];
        if let (Some((target, below)), Some(space)) = (target, to) {
            if target != lane {
                let own = FlowLane {
                    id: lane.clone(),
                    ..FlowLane::default()
                };
                let mut order: Vec<&FlowLane> = space
                    .lanes
                    .iter()
                    .filter(|known| known.id != lane)
                    .collect();
                let at = order.iter().position(|known| known.id == target)? + usize::from(below);
                order.insert(at, &own);
                edits.push(place_edit(&lane, &order, at));
            }
        }
        Some(edits)
    }

    /// Whether a chat can be put in a lane, or out of all lanes for `None`. A GBot's chats stay in
    /// the lanes of that bot and no other chat goes there: where a chat is says which Space's
    /// accounts it uses, and a bot's uses none.
    pub fn takes_chat(&self, chat: &str, lane: Option<&str>) -> bool {
        let all = self.chats();
        let chat = all.iter().map(|(_, known)| known).find(|it| it.id == chat);
        if chat.is_some_and(|chat| lane == Some(chat.home.as_str())) {
            return true;
        }
        let of_chat = chat.and_then(|chat| chat.project_key.as_deref());
        of_chat.filter(|key| is_gbot_key(key)) == lane.and_then(|lane| self.gbot_of(lane))
    }

    /// The same for a project, by its key.
    pub fn takes_project(&self, project: &str, lane: &str) -> bool {
        Some(project).filter(|key| is_gbot_key(key)) == self.gbot_of(lane)
    }

    /// Whether everything of one lane can go into another: a GBot's goes with that bot's only.
    pub fn takes_lane(&self, lane: &str, into: &str) -> bool {
        self.gbot_of(lane) == self.gbot_of(into)
    }

    /// The key of the GBot a lane is of.
    fn gbot_of<'a>(&'a self, lane: &'a str) -> Option<&'a str> {
        match self.lane(lane) {
            Some(lane) => lane.gbot(),
            None => founder_of(lane).filter(|key| is_gbot_key(key)),
        }
    }

    /// The edit that puts chats in a lane, or out of all lanes for `None`.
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
                FlowEdit::Own { chat, .. } => chats.push(chat),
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

/// `lane` put where `order` has it. Lanes below `at` that never had a place keep following Classic's
/// order.
fn place_edit(lane: &str, order: &[&FlowLane], at: usize) -> FlowEdit {
    let placed = order.iter().rposition(|known| known.placed);
    // The chats' own lanes under it, which may stand under another lane from now on.
    let own = order[at + 1..].iter().take_while(|known| known.own).count();
    let last = placed.unwrap_or(0).max(at + own);
    FlowEdit::Place {
        lane: lane.to_string(),
        order: order[..=last]
            .iter()
            .map(|known| known.id.clone())
            .collect(),
    }
}
