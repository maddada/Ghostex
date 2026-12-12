//! The folders of files a chat's tool calls named (read, wrote, edited), most recent first, sent
//! with a relative file link's open so the host can look for the file beside them.
//!
//! CDXC:SessionChat 2026-12-12 WHY:
//! GitHub #1583: an agent working in a subfolder writes links relative to it (`d/review.md`) while
//! the session's folder is the project. The tool calls name the files with absolute paths, so the
//! folder the agent was working in is known here; the search itself is
//! `resolve_relative_chat_link_near` in packages/paths/src/chat_link.rs, which the desktop and
//! gxserver share.
//! SEE-ALSO: apps/desktop/src/app/session_chat_context_menu.rs (`resolve_session_chat_file`).

use std::path::Path;

use crate::state::ChatState;
use crate::wire::{ChatBlock, ChatMessage};

/// The most folders one open carries.
pub const TOUCHED_FOLDERS_MAX: usize = 24;

/// The folders of the absolute file paths the chat's tool calls named, newest call first, without
/// repeats. Only the rows the chat holds count: a collapsed turn's calls not yet read back are
/// left out (the host's unique match in the project still finds those files).
pub fn touched_folders(state: &ChatState) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    let opened = state
        .transcript_view
        .deferred
        .values()
        .flat_map(|rows| rows.iter().rev());
    let live = state.messages.list.iter().rev();
    for message in live.chain(opened) {
        collect(message, &mut folders);
        if folders.len() >= TOUCHED_FOLDERS_MAX {
            break;
        }
    }
    folders.truncate(TOUCHED_FOLDERS_MAX);
    folders
}

/// [`touched_folders`] for a link that names a relative path (`d/review.md`), nothing for an
/// absolute or home path, which never needs them.
pub fn near_folders_for(state: &ChatState, path: &str) -> Vec<String> {
    let bytes = path.as_bytes();
    let absolute = path.starts_with(['/', '\\', '~'])
        || (bytes.len() > 1 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':');
    if absolute || path.starts_with("...") || path.starts_with('\u{2026}') {
        return Vec::new();
    }
    touched_folders(state)
}

fn collect(message: &ChatMessage, folders: &mut Vec<String>) {
    for block in message.blocks.iter().rev() {
        let ChatBlock::ToolCall { input, .. } = block else {
            continue;
        };
        let Some(path) = crate::transcript::tool_summary::tool_file_path(input) else {
            continue;
        };
        // Windows drive paths count as absolute on every computer the core runs on.
        let bytes = path.as_bytes();
        let drive = bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        if !path.starts_with('/') && !drive {
            continue;
        }
        let Some(folder) = Path::new(path)
            .parent()
            .map(|folder| folder.to_string_lossy().into_owned())
            .filter(|folder| !folder.is_empty())
        else {
            continue;
        };
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
}
