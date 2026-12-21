//! Autopilot's answer to a card that asks to open a folder rather than run a command: OpenCode's
//! "External Directory" (`external_directory`), which it raises before any tool (a read, a
//! search, a write, a shell's working folder) reaches outside the project.
//!
//! CDXC:Autopilot 2026-12-11 WHY: Such a card's text is a folder pattern (`C:/notes/*`), never a
//! command line, so it was read as one and declined as "the program it runs is a variable"
//! (GitHub #1560): 34 declines in 36 hours for plain reads, each told to the agent as the user's
//! no. It is judged by where the folder is instead. A folder inside the project is a safe step.
//! The card does not say whether the agent will only read there or also change files (OpenCode
//! asks the edit permission separately only where the session's rules ask it), so a folder
//! outside the project counts as the "changes outside the project" hard limit: approved when the
//! user allows that limit, otherwise left for the user, never declined as an unreadable command.
//! A folder that holds protected places (an agent's settings, shell startup files, keys) is
//! always left for the user, as a change there is.

use super::autopilot_hard_limits::{Limit, Limits};
use super::autopilot_write_reach::{reach, Reach};

/// The tools (lowercased) whose card text names folders the agent asks to open: OpenCode's
/// Native card (acp/driver_opencode/approvals.rs `opencode_permission_tool_name`) and its
/// terminal card, which carries the action as OpenCode names it
/// (session_chat_opencode/prompts.rs).
const FOLDER_TOOLS: [&str; 2] = ["external directory", "external_directory"];

/// Whether `tool` (lowercased) asks to open folders rather than run a command.
pub(super) fn opens_folder(tool: &str) -> bool {
    FOLDER_TOOLS.contains(&tool)
}

/// How a folder-access card reads against the user's rules.
pub(super) enum FolderAccess {
    /// Every folder is inside the project.
    Inside,
    /// A folder outside the project, so the outside-the-project limit.
    Outside(Limits),
    /// What Autopilot leaves for the user, with this note.
    Left(&'static str),
}

/// The folders `text` names, one per line, judged by where each is.
pub(super) fn judge(text: &str, project_path: Option<&str>) -> FolderAccess {
    let mut folders = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();
    if folders.peek().is_none() {
        return FolderAccess::Left(
            "Autopilot couldn't tell which folder it opens, so it waits for you.",
        );
    }
    let mut outside = false;
    for pattern in folders {
        // OpenCode names a folder with everything in it (`dir/*`); the folder itself is judged.
        let folder = pattern.trim_end_matches('*').trim_end_matches(['/', '\\']);
        // A pattern that is not one folder (`*`, `dir/*/x`, `a?b`) may match anywhere.
        if folder.is_empty() || folder.contains(['*', '?', '[']) {
            return FolderAccess::Left(
                "Autopilot couldn't tell which folder it opens, so it waits for you.",
            );
        }
        match reach(folder, project_path) {
            Reach::Inside => {}
            Reach::Outside => outside = true,
            Reach::Protected => {
                return FolderAccess::Left(
                    "It asked to open a folder that holds settings or keys, which Autopilot leaves to you.",
                )
            }
        }
    }
    if outside {
        FolderAccess::Outside(Limits::only(Limit::WriteOutside))
    } else {
        FolderAccess::Inside
    }
}

/// The note for a folder outside the project when the user has not allowed changes there.
pub(super) const OUTSIDE_NOTE: &str = "It asked to open a folder outside the project, where it may also change files, so it waits for you.";
