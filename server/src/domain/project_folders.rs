//! A project's folders: its main folder (`path`) and its extra folders (`extraFolders`).
//!
//! CDXC:Projects 2026-12-15 DECISION:
//! User, on the "Projects with several folders" page (Q1584 to Q1586): a project keeps one main
//! folder and gains extra folders ("A. Main folder plus extra folders"), shown behind a folder
//! count chip on the project header that unfolds the folder rows ("A. Count chip, folders on
//! expand"), and "Build it". New chats start in the main folder; Claude and Codex get each extra
//! folder as `--add-dir`, Gemini as `--include-directories`, every other agent is told the paths
//! in its launch note. Changes and Files cover every folder; worktree chats use the main folder
//! only (user, 2026-12-15). The list is per computer, since paths differ between computers.
//! SEE-ALSO: server/src/agents/extra_folders.rs (agent flags), server/src/multi_repo/ (Changes),
//! server/src/project_file_search.rs (Files), packages/gx-core/src/sidebar_menu/project_folders.rs
//! (the Folders menu), apps/desktop/src/app/native_sidebar/project_folders.rs (chip and rows),
//! apps/mobile/app/src/components/sessions/ProjectFolders.tsx (the phone's).

use serde_json::{json, Map, Value};

use crate::domain::path::{normalize_existing_directory_path, normalize_path_for_comparison};
use crate::domain::{DomainResult, DomainStateError};

/// The project's extra folders as stored, in order.
pub(crate) fn extra_folders(project: &Value) -> Vec<String> {
    project
        .get("extraFolders")
        .and_then(Value::as_array)
        .map(|folders| {
            folders
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn main_folder(project: &Value) -> Option<String> {
    project
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

fn same_folder(left: &str, right: &str) -> bool {
    normalize_path_for_comparison(left) == normalize_path_for_comparison(right)
}

fn inside(child: &str, parent: &str) -> bool {
    let child = normalize_path_for_comparison(child);
    let parent = normalize_path_for_comparison(parent);
    std::path::Path::new(&child).starts_with(&parent) && child != parent
}

fn refuse_worktree(project: &Value) -> DomainResult<()> {
    if project
        .get("worktree")
        .is_some_and(|worktree| !worktree.is_null())
    {
        return Err(DomainStateError::bad_request(
            "This project is a worktree. Add folders to its main project instead.",
        ));
    }
    Ok(())
}

fn update(project_id: &str, path: Option<String>, extras: Vec<String>) -> Map<String, Value> {
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    if let Some(path) = path {
        update.insert("path".to_string(), json!(path));
    }
    update.insert("extraFolders".to_string(), json!(extras));
    update
}

/// The update that adds `path` to the project's extra folders.
pub(crate) fn add_folder_update(
    project_id: &str,
    project: &Value,
    path: Option<&Value>,
) -> DomainResult<Map<String, Value>> {
    refuse_worktree(project)?;
    let path = normalize_existing_directory_path(path, "path")?;
    let main = main_folder(project).ok_or_else(|| {
        DomainStateError::bad_request("This project has no folder to add folders to.")
    })?;
    if same_folder(&path, &main) {
        return Err(DomainStateError::bad_request(
            "That folder is already the project's main folder.",
        ));
    }
    if inside(&path, &main) {
        return Err(DomainStateError::bad_request(
            "That folder is already inside the project's main folder.",
        ));
    }
    let mut extras = extra_folders(project);
    if extras.iter().any(|extra| same_folder(extra, &path)) {
        return Err(DomainStateError::bad_request(
            "That folder is already in this project.",
        ));
    }
    extras.push(path);
    Ok(update(project_id, None, extras))
}

/// The update that takes `path` out of the project's extra folders. Nothing on disk changes.
pub(crate) fn remove_folder_update(
    project_id: &str,
    project: &Value,
    path: Option<&Value>,
) -> DomainResult<Map<String, Value>> {
    let path = read_path(path)?;
    let mut extras = extra_folders(project);
    let before = extras.len();
    extras.retain(|extra| !same_folder(extra, &path) && extra != &path);
    if extras.len() == before {
        return Err(DomainStateError::not_found(
            "That folder isn't one of this project's extra folders.",
        ));
    }
    Ok(update(project_id, None, extras))
}

/// The update that makes the extra folder `path` the main folder; the old main folder takes its
/// place among the extra folders.
pub(crate) fn set_main_folder_update(
    project_id: &str,
    project: &Value,
    path: Option<&Value>,
) -> DomainResult<Map<String, Value>> {
    refuse_worktree(project)?;
    let path = read_path(path)?;
    let main = main_folder(project)
        .ok_or_else(|| DomainStateError::bad_request("This project has no main folder."))?;
    let mut extras = extra_folders(project);
    let Some(index) = extras
        .iter()
        .position(|extra| extra == &path || same_folder(extra, &path))
    else {
        return Err(DomainStateError::not_found(
            "That folder isn't one of this project's extra folders.",
        ));
    };
    let new_main = std::mem::replace(&mut extras[index], main);
    if !std::path::Path::new(&new_main).is_dir() {
        return Err(DomainStateError::not_found(format!(
            "That folder is missing: {new_main}"
        )));
    }
    Ok(update(project_id, Some(new_main), extras))
}

fn read_path(path: Option<&Value>) -> DomainResult<String> {
    path.and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request("path must be a non-empty path."))
}
