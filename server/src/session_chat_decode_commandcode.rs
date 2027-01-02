//! CDXC:SessionChat 2026-11-28 WHY:
//! Command Code keeps each conversation in `~/.commandcode/projects/<folder>/<session id>.jsonl`. The file is Pi's session tree (`session`, then `message`, `model_change`, `compaction` and `session_info` entries linked by `id`/`parentId`), but each message holds Anthropic content blocks (`text`, `thinking`, `tool_use`, `tool_result`, `image`) and tool results come back as user messages. So the tree is read by the Pi tree reader (`read_pi_session_chat_transcript_tail_file`) and the blocks by the Claude block mapper (`claude_content_block`).
//! SEE-ALSO: server/src/session_chat_commandcode.rs finds a session's file.

use serde_json::{Map, Value};

use crate::session_chat::*;
use crate::session_chat_decode_claude::claude_content_block;

/// Who wrote a user message (`message.meta.source`): `user`, `followup` and `steering` are what
/// the person typed, `tool` carries tool results. A user message without a source is a notice the
/// CLI wrote itself (an API error, "Insufficient credits") or, with `isSummary`, the summary a
/// compaction hands the model, which the `compaction` entry already shows.
fn user_source(message: &Map<String, Value>) -> Option<&str> {
    as_record(message.get("meta"))
        .and_then(|meta| meta.get("source"))
        .and_then(Value::as_str)
}

fn is_compaction_summary(message: &Map<String, Value>) -> bool {
    as_record(message.get("meta")).and_then(|meta| meta.get("isSummary"))
        == Some(&Value::Bool(true))
}

/// The visible blocks and the thinking of one message's content, in order.
fn commandcode_content(
    content: Option<&Value>,
    written_at: Option<i64>,
    pictures: DecodePictures,
) -> (Vec<SessionChatBlock>, Vec<SessionChatBlock>) {
    let mut visible = Vec::new();
    let mut reasoning = Vec::new();
    let Some(Value::Array(items)) = content else {
        if let Some(Value::String(text)) = content {
            if !text.trim().is_empty() {
                visible.push(text_block(text.clone()));
            }
        }
        return (visible, reasoning);
    };
    for record in items.iter().filter_map(Value::as_object) {
        let is_thinking = record.get("type").and_then(Value::as_str) == Some("thinking");
        let Some(block) = claude_content_block(record) else {
            continue;
        };
        if is_thinking {
            reasoning.push(block);
            continue;
        }
        visible.push(block);
        if record.get("type").and_then(Value::as_str) == Some("tool_result") {
            visible.extend(tool_result_pictures(record.get("content"), pictures));
            visible.extend(crate::session_chat_sounds::tool_result_sounds(
                record.get("content"),
                crate::session_chat_sounds::SoundsOf::AnyTool,
                written_at,
            ));
        }
    }
    (visible, reasoning)
}

fn transcript_message(
    id: String,
    role: SessionChatRole,
    blocks: Vec<SessionChatBlock>,
    timestamp: Option<i64>,
) -> SessionChatMessage {
    SessionChatMessage {
        id,
        role,
        blocks,
        timestamp,
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    }
}

/// Every chat row one Command Code entry holds, in display order. An assistant message mixes
/// thinking with its reply and tool calls, so its thinking becomes a Reasoning row ahead of it,
/// stamped a millisecond earlier, as Pi's entries are split (`decode_pi_transcript_entry`).
pub fn decode_commandcode_transcript_entry(
    line: &str,
    fallback_id: &str,
) -> Vec<SessionChatMessage> {
    let Some(record) = parse_json_object(line) else {
        return Vec::new();
    };
    decode_commandcode_transcript_entry_record(&record, fallback_id)
}

/// [`decode_commandcode_transcript_entry`] with explicit picture handling.
pub fn decode_commandcode_transcript_entry_with_pictures(
    line: &str,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Vec<SessionChatMessage> {
    let Some(record) = parse_json_object(line) else {
        return Vec::new();
    };
    decode_commandcode_transcript_entry_record_with_pictures(&record, fallback_id, pictures)
}

/// Same as [`decode_commandcode_transcript_entry`] for a record the caller already parsed.
pub(crate) fn decode_commandcode_transcript_entry_record(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Vec<SessionChatMessage> {
    decode_commandcode_transcript_entry_record_with_pictures(
        record,
        fallback_id,
        DecodePictures::Skip,
    )
}

/// Same as [`decode_commandcode_transcript_entry_record`] with explicit picture handling.
pub(crate) fn decode_commandcode_transcript_entry_record_with_pictures(
    record: &Map<String, Value>,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Vec<SessionChatMessage> {
    let id = extract_string(record.get("id")).unwrap_or_else(|| fallback_id.to_string());
    let timestamp = parse_timestamp(record.get("timestamp"));
    match record.get("type").and_then(Value::as_str) {
        Some("compaction") => extract_string(record.get("summary"))
            .map(|summary| {
                vec![SessionChatMessage {
                    // Command Code records how large the conversation was before it compacted.
                    compaction: SessionChatCompaction::from_counts(
                        record.get("tokensBefore").and_then(Value::as_u64),
                        None,
                    ),
                    ..transcript_message(
                        id,
                        SessionChatRole::System,
                        vec![text_block(summary)],
                        timestamp,
                    )
                }]
            })
            .unwrap_or_default(),
        Some("message") => {
            let Some(message) = as_record(record.get("message")) else {
                return Vec::new();
            };
            let (blocks, reasoning) =
                commandcode_content(message.get("content"), timestamp, pictures);
            match message.get("role").and_then(Value::as_str) {
                Some("user") => {
                    if blocks.is_empty() || is_compaction_summary(message) {
                        return Vec::new();
                    }
                    let role = match user_source(message) {
                        Some("tool") => SessionChatRole::Tool,
                        Some(_) => SessionChatRole::User,
                        None => SessionChatRole::System,
                    };
                    vec![transcript_message(id, role, blocks, timestamp)]
                }
                Some("assistant") => {
                    let mut rows = Vec::new();
                    if !reasoning.is_empty() {
                        let role_only_reasoning = blocks.is_empty();
                        rows.push(transcript_message(
                            if role_only_reasoning {
                                id.clone()
                            } else {
                                format!("{id}:thinking")
                            },
                            SessionChatRole::Reasoning,
                            reasoning,
                            if role_only_reasoning {
                                timestamp
                            } else {
                                timestamp.map(|timestamp| timestamp - 1)
                            },
                        ));
                    }
                    if !blocks.is_empty() {
                        rows.push(transcript_message(
                            id,
                            SessionChatRole::Assistant,
                            blocks,
                            timestamp,
                        ));
                    }
                    rows
                }
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// The one row the line-local readers (the send watchdog) see: an entry's last row.
pub fn decode_commandcode_transcript_line(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_commandcode_transcript_entry(line, fallback_id).pop()
}

/// [`decode_commandcode_transcript_line`] saving inline tool pictures to `<data>/i/`.
pub fn decode_commandcode_transcript_line_saving_pictures(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    let record = parse_json_object(line)?;
    decode_commandcode_transcript_entry_record_with_pictures(
        &record,
        fallback_id,
        DecodePictures::Save,
    )
    .pop()
}

/// [`decode_commandcode_transcript_line`] resolving only already-saved `<data>/i/` pictures.
pub fn decode_commandcode_transcript_line_existing_pictures(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    let record = parse_json_object(line)?;
    decode_commandcode_transcript_entry_record_with_pictures(
        &record,
        fallback_id,
        DecodePictures::ExistingOnly,
    )
    .pop()
}

/// Command Code writes no turn markers: a message the person sent opens a turn, and an assistant
/// message that calls no tool, or a notice the CLI wrote itself (an API error), closes it. A turn
/// stopped before the model said anything ends with an assistant message without content.
pub fn decode_commandcode_turn_lifecycle(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    decode_commandcode_turn_lifecycle_record(&parse_json_object(line)?, fallback_id)
}

/// Same as [`decode_commandcode_turn_lifecycle`] for a record the caller already parsed.
pub(crate) fn decode_commandcode_turn_lifecycle_record(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    if record.get("type").and_then(Value::as_str) != Some("message") {
        return None;
    }
    let message = as_record(record.get("message"))?;
    let calls_a_tool = || {
        message
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.get("type").and_then(Value::as_str) == Some("tool_use"))
            })
    };
    // A reply can be plain text instead of a list of blocks (`commandcode_content` shows both).
    let has_content = match message.get("content") {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        _ => false,
    };
    let state = match message.get("role").and_then(Value::as_str)? {
        "user" if is_compaction_summary(message) => return None,
        "user" => match user_source(message) {
            Some("tool") => return None,
            Some(_) => SessionChatTurnLifecycleState::Working,
            None => SessionChatTurnLifecycleState::Completed,
        },
        "assistant" if !has_content => SessionChatTurnLifecycleState::Interrupted,
        "assistant" if !calls_a_tool() => SessionChatTurnLifecycleState::Completed,
        _ => return None,
    };
    Some(SessionChatTurnLifecycle {
        state,
        turn_id: extract_string(record.get("id")).unwrap_or_else(|| fallback_id.to_string()),
        timestamp: parse_timestamp(record.get("timestamp")),
    })
}
