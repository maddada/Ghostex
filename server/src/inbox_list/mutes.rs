//! Which projects are muted right now, by themselves or by their Space, as one answer for
//! everything that would tell the user about a project: its row (`muted`, `mutedBySpace`), the
//! Inbox, notifications and pushes. A project is in at most one Space, itself or through its group,
//! and a worktree goes with its main project.

use std::collections::BTreeSet;
use std::sync::RwLock;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;

#[derive(Clone, Debug, Default, PartialEq)]
struct Mutes {
    /// Muted by themselves.
    own: BTreeSet<String>,
    /// In a muted Space.
    by_space: BTreeSet<String>,
    /// The muted Spaces, in the row's order: `{spaceId, name, icon, color, projectIds}`.
    spaces: Vec<Value>,
}

static NOW: RwLock<Option<Mutes>> = RwLock::new(None);

fn ids(value: &Value) -> impl Iterator<Item = String> + '_ {
    (value.as_array().into_iter().flatten()).filter_map(|id| id.as_str().map(str::to_string))
}

/// Reads the choices again. Returns the projects whose answer changed, so their rows can be sent.
pub(crate) fn refresh_mutes(db: &Connection, paths: &GxserverPaths) -> Vec<String> {
    let mut next = Mutes {
        own: super::projects::read(paths).muted,
        ..Mutes::default()
    };
    let spaces = crate::sidebar_spaces::read_sidebar_spaces(db).unwrap_or_default();
    let groups = crate::sidebar_project_collections::read_sidebar_project_collections(db)
        .unwrap_or_default();
    if crate::sidebar_spaces::read_sidebar_spaces_enabled(paths) {
        for space_id in ids(&spaces["order"]) {
            let space = &spaces["spaces"][space_id.as_str()];
            if space["muted"] != true {
                continue;
            }
            let mut members: BTreeSet<String> = ids(&space["memberProjectIds"]).collect();
            for group in ids(&space["memberCollectionIds"]) {
                members.extend(ids(&groups["collections"][group.as_str()]["projectIds"]));
            }
            next.spaces.push(json!({
                "spaceId": space_id,
                "name": space["name"],
                "icon": space["icon"],
                "color": space["color"],
                "projectIds": members,
            }));
            next.by_space.extend(members);
        }
    }
    let Ok(mut now) = NOW.write() else {
        return Vec::new();
    };
    let before = now.replace(next.clone()).unwrap_or_default();
    let changed = (before.own.symmetric_difference(&next.own))
        .chain(before.by_space.symmetric_difference(&next.by_space));
    changed
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Whether the project is muted (by itself, by its Space). `parent` is a worktree's main project.
pub(crate) fn mute_of(project_id: &str, parent: Option<&str>) -> (bool, bool) {
    let now = NOW.read().ok();
    let Some(now) = now.as_ref().and_then(|now| now.as_ref()) else {
        return (false, false);
    };
    let has = |set: &BTreeSet<String>| {
        set.contains(project_id) || parent.is_some_and(|parent| set.contains(parent))
    };
    (has(&now.own), has(&now.by_space))
}

pub(crate) fn muted_spaces() -> Vec<Value> {
    let now = NOW.read().ok();
    let now = now.as_ref().and_then(|now| now.as_ref());
    now.map(|now| now.spaces.clone()).unwrap_or_default()
}

/// `muted` and `mutedBySpace` on a project's row, each present only when true.
pub(crate) fn insert_mute(project: &Value, output: &mut Map<String, Value>) {
    let id = project["projectId"].as_str().unwrap_or_default();
    let (own, by_space) = mute_of(id, project["worktree"]["parentProjectId"].as_str());
    if own {
        output.insert("muted".to_string(), Value::Bool(true));
    }
    if by_space {
        output.insert("mutedBySpace".to_string(), Value::Bool(true));
    }
}
