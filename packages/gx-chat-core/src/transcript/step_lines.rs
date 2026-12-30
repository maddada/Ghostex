//! The one-line updates Ghostex writes into a coordinator's chat: what finished, what was answered
//! and where running work stands. They come with the coordinator's work items (`work.stepLines`) and
//! are placed by time, so nothing is written to the transcript and no agent is woken.
//!
//! CDXC:Coordinators 2026-12-30 SEE-ALSO: server/src/coordinators/step_lines.rs (the user's
//! decision, what gets a line and how often).

use std::sync::Arc;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource};
use serde_json::Value;

use crate::state::{ChatRow, ChatState};

const STEP_LINE_ID_PREFIX: &str = "step-line:";

/// Whether `message` is one of Ghostex's own one-line updates.
pub fn is_step_line(message: &ChatMessage) -> bool {
    message.role == ChatRole::Assistant && is_step_line_id(&message.id)
}

pub(crate) fn is_step_line_id(id: &str) -> bool {
    id.starts_with(STEP_LINE_ID_PREFIX)
}

/// Whether Ghostex placed `message` into the chat by its time, in the agent's column but not from
/// the agent: what a thread sent to the Inbox, its Live page (`inbox_deliveries.rs`) or a one-line
/// update.
pub fn is_placed_row(message: &ChatMessage) -> bool {
    crate::transcript::inbox_deliveries::is_delivered_row(message) || is_step_line(message)
}

fn lines_of(state: &ChatState) -> &[Value] {
    crate::extras::work_source::work_of(state)
        .and_then(|work| work["stepLines"].as_array())
        .map_or(&[], Vec::as_slice)
}

/// What the lines of a chat are, for the composition's keys. A line never changes once written and
/// the oldest ones go first, so how many there are and the newest one's time name them all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepLinesKey {
    count: usize,
    /// Epoch ms.
    pub newest_at: Option<i64>,
    /// Older rows are still to be loaded, and the lines among them come with them.
    has_more: bool,
}

impl StepLinesKey {
    pub fn of(state: &ChatState) -> Self {
        let lines = lines_of(state);
        let Some(newest) = lines.last() else {
            return Self::default();
        };
        Self {
            count: lines.len(),
            newest_at: newest["at"].as_i64(),
            has_more: state.messages.has_more,
        }
    }
}

/// `transcript` with the chat's one-line updates in it, each before the first row written after it.
/// Those older than the loaded rows are left out until the older rows are there too.
pub fn with_step_line_rows(transcript: Vec<ChatRow>, state: &ChatState) -> Vec<ChatRow> {
    let lines = lines_of(state);
    let Some(first_at) = transcript.iter().find_map(|row| row.timestamp) else {
        return transcript;
    };
    let mut next = lines
        .iter()
        .filter_map(|line| Some((line["at"].as_i64()?, line["text"].as_str()?)))
        .filter(|(at, _)| !state.messages.has_more || *at >= first_at)
        .map(|(at, text)| step_line_row(at, text))
        .peekable();
    if next.peek().is_none() {
        return transcript;
    }
    let mut out = Vec::with_capacity(transcript.len() + lines.len());
    for row in transcript {
        if row.timestamp.is_some() {
            while let Some(line) = next.next_if(|line| line.timestamp < row.timestamp) {
                out.push(line);
            }
        }
        out.push(row);
    }
    out.extend(next);
    out
}

fn step_line_row(at: i64, text: &str) -> ChatRow {
    Arc::new(ChatMessage {
        id: format!("{STEP_LINE_ID_PREFIX}{at}"),
        role: ChatRole::Assistant,
        blocks: vec![ChatBlock::Text {
            text: text.to_string(),
        }],
        async_questions: None,
        timestamp: Some(at),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: None,
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    })
}
