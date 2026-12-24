//! Claude Code's own record that it moved a chat to another model after a refusal.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! GitHub #2132: when the model's safeguards refuse a request, Claude Code retries it on another model and keeps the chat on that one. It says so only in a `model_refusal_fallback` system row, which the decoder dropped, so the chat box's model changed with no word about it and looked like a wrong label. The transcript writes the row's fields in camelCase and the stream in snake_case. `scope: "local"` is a subagent's or a side question's own retry, which leaves the chat's model alone; a Claude Code from before `scope` means the whole chat. Its `model_fallback` (a model that is overloaded or gone) is not read: that one is on the stream only, never in the transcript, and lasts one turn.
//! SEE-ALSO: packages/gx-chat-core/src/transcript/model_change.rs (what the chat's row says).

use ghostex_gx_chat_core::transcript::model_change::MODEL_REFUSAL_FALLBACK;
use serde_json::{json, Map, Value};

use crate::session_chat::{
    SessionChatBlock, SessionChatCustomMessage, SessionChatMessage, SessionChatRole,
    SessionChatSource,
};

/// The model change a `model_refusal_fallback` row or stream message reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClaudeModelChange {
    pub from: Option<String>,
    pub to: String,
    /// What the refusal was about, in Claude's word for it (`cyber`, `bio`, …).
    pub category: Option<String>,
}

/// The change `record` reports for the chat itself, or `None` for any other record.
pub(crate) fn claude_model_change(record: &Map<String, Value>) -> Option<ClaudeModelChange> {
    let text = |camel: &str, snake: &str| {
        record
            .get(camel)
            .or_else(|| record.get(snake))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let is = |key: &str, value: &str| record.get(key).and_then(Value::as_str) == Some(value);
    if !is("type", "system")
        || !is("subtype", "model_refusal_fallback")
        || is("scope", "local")
        || record.get("isSidechain") == Some(&Value::Bool(true))
        // Older versions also wrote `revert` and `sticky` about a change already reported.
        || record.get("direction").is_some_and(|value| value != "retry")
    {
        return None;
    }
    Some(ClaudeModelChange {
        from: text("originalModel", "original_model"),
        to: text("fallbackModel", "fallback_model")?,
        category: text("apiRefusalCategory", "api_refusal_category"),
    })
}

/// The chat's row for a transcript record that reports a change. Its text is Claude's own words,
/// which a chat from before this row shows as they are.
pub(crate) fn decode_claude_model_change(
    record: &Map<String, Value>,
    id: String,
    timestamp: Option<i64>,
) -> Option<SessionChatMessage> {
    let change = claude_model_change(record)?;
    let text = record
        .get("content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|content| !content.is_empty())
        .map_or_else(|| format!("Switched to {}.", change.to), str::to_string);
    Some(SessionChatMessage {
        id,
        role: SessionChatRole::System,
        blocks: vec![SessionChatBlock::Text { text }],
        timestamp,
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: Some(SessionChatCustomMessage {
            custom_type: MODEL_REFUSAL_FALLBACK.to_string(),
            details: Some(json!({
                "from": change.from,
                "to": change.to,
                "category": change.category,
            })),
        }),
        compaction: None,
    })
}
