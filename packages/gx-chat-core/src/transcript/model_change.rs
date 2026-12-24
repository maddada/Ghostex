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

/// The same row when the organization's settings do not allow the model that was asked for (`from`).
/// It has a type of its own because a chat from before it would give a safety check as the reason;
/// that one shows the message's text instead.
///
/// CDXC:SessionChat 2026-12-24 DECISION:
/// User (Q2705, T3 Code comparison page, "A note when your organization does not allow a model"): the chat says that Claude uses another model because of the organization, in the same row as after a safety check, instead of Claude's own sentence with raw model names.
pub const MODEL_RESTRICTION: &str = "model-restriction";

/// The `reason` in a restriction's details.
pub const ORGANIZATION: &str = "organization";

fn details(message: &ChatMessage) -> Option<&Value> {
    if message.role != ChatRole::System {
        return None;
    }
    message
        .custom_message
        .as_ref()
        .filter(|custom| {
            [MODEL_REFUSAL_FALLBACK, MODEL_RESTRICTION].contains(&custom.custom_type.as_str())
        })?
        .details
        .as_ref()
}

fn model_name(details: &Value, key: &str) -> Option<String> {
    let name = shown_model_name(details[key].as_str()?);
    // Claude names the model it was asked for the way it was asked: "opus[1m]" for "Opus".
    let name = name.split('[').next().unwrap_or_default().trim();
    let mut letters = name.chars();
    let first = letters.next()?;
    Some(format!("{}{}", first.to_uppercase(), letters.as_str()))
}

/// The row's title, or `None` for any other row.
pub fn model_change_label(message: &ChatMessage) -> Option<String> {
    title(details(message)?)
}

fn title(details: &Value) -> Option<String> {
    Some(format!("Claude switched to {}", model_name(details, "to")?))
}

/// Why it moved, and how to go back when that is possible.
fn note(details: &Value) -> String {
    if details["reason"] == ORGANIZATION {
        return match model_name(details, "from") {
            Some(from) => format!("Your organization doesn't allow {from}."),
            None => "Your organization doesn't allow the model you picked.".to_string(),
        };
    }
    let check = match details["category"].as_str() {
        Some("cyber") => "A cybersecurity safety check",
        Some("bio") => "A biology safety check",
        // Claude adds categories over time; one without a plain word here is a safety check.
        _ => "A safety check",
    };
    match model_name(details, "from") {
        Some(from) => {
            format!("{check} stopped {from}'s reply. Pick {from} in the chat box to go back.")
        }
        None => {
            format!("{check} stopped the reply. Pick your old model in the chat box to go back.")
        }
    }
}

/// The row as one line of text, for a chat from before this row, which shows the message's text.
pub fn model_change_text(details: &Value) -> Option<String> {
    Some(format!("{}. {}", title(details)?, note(details)))
}

/// The status row of a model change: its title, and why under it (`note`).
pub fn presentation(message: &ChatMessage) -> Option<Value> {
    let details = details(message)?;
    let label = title(details)?;
    Some(json!({
        "kind": "status",
        "subject": "setting",
        "label": label,
        "text": "",
        "statuses": [{ "label": label, "tone": "neutral" }],
        "note": note(details),
    }))
}
