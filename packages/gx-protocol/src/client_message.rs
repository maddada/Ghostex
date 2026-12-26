//! Messages a client sends on an `/api/events` socket.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stream position a client already holds for one conversation, sent on reconnect so gxserver can
/// answer `sessionChatResumed` plus only missed frames instead of a full snapshot (`chatResume`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStreamResume {
    pub server_id: String,
    pub epoch: i64,
    pub seq: i64,
}

/// Client to server socket message. The server ignores any `type` it does not know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ClientMessage {
    /// Answered by exactly one `presentationSnapshot` or `presentationSnapshotCurrent`, or by
    /// nothing when the daemon cannot build a snapshot: always pair it with a timeout.
    SubscribePresentation {
        /// Echoed back on the snapshot frame; not used for routing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
        /// The revision the client already applied. Omit on a first connect.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_revision: Option<i64>,
        /// `true` registers this socket as a renderer-command target, which obliges it to answer
        /// every `rendererCommand`. Send it only when ready to handle them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        renderer_commands: Option<bool>,
        /// `true` asks for each project icon once (`PresentationSnapshot::icons_by_ref`) instead
        /// of inside every project that has it. An older daemon ignores it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon_refs: Option<bool>,
    },
    /// No acknowledgement frame exists: the reply is the next `sessionChatSnapshot` (or
    /// `sessionChatResumed` plus missed frames when `resume` matches the current generation), and
    /// an unknown session gets no reply at all.
    SubscribeSessionChat {
        project_id: String,
        session_id: String,
        /// Clamped by the server to `0..=10000`, default 300. Raising it respawns the follower
        /// (new epoch); lowering it does nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Optional stream position for reconnect resume (`chatResume`). Older servers ignore this
        /// field and reply with a full snapshot; omit on first subscribe or explicit refresh.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume: Option<ChatStreamResume>,
        /// Asks gxserver to send compact `coordinatorThreadsPatch` diffs instead of resending the
        /// entire `coordinatorThreads` list on every state update (`chat_frame_dedupe.rs`). Older
        /// servers ignore this field and send the whole list.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coordinator_threads_patch: Option<bool>,
    },
    UnsubscribeSessionChat {
        project_id: String,
        session_id: String,
    },
    RendererCommandResult {
        command_id: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}
