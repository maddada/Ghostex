//! The row where the agent itself moved the chat to another model.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! GitHub #2132: Claude Code can move a chat to another model after a refusal, and the chat box then named a model nobody picked. The row names both models in its title and, under it, the reason, in the look an automatic compaction's row has. It is a setting status, so it stays in view where the change happened instead of folding into the turn's work.
//!
//! CDXC:SessionChat 2026-12-25 DECISION:
//! User, after a chat ran on Haiku for 14 hours unseen: a chat's model must never change by accident, and a change always shows in the chat as one quiet line, "Model changed from Opus 5.6 to Haiku 5.5", with a one-click way back, whoever changed it: a pick, `/model` in the terminal, a limit or a refusal. The way back restores the reasoning level too, sits on the newest change only while the chat still runs that model, and is not offered on the change that went back.
//! SEE-ALSO: server/src/session_chat_claude_model_change.rs (where a refusal is read) and server/src/session_chat_model_trail.rs (where every other change is recorded).

use std::sync::Arc;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};
use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::menus::picker::{ModelPickerSelection, ModelSelectionScope};
use crate::state::{ChatContext, ChatRow, ChatState};
use crate::transcript::foreign::effort_label;
use crate::transcript::noise::{model_named_by_output, shown_model_name};

/// The custom message type gxserver gives the row of any other change. Its details are `from`,
/// `fromEffort`, `to`, `toEffort` and `scope` (`session`, or `default` when the pick was saved for
/// new chats too), and `fromName` and `toName`, what the model list called them that day ("opus" moves to newer models). The row's text stays the agent's own "Set model to …", which a chat from before
/// this type shows.
pub const MODEL_CHANGE: &str = "model-change";

/// Where [`stamp_go_back`] marks the one row that offers the way back.
const GO_BACK: &str = "goBack";

/// Where [`stamp_go_back`] marks the one row that warns about the model the coordinator is on.
const ADVICE: &str = "coordinatorAdvice";

/// CDXC:Coordinators 2026-12-25 DECISION:
/// User (Q2820, a coordinator that lands on a smaller model): it carries on with only the line in the chat, and "Warn that this will degrade the experience and say that they should use a minimum of Sonnet or Terra level model at High effort for the coordinator (Opus/Sol level does best)." The warning belongs to a change of model; the amber pill on Low effort keeps its own rule (gx-protocol coordinator.rs, 2026-12-07).
const COORDINATOR_ADVICE: &str = "The coordinator will work less well. Use at least Sonnet or Terra at High effort; Opus or Sol does best.";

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
    let custom = message.custom_message.as_ref()?;
    let ours = match message.role {
        ChatRole::System => {
            [MODEL_REFUSAL_FALLBACK, MODEL_RESTRICTION].contains(&custom.custom_type.as_str())
        }
        ChatRole::User => custom.custom_type == MODEL_CHANGE,
        _ => false,
    };
    custom.details.as_ref().filter(|_| ours)
}

fn is_plain_change(message: &ChatMessage) -> bool {
    message
        .custom_message
        .as_ref()
        .is_some_and(|custom| custom.custom_type == MODEL_CHANGE)
}

/// The model a row says the chat moved to, as the chat names it: a recorded change, or an agent's
/// own "Set model to …" output. gxserver pairs its record of a change with that row by it.
pub fn model_moved_to(message: &ChatMessage) -> Option<String> {
    if let Some(details) = details(message) {
        return (details["reason"] != ORGANIZATION)
            .then(|| model_name(details, "to"))
            .flatten();
    }
    if message.role != ChatRole::User {
        return None;
    }
    let text = message
        .blocks
        .iter()
        .filter_map(|block| match block {
            ChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    text.trim_start()
        .starts_with("<local-command-stdout")
        .then(|| model_named_by_output(&text))
        .flatten()
}

/// Whether two names or ids are the same model to the reader (an alias, a full id, a 1M window).
pub fn same_model(left: &str, right: &str) -> bool {
    let name = |raw: &str| model_name(&json!({ "m": raw }), "m");
    name(left) == name(right)
}

fn model_name(details: &Value, key: &str) -> Option<String> {
    let named = details[format!("{key}Name")].as_str();
    let name = shown_model_name(named.or_else(|| details[key].as_str())?);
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
    let to = model_name(details, "to")?;
    if details["reason"] == ORGANIZATION {
        return Some(format!("Claude switched to {to}"));
    }
    let moved = match model_name(details, "from") {
        Some(from) => format!("Model changed from {from} to {to}"),
        None => format!("Model changed to {to}"),
    };
    // The level is said only when it moved along with the model.
    Some(match details["toEffort"].as_str() {
        Some(effort)
            if !effort.is_empty()
                && details["fromEffort"]
                    .as_str()
                    .is_some_and(|from| from != effort) =>
        {
            format!("{moved} with {} effort", effort_label(effort))
        }
        _ => moved,
    })
}

/// Why it moved.
fn why(details: &Value) -> String {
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
        Some(from) => format!("{check} stopped {from}'s reply."),
        None => format!("{check} stopped the reply."),
    }
}

/// [`why`], and how to go back for a row without the button for it.
fn note(details: &Value) -> String {
    let why = why(details);
    if details["reason"] == ORGANIZATION || details[GO_BACK] == true {
        return why;
    }
    match model_name(details, "from") {
        Some(from) => format!("{why} Pick {from} in the chat box to go back."),
        None => format!("{why} Pick your old model in the chat box to go back."),
    }
}

/// The row as one line of text, for a chat from before this row, which shows the message's text.
pub fn model_change_text(details: &Value) -> Option<String> {
    Some(format!("{}. {}", title(details)?, note(details)))
}

/// The status row of a model change: its title, why under it (`note`, when Claude moved it), and
/// `goBack`, the way back (`label` and the `command` a press sends).
pub fn presentation(message: &ChatMessage) -> Option<Value> {
    let details = details(message)?;
    let label = title(details)?;
    Some(json!({
        "kind": "status",
        "subject": "setting",
        "label": label,
        "text": "",
        "statuses": [{ "label": label, "tone": "neutral" }],
        "note": noted(message, details),
        "goBack": go_back(message, details),
    }))
}

fn noted(message: &ChatMessage, details: &Value) -> String {
    let why = (!is_plain_change(message)).then(|| note(details));
    let default_kept =
        (details["defaultKept"] == true).then(|| "Codex kept its default.".to_string());
    let advice = (details[ADVICE] == true).then(|| COORDINATOR_ADVICE.to_string());
    why.into_iter()
        .chain(default_kept)
        .chain(advice)
        .collect::<Vec<_>>()
        .join(" ")
}

fn go_back(message: &ChatMessage, details: &Value) -> Option<Value> {
    if details[GO_BACK] != true {
        return None;
    }
    Some(json!({
        "label": format!("Go back to {}", model_name(details, "from")?),
        "command": { "type": "goBackToModel", "id": message.id },
    }))
}

/// The model the chat runs now, as its pill names it (a pick on its way included), so the way back
/// goes away the moment it is pressed.
pub fn running_model(state: &ChatState) -> Option<String> {
    let menu = state
        .pickers
        .model_menu_context
        .as_ref()
        .filter(|menu| !menu.draft)?;
    let value = menu.model_value.clone()?;
    let label = menu.provider.and_then(|provider| {
        let agent = state.menus.model_catalog.agents.get(provider.as_str())?;
        let model = agent.models.iter().find(|model| model.value == value)?;
        Some(model.label.clone())
    });
    Some(label.unwrap_or(value))
}

/// Whether this is a coordinator's chat on less than a Sonnet or Terra level model at High effort.
/// A stronger model counts at any level, and a level not known yet is no reason.
pub fn below_coordinator_minimum(state: &ChatState) -> bool {
    if !crate::extras::coordinator_threads::is_coordinator(
        state.session.coordinator_threads.as_deref(),
    ) {
        return false;
    }
    let effort = state
        .pickers
        .model_menu_context
        .as_ref()
        .and_then(|menu| menu.effort_value.as_deref())
        .unwrap_or_default();
    running_model(state).is_some_and(|model| {
        let model = model.to_ascii_lowercase();
        let is = |names: &[&str]| {
            model
                .split(|letter: char| !letter.is_ascii_alphanumeric())
                .any(|word| names.contains(&word))
        };
        is(&["haiku", "luna", "mini", "nano", "lite", "flash"])
            || (is(&["sonnet", "terra"]) && ["none", "minimal", "low", "medium"].contains(&effort))
    })
}

/// Whether the change's `key` side is the model called `name`.
fn is_model(details: &Value, key: &str, name: &str) -> bool {
    model_name(details, key).is_some_and(|it| same_model(&it, name))
        || details[key].as_str().is_some_and(|it| same_model(it, name))
}

/// Whether a list extended by `rows` has to be stamped again from its start.
pub fn any_change(rows: &[ChatRow]) -> bool {
    rows.iter().any(|row| details(row).is_some())
}

/// Marks the newest change with the way back while the chat runs on the model it moved to, and with
/// the coordinator's warning when that model is `below` what a coordinator needs.
pub fn stamp_go_back(rows: &mut [ChatRow], running: Option<&str>, below: bool) {
    let warned = rows
        .iter()
        .rposition(|row| details(row).is_some())
        .filter(|at| {
            below
                && details(&rows[*at]).is_some_and(|details| {
                    running.is_some_and(|running| is_model(details, "to", running))
                })
        });
    let mut changes = rows
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| details(row).is_some());
    let newest = changes.next().and_then(|(at, row)| {
        let details = details(row)?;
        let (from, to) = (model_name(details, "from")?, model_name(details, "to")?);
        let went_back = changes.next().is_some_and(|(_, previous)| {
            self::details(previous).is_some_and(|previous| {
                is_model(previous, "from", &to) && is_model(previous, "to", &from)
            })
        });
        (!went_back
            && details["reason"] != ORGANIZATION
            && from != to
            && running.is_some_and(|running| is_model(details, "to", running)))
        .then_some(at)
    });
    for (at, row) in rows.iter_mut().enumerate() {
        let offered = Some(at) == newest;
        let advised = Some(at) == warned;
        if details(row).is_none_or(|details| {
            (details[GO_BACK] == true) == offered && (details[ADVICE] == true) == advised
        }) {
            continue;
        }
        if let Some(details) = Arc::make_mut(row)
            .custom_message
            .as_mut()
            .and_then(|custom| custom.details.as_mut())
        {
            details[GO_BACK] = json!(offered);
            details[ADVICE] = json!(advised);
        }
    }
}

/// `goBackToModel`: picks the model and level the change left, for this chat or for new chats too,
/// as the change itself was.
pub fn go_back_to_model(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let id = action
        .param("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(details) = state
        .messages
        .composed
        .iter()
        .find(|row| row.id == id)
        .and_then(|row| details(row).cloned())
    else {
        return Vec::new();
    };
    let Some(from) = details["from"].as_str() else {
        return Vec::new();
    };
    let Some(provider) = state
        .pickers
        .model_menu_context
        .as_ref()
        .and_then(|menu| menu.provider)
    else {
        return Vec::new();
    };
    // A refusal names the model by the id Claude ran, which the pick takes in the catalog's words.
    let model = state
        .menus
        .model_catalog
        .agents
        .get(provider.as_str())
        .and_then(|agent| {
            let models = &agent.models;
            models.iter().find(|model| model.value == from).or_else(|| {
                models.iter().find(|model| {
                    is_model(&details, "from", &model.value)
                        || is_model(&details, "from", &model.label)
                })
            })
        })
        .map_or_else(|| from.to_string(), |model| model.value.clone());
    let scope = if details["scope"] == "default"
        || !crate::menus::picker::model_picker::model_picker_supports_session_scope(provider)
    {
        ModelSelectionScope::Default
    } else {
        ModelSelectionScope::Session
    };
    crate::menus::picker::settle::queue_model_selection(
        state,
        ModelPickerSelection {
            model,
            effort: details["fromEffort"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        },
        Some(provider),
        scope,
        context.random_id(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_kept_adds_note_under_model_change_row() {
        let message: ChatMessage = serde_json::from_value(json!({
            "id": "local-command:1",
            "role": "user",
            "blocks": [],
            "timestamp": 1_000,
            "source": "transcript",
            "customMessage": {
                "customType": MODEL_CHANGE,
                "details": {
                    "from": "gpt-6.1-terra",
                    "fromName": "GPT-6.1 Terra",
                    "to": "gpt-6.3-astra",
                    "toName": "GPT-6.3 Astra",
                    "fromEffort": "high",
                    "toEffort": "ultra",
                    "scope": "session",
                    "defaultKept": true,
                },
            },
        }))
        .expect("model change message");
        let row = presentation(&message).expect("model change presentation");
        assert_eq!(row["note"], "Codex kept its default.");
    }
}
