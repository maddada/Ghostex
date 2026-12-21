//! A project's extra folders (domain/project_folders.rs) handed to the agent it starts: the
//! agent runs in the main folder and may also read and write these.
//!
//! CDXC:Projects 2026-12-15 WHY: the folders are passed as they are, never copied or put in a
//! worktree (user, 2026-12-15: worktree chats use the main folder only). Each agent gets them
//! through its own flag (Claude, Codex and Copilot `--add-dir`, Gemini and Qwen
//! `--include-directories`); an agent without such a flag reaches them by their absolute paths.
//! A folder that is gone is left out, so a missing extra folder never stops a chat starting.

use serde_json::Value;

use super::helpers::quote_shell_arg;
use super::{default_agent_icon_to_id, default_agent_session_title_name};

/// The extra folders a chat of `project` gets, those that are there now, in order: the project's
/// own, or for a worktree its main project's (the worktree stands in for the main folder only).
pub(crate) fn launch_extra_folders(db: &rusqlite::Connection, project: &Value) -> Vec<String> {
    let parent = project
        .get("worktree")
        .and_then(|worktree| worktree.get("parentProjectId"))
        .and_then(Value::as_str);
    let folders = match parent {
        Some(parent_id) => db
            .query_row(
                "SELECT extraFoldersJson FROM projects WHERE projectId = ?1",
                [parent_id],
                |row| row.get::<_, String>(0),
            )
            .ok()
            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            .unwrap_or_default(),
        None => crate::domain::project_folders::extra_folders(project),
    };
    folders
        .into_iter()
        .filter(|folder| std::path::Path::new(folder).is_dir())
        .collect()
}

/// [`launch_extra_folders`] for a caller without the database at hand: it is opened only for a
/// worktree, whose folders are its main project's.
pub(crate) fn launch_extra_folders_opening_db(project: &Value) -> Vec<String> {
    if cfg!(test) {
        return Vec::new();
    }
    let is_worktree = project
        .get("worktree")
        .and_then(|worktree| worktree.get("parentProjectId"))
        .is_some();
    if !is_worktree {
        return crate::domain::project_folders::extra_folders(project)
            .into_iter()
            .filter(|folder| std::path::Path::new(folder).is_dir())
            .collect();
    }
    crate::storage::open_gxserver_database(&crate::paths::get_gxserver_paths(None))
        .map(|db| launch_extra_folders(&db, project))
        .unwrap_or_default()
}

/// `command` with each folder behind its agent's flag; folders the command already names stay
/// once.
pub(crate) fn with_extra_folders(
    agent_id: &str,
    icon: Option<&str>,
    command: &str,
    folders: &[String],
) -> String {
    if folders.is_empty() || command.trim().is_empty() {
        return command.to_string();
    }
    // Gemini and Qwen are not built-in agents, so they are known by their program's name.
    let program = command
        .split_whitespace()
        .next()
        .map(|program| program.trim_matches(['\'', '"']))
        .and_then(|program| std::path::Path::new(program).file_stem()?.to_str())
        .unwrap_or_default();
    let family = if default_agent_session_title_name(agent_id).is_some() {
        Some(agent_id)
    } else if let Some(family) = icon.and_then(default_agent_icon_to_id) {
        Some(family)
    } else {
        Some(program).filter(|program| matches!(*program, "gemini" | "qwen"))
    };
    let named = |folder: &str| {
        command.contains(&quote_shell_arg(folder))
            || command.split_whitespace().any(|t| t == folder)
    };
    match family {
        Some("claude" | "codex" | "copilot") => {
            let mut command = command.trim_end().to_string();
            // `--add-dir=<folder>`: Claude and Copilot read `--add-dir <folders...>` as a list up
            // to the next flag, so the spaced form would swallow a word put after it.
            for folder in folders.iter().filter(|folder| !named(folder)) {
                command.push_str(" --add-dir=");
                command.push_str(&quote_shell_arg(folder));
            }
            command
        }
        Some("gemini" | "qwen") if !command.contains("--include-directories") => {
            let list: Vec<&str> = folders
                .iter()
                .map(String::as_str)
                .filter(|folder| !named(folder))
                .collect();
            if list.is_empty() {
                return command.to_string();
            }
            format!(
                "{} --include-directories {}",
                command.trim_end(),
                quote_shell_arg(&list.join(","))
            )
        }
        _ => command.to_string(),
    }
}
