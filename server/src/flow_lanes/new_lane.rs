//! A new lane's coordinator: the folder it works in, and what it is told on top of its guide until
//! its lane is a project's. What that comes to is gx-core's (`flow_lanes/open_project.rs`).

use std::path::{Path, PathBuf};

use ghostex_gx_core::flow_lanes::{made_lane_token, FlowSpaceRef};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;

use super::store::read_flow_document;

/// What says in a chat's `runtimeSettings` that New lane made it. It stays there, so the chat keeps
/// its folder and `ghostex lanes open` knows the lane before it has synced to this computer.
const NEW_LANE_KEY: &str = "newLane";

const CHAPTER: &str = include_str!("new_lane.md");

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct NewLane {
    /// The lane the chat opened.
    pub(crate) id: String,
    /// The Space it opened in.
    pub(crate) space: FlowSpaceRef,
    /// The main computer, which could not be reached, so the chat started on this one.
    pub(crate) instead_of: Option<String>,
}

/// The lane a chat opened, when New lane made it.
pub(crate) fn new_lane_of(session: &Value) -> Option<NewLane> {
    let lane = session.get("runtimeSettings")?.get(NEW_LANE_KEY)?;
    let lane: NewLane = serde_json::from_value(lane.clone()).ok()?;
    made_lane_token(&lane.id).is_some().then_some(lane)
}

fn lane_folders(paths: &GxserverPaths) -> PathBuf {
    paths.app_data_dir.join("lanes")
}

/// Whether `folder` is one of these, which no agent has to ask about.
pub(crate) fn is_lane_folder(folder: &Path) -> bool {
    let all = lane_folders(&crate::paths::get_gxserver_paths(None));
    let all = std::fs::canonicalize(&all).unwrap_or(all);
    folder.parent() == Some(&all)
}

/// The folder for a chat that New lane makes, there now; `None` for every other chat, and when it
/// can't be made.
///
/// CDXC:Islands 2026-12-24 DECISION:
/// User (Q106 "made"), asked where a new lane's coordinator works: in a folder Ghostex makes for the lane. It goes on working there and never moves into the project it finds; the lane is the project, and its threads start in it.
pub(crate) fn make_lane_folder(params: &Map<String, Value>) -> Option<PathBuf> {
    let lane = new_lane_of(&json!({ "runtimeSettings": params.get("runtimeSettings")? }))?;
    let folder = lane_folders(&crate::paths::get_gxserver_paths(None));
    let folder = folder.join(made_lane_token(&lane.id)?);
    match std::fs::create_dir_all(&folder) {
        Ok(()) => Some(folder),
        Err(error) => {
            eprintln!(
                "Ghostex started a new lane's chat without a folder of its own: could not make {}: {error}",
                folder.display()
            );
            None
        }
    }
}

/// Takes away the empty folders of lanes that came to nothing, with gxserver's start. One that a
/// chat still has stays: a chat without its folder can't start again.
pub(crate) fn drop_empty_lane_folders(paths: &GxserverPaths, db: &Connection) {
    let Ok(folders) = std::fs::read_dir(lane_folders(paths)) else {
        return;
    };
    for folder in folders.flatten().map(|entry| entry.path()) {
        let used = db
            .prepare_cached("SELECT 1 FROM sessions WHERE cwd = ?1 LIMIT 1")
            .and_then(|mut found| found.exists([folder.to_string_lossy()]))
            .unwrap_or(true);
        if !used {
            // Only ever an empty one.
            let _ = std::fs::remove_dir(&folder);
        }
    }
}

/// The chapter a new lane's coordinator reads after its guide, until its lane is a project's.
pub(crate) fn new_lane_chapter(
    db: &Connection,
    paths: &GxserverPaths,
    session: &Value,
) -> Option<String> {
    let lane = new_lane_of(session)?;
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    // As the lanes name it (gx-core `flow_chat_ref`).
    let chat = text("globalRef")?;
    let server_id = chat.split(':').next()?;
    let document = read_flow_document(db).ok()?;
    if !document.waits_for_project(chat, &lane.id) {
        return None;
    }
    let computer = crate::connected_computers::this_computer_name();
    let away = lane.instead_of.map(|main| {
        format!(" The user's main computer is {main}, which could not be reached, so you started here instead. Say that in your first reply, in a few words.")
    });
    let projects = DomainRepository::new(db, server_id).list_projects_without_session_history();
    let (projects, guessed) = projects_folder(paths, &projects.unwrap_or_default());
    let picked = match guessed {
        false => String::new(),
        true => " (no projects folder is set in Settings > Projects, so this is the one most of the projects are in; say so when you put something there)".to_string(),
    };
    Some(
        CHAPTER
            .replace("{computer}", &computer)
            .replace("{away}", away.as_deref().unwrap_or_default())
            .replace("{folder}", text("cwd").unwrap_or("your working folder"))
            .replace("{projects}", &projects)
            .replace("{guessed}", &picked),
    )
}

/// Whether a project is one the user works in: none of Ghostex's own, and no worktree.
pub(crate) fn is_users(project: &Value) -> bool {
    project["visibility"].as_str() != Some("hidden")
        && project["worktree"].is_null()
        && !super::space::is_homeless(project)
}

/// Where projects go on this computer: the folder Settings names, else the one that most of
/// `projects` are in (then `true`).
pub(crate) fn projects_folder(paths: &GxserverPaths, projects: &[Value]) -> (String, bool) {
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    let named = settings.as_ref().and_then(|settings| {
        let folder = settings.get("defaultProjectsFolder")?.as_str()?.trim();
        (!folder.is_empty()).then(|| folder.to_string())
    });
    if let Some(named) = named {
        let folder = crate::resume_lookup::expand_home(&named);
        return (folder.to_string_lossy().to_string(), false);
    }
    let mut parents: Vec<(PathBuf, usize)> = Vec::new();
    for project in projects.iter().filter(|project| is_users(project)) {
        let path = project["path"].as_str().map(PathBuf::from);
        let Some(parent) = path.as_deref().and_then(Path::parent) else {
            continue;
        };
        match parents.iter_mut().find(|(known, _)| known == parent) {
            Some((_, count)) => *count += 1,
            None => parents.push((parent.to_path_buf(), 1)),
        }
    }
    // The first of several with as many, in the order of the sidebar.
    let most = parents.iter().map(|(_, count)| *count).max();
    let found = parents.iter().find(|(_, count)| Some(*count) == most);
    let folder = found.map(|(folder, _)| folder.clone());
    // What Add Project suggests on a computer without projects.
    let folder = folder.unwrap_or_else(|| crate::resume_lookup::expand_home("~/dev"));
    (folder.to_string_lossy().to_string(), true)
}
