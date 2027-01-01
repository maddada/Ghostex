//! The row that says a safety check stopped a helper agent, right after the helper's own result.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! A chat whose own reply is stopped waits and asks (server/src/model_switch_question.rs), but Claude Code never asks for a helper agent: the helper ends with an error, and the agent that started it carries on. That error is folded into the turn's work, so the reader saw a normal answer with a part missing. The row stays in view where it happened, like a model Claude changed by itself (`model_change.rs`).
//! SEE-ALSO: packages/i18n/src/sent.rs and the phone's src/copy/chatNotes.ts (the translations).

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource, CustomMessage};
use serde_json::{json, Value};

use crate::state::ChatRow;

const HELPER_STOPPED: &str = "helper-stopped";
const LABEL: &str = "A safety check stopped a helper";
const NOTE: &str = "Its part of the work may be missing. Check the answer before you use it.";

/// How Claude Code starts the result of a helper that ended with an API error.
const ENDED_EARLY: &str = "Agent terminated early due to an API error";
const FLAGGED: &str = "safeguards flagged this message";

/// Whether `message` is the result of a helper a safety check stopped: its tool result, or the
/// harness notification a helper in the background ends with.
fn reports_stop(message: &ChatMessage) -> bool {
    message.blocks.iter().any(|block| match block {
        ChatBlock::ToolResult {
            output,
            is_error: Some(true),
            ..
        } => output.starts_with(ENDED_EARLY) && output.contains(FLAGGED),
        ChatBlock::Text { text } if message.role == ChatRole::User => {
            text.trim_start().starts_with("<task-notification>")
                && crate::transcript::noise::parse_task_notifications(text)
                    .iter()
                    .any(|row| row.label.contains(ENDED_EARLY) && row.label.contains(FLAGGED))
        }
        _ => false,
    })
}

/// `transcript` with the row after each such result.
pub fn with_helper_stop_rows(transcript: Vec<ChatRow>) -> Vec<ChatRow> {
    if !transcript.iter().any(|message| reports_stop(message)) {
        return transcript;
    }
    let mut rows = Vec::with_capacity(transcript.len() + 1);
    for message in transcript {
        let stopped = reports_stop(&message).then(|| helper_stop_row(&message));
        rows.push(message);
        rows.extend(stopped);
    }
    rows
}

fn helper_stop_row(result: &ChatMessage) -> ChatRow {
    std::sync::Arc::new(ChatMessage {
        id: format!("{HELPER_STOPPED}:{}", result.id),
        role: ChatRole::System,
        blocks: vec![ChatBlock::Text {
            text: format!("{LABEL}. {NOTE}"),
        }],
        async_questions: None,
        timestamp: result.timestamp,
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: Some(CustomMessage {
            custom_type: HELPER_STOPPED.to_string(),
            details: None,
        }),
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    })
}

/// The row's title, or `None` for any other row.
pub fn helper_stop_label(message: &ChatMessage) -> Option<String> {
    (message.role == ChatRole::System
        && message
            .custom_message
            .as_ref()
            .is_some_and(|custom| custom.custom_type == HELPER_STOPPED))
    .then(|| LABEL.to_string())
}

/// The status row, with what it means under it.
pub fn presentation(message: &ChatMessage) -> Option<Value> {
    let label = helper_stop_label(message)?;
    Some(json!({
        "kind": "status",
        "subject": "setting",
        "label": label,
        "text": "",
        "statuses": [{ "label": label, "tone": "neutral" }],
        "note": NOTE,
    }))
}
