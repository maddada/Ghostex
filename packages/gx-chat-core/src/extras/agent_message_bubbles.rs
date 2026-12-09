//! Whether this chat draws messages between agents as bubbles: only in a coordinator's worker
//! thread, which has no messages of the user's own, so its conversation is the coordinator's
//! messages and its own sends.
//!
//! CDXC:SessionChat 2026-12-09 DECISION:
//! User: "when i'm looking at a worker thread please always show the messages coming from other agents there like we show user messages in normal threads but with an icon indicating who sent each message ... also show the messages sent by this coordinator to other agents the same way but aligned right and have an icon". From the options page (docs/2026-12-09/agent-messages-in-chats/page.html) the user picked: a message from another agent is a bubble on the left tinted slightly with the theme's colour ("use the color of the theme to tint the message slightly"), the sender's icon and name inside its top line ("render those messages like we do for user messages"), a coordinator's icon the sidebar's crown; the chat's own sends are outlined bubbles on the right with the recipient's icon beside them; a long message shows five lines and Show more, which opens all of it, the thread rules included; thread reports keep their one-line card; the phone matches the desktop. Then the scope: "just for coordinator workers we need to expand these messages and reports expanded by default so we can see the convo since no user messages there. for regular threads and coordinator threads then we don't do expand them by default we keep same behavor as now exactly pls". So only a worker thread's chat (a session a coordinator started or linked, not itself a coordinator) gets the bubbles and opens its report cards by default; every other chat keeps the one-line cards of the 2026-10-12 DECISION in transcript/agent_message_card.rs exactly.
//! SEE-ALSO: apps/desktop/src/app/native_chat/agent_message_bubble.rs and apps/mobile/app/src/chat/native/transcript/AgentMessageBubble.tsx draw the bubbles; apps/desktop/src/app/gx_chat/session_directory.rs and apps/mobile/app/src/chat/rust/sessionDirectory.ts set `coordinatorWorker`; visual/agent-message-bubble.json holds the shared sizes.

use crate::event::KnownSession;

/// Whether the session `project_id`/`session_id` is a coordinator's worker thread, as the host's
/// session list knows it.
pub fn is_worker_thread(sessions: &[KnownSession], project_id: &str, session_id: &str) -> bool {
    !session_id.is_empty()
        && sessions.iter().any(|session| {
            session.coordinator_worker
                && session.session_id == session_id
                && (project_id.is_empty() || session.project_id == project_id)
        })
}
