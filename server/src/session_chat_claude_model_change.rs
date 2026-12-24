//! Claude Code's own record that it moved a chat to another model after a refusal.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! GitHub #2132: when the model's safeguards refuse a request, Claude Code retries it on another model and keeps the chat on that one. It says so only in a `model_refusal_fallback` system row, which the decoder dropped, so the chat box's model changed with no word about it and looked like a wrong label. The transcript writes the row's fields in camelCase and the stream in snake_case. `scope: "local"` is a subagent's or a side question's own retry, which leaves the chat's model alone; a Claude Code from before `scope` means the whole chat. Its `model_fallback` (a model that is overloaded or gone) is not read: that one is on the stream only, never in the transcript, and lasts one turn.
//! SEE-ALSO: packages/gx-chat-core/src/transcript/model_change.rs (what the chat's row says).

use std::io::{Read as _, Seek as _, SeekFrom};

use ghostex_gx_chat_core::transcript::model_change::{model_change_text, MODEL_REFUSAL_FALLBACK};
use serde_json::{json, Map, Value};

use crate::session_chat::{
    SessionChatBlock, SessionChatCustomMessage, SessionChatMessage, SessionChatRole,
    SessionChatSource,
};

/// Claude's name for the record, in its transcript and on its stream.
const MODEL_REFUSAL_FALLBACK_SUBTYPE: &str = "model_refusal_fallback";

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
        || !is("subtype", MODEL_REFUSAL_FALLBACK_SUBTYPE)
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

/// How much of a transcript's end is searched for the last change.
const TAIL_BYTES: u64 = 4 * 1024 * 1024;

/// Whether the chat whose transcript is at `path` was last moved to its model by a refusal, with no
/// `/model` typed since. BLOCKING.
pub(crate) fn runs_on_fallback_model(path: &str) -> bool {
    let Some(tail) = read_tail(path) else {
        return false;
    };
    for line in tail.lines().rev() {
        let picks_model = line.contains("<command-name>/model</command-name>");
        if !picks_model && !line.contains(MODEL_REFUSAL_FALLBACK_SUBTYPE) {
            continue;
        }
        let Ok(Value::Object(record)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if picks_model && record.get("isSidechain") != Some(&Value::Bool(true)) {
            return false;
        }
        if claude_model_change(&record).is_some() {
            return true;
        }
    }
    false
}

fn read_tail(path: &str) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The chat's row for a transcript record that reports a change. A chat from before this row shows
/// its text, so that is the row's own wording and not Claude's sentence about its safeguards.
pub(crate) fn decode_claude_model_change(
    record: &Map<String, Value>,
    id: String,
    timestamp: Option<i64>,
) -> Option<SessionChatMessage> {
    let change = claude_model_change(record)?;
    let details = json!({
        "from": change.from,
        "to": change.to,
        "category": change.category,
    });
    let text = model_change_text(&details)?;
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
            details: Some(details),
        }),
        compaction: None,
    })
}
