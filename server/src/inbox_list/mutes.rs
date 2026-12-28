//! Which projects are muted right now, by themselves or by their Space, as one answer for
//! everything that would tell the user about a project: its row (`muted`, `mutedBySpace`), the
//! Inbox, notifications and pushes. A project is in at most one Space, itself or through its group,
//! and a worktree goes with its main project.
//!
//! CDXC:Mute 2026-12-28 DECISION:
//! User: "i actully want to mute projects and spaces and unmute them. when muted we dont show any notifications from them, and we hide the dots in the sidebar and hide them from places where we show pending work / this is the same mute we have in inbox now basically so they are related pls". On the page they picked: nothing at all comes through, which wins, inside muted projects only, over the red dot that always notifies (packages/gx-core/src/alert_rule.rs), the permission request that stays in Notifications (notification_feed/store.rs) and the limit card that reaches the phone (cloud_boxes/runs/project_ask.rs); and muted until unmuted, without a time. A project in a muted Space can't be unmuted alone.
//!
//! CDXC:Mute 2026-12-28 WHY:
//! A mute changes what is told, never what is true: a muted chat's row keeps `awaitingApproval`, its question and its stuck state, because they also keep it from being slept or closed. Clients read `muted` on the project's row. `muted` on the session's row also turns off `alerts` and the red dot's alert (presentation/attention_alerts.rs), so apps that predate mute stay silent too.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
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
/// Moves with every change of `NOW`, for the kept snapshots and session lists
/// (`PresentationSnapshotOverlays` in presentation/snapshot.rs).
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn mutes_generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

fn ids(value: &Value) -> impl Iterator<Item = String> + '_ {
    (value.as_array().into_iter().flatten()).filter_map(|id| id.as_str().map(str::to_string))
}

/// Reads the choices again. Returns the projects whose answer changed, so their rows can be sent.
///
/// An error leaves the answer as it was: read as "nothing is muted", it would tell the user of
/// everything and mark it read as if they had unmuted. One caller at a time (`publish_mutes`).
pub(crate) fn refresh_mutes(db: &Connection, paths: &GxserverPaths) -> Result<Vec<String>, String> {
    let mut next = Mutes {
        own: (super::projects::try_read(paths).map_err(|error| error.to_string())?).muted,
        ..Mutes::default()
    };
    let spaces = crate::sidebar_spaces::read_sidebar_spaces(db).map_err(|error| error.message)?;
    let groups = crate::sidebar_project_collections::read_sidebar_project_collections(db)
        .map_err(|error| error.message)?;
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
    // The worktrees there are now; one made later is taken in by `take_in_worktrees`.
    let repository = crate::domain::DomainRepository::new(db, "");
    (repository.with_project_metadata(|projects| next.take_in_worktrees(projects)))
        .map_err(|error| error.message)?;
    let mut now = NOW.write().unwrap_or_else(|held| held.into_inner());
    let before = now.replace(next.clone()).unwrap_or_default();
    if before != next {
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
    let changed: BTreeSet<&String> = (before.own.symmetric_difference(&next.own))
        .chain(before.by_space.symmetric_difference(&next.by_space))
        .collect();
    drop(now);
    // Again, for one made between the reading above and the new answer.
    let _ = repository.with_project_metadata(take_in_worktrees);
    Ok(changed.into_iter().cloned().collect())
}

impl Mutes {
    /// A worktree goes with its main project. Returns whether one was new.
    fn take_in_worktrees(&mut self, projects: &[Value]) -> bool {
        let mut new = false;
        for project in projects {
            let parent = project["worktree"]["parentProjectId"].as_str();
            let (Some(id), Some(parent)) = (project["projectId"].as_str(), parent) else {
                continue;
            };
            for set in [&mut self.own, &mut self.by_space] {
                if set.contains(parent) && !set.contains(id) {
                    new |= set.insert(id.to_string());
                }
            }
        }
        new
    }
}

/// A worktree made after the mute is muted from its first row on: every reader of the projects
/// gets them from the set this is called for (domain/repository/project_cache.rs).
pub(crate) fn take_in_worktrees(projects: &[Value]) {
    let mut now = NOW.write().unwrap_or_else(|held| held.into_inner());
    if let Some(now) = now.as_mut().filter(|now| **now != Mutes::default()) {
        if now.take_in_worktrees(projects) {
            GENERATION.fetch_add(1, Ordering::AcqRel);
        }
    }
}

/// Whether this computer's `project` (its stored row) is muted, by itself or by its Space.
pub(crate) fn is_muted(project: &Value) -> bool {
    let id = project["projectId"].as_str().unwrap_or_default();
    mute_of(id, project["worktree"]["parentProjectId"].as_str()) != (false, false)
}

/// The muted ones of `projects`, this computer's stored rows.
pub(crate) fn muted_ids(projects: &[Value]) -> Vec<&str> {
    let any = (NOW.read().ok())
        .is_some_and(|now| (now.as_ref()).is_some_and(|now| *now != Mutes::default()));
    if !any {
        return Vec::new();
    }
    (projects.iter().filter(|project| is_muted(project)))
        .filter_map(|project| project["projectId"].as_str())
        .collect()
}

/// The projects of another computer's `/api/listProjects` answer, the ones its `mutedProjectIds`
/// names marked with `muted`: their stored rows know nothing of mutes. A computer that predates
/// mute names none.
pub(crate) fn take_marked_projects(mut answer: Value) -> Option<Vec<Value>> {
    let Value::Array(mut projects) = answer.get_mut("projects")?.take() else {
        return None;
    };
    let muted: BTreeSet<String> = ids(&answer["mutedProjectIds"]).collect();
    for project in &mut projects {
        if (project["projectId"].as_str()).is_some_and(|id| muted.contains(id)) {
            project["muted"] = Value::Bool(true);
        }
    }
    Some(projects)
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
