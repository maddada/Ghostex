use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io,
    path::Path,
    time::Duration,
};

#[cfg(unix)]
use std::os::unix::fs::{FileExt, MetadataExt};
#[cfg(windows)]
use std::os::windows::fs::{FileExt, MetadataExt};

pub use crate::session_chat_file_patch::{SessionChatPatchHunk, SessionChatToolPatch};
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/*
CDXC:SessionChat 2026-07-31:
Session Chat renders an agent terminal session as a normalized chat by tailing
the agent CLI's own JSONL transcript. This module is the Rust mirror of
`packages/shared/session-chat.ts` plus the upstream chat spec's decoders/readers/watch
engine: serde shapes must serialize to IDENTICAL JSON (kebab-case block tags,
camelCase fields, skip-none optionals), decoders never throw on unknown
records, and the reverse tail reader keeps the spec's exact limit/hasMore/
over-read-by-one semantics. The follower engine emits sessionChatSnapshot/
Appended/Replaced/State frames through a caller-provided broadcast closure;
epoch/seq live in `SessionChatStream` so `/api/readSessionChat` can report the
live stream position without touching the presentation revision sequencer.
*/

pub const SESSION_CHAT_INITIAL_LIMIT: usize = 300;
pub const SESSION_CHAT_MAX_LIMIT: usize = 10_000;

#[cfg(unix)]
pub(crate) fn read_exact_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    file.read_exact_at(buffer, offset)
}

#[cfg(windows)]
pub(crate) fn read_exact_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    let mut read = 0;
    while read < buffer.len() {
        let count = file.seek_read(&mut buffer[read..], offset + read as u64)?;
        if count == 0 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        read += count;
    }
    Ok(())
}

/*
CDXC:SessionChat 2026-08-24:
The largest transcript line the reader will parse. This was 2 MiB, which real
rollouts exceed routinely — one 106 MB Codex rollout on this machine holds 15
lines above 2 MiB (up to 8.4 MB), all giant `custom_tool_call_output` /
`function_call_output` records — and every one of those lines was dropped, so
the matching tool-call/tool-result rows silently vanished from the middle of the
chat. 16 MiB clears the observed ceiling with room to spare; the cost is
transient (one line is held while it is parsed, and tail reads stay chunked at
TAIL_CHUNK_BYTES). The cap now exists only to bound a pathological line, NOT to
bound what reaches a client — DISPLAY size is bounded per block at decode time,
see MAX_SESSION_CHAT_TOOL_PAYLOAD_CHARS.
*/
pub(crate) const MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const TAIL_CHUNK_BYTES: usize = 64 * 1024;
/// The first piece read from the end; each next one is twice as large, up to [`TAIL_CHUNK_BYTES`].
pub(crate) const FIRST_TAIL_CHUNK_BYTES: usize = 8 * 1024;
const APPEND_BATCH_MESSAGE_LIMIT: usize = 40;
const BOUNDARY_FINGERPRINT_BYTES: u64 = 64;
pub(crate) const RECONCILIATION_INTERVAL: Duration = Duration::from_millis(1_000);
pub(crate) const INITIAL_RESOLVE_POLL: Duration = Duration::from_millis(500);
pub(crate) const MAX_RESOLVE_POLL: Duration = Duration::from_millis(5_000);
/// How often a follower waiting for its transcript looks at the agent's statusline payload, one
/// file stat each: the payload is the first thing that names a new Claude chat's model and effort.
pub(crate) const STATUSLINE_WATCH_POLL: Duration = Duration::from_millis(100);
/// How long a subscribe waits for its one model/effort probe before emitting
/// the snapshot anyway, and how long a read waits for the same probe before
/// answering without the screen-derived fields. See
/// `CDXC:AgentScreenDetection` and `CDXC:AgentScreenDetection`.
pub(crate) const SEED_OPTION_DETECTION_DEADLINE: Duration = Duration::from_millis(500);
/// How long a read waits for that probe when the session has not reported its conversation yet:
/// its screen is all its chat can show (CDXC:SessionChat 2026-11-08 in session_chat_read.rs).
pub(crate) const STARTING_SESSION_DETECTION_DEADLINE: Duration = Duration::from_millis(3_000);
/// How long the steady-state model/effort/notice probe may take before the
/// reconcile pass abandons it. The probe runs on the blocking pool but is
/// awaited inline, so without a deadline a daemon that accepts the capture
/// connection and never answers wedges the whole follower.
pub(crate) const STEADY_OPTION_DETECTION_DEADLINE: Duration = Duration::from_millis(10_000);
/*
CDXC:AgentScreenDetection 2026-08-24:
How long a follower task may run without reaching a new reconcile iteration
before the sync path calls it wedged and respawns it. Every legitimate long
wait PARKS the heartbeat and is exempt, so this only has to clear the longest
inline await a healthy pass can contain (the 10s steady-state probe deadline,
plus the blocking drain / re-resolution / successor scan behind it).
*/
pub(crate) const SESSION_CHAT_FOLLOWER_WEDGE_DEADLINE: Duration = Duration::from_millis(45_000);
/// A working session whose transcript has been silent this long is tailing a
/// file the agent has moved on from; re-resolve the path.
pub(crate) const STALE_TRANSCRIPT_IDLE: Duration = Duration::from_millis(10_000);
pub(crate) const INTERRUPTED_STATUS_TEXT: &str = "Conversation interrupted";
/*
CDXC:SessionChat 2026-08-23:
Codex's compaction seam. Unlike Claude, Codex leaves every summarised turn in
the rollout, so a compaction changes nothing a transcript projection can see —
the conversation just silently stops carrying the older turns' context. Its TUI
draws the seam as an info row (`• Context compacted`), and chat draws the same
one from the `ContextCompaction` thread item behind it. The wording is Codex's
own so the two surfaces read alike; the client renders it as the completed-
action status row Claude's compaction already gets.
*/
pub(crate) const CONTEXT_COMPACTED_STATUS_TEXT: &str = "Context compacted";
/*
The upstream chat spec persists pasted clipboard images as `<host>-paste-*.png`
temp files whose absolute path Grok concatenates with the typed prompt. Ghostex
uses its own prefix; the surrounding match logic stays identical to the spec's
regex shape.
*/
pub(crate) const GROK_PASTED_IMAGE_TOKEN: &str = "ghostex-paste-";

// ---------------------------------------------------------------------------
// Schema (Rust mirror of packages/shared/session-chat.ts)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionChatRole {
    User,
    Assistant,
    Reasoning,
    Tool,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionChatSource {
    Transcript,
    Hook,
    Client,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SessionChatBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "tool-call")]
    ToolCall {
        name: String,
        #[serde(default)]
        input: Value,
        /// The agent's id for this call (Claude's `tool_use.id`, Codex's `call_id`), which its
        /// result names: parallel calls can finish out of order.
        #[serde(rename = "callId", skip_serializing_if = "Option::is_none", default)]
        call_id: Option<String>,
    },
    #[serde(rename = "tool-result")]
    ToolResult {
        output: String,
        #[serde(rename = "isError", skip_serializing_if = "Option::is_none", default)]
        is_error: Option<bool>,
        /// The id of the call this answers, when the agent records one.
        #[serde(rename = "callId", skip_serializing_if = "Option::is_none", default)]
        call_id: Option<String>,
        /// The file edit this result made, as the agent recorded it (`session_chat_file_patch.rs`).
        #[serde(skip_serializing_if = "Option::is_none", default)]
        patch: Option<SessionChatToolPatch>,
    },
    #[serde(rename = "image-ref")]
    ImageRef {
        #[serde(skip_serializing_if = "Option::is_none", default)]
        path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        alt: Option<String>,
    },
    /// A sound an agent's tool made or returned (session_chat_sounds.rs). A Ghostex or
    /// phone from before 15.0.0 drops the block and still shows the tool's own row.
    #[serde(rename = "sound-ref")]
    SoundRef {
        /// Where it is on the session's computer.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        path: Option<String>,
        /// The name it is shown under.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        name: Option<String>,
        /// How long it plays, when that was cheap to read.
        #[serde(rename = "lengthMs", skip_serializing_if = "Option::is_none", default)]
        length_ms: Option<u64>,
        /// `coming` while the computer still saves it, `ended` when it no longer can.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        state: Option<String>,
        /// Why there is no sound, in the tool's own words (may be empty); absent for a sound.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        failure: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionChatAsyncQuestion {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionChatMessage {
    pub id: String,
    pub role: SessionChatRole,
    pub blocks: Vec<SessionChatBlock>,
    #[serde(
        rename = "asyncQuestions",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub async_questions: Option<Vec<SessionChatAsyncQuestion>>,
    /// Epoch ms; serialized as `null` when absent (null sorts before any timestamp).
    pub timestamp: Option<i64>,
    pub source: SessionChatSource,
    #[serde(rename = "turnId", skip_serializing_if = "Option::is_none", default)]
    pub turn_id: Option<String>,
    /*
    CDXC:SessionChat 2026-08-01:
    Byte offset of the record's line in the transcript file. Stamped by the
    readers (the decoders are line-local and cannot know it), so it is stable
    across tail, incremental and pagination reads of the same file. Clients use
    it to break (timestamp) ties in file order instead of by random uuid, which
    reordered rows inside one turn and broke tool folding.
    */
    #[serde(
        rename = "byteOffset",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub byte_offset: Option<u64>,
    /*
    CDXC:SessionChat 2026-08-19:
    The row is a prompt sitting in the agent's own queue that has NOT been
    handed to the model yet (see `TranscriptQueueOp`). Clients label it; the
    server retracts it the moment the queue releases it, and the delivered row
    takes its place. Never set on client-sourced optimistic echoes — those
    render identically to real turns by design.
    */
    #[serde(default, skip_serializing_if = "is_not_queued")]
    pub queued: bool,
    /// The agent's own record that its API call failed (Claude's synthetic `isApiErrorMessage`
    /// row), with the error code it recorded (`server_error`, `rate_limit`, …). The chat draws a
    /// connection or server failure as an error card instead of prose; see
    /// `crate::api_error_retry`.
    #[serde(rename = "apiError", skip_serializing_if = "Option::is_none", default)]
    pub api_error: Option<String>,
    /// On a row OMP wrote as a `custom_message`: its own type and, for the types the chat draws as
    /// cards or rows, the details OMP recorded with it (`crate::session_chat_decode_pi`).
    #[serde(
        rename = "customMessage",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub custom_message: Option<SessionChatCustomMessage>,
    /// Token counts an agent recorded on a compaction record (Claude's `compact_boundary`,
    /// Copilot's `session.compaction_complete`, Pi/OMP's `compaction`). Absent when the agent
    /// recorded no counts; ignored by older clients.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub compaction: Option<SessionChatCompaction>,
}

/// Direct conversion from `SessionChatMessage` to `ghostex_gx_protocol::ChatMessage`, avoiding a
/// `serde_json::to_value` + `serde_json::from_value` round-trip in hot indexing and sweep paths.
pub(crate) fn to_chat_message(message: &SessionChatMessage) -> ghostex_gx_protocol::ChatMessage {
    use ghostex_gx_protocol::{
        AsyncQuestion, ChatBlock, ChatMessage, ChatRole, ChatSource, CompactionInfo, CustomMessage,
        PatchHunk, ToolPatch,
    };
    let role = match message.role {
        SessionChatRole::User => ChatRole::User,
        SessionChatRole::Assistant => ChatRole::Assistant,
        SessionChatRole::Reasoning => ChatRole::Reasoning,
        SessionChatRole::Tool => ChatRole::Tool,
        SessionChatRole::System => ChatRole::System,
    };
    let source = match message.source {
        SessionChatSource::Transcript => ChatSource::Transcript,
        SessionChatSource::Hook => ChatSource::Hook,
        SessionChatSource::Client => ChatSource::Client,
    };
    let blocks = message
        .blocks
        .iter()
        .map(|block| match block {
            SessionChatBlock::Text { text } => ChatBlock::Text { text: text.clone() },
            SessionChatBlock::ToolCall {
                name,
                input,
                call_id,
            } => ChatBlock::ToolCall {
                name: name.clone(),
                input: input.clone(),
                call_id: call_id.clone(),
            },
            SessionChatBlock::ToolResult {
                output,
                is_error,
                call_id,
                patch,
            } => ChatBlock::ToolResult {
                output: output.clone(),
                is_error: *is_error,
                call_id: call_id.clone(),
                patch: patch.as_ref().map(|p| ToolPatch {
                    created: p.created,
                    hunks: p
                        .hunks
                        .iter()
                        .map(|h| PatchHunk {
                            old_start: h.old_start,
                            new_start: h.new_start,
                            heading: h.heading.clone(),
                            lines: h.lines.clone(),
                        })
                        .collect(),
                }),
            },
            SessionChatBlock::ImageRef { path, url, alt } => ChatBlock::ImageRef {
                path: path.clone(),
                url: url.clone(),
                alt: alt.clone(),
            },
            SessionChatBlock::SoundRef {
                path,
                name,
                length_ms,
                state,
                failure,
            } => ChatBlock::SoundRef {
                path: path.clone(),
                name: name.clone(),
                length_ms: *length_ms,
                state: state.clone(),
                failure: failure.clone(),
            },
        })
        .collect();
    let async_questions = message.async_questions.as_ref().map(|items| {
        items
            .iter()
            .map(|q| AsyncQuestion {
                title: q.title.clone(),
                options: q.options.clone(),
            })
            .collect()
    });
    let custom_message = message.custom_message.as_ref().map(|custom| CustomMessage {
        custom_type: custom.custom_type.clone(),
        details: custom.details.clone(),
    });
    let compaction = message.compaction.as_ref().map(|info| CompactionInfo {
        tokens_before: info.tokens_before,
        tokens_after: info.tokens_after,
        trigger: info.trigger.clone(),
        ..CompactionInfo::default()
    });
    ChatMessage {
        id: message.id.clone(),
        role,
        blocks,
        async_questions,
        timestamp: message.timestamp,
        source,
        turn_id: message.turn_id.clone(),
        byte_offset: message.byte_offset,
        queued: message.queued,
        deferred_work: None,
        startup_delivery: None,
        api_error: message.api_error.clone(),
        mention_paths: None,
        custom_message,
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction,
    }
}

/// Token counts recorded on an agent's compaction event, in raw tokens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionChatCompaction {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tokens_before: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tokens_after: Option<u64>,
    /// How the transcript says it started (Claude's `manual` or `auto`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub trigger: Option<String>,
}

impl SessionChatCompaction {
    pub(crate) fn from_counts(
        tokens_before: Option<u64>,
        tokens_after: Option<u64>,
    ) -> Option<Self> {
        let tokens_before = tokens_before.filter(|&count| count > 0);
        let tokens_after = tokens_after.filter(|&count| count > 0);
        (tokens_before.is_some() || tokens_after.is_some()).then_some(Self {
            tokens_before,
            tokens_after,
            trigger: None,
        })
    }
}

/// An OMP custom message's type (`advisor`, `async-result`, `irc:incoming`, …) and its details.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionChatCustomMessage {
    #[serde(rename = "customType")]
    pub custom_type: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub details: Option<Value>,
}

fn is_not_queued(queued: &bool) -> bool {
    !queued
}

/// Tracks the newest transcript timestamp seen so a mid-turn `queued_command` row stamped with its
/// queue time never jumps above earlier rows, while letting Claude's manual `/compact` command row
/// keep its real send time ahead of the `compact_boundary` Claude flushes right before it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TranscriptTimestampFloor {
    last: Option<i64>,
    /// `Some(floor)` when the immediately preceding row was a bare `compact_boundary`, holding the
    /// timestamp floor from before the boundary so the `/compact` command Claude writes right after
    /// it clamps only against what came before the compaction.
    before_compaction: Option<Option<i64>>,
}

impl TranscriptTimestampFloor {
    pub(crate) fn seed(&mut self, timestamp: Option<i64>) {
        self.last = timestamp;
        self.before_compaction = None;
    }

    pub(crate) fn last(&self) -> Option<i64> {
        self.last
    }

    /// CDXC:SessionChat 2026-10-31 WHY:
    /// Claude records a message that reaches it mid-turn (a thread report, a send typed while it works) as a `queued_command` row placed where the model took it, after the tool result it rode in with, but stamped with the time it was QUEUED, which is earlier than the rows written before it. Clients order rows by time, so the message moved up into the middle of the turn: gxserver's turn fold (file order) and the client's turns then both claimed the rows in between, and a message the agent sent there was drawn twice (2026-10-31, a sent card above and below "Worked for 38s"). Like `byte_offset`, this is stamped by the readers, since the decoders see one line: a user row takes the time of the row before it in the file when its own is earlier. Rows already in order keep their own time.
    ///
    /// Exception: for a manual `/compact`, Claude writes `compact_boundary` (stamped when
    /// compaction finished) BEFORE `<command-name>/compact</command-name>` (stamped when the user
    /// ran `/compact`). Clamping `/compact` onto `compact_boundary`'s completion time sorted the
    /// boundary above `/compact` and split the boundary from `<local-command-stdout>` behind it.
    /// Clamp `/compact` against the timestamp before `compact_boundary` instead, so it stays after
    /// any earlier turn and ahead of its own compaction row.
    pub(crate) fn stamp(&mut self, message: &mut SessionChatMessage) {
        if is_compact_boundary_row(message) {
            self.before_compaction = Some(self.last);
            if message.timestamp.is_some() {
                self.last = message.timestamp;
            }
            return;
        }
        if let Some(floor) = self.before_compaction.take() {
            if is_claude_compact_command_row(message) {
                if let (Some(own), Some(before)) = (message.timestamp, floor) {
                    if own < before {
                        message.timestamp = Some(before);
                    }
                }
                if let Some(ts) = message.timestamp {
                    if self.last.is_none_or(|last| ts > last) {
                        self.last = Some(ts);
                    }
                }
                return;
            }
        }
        if message.role == SessionChatRole::User {
            if let (Some(own), Some(before)) = (message.timestamp, self.last) {
                if own < before {
                    message.timestamp = Some(before);
                }
            }
        }
        if message.timestamp.is_some() {
            self.last = message.timestamp;
        }
    }
}

pub(crate) fn is_compact_boundary_row(message: &SessionChatMessage) -> bool {
    message.role == SessionChatRole::System
        && message.source == SessionChatSource::Transcript
        && message_text(message).trim() == CONTEXT_COMPACTED_STATUS_TEXT
}

fn is_claude_compact_command_row(message: &SessionChatMessage) -> bool {
    if message.role != SessionChatRole::User || message.source != SessionChatSource::Transcript {
        return false;
    }
    let text = message_text(message);
    let trimmed = text.trim_start();
    if !trimmed
        .as_bytes()
        .get(..9)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"<command-"))
    {
        return false;
    }
    let Some(open) = trimmed.find("<command-name") else {
        return false;
    };
    let rest = &trimmed[open + "<command-name".len()..];
    let Some(gt) = rest.find('>') else {
        return false;
    };
    let after_open = &rest[gt + 1..];
    let Some(close) = after_open.find("</command-name>") else {
        return false;
    };
    after_open[..close].trim().eq_ignore_ascii_case("/compact")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionChatTurnLifecycleState {
    Working,
    Completed,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionChatTurnLifecycle {
    pub state: SessionChatTurnLifecycleState,
    #[serde(rename = "turnId")]
    pub turn_id: String,
    pub timestamp: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionChatStatus {
    Loading,
    Ready,
    Working,
    Empty,
    Starting,
    Error,
    Unsupported,
}

impl SessionChatStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionChatStatus::Loading => "loading",
            SessionChatStatus::Ready => "ready",
            SessionChatStatus::Working => "working",
            SessionChatStatus::Empty => "empty",
            SessionChatStatus::Starting => "starting",
            SessionChatStatus::Error => "error",
            SessionChatStatus::Unsupported => "unsupported",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionChatTranscriptAgent {
    Acp,
    Antigravity,
    Claude,
    Codex,
    CommandCode,
    Copilot,
    Cursor,
    Dsh,
    Empryo,
    Freebuff,
    Grok,
    Hermes,
    Muse,
    OpenCode,
    Pi,
    Zcode,
}

/// The transcript reader for an agent label, from the one chat agent table every client reads
/// (`SESSION_CHAT_AGENTS` in gx-protocol): `claude` and `openclaude` share the Claude transcript
/// format, `pi` and `omp` Pi's.
pub fn resolve_session_chat_transcript_agent(
    agent: Option<&str>,
) -> Option<SessionChatTranscriptAgent> {
    let label = agent?.trim().to_ascii_lowercase();
    match ghostex_gx_chat_core::protocol::session_chat_transcript_family(&label)? {
        "acp" => Some(SessionChatTranscriptAgent::Acp),
        "antigravity" => Some(SessionChatTranscriptAgent::Antigravity),
        "claude" => Some(SessionChatTranscriptAgent::Claude),
        "codex" => Some(SessionChatTranscriptAgent::Codex),
        "command-code" => Some(SessionChatTranscriptAgent::CommandCode),
        "copilot" => Some(SessionChatTranscriptAgent::Copilot),
        "cursor" => Some(SessionChatTranscriptAgent::Cursor),
        "empryo" => Some(SessionChatTranscriptAgent::Empryo),
        "grok" => Some(SessionChatTranscriptAgent::Grok),
        "hermes" => Some(SessionChatTranscriptAgent::Hermes),
        "muse" => Some(SessionChatTranscriptAgent::Muse),
        "opencode" => Some(SessionChatTranscriptAgent::OpenCode),
        "pi" => Some(SessionChatTranscriptAgent::Pi),
        "zcode" => Some(SessionChatTranscriptAgent::Zcode),
        "freebuff" => Some(SessionChatTranscriptAgent::Freebuff),
        "dsh" => Some(SessionChatTranscriptAgent::Dsh),
        _ => None,
    }
}

pub fn session_chat_transcript_agent_id(agent: Option<&str>) -> Option<&'static str> {
    match resolve_session_chat_transcript_agent(agent)? {
        SessionChatTranscriptAgent::Acp => Some("acp"),
        SessionChatTranscriptAgent::Antigravity => Some("antigravity"),
        SessionChatTranscriptAgent::Claude => Some("claude"),
        SessionChatTranscriptAgent::Codex => Some("codex"),
        SessionChatTranscriptAgent::CommandCode => Some("command-code"),
        SessionChatTranscriptAgent::Copilot => Some("copilot"),
        SessionChatTranscriptAgent::Cursor => Some("cursor"),
        SessionChatTranscriptAgent::Empryo => Some("empryo"),
        SessionChatTranscriptAgent::Grok => Some("grok"),
        SessionChatTranscriptAgent::Hermes => Some("hermes"),
        SessionChatTranscriptAgent::Muse => Some("muse"),
        SessionChatTranscriptAgent::OpenCode => Some("opencode"),
        SessionChatTranscriptAgent::Pi => Some("pi"),
        SessionChatTranscriptAgent::Zcode => Some("zcode"),
        SessionChatTranscriptAgent::Freebuff => Some("freebuff"),
        SessionChatTranscriptAgent::Dsh => Some("dsh"),
    }
}

/// Whether decoding a transcript saves inline base64 pictures to `<data>/i/`.
///
/// CDXC:SessionChat 2026-12-29 DECISION:
/// GitHub #2871: inline tool screenshots and Claude pasted images are saved to `<data>/i/` only
/// when a chat is actually opened (desktop, web, phone, second computer, or Collab guest), never
/// by background readers (coordinator sweeps, inbox scans, search indexing, CLI reads, or peer
/// relays). Existing files in `<data>/i/` are never deleted and remain readable on every computer
/// and phone version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DecodePictures {
    /// Default for all internal/background readers: never write `<data>/i/` files and skip disk
    /// probes for inline transcript pictures.
    #[default]
    Skip,
    /// Read-only path checks (such as Collab image access): emit paths for pictures already kept
    /// on disk in `<data>/i/`, never create new files.
    ExistingOnly,
    /// Opened chat viewer: reuse an existing `<data>/i/` file or write it once from inline base64.
    Save,
}

pub type SessionChatLineDecoder = fn(&str, &str) -> Option<SessionChatMessage>;
pub type SessionChatLifecycleDecoder = fn(&str, &str) -> Option<SessionChatTurnLifecycle>;

pub fn session_chat_line_decoder(agent: SessionChatTranscriptAgent) -> SessionChatLineDecoder {
    session_chat_line_decoder_with_pictures(agent, DecodePictures::Skip)
}

pub fn session_chat_line_decoder_with_pictures(
    agent: SessionChatTranscriptAgent,
    pictures: DecodePictures,
) -> SessionChatLineDecoder {
    match (agent, pictures) {
        (SessionChatTranscriptAgent::Claude, DecodePictures::Save) => {
            decode_claude_transcript_line_saving_pictures
        }
        (SessionChatTranscriptAgent::Claude, DecodePictures::ExistingOnly) => {
            decode_claude_transcript_line_existing_pictures
        }
        (SessionChatTranscriptAgent::Codex, DecodePictures::Save) => {
            decode_codex_transcript_line_saving_pictures
        }
        (SessionChatTranscriptAgent::Codex, DecodePictures::ExistingOnly) => {
            decode_codex_transcript_line_existing_pictures
        }
        (SessionChatTranscriptAgent::CommandCode, DecodePictures::Save) => {
            decode_commandcode_transcript_line_saving_pictures
        }
        (SessionChatTranscriptAgent::CommandCode, DecodePictures::ExistingOnly) => {
            decode_commandcode_transcript_line_existing_pictures
        }
        (SessionChatTranscriptAgent::Pi, DecodePictures::Save) => {
            decode_pi_transcript_line_saving_pictures
        }
        (SessionChatTranscriptAgent::Pi, DecodePictures::ExistingOnly) => {
            decode_pi_transcript_line_existing_pictures
        }
        (SessionChatTranscriptAgent::Acp, _) => decode_acp_transcript_line,
        (SessionChatTranscriptAgent::Antigravity, _) => decode_antigravity_transcript_line,
        (SessionChatTranscriptAgent::Claude, DecodePictures::Skip) => decode_claude_transcript_line,
        (SessionChatTranscriptAgent::Codex, DecodePictures::Skip) => decode_codex_transcript_line,
        (SessionChatTranscriptAgent::CommandCode, DecodePictures::Skip) => {
            decode_commandcode_transcript_line
        }
        (SessionChatTranscriptAgent::Copilot, _) => decode_copilot_transcript_line,
        (SessionChatTranscriptAgent::Cursor, _) => decode_cursor_transcript_line,
        (SessionChatTranscriptAgent::Empryo, _) => decode_empryo_transcript_line,
        (SessionChatTranscriptAgent::Grok, _) => decode_grok_transcript_line,
        (SessionChatTranscriptAgent::Hermes, _) => decode_hermes_transcript_line,
        (SessionChatTranscriptAgent::Muse, _) => crate::session_chat_muse::decode_line,
        (SessionChatTranscriptAgent::OpenCode, _) => crate::session_chat_opencode::decode_line,
        (SessionChatTranscriptAgent::Pi, DecodePictures::Skip) => decode_pi_transcript_line,
        (SessionChatTranscriptAgent::Zcode, _) => decode_zcode_transcript_line,
        (SessionChatTranscriptAgent::Freebuff, _) => decode_freebuff_transcript_line,
        (SessionChatTranscriptAgent::Dsh, _) => decode_dsh_transcript_line,
    }
}

pub(crate) fn claude_decoder_pictures(decode: SessionChatLineDecoder) -> Option<DecodePictures> {
    if std::ptr::fn_addr_eq(
        decode,
        decode_claude_transcript_line as SessionChatLineDecoder,
    ) {
        Some(DecodePictures::Skip)
    } else if std::ptr::fn_addr_eq(
        decode,
        decode_claude_transcript_line_existing_pictures as SessionChatLineDecoder,
    ) {
        Some(DecodePictures::ExistingOnly)
    } else if std::ptr::fn_addr_eq(
        decode,
        decode_claude_transcript_line_saving_pictures as SessionChatLineDecoder,
    ) {
        Some(DecodePictures::Save)
    } else {
        None
    }
}

pub(crate) fn codex_decoder_pictures(decode: SessionChatLineDecoder) -> Option<DecodePictures> {
    if std::ptr::fn_addr_eq(
        decode,
        decode_codex_transcript_line as SessionChatLineDecoder,
    ) {
        Some(DecodePictures::Skip)
    } else if std::ptr::fn_addr_eq(
        decode,
        decode_codex_transcript_line_existing_pictures as SessionChatLineDecoder,
    ) {
        Some(DecodePictures::ExistingOnly)
    } else if std::ptr::fn_addr_eq(
        decode,
        decode_codex_transcript_line_saving_pictures as SessionChatLineDecoder,
    ) {
        Some(DecodePictures::Save)
    } else {
        None
    }
}

pub fn session_chat_lifecycle_decoder(
    agent: SessionChatTranscriptAgent,
) -> Option<SessionChatLifecycleDecoder> {
    match agent {
        SessionChatTranscriptAgent::Acp => Some(decode_acp_turn_lifecycle),
        SessionChatTranscriptAgent::Antigravity => Some(decode_antigravity_turn_lifecycle),
        SessionChatTranscriptAgent::Claude => Some(decode_claude_turn_lifecycle),
        SessionChatTranscriptAgent::Codex => Some(decode_codex_turn_lifecycle),
        SessionChatTranscriptAgent::CommandCode => Some(decode_commandcode_turn_lifecycle),
        SessionChatTranscriptAgent::Copilot => Some(decode_copilot_turn_lifecycle),
        SessionChatTranscriptAgent::Cursor => Some(decode_cursor_turn_lifecycle),
        SessionChatTranscriptAgent::Empryo => Some(decode_empryo_turn_lifecycle),
        SessionChatTranscriptAgent::Grok => Some(decode_grok_turn_lifecycle),
        SessionChatTranscriptAgent::Hermes => Some(decode_hermes_turn_lifecycle),
        SessionChatTranscriptAgent::Muse => Some(crate::session_chat_muse::decode_lifecycle),
        SessionChatTranscriptAgent::OpenCode => {
            Some(crate::session_chat_opencode::decode_lifecycle)
        }
        SessionChatTranscriptAgent::Pi => Some(decode_pi_turn_lifecycle),
        SessionChatTranscriptAgent::Zcode => Some(decode_zcode_turn_lifecycle),
        SessionChatTranscriptAgent::Freebuff => Some(decode_freebuff_turn_lifecycle),
        SessionChatTranscriptAgent::Dsh => Some(decode_dsh_turn_lifecycle),
    }
}

/// Agent-side prompt queue, replayed in file order.
/// Enqueue rows provide temporary messages until a keyed removal or delivered
/// user row identifies which entry left; priority deliveries need not be FIFO.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptQueueOp {
    /// A prompt entered the queue. `key` is its normalized text, empty when
    /// the row does not carry the text (still tracked for queue bookkeeping).
    Enqueued { key: String },
    /// One entry left the queue, delivered to the model or dropped by the user.
    /// `None` is an unnamed removal of the oldest entry, not a dequeue notice.
    Left { key: Option<String> },
    /// The whole queue was discarded at once.
    Cleared,
}

/*
CDXC:SessionChat 2026-09-02:
Claude Code's own resume loader reads `last-prompt` rows to decide which leaf a
reopened conversation continues from. Only `explicit: true` rows are leaf
markers: the harness also writes non-explicit ones as ordinary bookkeeping
after a turn, and treating those as markers would truncate live conversations.
`leafUuid: null` on an explicit row means the conversation was rewound to
before its first message. A marker is void the moment any tree row is written
after it, because that row is the new leaf.
*/
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptLeafMarker {
    /// `leafUuid` names the row the conversation was rewound to.
    Row(String),
    /// `leafUuid: null`, i.e. rewound to before the first message.
    Empty,
}

impl TranscriptLeafMarker {
    pub fn leaf_id(&self) -> Option<&str> {
        match self {
            Self::Row(id) => Some(id.as_str()),
            Self::Empty => None,
        }
    }
}

/// One row's position in a transcript that is a message TREE rather than a
/// flat log. Only Claude writes one (`uuid` / `parentUuid`); Pi has its own
/// tree reader, and the Codex/Grok rollouts are linear. Queue bookkeeping rows
/// and `last-prompt` leaf markers ride the same extractor because they are the
/// only other rows whose meaning spans lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptLineage {
    pub id: String,
    pub parent_id: Option<String>,
    #[allow(clippy::struct_field_names)]
    pub queue: Option<TranscriptQueueOp>,
    /// Content delivered by a tree row, separate from queue bookkeeping so
    /// the row still participates in active-branch selection.
    pub delivered_queue_keys: Vec<String>,
    /// Set only on an explicit `last-prompt` row, which carries no `uuid` and
    /// is never part of the tree itself.
    pub leaf_marker: Option<TranscriptLeafMarker>,
    /// A row of the agent's own answer (its words or a tool it calls).
    pub answer: bool,
    /// A `SessionStart` hook's row, which a resumed Claude writes between the row it resumed at and
    /// the next prompt.
    pub start_hook: bool,
}

/// `(line, fallback_id)` — queue rows carry no `uuid`, so they are identified
/// by the same `<path>:<byte offset>` id the decoder stamps on them.
pub type SessionChatLineageExtractor = fn(&str, &str) -> Option<TranscriptLineage>;

pub fn session_chat_lineage_extractor(
    agent: SessionChatTranscriptAgent,
) -> Option<SessionChatLineageExtractor> {
    match agent {
        SessionChatTranscriptAgent::Claude => Some(claude_transcript_lineage),
        SessionChatTranscriptAgent::Acp
        | SessionChatTranscriptAgent::Antigravity
        | SessionChatTranscriptAgent::Codex
        | SessionChatTranscriptAgent::CommandCode
        | SessionChatTranscriptAgent::Copilot
        | SessionChatTranscriptAgent::Cursor
        | SessionChatTranscriptAgent::Empryo
        | SessionChatTranscriptAgent::Grok
        | SessionChatTranscriptAgent::Hermes
        | SessionChatTranscriptAgent::Muse
        | SessionChatTranscriptAgent::OpenCode
        | SessionChatTranscriptAgent::Pi
        | SessionChatTranscriptAgent::Zcode
        | SessionChatTranscriptAgent::Freebuff
        | SessionChatTranscriptAgent::Dsh => None,
    }
}

/*
CDXC:SessionChat 2026-08-18:
Abandoned prompts. Submitting a prompt and then revising or re-sending it
before the model answered leaves BOTH rows in the transcript as siblings of the
same `parentUuid`; only the last one is ever answered. The terminal renders the
branch that was actually taken, so chat showed prompts the terminal never did
(reported for `290fff5d…`, two "ok please implement the fixes you suggested"
rows 13s apart, the first with no children at all).

The rule below is deliberately the NARROWEST one that catches it: a real prompt
row (role `User` — never a tool_result, meta or interrupted row) that no
user/assistant row descends from, whose parent already carries a NEWER prompt.
Walking the leaf chain instead would have been catastrophic — compaction and
resume legitimately break the chain, and a real turn's parallel tool calls and
hook `attachment` rows mean an ordinary parent has several children.

Both halves of "no reply" and "re-taken branch" are counted over decodable
message rows only. A prompt often collects a hook `attachment` child that is not
an answer, and letting a non-prompt sibling do the retracting would kill a
prompt typed while the previous turn was still streaming.

Measured over the 80 most recent local transcripts this drops 16 rows, every one
a re-sent or revised submission; "keep only the leaf chain" dropped 9k rows and
"keep the newest child of every parent" 9.2k.

CDXC:SessionChat 2026-09-02 (generalized to whole subtrees):
The rule above only ever fired on a prompt with NO message descendants, so a
`/rewind` → "Restore conversation" left its abandoned turns in chat: the rewind
writes nothing at the time, and the next prompt lands as a SECOND prompt child
of the rewound leaf while the answered rows in between stay in the file. The
read path therefore drops the older prompt sibling AND everything descending
from it (`session_chat_branch.rs`), which subsumes the no-descendants case
because that subtree is empty. Still not the leaf chain: only a real prompt
sibling can retract a branch, so compaction and resume boundaries, which break
the chain without ever producing two prompts on one parent, are untouched.
Re-measured over the 120 most recent local transcripts: 2,065 of 55,622 rows,
in 12 files, every drop a rewind or a revised re-send.
*/
pub(crate) fn parse_json_object(line: &str) -> Option<Map<String, Value>> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(trimmed).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

pub(crate) fn extract_string(value: Option<&Value>) -> Option<String> {
    value?
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

pub(crate) fn as_record(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value?.as_object()
}

pub(crate) fn timestamp_ms(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::String(text) => chrono::DateTime::parse_from_rfc3339(text.trim())
            .ok()
            .map(|parsed| parsed.timestamp_millis()),
        Value::Number(number) => {
            let raw = number.as_f64()?;
            if !raw.is_finite() || raw <= 0.0 {
                return None;
            }
            Some(if raw > 1_000_000_000_000.0 {
                raw as i64
            } else {
                (raw * 1_000.0) as i64
            })
        }
        _ => None,
    }
}

pub(crate) fn parse_timestamp(value: Option<&Value>) -> Option<i64> {
    timestamp_ms(value)
}

const TRANSCRIPT_POSITION_WIDTH: usize = 16;

pub fn transcript_fallback_id(file_path: &Path, byte_offset: u64) -> String {
    format!(
        "{}:{:0width$}",
        file_path.display(),
        byte_offset,
        width = TRANSCRIPT_POSITION_WIDTH
    )
}

/*
Kill-key bytes leaked into a recorded turn. The chat send path clears the TUI
composer with a Ctrl+U/Ctrl+K burst before pasting; when that burst coalesces
into the same stdin chunk as the paste frame, the TUI's chunk-level paste
handling inserts the burst as literal text at the head of the prompt (observed
2026-08-23: Claude Code recorded 39×0x15 + 39×0x0b inside a user message).
Those bytes are never typeable content, so decoded text drops all C0 controls
except \t/\n/\r (kept: real text) and ESC (kept: ANSI styling is the noise
filter's concern, and a bare strip would leave dangling `[1m` fragments).
*/
fn is_leaked_control_char(character: char) -> bool {
    matches!(
        character,
        '\u{00}'..='\u{08}'
            | '\u{0b}'
            | '\u{0c}'
            | '\u{0e}'..='\u{1a}'
            | '\u{1c}'..='\u{1f}'
            | '\u{7f}'
    )
}

fn strip_leaked_control_chars(text: String) -> String {
    if text.chars().any(is_leaked_control_char) {
        text.chars()
            .filter(|character| !is_leaked_control_char(*character))
            .collect()
    } else {
        text
    }
}

pub(crate) fn text_block(text: impl Into<String>) -> SessionChatBlock {
    SessionChatBlock::Text {
        text: strip_leaked_control_chars(text.into()),
    }
}

/*
CDXC:SessionChat 2026-08-24:
How much of a tool payload a client is shown. Tool outputs and raw tool-call
inputs are the only blocks that reach megabyte size, and every decoded block
crosses the events websocket into the page, so the DISPLAY copy is bounded here
while the transcript file keeps the record whole. This bounds a viewer; it hides
nothing — the truncation says so on its own line, and the full text is still one
`open the transcript` away.

Only tool payloads are bounded. User and assistant TEXT must never be, because
the chat's optimistic echo is de-duplicated by matching the decoded user text
against what the composer sent: a shortened user turn would never match and the
sent message would stay duplicated in the view.
*/
pub(crate) const MAX_SESSION_CHAT_TOOL_PAYLOAD_CHARS: usize = 64 * 1024;

/// Cuts `text` to `MAX_SESSION_CHAT_TOOL_PAYLOAD_CHARS` chars on a char
/// boundary (never mid-UTF-8) and marks the cut. Untouched below the bound.
pub(crate) fn bounded_tool_payload(text: String) -> String {
    // A char is at least one byte, so a short byte length can't be over-length.
    if text.len() <= MAX_SESSION_CHAT_TOOL_PAYLOAD_CHARS {
        return text;
    }
    let total = text.chars().count();
    if total <= MAX_SESSION_CHAT_TOOL_PAYLOAD_CHARS {
        return text;
    }
    let cut = text
        .char_indices()
        .nth(MAX_SESSION_CHAT_TOOL_PAYLOAD_CHARS)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    let mut bounded = text;
    bounded.truncate(cut);
    bounded.push_str(&format!(
        "\n… [tool payload truncated for display: {MAX_SESSION_CHAT_TOOL_PAYLOAD_CHARS} of {total} characters shown]"
    ));
    bounded
}

/// Bounds a tool-call INPUT the way `tool_result_output` bounds an output.
/// Only raw strings are measured: `custom_tool_call` carries its entire input as
/// one string and is the only input shape observed in the megabyte range, while
/// structured inputs are small and serializing every one of them just to size it
/// would cost more than the bound saves.
pub(crate) fn bounded_tool_call_input(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(bounded_tool_payload(text)),
        other => other,
    }
}

pub(crate) fn tool_result_output(value: Option<&Value>) -> String {
    bounded_tool_payload(tool_result_output_raw(value))
}

fn tool_result_output_raw(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            let mut parts: Vec<String> = Vec::new();
            for item in items {
                if let Value::String(text) = item {
                    parts.push(text.clone());
                    continue;
                }
                let record = item.as_object();
                if let Some(text) = extract_string(record.and_then(|inner| inner.get("text")))
                    .or_else(|| extract_string(record.and_then(|inner| inner.get("content"))))
                {
                    parts.push(text);
                }
            }
            parts.join("\n")
        }
        Value::Null => String::new(),
        other => {
            if let Some(record) = other.as_object() {
                if let Some(text) = extract_string(record.get("text"))
                    .or_else(|| extract_string(record.get("content")))
                {
                    return text;
                }
            }
            serde_json::to_string(other).unwrap_or_default()
        }
    }
}

pub(crate) const PASTED_IMAGE_ALT: &str = "Pasted image";

/*
CDXC:SessionChat 2026-08-01:
Claude records a pasted/screenshotted image as
`{"type":"image","source":{"type":"base64",…}}` — no url, no path. Returning
None there dropped the block, and an image-only user turn then decoded to zero
blocks and vanished from chat entirely. Base64 sources now emit an image-ref
carrying only `alt`, which the chat clients render as an attachment chip. The
bytes are deliberately NOT forwarded: transcripts hold multi-megabyte data URLs
and every frame crosses the websocket.
*/
/// The base64 bytes of a picture a tool result holds inline, in each agent's spelling: Pi's
/// `{"type":"image","data"}`, Claude's `{"type":"image","source":{"type":"base64","data"}}` and
/// Codex's `{"type":"input_image","image_url":"data:image/…;base64,…"}`.
pub(crate) fn inline_picture_data(record: &Map<String, Value>) -> Option<&str> {
    match record.get("type").and_then(Value::as_str) {
        Some("image") => record
            .get("data")
            .or_else(|| as_record(record.get("source")).and_then(|source| source.get("data")))
            .and_then(Value::as_str),
        Some("input_image") => record
            .get("image_url")
            .and_then(Value::as_str)
            .and_then(|url| url.strip_prefix("data:image/"))
            .and_then(|rest| rest.split_once(";base64,"))
            .map(|(_, data)| data),
        _ => None,
    }
    .filter(|data| !data.trim().is_empty())
}

/// The pictures a tool's result returned as bytes, each kept as a file on this machine and shown
/// by its path (`tool_picture_path`); a picture that cannot be kept is left out.
///
/// CDXC:SessionChat 2026-11-20 WHY:
/// An MCP screenshot (Claude's `mcp__cua-driver__get_window_state`, `mcp__chrome-devtools__take_screenshot`) or Codex's browser `js` screenshot came back inside the tool result, whose text alone reached the chat, so the picture the agent looked at never showed on any client. The same fix as Pi's (issue #680, `session_chat_decode_pi.rs`).
/// SEE-ALSO: packages/gx-chat-core/src/transcript/presentation.rs `image_blocks` leaves out a result's copy of the file its call read, which the call's row already shows.
pub(crate) fn tool_result_pictures(
    content: Option<&Value>,
    pictures: DecodePictures,
) -> Vec<SessionChatBlock> {
    if pictures == DecodePictures::Skip {
        return Vec::new();
    }
    let Some(Value::Array(items)) = content else {
        return Vec::new();
    };
    let resolve = match pictures {
        DecodePictures::Save => crate::session_chat_files::tool_picture_path,
        DecodePictures::ExistingOnly => crate::session_chat_files::existing_tool_picture_path,
        DecodePictures::Skip => return Vec::new(),
    };
    items
        .iter()
        .filter_map(Value::as_object)
        .filter_map(inline_picture_data)
        .filter_map(resolve)
        .map(|path| SessionChatBlock::ImageRef {
            path: Some(path.to_string_lossy().into_owned()),
            url: None,
            alt: None,
        })
        .collect()
}

pub(crate) fn image_ref_block(record: &Map<String, Value>) -> Option<SessionChatBlock> {
    let source = as_record(record.get("source"));
    let url = extract_string(source.and_then(|inner| inner.get("url")))
        .or_else(|| extract_string(record.get("url")))
        .or_else(|| extract_string(record.get("image_url")));
    let path = extract_string(record.get("path"))
        .or_else(|| extract_string(source.and_then(|inner| inner.get("path"))));
    let alt = extract_string(record.get("alt"))
        .or_else(|| extract_string(record.get("file_name")))
        .or_else(|| extract_string(source.and_then(|inner| inner.get("file_name"))));
    if url.is_none() && path.is_none() {
        let has_inline_bytes = source.is_some_and(|inner| {
            inner.get("data").is_some_and(|data| !data.is_null())
                || extract_string(inner.get("type")).as_deref() == Some("base64")
        });
        if !has_inline_bytes {
            return None;
        }
        return Some(SessionChatBlock::ImageRef {
            path: None,
            url: None,
            alt: Some(alt.unwrap_or_else(|| PASTED_IMAGE_ALT.to_string())),
        });
    }
    Some(SessionChatBlock::ImageRef { path, url, alt })
}

// ---------------------------------------------------------------------------
// Claude decoder (upstream chat spec §2.2)
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct SessionChatIncrementalState {
    pub(crate) codex_stats: crate::session_chat_codex_stats::CodexSessionStats,
    pub offset: u64,
    pending_chunks: Vec<Vec<u8>>,
    pending_start: u64,
    pending_bytes: usize,
    dropping_oversized_record: bool,
    /*
    CDXC:SessionChat 2026-08-18:
    Forward half of the abandoned-prompt rule (see `superseded_prompt_id`). The
    tail read can decide in one pass because it walks newest-first; the append
    stream sees the prompt BEFORE the row that abandons it, so it must publish
    the prompt immediately and retract it when the sibling lands — which can be
    a minute later, hence the state lives across drains. Only prompts that have
    no reply yet are held, so this is a handful of entries at most.
    */
    unanswered_prompt_by_parent: HashMap<String, String>,
    unanswered_prompt_parents: HashMap<String, String>,
    superseded_prompt_ids: Vec<String>,
    /*
    CDXC:SessionChat 2026-08-19:
    Prompts published with the "Queued" label that the agent's queue has not
    released yet, oldest first, as `(normalized text, message id)`. The release
    row retracts them through the same channel abandoned prompts use. Seeded
    from the tail read after every snapshot, because `rebase` wipes this state
    while the queue itself keeps waiting.
    */
    queued_prompts: VecDeque<(String, String)>,
    /*
    CDXC:SessionChat 2026-09-02:
    The newest tree row the stream has seen, seeded from the tail read after
    every snapshot. An ordinary prompt names it as its parent; a prompt that
    names anything else re-attaches further up the tree, which is a rewind and
    is answered by a fresh generation instead of an append, because retracting
    a whole dead subtree row by row would race the client's own ordering.
    */
    leaf_row_id: Option<String>,
    active_branch_changed: bool,
    /// The time of the newest row read so far, which a user row appended after it may not
    /// precede (`TranscriptTimestampFloor::stamp`). Seeded from the tail read like the leaf.
    timestamp_floor: TranscriptTimestampFloor,
    /// A Codex rollout's open Thought row, seeded from the tail read like the leaf; `None` leaves
    /// every row as it is decoded (`session_chat_codex_thoughts.rs`).
    codex_thoughts: Option<crate::session_chat_codex_thoughts::CodexThoughtStretch>,
    /// Last Claude API refusal text observed during an incremental drain, avoiding a second
    /// file read and JSON parse pass in `drain.rs`.
    api_refusal: Option<String>,
}

impl SessionChatIncrementalState {
    pub fn new() -> Self {
        Self {
            codex_stats: Default::default(),
            offset: 0,
            pending_chunks: Vec::new(),
            pending_start: 0,
            pending_bytes: 0,
            dropping_oversized_record: false,
            unanswered_prompt_by_parent: HashMap::new(),
            unanswered_prompt_parents: HashMap::new(),
            superseded_prompt_ids: Vec::new(),
            queued_prompts: VecDeque::new(),
            leaf_row_id: None,
            active_branch_changed: false,
            timestamp_floor: TranscriptTimestampFloor::default(),
            codex_thoughts: None,
            api_refusal: None,
        }
    }

    /// A reader that starts at `offset`, the start of a line (where an earlier reader's
    /// `resume_offset` stopped).
    pub(crate) fn starting_at(offset: u64) -> Self {
        Self {
            offset,
            pending_start: offset,
            ..Self::new()
        }
    }

    /// Where a later reader must start to miss nothing: the start of the line still being
    /// written, or the end of what was read.
    pub(crate) fn resume_offset(&self) -> u64 {
        if self.pending_bytes > 0 || !self.pending_chunks.is_empty() {
            self.pending_start
        } else {
            self.offset
        }
    }

    pub fn reset(&mut self) {
        self.codex_stats = Default::default();
        self.offset = 0;
        self.pending_chunks.clear();
        self.pending_start = 0;
        self.pending_bytes = 0;
        self.dropping_oversized_record = false;
        self.unanswered_prompt_by_parent.clear();
        self.unanswered_prompt_parents.clear();
        self.superseded_prompt_ids.clear();
        self.queued_prompts.clear();
        self.leaf_row_id = None;
        self.active_branch_changed = false;
        self.timestamp_floor = TranscriptTimestampFloor::default();
        self.codex_thoughts = None;
        self.api_refusal = None;
    }

    pub(crate) fn take_api_refusal(&mut self) -> Option<String> {
        self.api_refusal.take()
    }

    /// Hands the tail read's still-waiting queue entries to the append stream
    /// so their release rows can retract them. Call AFTER `rebase`.
    pub fn seed_queued_prompts(&mut self, entries: Vec<(String, String)>) {
        self.queued_prompts = entries.into_iter().collect();
    }

    /// Ids of already-published prompts that a later row proved abandoned.
    /// Drained by the caller, which removes them from the batch it is about to
    /// emit and reports the rest to clients.
    pub fn take_superseded_prompt_ids(&mut self) -> Vec<String> {
        std::mem::take(&mut self.superseded_prompt_ids)
    }

    /// Hands the tail read's active leaf to the append stream. Call AFTER
    /// `rebase`, like `seed_queued_prompts`.
    pub fn seed_leaf_row_id(&mut self, leaf_row_id: Option<String>) {
        self.leaf_row_id = leaf_row_id;
    }

    /// Hands the tail read's newest row time to the append stream. Call AFTER `rebase`.
    pub fn seed_last_message_timestamp(&mut self, timestamp: Option<i64>) {
        self.timestamp_floor.seed(timestamp);
    }

    /// Hands the tail read's full timestamp floor (including pre-compaction state when the tail
    /// ends at `compact_boundary`) to the append stream. Call AFTER `rebase`.
    pub(crate) fn seed_timestamp_floor(&mut self, floor: TranscriptTimestampFloor) {
        self.timestamp_floor = floor;
    }

    /// `true` once this stream has seen a row that moved the conversation onto
    /// another branch. Drained by the follower, which answers with a snapshot.
    pub fn take_active_branch_change(&mut self) -> bool {
        std::mem::take(&mut self.active_branch_changed)
    }

    fn observe_lineage(&mut self, row: &TranscriptLineage, message: Option<&SessionChatMessage>) {
        for key in &row.delivered_queue_keys {
            self.observe_queue_operation(
                &TranscriptQueueOp::Left {
                    key: Some(key.clone()),
                },
                &row.id,
            );
        }
        if let Some(queue_op) = row.queue.as_ref() {
            self.observe_queue_operation(queue_op, &row.id);
            return;
        }
        if row.leaf_marker.is_some() {
            // An explicit leaf marker appended live IS the rewind.
            self.active_branch_changed = true;
            return;
        }
        // Every tree row is the leaf until the next one lands, including the
        // hook `attachment` and `system` rows that decode to nothing.
        let previous_leaf = self.leaf_row_id.replace(row.id.clone());
        let Some(message) = message else {
            // Hook `attachment` and bookkeeping rows are neither an answer nor
            // a re-taken branch (see `session_chat_branch`).
            return;
        };
        let Some(parent_id) = row.parent_id.clone() else {
            return;
        };
        // A message descending from a prompt settles it: never abandoned now.
        if let Some(settled_prompt_parent) = self.unanswered_prompt_parents.remove(&parent_id) {
            self.unanswered_prompt_by_parent
                .remove(&settled_prompt_parent);
        }
        if !crate::session_chat_branch::transcript_message_is_branch_prompt(Some(message)) {
            return;
        }
        // A second PROMPT on the same parent means the branch was re-taken, so
        // the prompt that was waiting there was abandoned.
        if let Some(abandoned) = self.unanswered_prompt_by_parent.remove(&parent_id) {
            if abandoned != row.id {
                self.unanswered_prompt_parents.remove(&abandoned);
                self.superseded_prompt_ids.push(abandoned);
            }
        } else if previous_leaf.is_some_and(|leaf| leaf != parent_id) {
            /*
            The prompt skipped the leaf and re-attached further up: everything
            between its parent and the old leaf is a dead branch now. The
            retraction channel only carries ids the client already has, and the
            dead rows can be older than its window, so this is answered with a
            fresh generation instead.
            */
            self.active_branch_changed = true;
        }
        self.unanswered_prompt_by_parent
            .insert(parent_id.clone(), row.id.clone());
        self.unanswered_prompt_parents
            .insert(row.id.clone(), parent_id);
    }

    /// Forward half of the queue rule (see `replay_transcript_queue`, which is
    /// the newest-first half). A removal that matches nothing is ignored, not
    /// treated as a FIFO pop, for the same reason.
    fn observe_queue_operation(&mut self, op: &TranscriptQueueOp, row_id: &str) {
        match op {
            TranscriptQueueOp::Enqueued { key } => {
                self.queued_prompts
                    .push_back((key.clone(), row_id.to_string()));
            }
            TranscriptQueueOp::Left { key: Some(key) } => {
                if let Some(index) = self
                    .queued_prompts
                    .iter()
                    .position(|(queued, _)| queued == key)
                {
                    if let Some((_, id)) = self.queued_prompts.remove(index) {
                        self.superseded_prompt_ids.push(id);
                    }
                }
            }
            TranscriptQueueOp::Left { key: None } => {
                if let Some((_, id)) = self.queued_prompts.pop_front() {
                    self.superseded_prompt_ids.push(id);
                }
            }
            TranscriptQueueOp::Cleared => {
                for (_, id) in self.queued_prompts.drain(..) {
                    self.superseded_prompt_ids.push(id);
                }
            }
        }
    }

    /// Hands the tail read's open Codex Thought row to the append stream. Call AFTER `rebase`.
    pub(crate) fn seed_codex_thoughts(
        &mut self,
        stretch: Option<crate::session_chat_codex_thoughts::CodexThoughtStretch>,
    ) {
        self.codex_thoughts = stretch;
    }

    /// Where the next line not yet read in full starts: what a reader that keeps its place across
    /// a restart resumes from (with [`Self::rebase`]).
    pub(crate) fn line_start(&self) -> u64 {
        self.pending_start
    }

    /// The time of the newest row read so far, for [`Self::seed_last_message_timestamp`].
    pub(crate) fn last_message_timestamp(&self) -> Option<i64> {
        self.timestamp_floor.last()
    }

    pub fn rebase(&mut self, offset: u64) {
        self.reset();
        self.offset = offset;
        self.pending_start = offset;
    }

    fn retain_part(&mut self, part: &[u8]) {
        if self.dropping_oversized_record {
            return;
        }
        self.pending_bytes += part.len();
        if self.pending_bytes > MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES {
            self.pending_chunks.clear();
            self.dropping_oversized_record = true;
        } else {
            self.pending_chunks.push(part.to_vec());
        }
    }

    fn reset_pending_line(&mut self, next_start: u64) {
        self.pending_chunks.clear();
        self.pending_bytes = 0;
        self.pending_start = next_start;
        self.dropping_oversized_record = false;
    }

    fn take_pending_line(&mut self) -> Option<String> {
        let mut bytes: Vec<u8> = Vec::with_capacity(self.pending_bytes);
        for part in &self.pending_chunks {
            bytes.extend_from_slice(part);
        }
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        if bytes.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

impl Default for SessionChatIncrementalState {
    fn default() -> Self {
        Self::new()
    }
}

/// Decodes one line using an already-parsed JSON object for Claude/Codex transcripts so each
/// JSONL record is parsed once instead of 3 to 5 times.
pub(crate) fn decode_line_with_record(
    decode: SessionChatLineDecoder,
    line: &str,
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    if let Some(pictures) = claude_decoder_pictures(decode) {
        crate::session_chat_decode_claude::decode_claude_transcript_record_with_pictures(
            record,
            fallback_id,
            pictures,
        )
    } else if let Some(pictures) = codex_decoder_pictures(decode) {
        crate::session_chat_decode_codex::decode_codex_transcript_record_with_pictures(
            record,
            fallback_id,
            pictures,
        )
    } else {
        decode(line, fallback_id)
    }
}

pub(crate) fn decode_lifecycle_with_record(
    decode_lifecycle: SessionChatLifecycleDecoder,
    line: &str,
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    if std::ptr::fn_addr_eq(
        decode_lifecycle,
        decode_claude_turn_lifecycle as SessionChatLifecycleDecoder,
    ) {
        crate::session_chat_decode_claude::decode_claude_turn_lifecycle_record(record, fallback_id)
    } else if std::ptr::fn_addr_eq(
        decode_lifecycle,
        decode_codex_turn_lifecycle as SessionChatLifecycleDecoder,
    ) {
        crate::session_chat_decode_codex::decode_codex_turn_lifecycle_record(record, fallback_id)
    } else {
        decode_lifecycle(line, fallback_id)
    }
}

pub(crate) fn extract_lineage_with_record(
    extract: SessionChatLineageExtractor,
    line: &str,
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<TranscriptLineage> {
    if std::ptr::fn_addr_eq(
        extract,
        crate::session_chat_decode_claude::claude_transcript_lineage as SessionChatLineageExtractor,
    ) {
        crate::session_chat_decode_claude::claude_transcript_lineage_record(record, fallback_id)
    } else {
        extract(line, fallback_id)
    }
}

pub fn read_incremental_transcript_messages(
    file_path: &Path,
    state: &mut SessionChatIncrementalState,
    decode: SessionChatLineDecoder,
    mut on_batch: Option<&mut dyn FnMut(Vec<SessionChatMessage>)>,
    decode_lifecycle: Option<SessionChatLifecycleDecoder>,
    mut on_lifecycle: Option<&mut dyn FnMut(SessionChatTurnLifecycle)>,
    lineage: Option<SessionChatLineageExtractor>,
) -> std::io::Result<Vec<SessionChatMessage>> {
    let file = File::open(file_path)?;
    let end = file.metadata()?.len();
    if end <= state.offset {
        return Ok(Vec::new());
    }
    let is_claude = claude_decoder_pictures(decode).is_some();
    let mut messages: Vec<SessionChatMessage> = Vec::new();
    let mut absolute_offset = state.offset;
    let mut buffer = vec![0u8; TAIL_CHUNK_BYTES];
    while absolute_offset < end {
        crate::session_chat_one_read::keep_reading()?;
        let take = ((end - absolute_offset).min(TAIL_CHUNK_BYTES as u64)) as usize;
        read_exact_at(&file, &mut buffer[..take], absolute_offset)?;
        let mut segment_start = 0usize;
        for index in 0..take {
            if buffer[index] != b'\n' {
                continue;
            }
            state.retain_part(&buffer[segment_start..index]);
            if !state.dropping_oversized_record {
                if let Some(line) = state.take_pending_line() {
                    let fallback_id = transcript_fallback_id(file_path, state.pending_start);
                    let parsed = parse_json_object(&line);
                    if let Some(record) = parsed.as_ref() {
                        state.codex_stats.observe_record(record, false);
                        if is_claude {
                            if let Some(refusal) =
                                crate::session_chat_decode_claude::claude_api_refusal_record(record)
                            {
                                state.api_refusal = Some(refusal);
                            }
                        }
                        if let Some(decode_lifecycle) = decode_lifecycle {
                            if let Some(next) = decode_lifecycle_with_record(
                                decode_lifecycle,
                                &line,
                                record,
                                &fallback_id,
                            ) {
                                if let Some(on_lifecycle) = on_lifecycle.as_mut() {
                                    on_lifecycle(next);
                                }
                            }
                        }
                    } else {
                        state.codex_stats.observe(&line, false);
                        if let Some(decode_lifecycle) = decode_lifecycle {
                            if let Some(next) = decode_lifecycle(&line, &fallback_id) {
                                if let Some(on_lifecycle) = on_lifecycle.as_mut() {
                                    on_lifecycle(next);
                                }
                            }
                        }
                    }
                    let decoded = match parsed.as_ref() {
                        Some(record) => {
                            decode_line_with_record(decode, &line, record, &fallback_id)
                        }
                        None => decode(&line, &fallback_id),
                    };
                    if let Some(extract) = lineage {
                        let row = match parsed.as_ref() {
                            Some(record) => {
                                extract_lineage_with_record(extract, &line, record, &fallback_id)
                            }
                            None => extract(&line, &fallback_id),
                        };
                        if let Some(row) = row {
                            state.observe_lineage(&row, decoded.as_ref());
                        }
                    }
                    if let Some(mut message) = decoded {
                        message.byte_offset = Some(state.pending_start);
                        state.timestamp_floor.stamp(&mut message);
                        let mut waiting_in_batch = None;
                        if let Some(stretch) = state.codex_thoughts.as_mut() {
                            let fed = message.id.clone();
                            message = stretch.feed(message);
                            // A grown Thought row still waiting in this batch is replaced
                            // there; one already sent goes again under its id.
                            if message.id != fed {
                                waiting_in_batch = messages
                                    .iter()
                                    .rposition(|waiting| waiting.id == message.id);
                            }
                        }
                        if let Some(at) = waiting_in_batch {
                            messages[at] = message;
                        } else {
                            messages.push(message);
                            if let Some(on_batch) = on_batch.as_mut() {
                                if messages.len() >= APPEND_BATCH_MESSAGE_LIMIT {
                                    on_batch(std::mem::take(&mut messages));
                                }
                            }
                        }
                    }
                }
            }
            state.reset_pending_line(absolute_offset + index as u64 + 1);
            segment_start = index + 1;
        }
        if segment_start < take {
            state.retain_part(&buffer[segment_start..take]);
        }
        absolute_offset += take as u64;
        state.offset = absolute_offset;
    }
    Ok(messages)
}

// ---------------------------------------------------------------------------
// File version + boundary fingerprint (upstream chat spec §5.3–5.4)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptFileVersion {
    pub identity: String,
    pub size: u64,
    pub mtime_ms: i128,
    pub ctime_ms: i128,
}

pub fn read_transcript_file_version(file_path: &Path) -> std::io::Result<TranscriptFileVersion> {
    let metadata = fs::metadata(file_path)?;
    Ok(TranscriptFileVersion {
        identity: transcript_file_identity(file_path, &metadata)?,
        size: metadata.len(),
        mtime_ms: transcript_mtime_ms(&metadata),
        ctime_ms: transcript_ctime_ms(&metadata),
    })
}

pub fn read_transcript_file_version_from_file(
    file: &File,
) -> std::io::Result<TranscriptFileVersion> {
    let metadata = file.metadata()?;
    Ok(TranscriptFileVersion {
        identity: transcript_file_identity_from_file(file, &metadata)?,
        size: metadata.len(),
        mtime_ms: transcript_mtime_ms(&metadata),
        ctime_ms: transcript_ctime_ms(&metadata),
    })
}

#[cfg(unix)]
fn transcript_file_identity(_file_path: &Path, metadata: &fs::Metadata) -> io::Result<String> {
    Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
}

#[cfg(unix)]
fn transcript_file_identity_from_file(_file: &File, metadata: &fs::Metadata) -> io::Result<String> {
    Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn transcript_file_identity(file_path: &Path, metadata: &fs::Metadata) -> io::Result<String> {
    let file = File::open(file_path)?;
    transcript_file_identity_from_file(&file, metadata)
}

#[cfg(windows)]
fn transcript_file_identity_from_file(file: &File, _metadata: &fs::Metadata) -> io::Result<String> {
    use std::{mem::zeroed, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok(format!("{}:{index}", info.dwVolumeSerialNumber))
}

#[cfg(unix)]
fn transcript_mtime_ms(metadata: &fs::Metadata) -> i128 {
    i128::from(metadata.mtime()) * 1_000 + i128::from(metadata.mtime_nsec()) / 1_000_000
}

#[cfg(windows)]
fn transcript_mtime_ms(metadata: &fs::Metadata) -> i128 {
    windows_filetime_to_unix_ms(metadata.last_write_time())
}

#[cfg(unix)]
fn transcript_ctime_ms(metadata: &fs::Metadata) -> i128 {
    i128::from(metadata.ctime()) * 1_000 + i128::from(metadata.ctime_nsec()) / 1_000_000
}

#[cfg(windows)]
fn transcript_ctime_ms(metadata: &fs::Metadata) -> i128 {
    windows_filetime_to_unix_ms(metadata.creation_time())
}

#[cfg(windows)]
pub(crate) fn windows_filetime_to_unix_ms(filetime: u64) -> i128 {
    i128::from(filetime) / 10_000 - 11_644_473_600_000
}

/// Last ≤64 bytes before the read cursor, base64 — detects in-place rewrites
/// that preserve size and same-inode truncate+rewrite.
pub fn boundary_fingerprint(file_path: &Path, offset: u64) -> std::io::Result<String> {
    if offset == 0 {
        return Ok(String::new());
    }
    let file = File::open(file_path)?;
    let start = offset.saturating_sub(BOUNDARY_FINGERPRINT_BYTES);
    let length = (offset - start) as usize;
    let mut buffer = vec![0u8; length];
    read_exact_at(&file, &mut buffer, start)?;
    Ok(BASE64_STANDARD.encode(&buffer))
}

// ---------------------------------------------------------------------------
// Transcript path resolution
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Re-exports (Phase C2b split): external callers reached these items via
// `crate::session_chat::X` before the split into the flat session_chat_*
// family below. Keep these so every prior call site keeps compiling.
// ---------------------------------------------------------------------------
pub use crate::session_chat_decode_acp::*;
pub use crate::session_chat_decode_antigravity::*;
pub use crate::session_chat_decode_claude::*;
pub use crate::session_chat_decode_codex::*;
pub use crate::session_chat_decode_commandcode::*;
pub use crate::session_chat_decode_copilot::*;
pub use crate::session_chat_decode_cursor::*;
pub use crate::session_chat_decode_dsh::*;
pub use crate::session_chat_decode_empryo::*;
pub use crate::session_chat_decode_freebuff::*;
pub use crate::session_chat_decode_grok::*;
pub use crate::session_chat_decode_hermes::*;
pub use crate::session_chat_decode_pi::*;
pub use crate::session_chat_decode_zcode::*;
pub use crate::session_chat_follower::*;
pub use crate::session_chat_interactive::*;
pub use crate::session_chat_paths::*;
pub use crate::session_chat_stream::*;
pub use crate::session_chat_successor::*;
pub use crate::session_chat_tail::*;
