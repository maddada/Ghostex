//! Which Space a chat is in: its lane's. `build.rs` answers it for a whole list; this answers it
//! for one chat from what the computer it runs on knows, so gxserver can ask when it starts one.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::document::{FlowDocument, FlowSpaceRef};
use super::keys::{founder_of, CHAT, FLOW_UNGROUPED, SPACE};
use crate::settings_sync::is_gbot_key;

/// A chat and the coordinators above it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowChatLine {
    /// Each one's [`super::flow_chat_ref`], the chat first, and the lane it was made in while that
    /// is not saved yet.
    pub chats: Vec<(String, Option<String>)>,
    /// The project of the last one ([`super::flow_project_key`]); `None` for a chat of none.
    pub project: Option<String>,
    /// Whether that one is at Home: Ghostex AI's, or a chat without a project.
    pub at_home: bool,
}

/// The Spaces, and the one each project is in, in the order Ghostex Classic lists the projects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowPlaces {
    pub spaces: Vec<FlowSpaceRef>,
    pub projects: Vec<(String, FlowSpaceRef)>,
    /// The lanes that are one chat's own and there now, and the Space of the lane each came from.
    pub own: HashMap<String, Option<FlowSpaceRef>>,
}

/// A chat had what the Space of a lane holds when lanes went away, and its project is in another
/// Space (server/src/flow_lanes/kept_spaces.rs). It keeps that Space until it, or its project,
/// is taken to another one. `None` stands for being in no Space.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowKeptSpace {
    pub space: Option<FlowSpaceRef>,
    /// The Space it would be in without this.
    pub instead_of: Option<FlowSpaceRef>,
}

impl FlowKeptSpace {
    /// The Space it is in, when `now` is the one it would be in without this.
    pub fn space(
        &self,
        now: Option<FlowSpaceRef>,
        spaces: &[FlowSpaceRef],
    ) -> Option<FlowSpaceRef> {
        let here = |space: &FlowSpaceRef| match space.is_home() {
            true => Some(space.clone()),
            false => space_index(spaces, space).map(|at| spaces[at].clone()),
        };
        let was = self.instead_of.as_ref().and_then(here);
        if was.as_ref().map(|was| &was.id) != now.as_ref().map(|now| &now.id) {
            return now;
        }
        match &self.space {
            None => None,
            // The Space may be gone since.
            Some(space) => here(space).or(now),
        }
    }
}

impl FlowDocument {
    /// Whether someone gave `chat` a place of its own.
    pub fn has_place(&self, chat: &str) -> bool {
        self.text(CHAT, chat).is_some()
    }

    /// The lane a chat is in, `None` for Ungrouped.
    pub fn lane_of_chat(&self, line: &FlowChatLine, places: &FlowPlaces) -> Option<String> {
        for (chat, made_in) in &line.chats {
            match self.text(CHAT, chat).or(made_in.as_deref()) {
                Some(FLOW_UNGROUPED) => return None,
                Some(lane) if self.is_there(self.resolve(lane), places) => {
                    return Some(self.resolve(lane).to_string());
                }
                _ => {}
            }
        }
        Some(self.lane_of_project(line.project.as_deref()?))
    }

    /// The Space a chat is in: its lane's, `None` when that is in none, or Home without a lane.
    pub fn space_of_chat(&self, line: &FlowChatLine, places: &FlowPlaces) -> Option<FlowSpaceRef> {
        let Some(lane) = self.lane_of_chat(line, places) else {
            // A bot's chats have a list of their own.
            let is_loose = line.at_home || line.project.is_some();
            return is_loose.then(FlowSpaceRef::home);
        };
        let founder = founder_of(&lane);
        let own = places
            .projects
            .iter()
            .filter(|(project, _)| self.lane_of_project(project) == lane)
            .min_by_key(|(project, _)| Some(project.as_str()) != founder)
            .map(|(_, space)| space)
            .or_else(|| places.own.get(&lane)?.as_ref());
        let space = space_of_lane(self, &lane, own, &places.spaces)?;
        Some(places.spaces[space].clone())
    }

    /// Whether a lane is drawn: a made one always, another while it holds a project.
    fn is_there(&self, lane: &str, places: &FlowPlaces) -> bool {
        let holds = |project: &str| self.lane_of_project(project) == lane;
        match founder_of(lane) {
            Some(founder) => holds(founder) || self.project_keys().any(holds),
            // A chat's own lane goes with the chat, unless projects were put in it.
            None if self.chat_of_lane(lane).is_some() => {
                places.own.contains_key(lane) || self.project_keys().any(holds)
            }
            None => self.can_hold(lane),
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
    // Where a GBot is, the sidebar says (sidebar_view/gbots.rs). gxserver names none here, so its
    // chats get no accounts from a Space.
    if founder_of(lane).is_some_and(is_gbot_key) {
        return own();
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn space(id: &str) -> FlowSpaceRef {
        FlowSpaceRef {
            id: id.into(),
            name: id.to_uppercase(),
        }
    }

    /// Its Space holds accounts and sign-ins, which are not for a bot.
    #[test]
    fn a_gbots_chat_gets_no_space_from_the_lanes() {
        let document = FlowDocument::from_wire(&serde_json::json!({ "values": {
            "space/p:gbot:b_ada": { "id": "work", "name": "WORK" },
            "space/p:shop": { "id": "work", "name": "WORK" },
        }}));
        let places = FlowPlaces {
            spaces: vec![space("work")],
            ..FlowPlaces::default()
        };
        let space_of = |project: Option<&str>, made_in: &str| {
            let line = FlowChatLine {
                chats: vec![("chat".into(), Some(made_in.into()))],
                project: project.map(str::to_string),
                at_home: false,
            };
            document.space_of_chat(&line, &places).map(|space| space.id)
        };
        assert_eq!(space_of(Some("shop"), "p:shop").as_deref(), Some("work"));
        assert_eq!(space_of(None, "p:gbot:b_ada"), None);
    }

    #[test]
    fn a_kept_space_lasts_until_the_chat_or_its_project_moves() {
        let spaces = [space("work"), space("play"), space("third")];
        let kept = FlowKeptSpace {
            space: Some(space("play")),
            instead_of: Some(space("work")),
        };
        let now = |of: Option<&str>| kept.space(of.map(space), &spaces).map(|space| space.id);
        assert_eq!(now(Some("work")).as_deref(), Some("play"));
        assert_eq!(now(Some("third")).as_deref(), Some("third"));
        assert_eq!(now(None), None);
        // Its Space was deleted: the project's counts again.
        let gone = kept.space(Some(space("work")), &spaces[..1]);
        assert_eq!(gone.map(|space| space.id).as_deref(), Some("work"));

        let none = FlowKeptSpace {
            space: None,
            instead_of: Some(space("work")),
        };
        assert_eq!(none.space(Some(space("work")), &spaces), None);
    }
}
