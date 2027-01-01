//! The rows that say what changed: "Switched from Claude to Codex", "Moved from laptop to studio".

use crate::session_chat::{
    SessionChatBlock, SessionChatMessage, SessionChatRole, SessionChatSource,
};

/// Every divider's id starts like a fork's (`FORK_BOUNDARY_MESSAGE_ID_PREFIX`), so chats that know
/// no better (phones back to 11.2.1) draw it as the line they already have. What follows names the
/// icon: `fork-boundary:switched:<agent logo>:<id>`, `fork-boundary:moved::<id>` (a computer),
/// `fork-boundary:moved:folder:<id>` (a project) or `fork-boundary:moved:terminal:<id>` (a chat that
/// left the terminal, acp/leave_terminal.rs).
/// SEE-ALSO: packages/gx-chat-core/src/transcript/system_cards.rs (reads it).
const SWITCHED: &str = "fork-boundary:switched:";
const MOVED: &str = "fork-boundary:moved:";
const MOVED_TO_CHAT: &str = "fork-boundary:moved:terminal:";

pub(crate) fn is_joined_divider(id: &str) -> bool {
    id.starts_with(SWITCHED) || id.starts_with(MOVED)
}

/// The line of another agent, not of another place.
pub(crate) fn is_switch(id: &str) -> bool {
    id.starts_with(SWITCHED)
}

/// The line of another project.
pub(super) fn is_folder_move(id: &str) -> bool {
    id.strip_prefix(MOVED)
        .is_some_and(|rest| rest.starts_with("folder:"))
}

pub(crate) fn switched(
    from: &str,
    to: &str,
    icon: &str,
    back: bool,
    because: Option<&str>,
    at: i64,
) -> SessionChatMessage {
    let text = if let Some(because) = because {
        because.to_string()
    } else if back {
        format!("Switched back to {to}")
    } else {
        format!("Switched from {from} to {to}")
    };
    row(format!("{SWITCHED}{icon}:{}", id()), text, at)
}

pub(crate) fn moved(from: &str, to: &str, folder: bool, at: i64) -> SessionChatMessage {
    let icon = if folder { "folder" } else { "" };
    row(
        format!("{MOVED}{icon}:{}", id()),
        format!("Moved from {from} to {to}"),
        at,
    )
}

/// The line where a Terminal-based chat became Native. One short sentence: no client wraps these
/// lines.
pub(crate) fn moved_to_chat(id: &str, at: i64) -> SessionChatMessage {
    SessionChatMessage {
        // A row of the command archive has no place in the transcript file.
        byte_offset: None,
        ..row(
            format!("{MOVED_TO_CHAT}{id}"),
            "Moved from the terminal to Ghostex's chat".to_string(),
            at,
        )
    }
}

pub(crate) fn is_moved_to_chat(id: &str) -> bool {
    id.starts_with(MOVED_TO_CHAT)
}

fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn row(id: String, text: String, at: i64) -> SessionChatMessage {
    SessionChatMessage {
        id,
        role: SessionChatRole::System,
        blocks: vec![SessionChatBlock::Text { text }],
        timestamp: Some(at),
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: Some(0),
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    }
}
