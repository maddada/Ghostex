use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::paths::GxserverPaths;

/// Whether a project is one the user works in: none of Ghostex's own, and no worktree.
pub fn is_users(project: &Value) -> bool {
    project["visibility"].as_str() != Some("hidden")
        && project["worktree"].is_null()
        && !crate::flow_lanes::is_homeless(project)
}

/// Where projects go on this computer: the folder Settings names, else the one that most of
/// `projects` are in (then `true`).
pub fn projects_folder(paths: &GxserverPaths, projects: &[Value]) -> (String, bool) {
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
