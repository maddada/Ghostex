//! What the chat shows before the transcript catches up: optimistic send echoes, slash-command
//! markers, and the lines read straight off the agent's terminal.
//!
//! Owned by family a. It is the half of the composed list that has no authoritative record yet,
//! and every entry here is retired by the transcript row that replaces it.

use crate::state::ChatRow;
use ghostex_gx_protocol::{ChatMessage, StartupDelivery};

/// The optimistic half of the transcript.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingState {
    /// Sends accepted locally but not yet visible in the transcript. Bounded by
    /// `SESSION_CHAT_PENDING_SEND_LIMIT`.
    pub sends: Vec<PendingSend>,
    /// Slash-command and keystroke markers ("Ran /compact", "Interrupted the agent"). Bounded by
    /// `SESSION_CHAT_COMMAND_MARKER_LIMIT`.
    pub markers: Vec<CommandMarker>,
    /// Each distinct transient line the agent painted over its own status row, kept until a
    /// transcript row carries the same text.
    pub terminal_status_messages: Vec<ChatRow>,
    /// The message the agent is painting right now, shown as the streaming bubble.
    pub terminal_stream: Option<TerminalStream>,
    /// The tool row read off the screen, and the hold that bridges the terminal's repaint gaps.
    pub terminal_tool: Option<ChatMessage>,
    /// When the hold expires, or `None` when no hold is armed.
    pub terminal_tool_hold_until_ms: Option<f64>,
    /// gxserver's `shell-command` activity: a `!` command still running, with the output the
    /// terminal shows so far. It feeds the running Shell card.
    pub terminal_shell: Option<serde_json::Value>,
    /// The counter behind a pending send's id. Monotonic, never reused, so the ids are
    /// deterministic and the core needs no random source.
    pub send_counter: u64,
    /// The bubbles of the answer that leaves its Undo right now, for the send it makes to take
    /// over (`session/sends.rs` `release_cards`). Empty between turns.
    pub leaving_cards: Vec<String>,
    /// The bubbles of messages a press outside the chat box sent, by their call's id
    /// (`session/sends.rs` `begin_press_message`).
    pub press_messages: std::collections::BTreeMap<u64, String>,
    /// Since when the agent has been idle with an accepted send still not in the transcript
    /// (`session/unrecorded.rs`).
    pub unrecorded_idle_since_ms: Option<i64>,
}

/// One accepted send with no transcript row yet.
///
/// The fields exist to match an echo with the authoritative turn that replaces it, which is what
/// makes the swap invisible.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingSend {
    pub id: String,
    /// The queue row this send became, once the receipt names one.
    pub queued_prompt_id: Option<String>,
    /// The queue row's delivery state, for a send reconstructed at startup from the queue.
    pub startup_delivery: Option<StartupDelivery>,
    pub text: String,
    pub image_paths: Vec<String>,
    pub sent_at_ms: i64,
    /// The last authoritative message id when the send was issued; `None` means none.
    pub after_message_id: Option<String>,
    pub after_message_timestamp: Option<i64>,
    /// One-based among identical sends sharing a boundary.
    pub matching_occurrence: Option<u32>,
    pub matching_after_timestamp: Option<i64>,
    /// The agent was already mid-response, so the prompt sits in the agent's own queue rather than
    /// starting a turn. The echo carries `queued` then, matching the server's own queued row.
    pub sent_while_working: bool,
    /// A `!` shell command for an agent that records one as a shell row: the echo draws as that
    /// row's tool card, still running, so the swap to the recorded card is invisible.
    pub shell_command: bool,
    /// When the queue was first seen without this send's row
    /// (`session/startup_sends.rs::settle_rows_gone_from_queue`).
    pub left_queue_at_ms: Option<i64>,
    /// The send has not left yet: it waits for pictures still on their way into the chat box, so
    /// no transcript row can be it (`crate::composer::attaching`).
    pub awaiting_attachments: bool,
    /// Set while this is an answer from a card that gxserver has not taken yet.
    pub card: Option<CardSend>,
}

/// How far an answer from a card is, whose bubble stands in the chat from the press on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardSend {
    /// It waits behind its Undo: no agent has it, so it is no turn that runs.
    Undoable,
    /// It is on its way. A queue row with its words is its own, also when the queue's broadcast
    /// gets here before the answer that names the row.
    OnItsWay,
}

/// A command Ghostex typed into the agent, shown as its own row until the transcript covers it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandMarker {
    pub id: String,
    pub command: String,
    pub sent_at_ms: i64,
    /// Row text override. A keystroke dispatch is not a slash command, so "Ran /x" would read
    /// wrong.
    pub label: Option<String>,
    /// Compaction records the transcript already held when the marker was created. A `/compact`
    /// marker retires once that COUNT grows, deliberately not on a timestamp: a remote session's
    /// transcript stamps come off the remote host's clock, and any skew would either retire the
    /// marker on sight or strand it forever.
    pub compaction_records_before: Option<usize>,
    /// Server identities already visible when the send began, independent of clock skew.
    pub local_command_ids_before: Vec<String>,
}

/// The line the agent is painting right now.
///
/// CDXC:AgentScreenDetection 2026-09-11 DECISION:
/// User: while the agent streams a long reply, show the text as it comes in from the terminal
/// (chunks every second are enough) and switch to the transcript's message the moment it is saved
/// to the JSONL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalStream {
    /// `detectedAt` of the run: stable for one message across probes.
    pub id: String,
    /// Epoch ms of `id`.
    pub started_at_ms: i64,
    /// The message as painted so far.
    pub text: String,
    /// Normalized first paragraph, the transcript match key.
    pub key: String,
    /// Still the newest thing on screen. Once false, the stream is held for the transcript to
    /// retire rather than dropped outright.
    pub live: bool,
}
