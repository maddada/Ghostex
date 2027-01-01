//! What Ghostex Classic reads of the lanes: where the user put a chat, and the chats that stand on
//! their own. Ghostex Flow's strip reads the same since 2026-12-25 ([`FlowDocument::for_strips`]).
//! The rest (merged lanes, the ones made by hand, names) is what 14.2.0 and older saved.

use serde_json::{json, Value};

use super::document::{FlowDocument, FlowSpaceRef};
use super::keys::{
    founder_of, project_lane_id, BESIDE, CHAT, COORDINATOR, FLOW_UNGROUPED, HIDDEN, MADE, NAME,
    OWN, SPACE,
};
use super::own_lanes::Beside;

/// Where a chat's saved place is among Classic's projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClassicPlace<'a> {
    /// In a chat's own lane, by its id.
    Own(&'a str),
    /// With a project, by its key.
    Project(&'a str),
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

    /// What the strip of Ghostex Flow is worked out from: one lane for each project as Classic's
    /// sidebar has them, and one for each chat on a line of its own.
    ///
    /// CDXC:Islands 2026-12-25 DECISION:
    /// User (Q135, "One strip per project"): "forget about the weird lane = no specific project folder thing and go ahead and just revert the sidebar in flow mode to work exactly like the one in classic mode, only difference being that for each project you have in sidebar that's 1 project in flow mode". So merged lanes, lanes made by hand and the names, places and hiding of lanes no longer count anywhere, and a chat that was in such a lane is with its project. This supersedes the 2026-12-23 decision in mod.rs (Q18, projects dragged together into one lane).
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// Those facts are left out here and never removed from what is saved: 14.2.0 still reads them, on this computer after going back and on the user's others through sync.
    pub fn for_strips(&self) -> FlowDocument {
        let mut strips = FlowDocument::default();
        for (chat, place) in self.classic_places() {
            let lane = match place {
                ClassicPlace::Own(lane) => lane.to_string(),
                ClassicPlace::Project(project) => project_lane_id(project),
                ClassicPlace::Loose => FLOW_UNGROUPED.to_string(),
            };
            strips.set(&format!("{CHAT}/{chat}"), Some(json!(lane)));
        }
        for (lane, _) in self.own_lanes() {
            for kind in [MADE, OWN, COORDINATOR, NAME, SPACE, HIDDEN] {
                let fact = self.get(kind, lane).cloned();
                strips.set(&format!("{kind}/{lane}"), fact);
            }
            let beside = self.beside(lane).map(|beside| Beside {
                under: match beside.under.is_empty() {
                    true => beside.under,
                    false => first_lane_of(&beside.under),
                },
                at: beside.at,
            });
            let beside = beside.map_or(Value::Null, |beside| json!(beside));
            strips.set(&format!("{BESIDE}/{lane}"), Some(beside));
        }
        strips
    }
}

/// The lane of a project that is in no Group, whichever of its lanes `lane` is.
pub(crate) fn first_lane_of(lane: &str) -> String {
    founder_of(lane).map_or_else(|| lane.to_string(), project_lane_id)
}
