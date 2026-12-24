//! What the sidebar remembers about how the user left the list: which lanes are open, whose older
//! chats are listed. It stays on this client, like Ghostex Classic's folds.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::list::{FlowChat, FlowLane, FlowList};

/// The client-storage key, in the same table as the Unified sidebar's.
pub const FLOW_SIDEBAR_STATE_KEY: &str = "ghostex.sidebar.flow.v1";

/// Something in the list that folds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FlowFold {
    Lane(String),
    /// The older chats of a lane.
    LaneOlder(String),
    /// The threads of a coordinator inside a lane or in Ungrouped.
    Threads(String),
    ThreadsOlder(String),
    Ungrouped,
    Recent,
    More,
    /// The parked and snoozed chats in More chats.
    MoreAway,
}

impl FlowFold {
    /// The name a row, an animation and a sidebar command know it by.
    pub fn key(&self) -> String {
        match self {
            Self::Lane(id) => format!("lane:{id}"),
            Self::LaneOlder(id) => format!("lane-older:{id}"),
            Self::Threads(id) => format!("chat:{id}"),
            Self::ThreadsOlder(id) => format!("chat-older:{id}"),
            Self::Ungrouped => "ungrouped".to_string(),
            Self::Recent => "recent".to_string(),
            Self::More => "more".to_string(),
            Self::MoreAway => "more-away".to_string(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key.split_once(':') {
            Some(("lane", id)) => Self::Lane(id.to_string()),
            Some(("lane-older", id)) => Self::LaneOlder(id.to_string()),
            Some(("chat", id)) => Self::Threads(id.to_string()),
            Some(("chat-older", id)) => Self::ThreadsOlder(id.to_string()),
            _ => match key {
                "ungrouped" => Self::Ungrouped,
                "recent" => Self::Recent,
                "more" => Self::More,
                "more-away" => Self::MoreAway,
                _ => return None,
            },
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowSidebarState {
    /// `None` until the list first shows.
    pub open_lanes: Option<BTreeSet<String>>,
    /// What has its older chats, or the ones put away, listed (by [`FlowFold::key`]).
    pub older_shown: BTreeSet<String>,
    /// Which of Ungrouped, Recent and More chats are not the way they start: the first two open,
    /// the last one folded.
    pub toggled: BTreeSet<String>,
    /// The lanes Collapse All folded last, which is what opens again.
    pub folded_together: BTreeSet<String>,
    /// Coordinators inside a lane whose threads show; folded again on every start, as in Classic
    /// (CDXC:Coordinators 2026-11-20 in unified_sidebar/saved.rs).
    #[serde(skip)]
    pub open_coordinators: BTreeSet<String>,
    /// The chat last brought on screen: listed even when it is an older one.
    #[serde(skip)]
    pub reveal: Option<String>,
    /// The lanes seen since the list first showed, in the run that is new to it.
    #[serde(skip)]
    seen: Option<BTreeSet<String>>,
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

    /// The first time the list shows, lanes with something running or waiting are open and the
    /// others folded, because someone coming from Classic starts with a lane per project. A lane
    /// that turns up later in that run (another computer connects) starts the same way. Returns
    /// whether anything changed.
    pub fn start(&mut self, list: &FlowList) -> bool {
        if self.open_lanes.is_none() {
            self.seen = Some(BTreeSet::new());
        }
        let Some(seen) = &mut self.seen else {
            return false;
        };
        let open = self.open_lanes.get_or_insert_with(BTreeSet::new);
        let mut changed = false;
        for lane in list.lanes() {
            if seen.insert(lane.id.clone()) {
                changed = true;
                if super::sidebar::lane_status(lane).any() {
                    open.insert(lane.id.clone());
                }
            }
        }
        changed
    }

    pub fn is_open(&self, fold: &FlowFold) -> bool {
        let key = || fold.key();
        match fold {
            FlowFold::Lane(id) => self
                .open_lanes
                .as_ref()
                .is_some_and(|open| open.contains(id)),
            FlowFold::LaneOlder(_) | FlowFold::ThreadsOlder(_) | FlowFold::MoreAway => {
                self.older_shown.contains(&key())
            }
            FlowFold::Threads(id) => self.open_coordinators.contains(id),
            FlowFold::Ungrouped | FlowFold::Recent => !self.toggled.contains(&key()),
            FlowFold::More => self.toggled.contains(&key()),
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
            FlowFold::Threads(id) => (&mut self.open_coordinators, id.clone()),
            FlowFold::LaneOlder(_) | FlowFold::ThreadsOlder(_) | FlowFold::MoreAway => {
                (&mut self.older_shown, fold.key())
            }
            FlowFold::Ungrouped | FlowFold::Recent | FlowFold::More => {
                (&mut self.toggled, fold.key())
            }
        };
        if !set.remove(&name) {
            set.insert(name);
        }
        true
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

    /// Opens what folds `chat` away, so its row is drawn. Returns whether anything changed.
    pub fn reveal(&mut self, list: &FlowList, chat: &str) -> bool {
        let mut changed = self.reveal.as_deref() != Some(chat);
        self.reveal = Some(chat.to_string());
        let mut above = Vec::new();
        let at = |chats: &[FlowChat], above: &mut Vec<String>| {
            chats.iter().any(|top| path_to(top, chat, above))
        };
        let lane_of = |lane: &FlowLane, above: &mut Vec<String>| {
            // The coordinator's own threads stand in the lane like its other chats.
            lane.coordinator
                .as_ref()
                .is_some_and(|top| at(&top.threads, above))
                || at(&lane.chats, above)
        };
        if let Some(lane) = list.lanes().find(|lane| lane_of(lane, &mut above)) {
            changed |= self.set_open(&FlowFold::Lane(lane.id.clone()), true);
        } else if at(&list.recent, &mut above) {
            changed |= self.set_open(&FlowFold::Ungrouped, true);
            changed |= self.set_open(&FlowFold::Recent, true);
        } else if at(&list.more, &mut above) {
            changed |= self.set_open(&FlowFold::Ungrouped, true);
            changed |= self.set_open(&FlowFold::More, true);
        }
        for coordinator in above {
            changed |= self.set_open(&FlowFold::Threads(coordinator), true);
        }
        changed
    }
}

/// Whether `chat` is `top` or under it; `above` gets the coordinators on the way.
fn path_to(top: &FlowChat, chat: &str, above: &mut Vec<String>) -> bool {
    if top.id == chat {
        return true;
    }
    let found = top
        .threads
        .iter()
        .any(|thread| path_to(thread, chat, above));
    if found {
        above.push(top.id.clone());
    }
    found
}
