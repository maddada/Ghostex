//! The row where the agent itself moved the chat to another model.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! GitHub #2132: Claude Code can move a chat to another model after a refusal, and the chat box then named a model nobody picked. The row names the new model in its title and, under it, the reason and the model it left, in the look an automatic compaction's row has. It is a setting status, so it stays in view where the change happened instead of folding into the turn's work; a model the reader picked keeps its own "Set model to …" row.
//! SEE-ALSO: server/src/session_chat_claude_model_change.rs (where the change is read).

use ghostex_gx_protocol::{ChatMessage, ChatRole};
use serde_json::{json, Value};

use crate::transcript::noise::shown_model_name;

/// The custom message type gxserver gives the row, whose details are `from`, `to` and `category`.
pub const MODEL_REFUSAL_FALLBACK: &str = "model-refusal-fallback";

fn details(message: &ChatMessage) -> Option<&Value> {
    if message.role != ChatRole::System {
        return None;
    }
    message
        .custom_message
        .as_ref()
        .filter(|custom| custom.custom_type == MODEL_REFUSAL_FALLBACK)?
        .details
        .as_ref()
}

fn model_name(details: &Value, key: &str) -> Option<String> {
    let name = shown_model_name(details[key].as_str()?);
    (!name.is_empty()).then_some(name)
}

/// The row's title, or `None` for any other row.
pub fn model_change_label(message: &ChatMessage) -> Option<String> {
    Some(format!(
        "Claude switched to {}",
        model_name(details(message)?, "to")?
    ))
}

/// The status row of a model change: its title, and why under it (`note`).
pub fn presentation(message: &ChatMessage) -> Option<Value> {
    let label = model_change_label(message)?;
    let details = details(message)?;
    let check = match details["category"].as_str() {
        Some("cyber") => "A cybersecurity safety check",
        Some("bio") => "A biology safety check",
        // Claude adds categories over time; one without a plain word here is a safety check.
        _ => "A safety check",
    };
    let note = match model_name(details, "from") {
        Some(from) => {
            format!("{check} stopped {from}'s reply. Pick {from} in the chat box to go back.")
        }
        None => format!("{check} stopped the reply."),
    };
    Some(json!({
        "kind": "status",
        "subject": "setting",
        "label": label,
        "text": "",
        "statuses": [{ "label": label, "tone": "neutral" }],
        "note": note,
    }))
}
