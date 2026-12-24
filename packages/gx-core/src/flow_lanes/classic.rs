//! What Ghostex Classic reads of the lanes: where the user put a chat, and the chats that stand on
//! their own. The rest (merged lanes, the ones made by hand, names) is Ghostex Flow's alone.

use serde_json::{json, Map, Value};

use super::document::{FlowDocument, FlowSpaceRef};
use super::keys::{
    flow_project_key, flow_repo_keys, founder_of, project_lane_id, FlowProjectIdentity, CHAT,
    FLOW_UNGROUPED, HIDDEN, NAME, SPACE,
};
use super::own_lanes::Beside;
use super::project_groups::{group_lane_id, is_group_lane_id};

/// Where a chat's saved place is among Classic's projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClassicPlace<'a> {
    /// In a chat's own lane, by its id.
    Own(&'a str),
    /// With a project, by its key.
    Project(&'a str),
    /// With the projects of a Group, by the id of the Group's lane.
    Group(&'a str),
    /// With the chats that have no project.
    Loose,
}

/// A chat's own lane as Classic draws it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ClassicOwnLane {
    /// The name the user gave it.
    pub(crate) name: Option<String>,
    /// The Space it was moved to.
    pub(crate) space: Option<FlowSpaceRef>,
    pub(crate) hidden: bool,
    pub(crate) beside: Option<Beside>,
}

impl FlowDocument {
    /// Every chat with a place of its own that Classic has too, by [`super::flow_chat_ref`].
    pub(crate) fn classic_places(&self) -> impl Iterator<Item = (&str, ClassicPlace<'_>)> {
        self.of_kind(CHAT).filter_map(|(chat, lane)| {
            let lane = lane.as_str()?;
            let place = if lane == FLOW_UNGROUPED {
                ClassicPlace::Loose
            } else if let Some(project) = founder_of(lane) {
                ClassicPlace::Project(project)
            } else if is_group_lane_id(lane) {
                ClassicPlace::Group(lane)
            } else {
                // A lane made by hand is there in Flow alone.
                self.chat_of_lane(lane)?;
                ClassicPlace::Own(lane)
            };
            Some((chat, place))
        })
    }

    pub(crate) fn classic_own_lane(&self, lane: &str) -> ClassicOwnLane {
        let space = self.get(SPACE, lane);
        ClassicOwnLane {
            name: self.text(NAME, lane).map(str::to_string),
            space: space.and_then(|space| serde_json::from_value(space.clone()).ok()),
            hidden: self.get(HIDDEN, lane).is_some(),
            beside: self.beside(lane),
        }
    }

    /// The same for a client without this core, which only matches ids: which lane each of
    /// `projects` (its id, and what its key is worked out from, a worktree's being its parent's)
    /// and `groups` is, where each chat was put, and the chats' own lanes in the order they stand
    /// among those under the same lane.
    ///
    /// CDXC:Sidebar 2026-12-24 SEE-ALSO: apps/mobile/app/src/contract/chatPlaces.ts draws the
    /// phone's list from it, as `sidebar_view/placed_chats.rs` draws Classic's.
    pub fn classic_places_json(
        &self,
        projects: &[(String, FlowProjectIdentity)],
        groups: &[&str],
    ) -> Map<String, Value> {
        let repos = flow_repo_keys(projects.iter().map(|(_, identity)| identity), self);
        let projects: Map<String, Value> = projects
            .iter()
            .map(|(id, identity)| {
                let lane = project_lane_id(&flow_project_key(identity, &repos));
                (id.clone(), json!(lane))
            })
            .collect();
        let groups: Map<String, Value> = groups
            .iter()
            .map(|id| (id.to_string(), json!(group_lane_id(id))))
            .collect();
        let chats: Map<String, Value> = self
            .classic_places()
            .map(|(chat, place)| {
                let lane = match place {
                    ClassicPlace::Own(lane) | ClassicPlace::Group(lane) => lane.to_string(),
                    ClassicPlace::Project(project) => project_lane_id(project),
                    ClassicPlace::Loose => FLOW_UNGROUPED.to_string(),
                };
                (chat.to_string(), json!(lane))
            })
            .collect();
        let mut own: Vec<(&str, &str, ClassicOwnLane)> = self
            .own_lanes()
            .map(|(lane, chat)| (lane, chat, self.classic_own_lane(lane)))
            .collect();
        let at = |lane: &ClassicOwnLane| lane.beside.as_ref().map_or(0.0, |beside| beside.at);
        own.sort_by(|left, right| {
            at(&left.2)
                .total_cmp(&at(&right.2))
                .then_with(|| left.0.cmp(right.0))
        });
        let own: Vec<Value> = own
            .into_iter()
            .map(|(lane, chat, is)| {
                let mut row = json!({ "lane": lane, "chat": chat });
                if let Some(name) = is.name {
                    row["name"] = json!(name);
                }
                if let Some(space) = is.space {
                    row["space"] = json!(space);
                }
                if is.hidden {
                    row["hidden"] = json!(true);
                }
                if let Some(beside) = is.beside {
                    row["under"] = json!(first_lane_of(&beside.under));
                }
                row
            })
            .collect();
        [
            ("projects", Value::Object(projects)),
            ("groups", Value::Object(groups)),
            ("chats", Value::Object(chats)),
            ("own", Value::Array(own)),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
    }
}

/// The lane of a project that is in no Group, whichever of its lanes `lane` is.
pub(crate) fn first_lane_of(lane: &str) -> String {
    founder_of(lane).map_or_else(|| lane.to_string(), project_lane_id)
}
