//! Session chat frames, messages, and the `readSessionChat` result.
//!
//! The most error-prone part of the chat contract is what an absent key means, and it differs per
//! key and per frame type. [`ChatSideState`] documents each one. These types only carry the wire
//! facts (absent, `null`, value); folding them into a view is the store's job.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tri::Tri;

/// Routing and ordering keys shared by all four chat frame types.
///
/// `epoch` and `seq` live in memory per follower. Each follower generation takes a new epoch that is
/// higher than every epoch gxserver handed out before it, a restarted gxserver included (its
/// `server_id` stays the same), and `seq` starts again inside it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatFrameBase {
    pub project_id: String,
    pub session_id: String,
    /// Follower generation: rises with every new generation and across gxserver restarts.
    pub epoch: i64,
    /// Frame counter inside the epoch; the first frame is 1.
    pub seq: i64,
    pub protocol_version: u64,
    pub server_id: String,
}

open_string_enum! {
    ChatRole {
        User => "user",
        Assistant => "assistant",
        Reasoning => "reasoning",
        Tool => "tool",
        System => "system",
    }
}

open_string_enum! {
    ChatSource {
        Transcript => "transcript",
        Hook => "hook",
        Client => "client",
    }
}

open_string_enum! {
    ChatStatus {
        Loading => "loading",
        Ready => "ready",
        Working => "working",
        Empty => "empty",
        Starting => "starting",
        Error => "error",
        Unsupported => "unsupported",
    }
}

open_string_enum! {
    TurnLifecycleState {
        Working => "working",
        Completed => "completed",
        Interrupted => "interrupted",
    }
}

/// One content block of a message, tagged by `type`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ChatBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "tool-call")]
    ToolCall {
        name: String,
        /// Any JSON; bounded to 64 KiB of characters by the server.
        #[serde(default)]
        input: Value,
        /// The agent's id for this call, which its result names (Claude, Codex); absent for agents
        /// that record none.
        #[serde(rename = "callId", default, skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
    },
    #[serde(rename = "tool-result")]
    ToolResult {
        output: String,
        #[serde(rename = "isError", default, skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
        /// The id of the call this answers, when the agent records one.
        #[serde(rename = "callId", default, skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
        /// The file edit this result made, as the agent recorded it; absent for every other tool.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patch: Option<ToolPatch>,
    },
    #[serde(rename = "image-ref")]
    ImageRef {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
    },
    /// A sound an agent's tool made or returned (server/src/session_chat_sounds.rs). A Ghostex or
    /// phone from before 15.0.0 drops the block and still shows the tool's own row.
    #[serde(rename = "sound-ref")]
    SoundRef {
        /// Where it is on the session's computer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// The name it is shown under.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// How long it plays, when that was cheap to read.
        #[serde(rename = "lengthMs", default, skip_serializing_if = "Option::is_none")]
        length_ms: Option<u64>,
        /// `coming` while the computer still saves it, `ended` when it no longer can.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
        /// Why there is no sound, in the tool's own words (may be empty); absent for a sound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failure: Option<String>,
    },
    /// A block type this client does not know. Its content is dropped.
    #[serde(other, rename = "unknown")]
    Unknown,
}

/// What a file edit changed, as the agent wrote it in its transcript (Claude's `structuredPatch`).
///
/// The tool call only holds the text it replaced, so this is the one place the file's own line
/// numbers and surrounding lines come from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolPatch {
    /// The edit created the file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub created: bool,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub hunks: Vec<PatchHunk>,
}

/// One unified-diff hunk: its first line in the old and new file and its lines, each prefixed
/// with `' '`, `'-'` or `'+'`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchHunk {
    #[serde(default)]
    pub old_start: u32,
    #[serde(default)]
    pub new_start: u32,
    /// The nearest line above the hunk that starts a declaration, the way `git diff` heads a hunk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncQuestion {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
}

/// Stands in for the collapsed rows of an older completed turn. Snapshot and replaced frames
/// reduce each such turn to its user prompt row plus this key; expanding it is a `readSessionChat`
/// call with `historyMode: "detail"` and this `before_offset`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeferredWork {
    pub before_offset: u64,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub start_id: String,
    #[serde(default)]
    pub end_id: Option<String>,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default, deserialize_with = "crate::de::lenient_u64")]
    pub message_count: u64,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub file_paths: Vec<String>,
    /// The picture files the held-back rows opened from disk, which the turn's fold shows as
    /// thumbnails before it is opened (gx-chat-core `transcript/read_images.rs`).
    #[serde(
        default,
        deserialize_with = "crate::de::null_as_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub image_paths: Vec<String>,
    /// How many tool calls the turn's rows hold, the held-back ones and those in view alike, so a
    /// Quiet View line counts them before the turn is read (gx-chat-core
    /// `transcript/quiet_view.rs`). Absent from a gxserver older than it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_count: Option<u64>,
}

/// One transcript row: the server's `SessionChatMessage` plus the client-only `deferredWork`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: ChatRole,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub blocks: Vec<ChatBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub async_questions: Option<Vec<AsyncQuestion>>,
    /// Epoch ms. Always on the wire, `null` when unknown. Order rows by `(timestamp, byte_offset)`,
    /// never by id.
    #[serde(default)]
    pub timestamp: Option<i64>,
    pub source: ChatSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// Line offset in the transcript file; the tie-breaker for equal timestamps.
    #[serde(
        default,
        deserialize_with = "crate::de::lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub byte_offset: Option<u64>,
    /// A prompt sitting in the agent's own queue, not handed to the model yet. Omitted when false.
    #[serde(
        default,
        deserialize_with = "crate::de::null_as_default",
        skip_serializing_if = "is_false"
    )]
    pub queued: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred_work: Option<DeferredWork>,
    /// A client's presentation of an accepted send still waiting for the terminal.
    ///
    /// Never on the wire: only a client-sourced row carries it, and the renderer draws the row's
    /// "Queued" or "Failed" label from it. Not the agent CLI's own queue, which is `queued`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_delivery: Option<StartupDelivery>,
    /// The agent's own record that its API call failed, with the code it recorded
    /// (`server_error`, `rate_limit`, …). Omitted on every other row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_error: Option<String>,
    /// On a user row that has `@` mentions: the ones gxserver found on disk, in the spelling
    /// `bare_file_paths` gives them; only these become file pills
    /// (server/src/session_chat_mention_paths.rs). Absent on every other row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_paths: Option<Vec<String>>,
    /// On a row OMP wrote as a `custom_message`: its own type and, for the types the chat draws as
    /// cards or rows, the details OMP recorded with it (server/src/session_chat_decode_pi.rs). Also
    /// on the row of a model Claude changed by itself (gx-chat-core `transcript/model_change.rs`).
    /// Absent on every other row and from an older gxserver; the row's text is the same either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_message: Option<CustomMessage>,
    /// On a message the user wrote: its number in this chat (12 for M12), which gxserver hands
    /// out (server/src/chat_message_numbers.rs). Absent on every other row, on messages sent
    /// before message IDs existed, and from an older gxserver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_number: Option<u32>,
    /// The same message's ID as it is written from anywhere: `G9jt7.M12`, the session's id and
    /// the number. Present exactly when `message_number` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_ref: Option<String>,
    /// On a user row the chat shows: the messages `ghostex agents send --with-next` held for it,
    /// which went to the agent inside its `<ghostex-system>` block (gx-chat-core
    /// `session::appended_notes::held_notes`). Never on the wire: the chat core fills it as it
    /// takes the block out of the row, and draws "2 held notes went in with this message".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_notes: Option<Vec<String>>,
    /// On a user row whose words are ones Ghostex sends too: the user wrote them, so they show.
    /// Never on the wire: the chat core fills it as it takes gxserver's mark out of the row
    /// (gx-chat-core `transcript/ghostex_words.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_wrote: bool,
    /// Token counts an agent recorded on a compaction record (Claude's `compact_boundary`,
    /// Copilot's `session.compaction_complete`, Pi/OMP's `compaction`). Absent on every other row,
    /// when the agent recorded no counts, and from an older gxserver; ignored by older clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<CompactionInfo>,
}

/// Token counts recorded on an agent's compaction event, in raw tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_after: Option<u64>,
    /// How the agent's transcript says it started, when it does: Claude's `manual` or `auto`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// Why it happened when the user did not ask for it (server/src/chat_compactions.rs): `idle`,
    /// `coordinator`, `worker`, `beforeSending`, `quick`, `full`, `restart`, `limit`, `autopilot`,
    /// or `unknown` when nothing recorded it. Also on the `/compact` row that asked for it. Absent
    /// on the user's own and from an older gxserver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The settings key that turns this kind of compaction off, when one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting: Option<String>,
    /// Never on the wire: the chat core fills it with where that setting stands
    /// (gx-chat-core `transcript/compaction.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<CompactionSwitch>,
    /// Never on the wire either: the chat's agent, on a row it compacted by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// Where the setting behind an automatic compaction stands, for the row's menu and words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSwitch {
    pub on: bool,
    /// The user changed it from this row, which says so and offers Undo.
    #[serde(default)]
    pub changed: bool,
    /// The chat's running agent keeps the old choice until it is started again.
    #[serde(default)]
    pub later: bool,
    /// Why the change did not take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

/// An OMP custom message's type (`advisor`, `async-result`, `irc:incoming`, …) and its details.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomMessage {
    pub custom_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// Where an accepted send stands with the terminal, as the sending client sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupDelivery {
    pub prompt_id: String,
    /// `queued`, `sending` or `failed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    /// Why gxserver still holds it, in the user's words; set once the row has waited about a
    /// minute (server/src/session_chat_queue_runtime/wait_reason.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
    /// The name of the agent it waits for, once that agent is slow to start
    /// (server/src/session_chat_slow_start.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow_start: Option<String>,
}

/// A mode the session's agent cannot use, and how to turn it on
/// (server/src/session_chat_mode_availability.rs).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnavailableMode {
    pub value: String,
    pub why: String,
    /// Set when Ghostex can restart the agent in this mode once it is idle (Claude's Bypass,
    /// server/src/session_chat_mode_restart.rs). Absent from older computers, and wherever a
    /// restart can't bring the mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<ModeRestart>,
}

/// How a secret request (`ghostex secret request`) ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SecretLineOutcome {
    /// The user saved it.
    Saved,
    /// The user declined.
    Declined,
    /// The agent stopped waiting before the user answered.
    Withdrawn,
    /// Nobody answered in time.
    Expired,
    /// The answer the user saved earlier for this label was handed over again.
    Reused,
    /// An outcome a newer gxserver added; the chat draws no line for it.
    #[serde(other)]
    Unknown,
}

impl SecretLineOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Declined => "declined",
            Self::Withdrawn => "withdrawn",
            Self::Expired => "expired",
            Self::Reused => "reused",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "saved" => Self::Saved,
            "declined" => Self::Declined,
            "withdrawn" => Self::Withdrawn,
            "expired" => Self::Expired,
            "reused" => Self::Reused,
            _ => Self::Unknown,
        }
    }
}

/// The transcript line of a secret request that ended (server/src/secret_requests/lines.rs): its
/// label, the outcome and when, never the value, its file or the request's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretLine {
    pub id: String,
    pub label: String,
    pub outcome: SecretLineOutcome,
    pub at_ms: i64,
}

/// One thing a thread sent to its coordinator's Inbox (server/src/inbox_deliveries.rs), which the
/// chat draws as a card where it arrived (gx-chat-core `transcript/inbox_deliveries.rs`). A Live
/// page is not one: the chat has those from `resourceIndex`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InboxDelivery {
    /// `S12` for a status, `Q61` for a question, `approval:<key>:<when>` for an approval.
    pub id: String,
    /// The Inbox section it went to: `pings`, `blocked`, `review`, `finished` or `suggestions`.
    pub place: String,
    /// What it is: `question`, `task`, `approval`, `result`, `pullRequest`, `check` or `suggestion`.
    pub kind: String,
    pub title: String,
    /// The thread that sent it, by name, and its `<project>:<session>`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub thread: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub thread_ref: String,
    /// The Live page it links, whose own card stands for both.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub page_id: String,
    /// How it ended: `picked` (one of a question's own choices), `answered`, `approved`, `merged`, `seen`, `cleared` or `withdrawn`; empty
    /// while it waits.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub outcome: String,
    /// What the user picked or wrote.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub answer: String,
    pub at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled_at_ms: Option<i64>,
    /// The agent the thread runs on, by its icon or id: its logo once the thread is closed and no
    /// session list has it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// The pull request it is about, which a click opens.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
}

/// The Mode menu's "Claude in Chrome" switch of a Claude Code chat
/// (retired: a current gxserver always sends it not offered;
/// server/src/acp/claude_chrome.rs).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeChromeSwitch {
    /// False where the chat has no switch (not Claude Code, or a box that can't reach Chrome).
    #[serde(default)]
    pub offered: bool,
    /// Whether the chat runs with Chrome, or will once the waiting restart happens.
    #[serde(default)]
    pub on: bool,
    /// A restart that brings `on` waits for Claude to be idle.
    #[serde(default)]
    pub pending: bool,
    /// Why the last restart did not happen, in the user's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// While the waiting restart is held by background shells or monitors a restart would end:
    /// how many (0 when the count isn't known). A gxserver before 2026-12-07 never writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_tasks: Option<u32>,
}

/// The "restart in this mode when idle" switch beside an [`UnavailableMode`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeRestart {
    /// The user turned it on: the agent restarts in the mode as soon as it is idle.
    #[serde(default)]
    pub pending: bool,
    /// Why the last restart did not happen, in the user's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// As [`ClaudeChromeSwitch::background_tasks`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_tasks: Option<u32>,
}

/// A chat's connectors reload (server/src/connectors/reload/): `pending` while it waits for the
/// agent's current reply to end, which the chat shows as a card while the agent works.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorsReload {
    #[serde(default)]
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnLifecycle {
    pub state: TurnLifecycleState,
    pub turn_id: String,
    #[serde(default)]
    pub timestamp: Option<i64>,
}

/// State keys shared by snapshot, replaced, and state frames, and by the `readSessionChat` result.
///
/// What an absent key means:
///
/// | Key | Absent means |
/// | --- | --- |
/// | `prompt`, `terminalNotice`, `terminalActivity`, `agentFleet`, `agentTasks`, `agentGone` | CLEARED |
/// | `selectedOptions`, `draft`, `appCommands`, `returnedPrompt`, `coordinatorThreads`, `sideChats`, `agentMessageDeliveries`, `secretRequests`, `ownerAsks`, `needsYou`, `branchChange` | UNCHANGED |
/// | `queue` | the daemon has no queue support (present even when empty otherwise) |
/// | `screenProbed` | not probed yet (sticky once true) |
/// | `agentSessionId` | snapshot or replaced: cleared; state: unchanged |
/// | `accountSwitch`, `apiRetry`, `pendingModelSelection`, `asyncQuestionsSince`, `forkedAt` | a daemon without queue support; otherwise always written, `null` meaning none |
/// | `retiredAsyncQuestionIds`, `laterQuestionIds`, `removedQuestionIds` | a daemon without queue support; otherwise always written |
/// | `retiredPageIds` | UNCHANGED (a daemon before 2026-11-16 never writes it) |
/// | `starredPageIds` | UNCHANGED (a daemon before 2026-11-16 never writes it) |
/// | `laterQuestionUntil` | UNCHANGED (a daemon before 2026-11-16 never writes it) |
/// | `remindedQuestionIds` | UNCHANGED (a daemon before 2026-12-07 never writes it) |
/// | `resourceIndex` | UNCHANGED (a daemon before 2026-10-30 never writes it) |
/// | `agentRestartedAt` | UNCHANGED (a daemon before 2026-11-24 never writes it) |
/// | `secretLines` | UNCHANGED (a daemon before 2026-12-22 never writes it, so its chats keep the closed secret cards) |
/// | `inboxDeliveries` | UNCHANGED (a daemon before 2026-12-30 never writes it) |
/// | `quotePills` | UNCHANGED (a daemon before 2026-11-28 never writes it, so its chats start without) |
///
/// Payload shapes are kept loose (`Value`) until the native chat needs each one typed; every one
/// has a TypeScript interface in `packages/shared/session-chat.ts`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSideState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_options: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_notice: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_activity: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_fleet: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_tasks: Option<Value>,
    /// Claude's Workflow runs (`{ runs: [...] }`, `server/src/session_chat_claude_workflow_cards.rs`),
    /// one per Workflow call, for the chat's workflow cards. Cleared on omission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflows: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_probed: Option<bool>,
    /// The agent wrote its conversation and is gone from its terminal, with no notice saying so
    /// (server/src/session_chat_start_failure.rs `agent_left_conversation`). Written only when
    /// true; absent means it runs (CLEARED, like `terminalNotice`). Nothing draws it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_gone: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_version: Option<u64>,
    /// Monotonic per-session counter bumped on every Inbox/open-questions/work/needs-you/secret
    /// mutation on gxserver. Older frames with a strictly lower `inboxVersion` never overwrite
    /// newer Inbox state on clients. Optional and ignored by older phones (11.2.1+).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox_version: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<crate::shared::Shared<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_commands: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returned_prompt: Option<Value>,
    /// The new chat a safety check card just opened (`{ card, projectId, sessionId }`,
    /// server/src/model_switch_question/handover.rs), for a short while.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_chat: Option<Value>,
    /// A coordinator's threads (`{ threads: [...], doneCount }`), carried only for a coordinator
    /// session; the Threads panel above its composer. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinator_threads: Option<crate::shared::Shared<Value>>,
    /// In place of `coordinator_threads` on a state frame: what changed since the list this socket
    /// last carried (`{ base, ops: [{ path, value } | { path, remove: true }] }`, `base` the base
    /// list's `revision`). Sent only to a client that asked for it in its subscribe
    /// (`coordinatorThreadsPatch: true`); the chat core rebuilds the whole list before it applies
    /// the frame (gx-chat-core session/thread_patch.rs, server/src/server/chat_frame_dedupe.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinator_threads_patch: Option<Value>,
    /// This session's side chats (`[{ projectId, sessionId, title, working, lifecycleState,
    /// needsApproval?, needsAnswer?, unread? }]`, server/src/side_chats/panel.rs), carried once it
    /// has had one; the Side chats pill above its composer. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chats: Option<Value>,
    /// For a side chat, its main session (`{ sessionId, title }`); the "Side chat of" bar with
    /// Bring back and Delete. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat_of: Option<Value>,
    /// The secret requests an agent of this session made with `ghostex secret request`
    /// (`[{ id, label, reason, placeholder?, status, createdAtMs, expiresAtMs,
    /// acceptsReference, dismissible? }]`, server/src/secret_requests/; `dismissible` marks a
    /// saved card its reader may close), never a value; the private cards above
    /// its composer. gxserver writes it on every frame. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_requests: Option<Value>,
    /// Which waits this chat shows were snoozed, on any chat or in the Inbox (`{ card,
    /// "secret:<id>", "thread:<projectId>:<sessionId>" }`: when each is back in epoch ms, 0 for one
    /// brought back by hand; server/src/session_snoozed_waits.rs). It wins over the chat's own list
    /// of what is put off. Absent means unchanged, and on an older gxserver never known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_waits: Option<Value>,
    /// What agents ask gxserver for that only the user may allow (`[{ id, createdAtMs, title,
    /// detail, threads, answers, request }]`, server/src/owner_asks/); blocked rows on top of the
    /// Inbox. gxserver writes it on every frame. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_asks: Option<Value>,
    /// Owner can save a private file without an agent prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_attach_secret: Option<bool>,
    /// The to-dos for the user this session's agent added with `ghostex needs-you add`
    /// (`{ items: [{ tag, title, detail, command, answers, askedAt }] }`,
    /// server/src/session_needs_you/); rows of the dock above its composer. gxserver writes it on
    /// every frame since 2026-11-16. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_you: Option<Value>,
    /// The branch this chat last ran on when its folder is on another one now (`{ lastBranch,
    /// currentBranch }`, neither for no card, server/src/session_branch_change.rs); the Branch
    /// changed card above its composer. gxserver writes it on every frame since 2026-11-28. Since
    /// 2026-11-30 it also carries `folderBranch`, the branch the chat's folder is on now (`null`
    /// off a branch), which the chat's branch chip shows. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_change: Option<Value>,
    /// This session's own work items while the Work items extension is on (`{ enabled, work?,
    /// topic? }`, server/src/coordinators/session_work.rs): the Work panel, its dock rows and the
    /// header's Work button for an ordinary session. `{ enabled: false }` for a coordinator, its
    /// threads and any session while the extension is off. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_work: Option<Value>,
    /// For a coordinator's thread, the approvals its coordinator's chat answered for it in the
    /// last 12 hours (`[{ at, label, from, question }]`, server/src/coordinators/relay.rs), drawn
    /// where its card was. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relayed_answers: Option<Value>,
    /// Autopilot for this chat (`{ on, covered }`, server/src/autopilot/mod.rs): on for
    /// everything, and whether it covers this session. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopilot: Option<Value>,
    /// Ghostex Collab for this chat (`{ shared: false }` or who watches, who types and the guest
    /// messages waiting; server/collab/src/shares.rs). Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collab: Option<Value>,
    /// How the messages this session's agent sent with `ghostex agents send` and left waiting
    /// ended, by `sendRequestId` (`{ "<id>": { state: "delivered" | "failed", failure? } }`;
    /// server/src/agent_message_deliveries.rs). Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_message_deliveries: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub account_switch: Tri<Value>,
    /// Ghostex's automatic retry after the agent's API call failed on a connection or server
    /// error (server/src/accounts/api_errors.rs), or `null` when none is running.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub api_retry: Tri<Value>,
    /// A switch to another account waiting for the agent's task to finish (`{ accountId,
    /// accountName, provider, requestedAt, failed?, failedAt? }`, `failed` once it could not
    /// happen; server/src/accounts/queued_switch.rs), or `null` when none waits. Absent means
    /// unchanged (a gxserver before 2026-12-12 never sends it).
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub account_switch_queued: Tri<Value>,
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub pending_model_selection: Tri<Value>,
    /// A new coordinator's first message, typed into its agent's input box and waiting for Start
    /// (`{ text, state, createdAt }`, `state` one of `waiting`, `typed`, `lifted` and `left`;
    /// server/src/session_chat_first_message.rs), or `null` when none waits. Absent means
    /// unchanged (an older gxserver never sends it).
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub first_message: Tri<Value>,
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub async_questions_since: Tri<i64>,
    /// When this session was forked from another, in epoch ms, or `null` when it is no fork: the
    /// questions its transcript carries from before then were asked in the parent.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub forked_at: Tri<i64>,
    /// When gxserver restarted this session's agent because its Native host died in the middle of
    /// a turn, in epoch ms, oldest first (server/src/session_chat_agent_restarts.rs): the chat
    /// marks the turn each one cut off. Absent means unchanged (an older gxserver never sends it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_restarted_at: Option<Vec<i64>>,
    /// How this chat's secret requests ended, oldest first, each drawn as one transcript line.
    /// Absent means unchanged; an older gxserver never sends it, and its chats keep the closed
    /// secret cards (`secretRequests`) instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_lines: Option<Vec<SecretLine>>,
    /// What the chat's threads sent to its Inbox, oldest first. Absent means unchanged; an older
    /// gxserver never sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox_deliveries: Option<Vec<InboxDelivery>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_async_question_ids: Option<Vec<String>>,
    /// The question forms and pages the user put off "For later" (form or page ids,
    /// server/src/session_chat_open_questions/): still answerable, but not counted as waiting.
    /// Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub later_question_ids: Option<Vec<String>>,
    /// The modes this session's agent cannot use, which its mode menu greys out with how to turn
    /// them on. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_modes: Option<Vec<UnavailableMode>>,
    /// The Mode menu's "Claude in Chrome" switch. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_chrome: Option<ClaudeChromeSwitch>,
    /// A connectors reload waiting for the agent's current reply to end
    /// (server/src/connectors/reload/). Absent means unchanged (an older gxserver never sends it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connectors_reload: Option<ConnectorsReload>,
    /// True while this session runs through a Non-CLI host (e.g. ACP), so the chat box's Mode
    /// button offers the four approval levels instead of the agent CLI's Shift+Tab modes.
    /// Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_cli_mode: Option<bool>,
    /// True when this gxserver turns quote pills (`ghostex-quote:` links, gx-chat-core
    /// `composer/quote_pills.rs`) into plain "> " quotes before the agent gets them, so the chat
    /// may put pills in the chat box. A gxserver before 2026-11-28 never writes it, and its chats
    /// keep plain quotes. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_pills: Option<bool>,
    /// True when this gxserver honours `paused: true` on `queueSessionChatPrompt` (so Stash can
    /// queue a message already paused even while the agent is idle) and keeps a queued row's
    /// pictures when `removeSessionChatQueuedPrompt` runs with `edit: true`. Older gxservers never
    /// write it. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_paused: Option<bool>,
    /// True while a Terminal -> Native switch is queued until the active reply finishes (`Q4771`).
    /// Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_to_native_queued: Option<bool>,
    /// What that queued switch waits on: `"reply"`, `"background"` (queued messages or background
    /// work) or `"answer"` (an approval or question). Absent or null means unknown (older
    /// gxserver, or none queued).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_to_native_wait: Option<String>,
    /// The question forms and pages the user removed without answering (form or page ids,
    /// server/src/session_chat_open_questions/): no longer counted as waiting. Absent means
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_question_ids: Option<Vec<String>>,
    /// The pages their agent retired with `ghostex page retire` (page ids,
    /// server/src/visual_pages/retire.rs): also in `removed_question_ids`, so older clients stop
    /// counting them; this list lets a card say Replaced. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_page_ids: Option<Vec<String>>,
    /// The pages the reader starred in this chat (page ids,
    /// server/src/session_chat_open_questions/starred_pages.rs `set_starred`): Resources' Starred filter and the
    /// star on their cards. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred_page_ids: Option<Vec<String>>,
    /// The pages that wait only to be looked at which the reader opened (page ids,
    /// server/src/session_chat_open_questions/opened_pages.rs `set_opened`): they keep their dock row but no
    /// longer count as unseen. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_page_ids: Option<Vec<String>>,
    /// The Inbox's pings the reader marked read (dock row keys,
    /// server/src/session_chat_open_questions/opened_pages.rs `set_pings_read`): they keep their row and lose
    /// only their unread look. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_ping_keys: Option<Vec<String>>,
    /// When each snoozed form or page comes back (epoch ms, by id; one put off For later with no
    /// end is not in it), server/src/session_chat_open_questions/for_later.rs `LATER_UNTIL_KEY`: the dock's
    /// Snoozed row. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub later_question_until: Option<std::collections::BTreeMap<String, i64>>,
    /// The forms and pages back in the Inbox because a snooze on them ended (ids,
    /// server/src/session_chat_open_questions/for_later.rs `REMINDED_KEY`): their rows are reminders, drawn
    /// with a clock. Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminded_question_ids: Option<Vec<String>>,
    /// The session's resource index (`ResourceEntry` records, gx-chat-core
    /// `questions/resource_index.rs`; server/src/session_chat_resources.rs): every question form,
    /// page and chart the whole conversation held, so the Resources list and count cover more than
    /// the loaded rows. A coordinator's also lists the pages its threads posted. Absent means
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_index: Option<crate::shared::Shared<Vec<Value>>>,
}

/// What a chat read says of the quiet lines (gx-chat-core `transcript/quiet_view.rs`): Expand the
/// last turn (`chatQuietViewExpandLast`), and for a phone from before 2026-12-30, whose core still
/// had a switch for them, that they are on (`coordinators`, `chats`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatQuietViewSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinators: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chats: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expand_last: Option<bool>,
}

/// One of a chat's view records as the session's computer keeps it: the value the user picked
/// (`None` follows the default) and when, in the picking device's milliseconds since the epoch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatViewField {
    #[serde(default)]
    pub value: Option<bool>,
    #[serde(default)]
    pub at: i64,
}

/// A chat's view pick, kept by the computer that owns the session so every device opens the chat
/// in the same view: one [`ChatViewField`] per view record the chat core keeps (`summary`,
/// `simple`, `verbose`, `quietView`; gx-chat-core `transcript/view_sync.rs`). The newest pick of
/// each record wins; gxserver keeps only those four records.
pub type ChatViewPick = std::collections::BTreeMap<String, ChatViewField>;

/// `sessionChatSnapshot` and `sessionChatReplaced`: an authoritative tail window.
///
/// A snapshot is the first frame of a follower generation and the answer to every subscribe by
/// any client, so expect unsolicited snapshots with a new epoch at any time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSnapshotFrame {
    #[serde(flatten)]
    pub base: ChatFrameBase,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub messages: Vec<ChatMessage>,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub has_more: bool,
    /// `true` marks `has_more` as exact; older daemons omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_more_exact: Option<bool>,
    /// Byte offset into the transcript file: the cursor for the next older page.
    #[serde(default, deserialize_with = "crate::de::lenient_u64")]
    pub before_offset: u64,
    pub status: ChatStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The three read-only draft-agent fields an ordinary daemon frame does NOT own.
    ///
    /// A host that synthesizes snapshots from reads (the mobile SSH host, and the retained-session
    /// store's own `snapshotEvent`) sets them as own properties deliberately, including a cleared
    /// one on promotion. Absent means the frame does not own them and the folded value stands;
    /// present means it does, and an explicit `null` clears the field. `controller.ts` tests
    /// exactly that with `'sessionAgentId' in event`; JSON has no `undefined`, so a host that
    /// crosses a JSON boundary spells "owned and cleared" as `null`. Every gxserver socket frame
    /// omits all three.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub session_agent_id: Tri<String>,
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub available_agents: Tri<Value>,
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub switchable_agents: Tri<Value>,
    /// [`ReadSessionChatResult::chat_agents`] on a snapshot a host made from a read; absent leaves
    /// what the core knows.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub chat_agents: Tri<Value>,
    /// Absent on a snapshot or replaced frame means cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<TurnLifecycle>,
    /// The chat's view pick as the session's computer keeps it ([`ChatViewPick`]). A host that
    /// synthesizes snapshots from reads (the phone) passes the read's along; every gxserver socket
    /// frame omits it, and absent means the frame does not speak for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_view: Option<ChatViewPick>,
    #[serde(flatten)]
    pub state: ChatSideState,
}

/// `sessionChatAppended`: new transcript rows only. Never carries queue, draft, prompt, or
/// screen state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAppendedFrame {
    #[serde(flatten)]
    pub base: ChatFrameBase,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub messages: Vec<ChatMessage>,
    /// Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<TurnLifecycle>,
    /// Omitted on the wire when empty.
    #[serde(
        default,
        deserialize_with = "crate::de::null_as_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub superseded_message_ids: Vec<String>,
}

/// `sessionChatState`: a state change without new rows.
///
/// `status` is not taken verbatim by a client: a state frame must not downgrade a loaded
/// transcript.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStateFrame {
    #[serde(flatten)]
    pub base: ChatFrameBase,
    pub status: ChatStatus,
    /// Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working: Option<bool>,
    /// Absent means unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<TurnLifecycle>,
    #[serde(flatten)]
    pub state: ChatSideState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatForkInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from_id: Option<String>,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub ancestor_ids: Vec<String>,
}

/// The chat look settings as the stored option ids (`chatMessageLayout`, `chatUserMessageStyle`,
/// `chatAgentWorkStyle`, `chatMessageSpacing`) and the Agent replies in a bubble switch, which the chat read and
/// the desktop host's chat settings carry. A field left out keeps what the chat core has; the core
/// reads an unknown id as Default (`gx-chat-core`'s `transcript/chat_look.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatLookSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_work: Option<String>,
    /// Status line in the chat, whose setting (`chatStatusInTranscript`) is gone since 2026-11-27:
    /// always sent as false, kept for the phones that still read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_in_transcript: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<String>,
    /// Agent replies in a bubble (`chatAgentReplyBubble`); an older computer leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_bubble: Option<bool>,
    /// Show who sent each message (`chatShowMessageSender`); an older computer leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_names: Option<bool>,
}

/// Result of `POST /api/readSessionChat`: a snapshot without the routing keys.
///
/// `(epoch, seq)` is `(0, 0)` when no follower exists, and can be older than the live stream: a
/// read must never roll a newer live tail back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadSessionChatResult {
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub messages: Vec<ChatMessage>,
    #[serde(default, deserialize_with = "crate::de::null_as_default")]
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_more_exact: Option<bool>,
    #[serde(default, deserialize_with = "crate::de::lenient_u64")]
    pub before_offset: u64,
    #[serde(default)]
    pub epoch: i64,
    #[serde(default)]
    pub seq: i64,
    pub status: ChatStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_agents: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switchable_agents: Option<Value>,
    /// The agents a chat with a conversation can go on with in the same chat, in the shape
    /// `available_agents` has; empty when this chat keeps its agent, absent from an older gxserver.
    /// Its own field because phones that predate it switch an `available_agents` chat as an empty
    /// draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_agents: Option<Value>,
    /// With `chat_agents`: only the agent can change, the chat can't go to another project or
    /// computer (a coordinator and its threads, a GBot's chat, Ghostex AI). Reads alone carry it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_stays: Option<bool>,
    /// Whether the session runs on its own login and offers no account; reads alone carry it,
    /// and `None` (an older daemon, or a frame) leaves what the core already knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uses_own_login: Option<bool>,
    /// Whether the Catch me up setting is on; reads alone carry it, and `None` (an older daemon,
    /// or a frame) leaves what the core already knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catch_up: Option<bool>,
    /// Whether the Session details panel built-in extension is on, the same way as `catch_up`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_details: Option<bool>,
    /// Whether the Send when you pick an answer setting is on, the same way as `catch_up`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_on_pick: Option<bool>,
    /// Whether the Branch changed card setting (`chatBranchChangedCard`) is on, the same way as
    /// `catch_up`; absent on older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_changed_card: Option<bool>,
    /// Whether form and page answers wait for an idle agent; absent on older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers_wait_for_idle: Option<bool>,
    /// Whether the Varied thinking words setting (`chatVariedWorkingWords`) is on, the same way as
    /// `catch_up`; off, the working strip says Thinking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub varied_working_words: Option<bool>,
    /// Whether an Inbox row's reply arrow goes straight to the chat box (`chatInboxReplyArrow` set to `chat`),
    /// the same way as `catch_up`; off, it opens the small reply form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox_reply_in_chat: Option<bool>,
    /// Whether an answer tapped in a chat goes into the chat box (`chatAnswerTap` set to `chat`), the
    /// same way as `catch_up`; off, it is sent. Absent, this gxserver can't queue a message already
    /// paused, so tapped answers are sent whatever the client's own setting says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_tap_in_chat: Option<bool>,
    /// Whether a plain model or effort pick applies to this chat only (`chatModelPickScope` set to
    /// `session`), the same way as `catch_up`; off or absent, a pick saves the agent's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_picks_session_only: Option<bool>,
    /// The icons of the agents turned on in Settings › Agents (an agent with no icon gives its
    /// id), the same way as `catch_up`; the model menu shows only their providers' tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_agent_icons: Option<Vec<String>>,
    /// The Handover heading color strength setting (0 to 100), the same way as `catch_up`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marked_heading_strength: Option<f64>,
    /// The Text strength setting (0 to 100), the same way as `catch_up`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_text_strength: Option<f64>,
    /// The five chat look settings, the same way as `catch_up`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_look: Option<ChatLookSettings>,
    /// The chat's view pick as the session's computer keeps it ([`ChatViewPick`]): on every read
    /// from a gxserver that keeps one, an empty map when nothing was picked. `None` is an older
    /// gxserver, which keeps no pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_view: Option<ChatViewPick>,
    /// The computer's three Quiet View settings, the same way as `catch_up`, so a host with no
    /// settings of its own (the phone) opens chats in the computer's Quiet View defaults. `None` is
    /// an older gxserver: the chat keeps the full view there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_view: Option<ChatQuietViewSettings>,
    /// The status line the computer's own chat (its desktop app) shows under the chat box: each
    /// agent's saved context details record, keyed by its store (`claudeContext`, `codexContext`,
    /// ...), as that app saved it; an agent the app never saved a record for pins nothing. Sent on
    /// every read from a computer whose desktop app keeps its chat storage there, so a host that
    /// follows the computer (the phone) draws the same line. `None` is an older gxserver, or a
    /// computer with no desktop app: the host keeps its own line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_line_pins: Option<std::collections::BTreeMap<String, Value>>,
    /// Whether pressing Enter on a long, cold chat offers to compact first (`offerCompactBeforeSending`),
    /// so clients without the settings file (web, phone) follow the computer's switch; absent on older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_compact_before_sending: Option<bool>,
    /// The size at which that offer starts (`compactBeforeSendingAbove`: `"auto"` or tokens), the
    /// same way; absent on older daemons, which reads as Automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_before_sending_above: Option<String>,
    /// The last pick on the compact-before-sending card (`compactBeforeSendingChoice`: `"compact-picked"`
    /// or `"send"`), app-wide on this computer, which the card's countdown runs; absent on older
    /// daemons and before the first pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_before_sending_choice: Option<String>,
    /// Which automatic compactions are on, by settings key (gx-chat-core
    /// `transcript::compaction::SWITCHES`), so a compaction's row can turn its own off; absent on
    /// older daemons, whose rows offer none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic_compactions: Option<std::collections::BTreeMap<String, bool>>,
    /// True when this computer's gxserver supports Terminal -> Native switching with mid-reply queueing (`Q4772`).
    /// Absent on older daemons, which hides the offer quietly on remote computers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_mode_switch_capable: Option<bool>,
    /// Whether Skip permissions still checks delete commands first on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletes_checked: Option<bool>,
    /// True when this computer's `agentSessionMode` already enables Native for this session's agent (`Q4770`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_default_for_agent: Option<bool>,
    /// True when the user dismissed the "Switch to Native" strip chip for this session's agent (`Q4770`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_switch_dismissed: Option<bool>,
    /// True when this session's agent opens in Chat by default on this computer (`Q4768`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_chat_first: Option<bool>,
    /// True when this session is a coordinator worker thread (`Q4772`: hides the strip chip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_coordinator_thread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_info: Option<ChatForkInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<TurnLifecycle>,
    #[serde(flatten)]
    pub state: ChatSideState,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod custom_message_tests {
    use super::*;

    fn row(extra: Value) -> Value {
        let mut row = serde_json::json!({
            "id": "c1",
            "role": "system",
            "source": "transcript",
            "timestamp": 1,
            "blocks": [{ "type": "text", "text": "<irc>\nhi\n</irc>" }],
        });
        row.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        row
    }

    #[test]
    fn an_omp_row_reads_its_type_and_details_and_writes_them_back() {
        let wire = row(serde_json::json!({
            "customMessage": { "customType": "irc:incoming", "details": { "from": "Scout", "message": "hi" } },
        }));
        let message: ChatMessage = serde_json::from_value(wire.clone()).unwrap();
        let custom = message.custom_message.as_ref().expect("the type");
        assert_eq!(custom.custom_type, "irc:incoming");
        assert_eq!(custom.details.as_ref().unwrap()["from"], "Scout");
        assert_eq!(serde_json::to_value(&message).unwrap(), wire);
    }

    #[test]
    fn a_row_from_an_older_gxserver_has_no_custom_message_and_writes_none() {
        let wire = row(serde_json::json!({}));
        let message: ChatMessage = serde_json::from_value(wire.clone()).unwrap();
        assert!(message.custom_message.is_none());
        assert_eq!(serde_json::to_value(&message).unwrap(), wire);
        let typed_only: ChatMessage = serde_json::from_value(row(serde_json::json!({
            "customMessage": { "customType": "launch-completion" },
        })))
        .unwrap();
        assert_eq!(
            typed_only.custom_message,
            Some(CustomMessage {
                custom_type: "launch-completion".into(),
                details: None,
            })
        );
    }
}
