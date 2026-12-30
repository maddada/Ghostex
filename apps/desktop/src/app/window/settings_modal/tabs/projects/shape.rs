//! How many rows the Cloud box group of a project's page has, for the first visit ever: gxserver's
//! one list of all snapshots says it for every project. The page counts with the same functions and
//! remembers what it saw (cloud_box.rs).
use super::items::{ProjectItem, parent_of, project_of};
use ghostex_gx_protocol::cloud_box::{CloudSnapshot, ProjectCloudBoxSettings, SnapshotsResult};
use serde::Deserialize as _;
use serde_json::Value;

/// The rows of the group's card: one for a project without a cloud box, else the service, the
/// snapshots (or the row that says there are none) and the files.
pub(super) const NO_BOX_ROWS: usize = 1;
pub(super) const ROWS_WITH_ONE_SNAPSHOT: usize = 3;

/// Stands in the remembered counts once the snapshots were asked for: most projects need no count
/// of their own.
pub(crate) const ASKED: &str = "projects/cloudBox";

/// The card's name for `SettingsStore::skeleton_rows`.
pub(super) fn rows_key(project_id: &str) -> String {
    format!("{ASKED}/{project_id}")
}

pub(super) fn card_rows(snapshots: usize) -> usize {
    ROWS_WITH_ONE_SNAPSHOT - 1 + snapshots.max(1)
}

/// The rows of a project nothing is remembered of, by the services that are on in Settings > Cloud
/// Boxes.
pub(super) fn usual_rows(services_on: &[String]) -> usize {
    if services_on.iter().any(|service| service != "agentbox") {
        ROWS_WITH_ONE_SNAPSHOT
    } else {
        NO_BOX_ROWS
    }
}

/// Whether the project has a service, a size or files of its own. Its snapshot can be gone.
pub(super) fn something_picked(settings: &ProjectCloudBoxSettings) -> bool {
    let but_the_snapshot = ProjectCloudBoxSettings {
        snapshot_id: None,
        ..settings.clone()
    };
    but_the_snapshot.picked()
}

/// The counts for `SettingsStore::remember_rows`, only of projects where [`usual_rows`] would be
/// wrong, and [`ASKED`]. `snapshots` is `/api/cloudBoxes`' `snapshots` for no project, which
/// gxserver answers from its own files; `projects` is `hud.projectSettingsProjects`. `None` when
/// the snapshots can't be read.
pub(crate) fn shape_of(
    snapshots: &Value,
    projects: &[Value],
    services_on: &[String],
) -> Option<Vec<(String, usize)>> {
    let snapshots = SnapshotsResult::deserialize(snapshots).ok()?.snapshots;
    let projects: Vec<ProjectItem> = projects.iter().filter_map(project_of).collect();
    let usual = usual_rows(services_on);
    let mut counts: Vec<(String, usize)> = projects
        .iter()
        .filter_map(|project| {
            let saved = saved_snapshots(project, &projects, &snapshots);
            let empty = saved == 0 && usual == NO_BOX_ROWS && !something_picked(&project.cloud_box);
            let rows = if empty { NO_BOX_ROWS } else { card_rows(saved) };
            (rows != usual).then(|| (rows_key(&project.project_id), rows))
        })
        .collect();
    counts.push((ASKED.to_string(), counts.len()));
    Some(counts)
}

/// How many snapshots the project's repository has. The one in use says which repository it is; a
/// worktree made after it was saved has none yet, but its project does.
fn saved_snapshots(
    project: &ProjectItem,
    projects: &[ProjectItem],
    snapshots: &[CloudSnapshot],
) -> usize {
    let repository = |project: &ProjectItem| {
        let in_use = project.cloud_box.snapshot_id.as_ref()?;
        let snapshot = (snapshots.iter()).find(|snapshot| &snapshot.snapshot_id == in_use)?;
        Some(snapshot.project_key.as_str())
    };
    let of_its_project = || {
        let parent = parent_of(projects, project)?;
        // A repository without an address goes by its folder, and a worktree has another one.
        repository(parent).filter(|key| *key != parent.path)
    };
    let Some(key) = repository(project).or_else(of_its_project) else {
        return 0;
    };
    (snapshots
        .iter()
        .filter(|snapshot| snapshot.project_key == key))
    .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshot(id: &str, key: &str) -> Value {
        json!({
            "snapshotId": id, "provider": "instabox", "projectKey": key, "name": id,
            "status": "ready",
        })
    }

    fn project(id: &str, parent: Option<&str>, cloud_box: Value) -> Value {
        json!({
            "projectId": id, "path": format!("/code/{id}"), "cloudBox": cloud_box,
            "worktreeParentProjectId": parent,
        })
    }

    #[test]
    fn one_list_of_snapshots_says_how_many_rows_every_project_has() {
        let snapshots = json!({ "snapshots": [
            snapshot("new", "example.com/shop"),
            snapshot("old", "example.com/shop"),
            snapshot("notes", "/code/notes"),
            snapshot("notes-old", "/code/notes"),
        ] });
        let projects = [
            project("shop", None, json!({ "snapshotId": "new" })),
            project(
                "shop-worktree",
                Some("shop"),
                json!({ "remember": "cloud" }),
            ),
            project("notes", None, json!({ "snapshotId": "notes" })),
            project("notes-worktree", Some("notes"), Value::Null),
            project("blog", None, json!({ "snapshotId": "deleted" })),
            project("app", None, json!({ "size": "large" })),
        ];
        let counts = |services_on: &[&str]| {
            let on: Vec<String> = services_on.iter().map(|id| id.to_string()).collect();
            shape_of(&snapshots, &projects, &on).expect("the snapshots were read")
        };
        let known = |rows: &[(&str, usize)]| -> Vec<(String, usize)> {
            let key = |project: &str| match project {
                "" => ASKED.to_string(),
                project => rows_key(project),
            };
            (rows.iter().map(|(project, rows)| (key(project), *rows))).collect()
        };
        let with_service = [("shop", 4), ("shop-worktree", 4), ("notes", 4), ("", 3)];
        assert_eq!(counts(&["instabox"]), known(&with_service));
        // Without a service the others have one row, but not the one with a size of its own.
        let [shop, worktree, notes, _] = with_service;
        let without_service = [shop, worktree, notes, ("app", 3), ("", 4)];
        assert_eq!(counts(&["agentbox"]), known(&without_service));

        assert_eq!(shape_of(&Value::Null, &projects, &[]), None);
        let nothing = shape_of(&json!({ "snapshots": [] }), &[], &[]);
        assert_eq!(nothing, Some(known(&[("", 0)])));
    }
}
