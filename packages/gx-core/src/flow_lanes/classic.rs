//! What Ghostex Classic reads of the lanes: where the user put a chat, and the chats that stand on
//! their own. The rest (merged lanes, the ones made by hand, names) is Ghostex Flow's alone.

use super::document::{FlowDocument, FlowSpaceRef};
use super::keys::{founder_of, project_lane_id, CHAT, FLOW_UNGROUPED, HIDDEN, NAME, SPACE};
use super::own_lanes::Beside;
use super::project_groups::is_group_lane_id;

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
}

/// The lane of a project that is in no Group, whichever of its lanes `lane` is.
pub(crate) fn first_lane_of(lane: &str) -> String {
    founder_of(lane).map_or_else(|| lane.to_string(), project_lane_id)
}
