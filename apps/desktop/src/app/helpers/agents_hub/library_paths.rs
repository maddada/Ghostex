//! The paths the Agents Hub's Open folder and Open in built-in editor buttons hand the app.
use std::path::{Path, PathBuf};

use crate::app::helpers::agents_hub::open_targets::*;
use crate::app::helpers::manage_docs_chat_files::*;
use crate::app::model::project_editor_placeholders::*;
use crate::prelude::*;

/// CDXC:AgentLauncher 2026-12-21 WHY:
/// The library's paths come from gxserver's answer about this computer's agent files (server/src/agents_hub/), drawn by the native Hub; no web page can name one. The old catalog check (proving a path against the desktop's own catalog builder, CDXC:AgentLauncher 2026-06-24) guarded paths a React page sent and would now disagree with gxserver's list, so the opener checks only that the path is absolute and exists, and opens a file's folder rather than the file, so nothing is ever run.
fn gpui_agents_hub_existing_path(path: &str) -> Result<PathBuf, String> {
    let normalized = path.trim();
    if normalized.is_empty() || !Path::new(normalized).is_absolute() {
        return Err("This file isn't on this computer.".to_string());
    }
    canonicalize_simplified(Path::new(normalized))
        .map_err(|_| "This file isn't on this computer any more.".to_string())
}

/// Opens a library file's folder, or a library folder, in the OS file manager.
pub(crate) fn gpui_agents_hub_library_open_folder(path: String) -> Result<(), String> {
    let resolved = gpui_agents_hub_existing_path(&path)?;
    if resolved.is_dir() {
        return gpui_open_path(&resolved);
    }
    let parent = resolved
        .parent()
        .ok_or_else(|| "This file has no folder to open.".to_string())?;
    gpui_open_path(parent)
}

/// A library file opened in the Code view, rooted at the file's folder.
pub(crate) fn gpui_agents_hub_library_source_target(
    file_path: String,
) -> Result<PendingSourceFileOpen, String> {
    let resolved = gpui_agents_hub_existing_path(&file_path)?;
    if !resolved.is_file() {
        return Err("Only files open in the editor.".to_string());
    }
    let project_path = resolved
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "This file has no folder to open.".to_string())?;
    Ok(PendingSourceFileOpen {
        column: None,
        file_path: resolved,
        line: None,
        origin: PendingSourceFileOpenOrigin::AgentsHub,
        project_path,
        remote_target: None,
        remote_working_directory: None,
    })
}
