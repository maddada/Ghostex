//! Ghostex Classic's Groups as lanes: the projects of one are one lane, made by itself.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User (Q55): "a Group is one lane". They found every project of a Group as a lane by itself in Ghostex Flow, and had asked for lanes made on their own from what they already have. So a Group wins over where a project was put before: a project in a Group is in the Group's lane, and the merges made by hand before that stay saved and count again once it leaves the Group. A project in no Group is a lane by itself, as decided on 2026-12-23 (mod.rs).
//!
//! Nothing is saved for such a lane until someone names it, moves it or puts a chat in it. Its id is
//! made from the Group's, in the form of a lane made by hand: an older version drops a fact about a
//! lane whose id it can't read, and it takes the sync of every computer down with it.

use std::collections::BTreeMap;

use super::list::FlowProjectInput;

const GROUP_LANE: &str = "l:group-";

/// A Group of projects in Ghostex Classic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowProjectGroup {
    /// The Group's own id, which settings sync keeps the same on every computer.
    pub id: String,
    pub name: String,
}

/// The lane a Group is.
pub fn group_lane_id(group: &str) -> String {
    // FNV-1a: the same on every computer and in every version, which `DefaultHasher` is not.
    let hash = group.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{GROUP_LANE}{hash:016x}")
}

pub(super) fn is_group_lane_id(lane: &str) -> bool {
    lane.strip_prefix(GROUP_LANE)
        .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Which lane each project of a Group is in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowGroups {
    /// By [`super::flow_project_key`].
    lanes: BTreeMap<String, String>,
    /// The name of each of those lanes.
    names: BTreeMap<String, String>,
}

impl FlowGroups {
    /// From every computer's projects, this one's first. Until two computers have synced, one Group
    /// can have two ids, so the name finds it too, as for Spaces.
    pub fn of<'a>(projects: impl IntoIterator<Item = &'a FlowProjectInput>) -> Self {
        let mut groups = Self::default();
        for project in projects {
            if let (Some(key), Some(group)) = (&project.key, &project.group) {
                groups.add(key, group);
            }
        }
        groups
    }

    pub fn add(&mut self, project: &str, group: &FlowProjectGroup) {
        if self.lanes.contains_key(project) {
            return;
        }
        let own = group_lane_id(&group.id);
        let same_name = |name: &&String| {
            let (name, wanted) = (name.trim(), group.name.trim());
            !name.is_empty() && name.eq_ignore_ascii_case(wanted)
        };
        let lane = match self.names.contains_key(&own) {
            true => own,
            false => {
                let known = self.names.iter().find(|(_, name)| same_name(name));
                known.map_or(own, |(lane, _)| lane.clone())
            }
        };
        self.names
            .entry(lane.clone())
            .or_insert_with(|| group.name.clone());
        self.lanes.insert(project.to_string(), lane);
    }

    pub(super) fn lane_of(&self, project: &str) -> Option<&str> {
        self.lanes.get(project).map(String::as_str)
    }

    pub(super) fn name_of(&self, lane: &str) -> Option<&str> {
        self.names.get(lane).map(String::as_str)
    }

    pub(super) fn has(&self, lane: &str) -> bool {
        self.names.contains_key(lane)
    }

    /// Every project that is in a Group.
    pub(super) fn projects(&self) -> impl Iterator<Item = &str> {
        self.lanes.keys().map(String::as_str)
    }

    /// The projects of the Group a lane is.
    pub(super) fn projects_of<'a>(&'a self, lane: &'a str) -> impl Iterator<Item = &'a str> {
        let mut lanes = self.lanes.iter();
        std::iter::from_fn(move || {
            lanes
                .find(|(_, known)| known.as_str() == lane)
                .map(|(project, _)| project.as_str())
        })
    }
}
