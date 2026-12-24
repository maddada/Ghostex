//! What can be changed about the lanes, as a client asks for it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::document::FlowSpaceRef;
use super::holds::FlowHeld;

/// One change. Several can go in one request; they are saved, listed and undone as one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FlowEdit {
    /// A lane made from nothing, first in its Space. `lane` is an id the client made
    /// (`l:<token>`), so a later edit of the same request can put things in it.
    New {
        #[serde(default)]
        lane: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        space: Option<FlowSpaceRef>,
    },
    /// No name gives the lane its project's name again.
    Rename {
        lane: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// A made lane goes and what was in it goes back where it was; a lane named after a project
    /// that holds others is split.
    Delete {
        lane: String,
    },
    /// Everything of `lane` moves into `into`, which keeps its name.
    Merge {
        lane: String,
        into: String,
    },
    /// Every project of the lane gets its own lane again.
    Split {
        lane: String,
    },
    /// A lane of its own for a chat, with its threads (`own_lanes.rs`), under the lane it came from
    /// until a `Place` says where. One that has its own lane keeps that. `lane` is as in `New`.
    Own {
        chat: String,
        #[serde(default)]
        lane: Option<String>,
        /// The Space it goes in, when that is not the one of the lane it came from.
        #[serde(default)]
        space: Option<FlowSpaceRef>,
        /// First in its Space, as a new lane is.
        #[serde(default)]
        first: bool,
    },
    /// The chat a lane is the own one of works on `project`, whose lane another chat leads.
    WorksOn {
        lane: String,
        project: String,
    },
    /// `order` is the lane's Space from the top as it should be drawn, `lane` included
    /// ([`super::FlowList::place_lane`] works it out from a drop).
    Place {
        lane: String,
        order: Vec<String>,
    },
    Space {
        lane: String,
        space: FlowSpaceRef,
    },
    /// Off the list with its chats, on every computer. Ghostex Classic keeps showing its projects.
    Hide {
        lane: String,
    },
    Unhide {
        lane: String,
    },
    PutProjects {
        lane: String,
        projects: Vec<String>,
    },
    /// Each project gets its own lane; the rest of the lane it was in stays together.
    TakeProjects {
        projects: Vec<String>,
    },
    /// `lane` empty puts them in Ungrouped.
    PutChats {
        #[serde(default)]
        lane: Option<String>,
        chats: Vec<FlowChatMove>,
    },
    /// The chats are in their project's lane again.
    FollowProject {
        chats: Vec<String>,
    },
    /// `chat` empty lets the lane pick its coordinator by itself again.
    Coordinator {
        lane: String,
        #[serde(default)]
        chat: Option<String>,
    },
    /// Whether the chats of a Space use a saved account. Without any, nothing limits them.
    SpaceAccount {
        space: FlowSpaceRef,
        account: FlowHeld,
        on: bool,
    },
    /// Whether the chats of a Space get a connected app. `others` are the ones they get now, which
    /// stay with the Space's first choice.
    SpaceConnector {
        space: FlowSpaceRef,
        app: FlowHeld,
        on: bool,
        #[serde(default)]
        others: Vec<FlowHeld>,
    },
    /// The chats of a Space get the apps every chat gets again.
    SpaceEveryConnector {
        space: FlowSpaceRef,
    },
    /// An app was connected from a Space: on there, off in the others.
    ConnectedInSpace {
        space: FlowSpaceRef,
        app: FlowHeld,
    },
    /// The pages of a Space open with sign-ins of its own (`own`), with those of a browser profile,
    /// or with the ones every page has.
    SpaceBrowser {
        space: FlowSpaceRef,
        #[serde(default)]
        own: bool,
        #[serde(default)]
        profile: Option<FlowHeld>,
    },
}

impl FlowEdit {
    /// Every lane it names.
    pub fn lanes(&self) -> Vec<&str> {
        match self {
            Self::New { lane, .. } | Self::Own { lane, .. } | Self::PutChats { lane, .. } => {
                lane.iter().map(String::as_str).collect()
            }
            Self::Merge { lane, into } => vec![lane, into],
            Self::Place { order, .. } => order.iter().map(String::as_str).collect(),
            Self::Rename { lane, .. }
            | Self::Delete { lane }
            | Self::Split { lane }
            | Self::WorksOn { lane, .. }
            | Self::Space { lane, .. }
            | Self::Hide { lane }
            | Self::Unhide { lane }
            | Self::PutProjects { lane, .. }
            | Self::Coordinator { lane, .. } => vec![lane],
            Self::TakeProjects { .. }
            | Self::FollowProject { .. }
            | Self::SpaceAccount { .. }
            | Self::SpaceConnector { .. }
            | Self::SpaceEveryConnector { .. }
            | Self::ConnectedInSpace { .. }
            | Self::SpaceBrowser { .. } => Vec::new(),
        }
    }

    /// The Space it names, to give it its name.
    pub fn space_mut(&mut self) -> Option<&mut FlowSpaceRef> {
        match self {
            Self::New { space, .. } | Self::Own { space, .. } => space.as_mut(),
            Self::Space { space, .. }
            | Self::SpaceAccount { space, .. }
            | Self::SpaceConnector { space, .. }
            | Self::SpaceEveryConnector { space }
            | Self::ConnectedInSpace { space, .. }
            | Self::SpaceBrowser { space, .. } => Some(space),
            _ => None,
        }
    }
}

/// A chat to place, and the lane it is in when nobody placed it (`ungrouped` for none), when the
/// client knows: putting it back there saves nothing, so it keeps following its project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowChatMove {
    pub chat: String,
    pub home: Option<String>,
}

/// What the client calls the lanes, chats and projects of a request, by id, for the sentence that
/// says what changed. gxserver only knows this computer's.
pub type FlowNames = BTreeMap<String, String>;
