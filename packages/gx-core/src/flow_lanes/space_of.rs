//! Which Space a chat is in: its lane's. `build.rs` answers it for a whole list; this answers it
//! for one chat from what the computer it runs on knows, so gxserver can ask when it starts one.

use super::document::{FlowDocument, FlowSpaceRef};
use super::keys::{founder_of, CHAT, FLOW_UNGROUPED, SPACE};

/// A chat and the coordinators above it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowChatLine {
    /// Each one's [`super::flow_chat_ref`], the chat first, and the lane it was made in while that
    /// is not saved yet.
    pub chats: Vec<(String, Option<String>)>,
    /// The project of the last one ([`super::flow_project_key`]); `None` for a chat of none.
    pub project: Option<String>,
}

/// The Spaces, and the one each project is in, in the order Ghostex Classic lists the projects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowPlaces {
    pub spaces: Vec<FlowSpaceRef>,
    pub projects: Vec<(String, FlowSpaceRef)>,
}

impl FlowDocument {
    /// The lane a chat is in, `None` for Ungrouped.
    pub fn lane_of_chat(&self, line: &FlowChatLine) -> Option<String> {
        for (chat, made_in) in &line.chats {
            match self.text(CHAT, chat).or(made_in.as_deref()) {
                Some(FLOW_UNGROUPED) => return None,
                Some(lane) if self.is_there(self.resolve(lane)) => {
                    return Some(self.resolve(lane).to_string());
                }
                _ => {}
            }
        }
        Some(self.lane_of_project(line.project.as_deref()?))
    }

    /// The Space a chat is in, `None` when it is in no lane or its lane in no Space.
    pub fn space_of_chat(&self, line: &FlowChatLine, places: &FlowPlaces) -> Option<FlowSpaceRef> {
        let lane = self.lane_of_chat(line)?;
        let founder = founder_of(&lane);
        let own = places
            .projects
            .iter()
            .filter(|(project, _)| self.lane_of_project(project) == lane)
            .min_by_key(|(project, _)| Some(project.as_str()) != founder)
            .map(|(_, space)| space);
        let space = space_of_lane(self, &lane, own, &places.spaces)?;
        Some(places.spaces[space].clone())
    }

    /// Whether a lane is drawn: a made one always, another while it holds a project.
    fn is_there(&self, lane: &str) -> bool {
        let holds = |project: &str| self.lane_of_project(project) == lane;
        match founder_of(lane) {
            Some(founder) => holds(founder) || self.project_keys().any(holds),
            None => self.can_exist(lane),
        }
    }
}

/// The index of the Space a lane is in: the one it was moved to, else `own`, its projects'.
pub(super) fn space_of_lane(
    document: &FlowDocument,
    lane: &str,
    own: Option<&FlowSpaceRef>,
    spaces: &[FlowSpaceRef],
) -> Option<usize> {
    let moved = document
        .get(SPACE, lane)
        .and_then(|space| serde_json::from_value::<FlowSpaceRef>(space.clone()).ok());
    let own = || space_index(spaces, own?);
    match moved {
        Some(moved) if moved.id.is_empty() => None,
        Some(moved) => space_index(spaces, &moved).or_else(own),
        None => own(),
    }
}

/// A Space by id, else by name: before two computers have synced, one Space has two ids.
pub(super) fn space_index(spaces: &[FlowSpaceRef], wanted: &FlowSpaceRef) -> Option<usize> {
    let name = wanted.name.trim();
    spaces
        .iter()
        .position(|space| space.id == wanted.id)
        .or_else(|| {
            spaces
                .iter()
                .position(|space| !name.is_empty() && space.name.trim().eq_ignore_ascii_case(name))
        })
}
