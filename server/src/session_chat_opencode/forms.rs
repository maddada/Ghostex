//! OpenCode's forms as the chat's question card, and the card's answers as the form's reply: for
//! the Native host (acp/driver_opencode/) and the Terminal-based chat (`prompts.rs`) alike.
//!
//! CDXC:SessionChat 2026-12-27 WHY:
//! What OpenCode 2.6.5 sends and takes, read from its server: its own question tool puts the
//! question in a field's `description` and a short name in `title`; `when` is a list of conditions
//! that must all hold; a field whose conditions don't hold must not be in the reply ("Form field
//! is not active"), a required one that is asked must be; an `external` field is a page to open,
//! answered with `true` once done; and a hidden field's default is not filled in by the server.
//! A form an MCP server asks for belongs to the session `global`, not to the chat
//! ([`GLOBAL_SESSION`]), and carries its words in `metadata.message`.

use serde_json::{json, Map, Value};

use crate::session_chat::*;

/// The session id of a form no session asked for: what an MCP server's elicitation comes with.
/// Its calls name the folder in the `x-opencode-directory` header.
pub(crate) const GLOBAL_SESSION: &str = "global";

/// What the card's answers mean for the form.
#[derive(Debug, PartialEq)]
pub(crate) enum FormReply {
    /// The body of `POST …/form/<id>/reply`.
    Answer(Value),
    /// The person chose Cancel on a page they had to open: `DELETE …/form/<id>`.
    Cancel,
}

fn fields(form: &Value) -> impl Iterator<Item = &Value> {
    form["fields"].as_array().into_iter().flatten()
}

/// The fields the card asks, one question each: all but the `hidden` ones.
fn is_asked(field: &Value) -> bool {
    field["hidden"] != true
}

/// Whether every field is hidden, so [`form_reply`] answers the form without asking.
pub(crate) fn asks_nothing(form: &Value) -> bool {
    !fields(form).any(is_asked)
}

fn conditions(field: &Value) -> Vec<&Value> {
    match &field["when"] {
        Value::Array(all) => all.iter().filter(|when| when.is_object()).collect(),
        when if when.is_object() => vec![when],
        _ => Vec::new(),
    }
}

/// Whether a field with conditions (`{key, op: eq|neq, value}`) applies given the answers so far; a
/// multiselect answer matches when it holds the value.
fn conditions_hold(field: &Value, answers: &Map<String, Value>) -> bool {
    conditions(field).into_iter().all(|when| {
        let Some(answer) = when["key"].as_str().and_then(|key| answers.get(key)) else {
            return false;
        };
        let equal = match answer {
            Value::Array(values) => values.contains(&when["value"]),
            other => other == &when["value"],
        };
        equal != (when["op"] == "neq")
    })
}

fn condition_label(form: &Value, field: &Value) -> Option<String> {
    let all: Vec<String> = conditions(field)
        .into_iter()
        .filter_map(|when| {
            let key = when["key"].as_str()?;
            let name = fields(form)
                .find(|other| other["key"] == key)
                .and_then(|other| other["title"].as_str())
                .unwrap_or(key);
            let value = match &when["value"] {
                Value::Bool(true) => "Yes".to_string(),
                Value::Bool(false) => "No".to_string(),
                Value::String(value) => value.clone(),
                value => value.to_string(),
            };
            let verb = if when["op"] == "neq" { "is not" } else { "is" };
            Some(format!("\u{201c}{name}\u{201d} {verb} {value}"))
        })
        .collect();
    (!all.is_empty()).then(|| format!("only when {}", all.join(" and ")))
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// What a field is called in a message about it.
fn field_name(field: &Value) -> &str {
    text(field, "title")
        .or_else(|| text(field, "description"))
        .or_else(|| text(field, "key"))
        .unwrap_or("this question")
}

/// `Demo: Pick deploy settings`, what an MCP server asks for before its form's own fields.
fn lead(form: &Value) -> Option<String> {
    let message = text(&form["metadata"], "message")?;
    Some(match text(&form["metadata"], "server") {
        Some(server) => format!("{server}: {message}"),
        None => message.to_string(),
    })
}

fn option(label: &str, description: Option<&str>) -> SessionChatQuestionOption {
    SessionChatQuestionOption {
        label: label.to_string(),
        description: description.map(str::to_string),
        preview: None,
    }
}

/// The card for one OpenCode form (a `/form` row, or the form a `form.created` event carries);
/// `None` for a form that asks nothing.
pub(crate) fn form_prompt(form: &Value) -> Option<SessionChatInteractivePrompt> {
    let mut lead = lead(form);
    let mut questions = Vec::new();
    for field in fields(form).filter(|field| is_asked(field)) {
        let external = field["type"] == "external";
        let options: Vec<_> = if external {
            vec![
                option("Done", Some("I finished on that page")),
                option("Cancel", None),
            ]
        } else if field["type"] == "boolean" {
            vec![option("Yes", None), option("No", None)]
        } else {
            field["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|choice| {
                    option(
                        choice["label"].as_str().unwrap_or(""),
                        choice["description"].as_str(),
                    )
                })
                .collect()
        };
        let (title, description) = (text(field, "title"), text(field, "description"));
        let mut question = match description.or(title) {
            Some(question) => question.to_string(),
            None if external && lead.is_some() => String::new(),
            None if external => "Open this page and finish there.".to_string(),
            None => field["key"].as_str().unwrap_or("").to_string(),
        };
        if let Some(lead) = lead.take() {
            question = if question.is_empty() {
                lead
            } else {
                format!("{lead}\n{question}")
            };
        }
        if let Some(condition) = condition_label(form, field) {
            question = format!("{question} ({condition})");
        }
        if let Some(default) = default_label(field) {
            question = format!("{question} (default: {default})");
        }
        if let Some(url) = text(field, "url").filter(|_| external) {
            question = format!("{question}\n{url}");
        }
        questions.push(SessionChatQuestion {
            question,
            header: title
                .filter(|_| description.is_some())
                .or_else(|| text(form, "title"))
                .or(Some("OpenCode question"))
                .map(str::to_string),
            multi_select: field["type"] == "multiselect",
            allow_custom: Some(!external && (options.is_empty() || field["custom"] == true)),
            tool_name: Some("opencode_form".into()),
            recommended: None,
            preview_layout: false,
            options,
        });
    }
    if questions.is_empty() {
        return None;
    }
    Some(SessionChatInteractivePrompt::Question {
        questions,
        tool_use_id: form["id"].as_str().map(str::to_string),
    })
}

/// A skipped question's default, which goes out in its place, as the card shows it.
fn default_label(field: &Value) -> Option<String> {
    let label = |value: &Value| {
        field["options"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|choice| choice["value"] == *value)
            .and_then(|choice| choice["label"].as_str())
            .map(str::to_string)
            .or_else(|| match value {
                Value::String(value) => Some(value.clone()),
                Value::Bool(true) => Some("Yes".to_string()),
                Value::Bool(false) => Some("No".to_string()),
                Value::Number(value) => Some(value.to_string()),
                _ => None,
            })
    };
    match &field["default"] {
        Value::Array(values) => {
            let labels: Vec<String> = values.iter().filter_map(label).collect();
            Some(labels.join(", "))
        }
        value => label(value),
    }
    .filter(|label| !label.trim().is_empty())
}

/// The card's `selections` (one per asked question, in order) as the form's reply. A question left
/// without an answer goes out with its default or not at all; `Err` names the one that needs an
/// answer, and the form keeps waiting.
pub(crate) fn form_reply(
    form: &Value,
    selections: &[SessionChatQuestionSelection],
) -> Result<FormReply, String> {
    if fields(form).filter(|field| is_asked(field)).count() != selections.len() {
        return Err("Answer every OpenCode question.".to_string());
    }
    let mut selections = selections.iter();
    let mut answers = Map::new();
    for field in fields(form) {
        let selection = is_asked(field).then(|| selections.next()).flatten();
        let key = field["key"]
            .as_str()
            .ok_or_else(|| "Invalid OpenCode question key.".to_string())?;
        // A field the earlier answers rule out is not part of the reply.
        if !conditions_hold(field, &answers) {
            continue;
        }
        let answer = match selection {
            Some(selection) if field["type"] == "external" => match selection.indices.as_slice() {
                [0] => Some(json!(true)),
                [1] => return Ok(FormReply::Cancel),
                _ => return Err("Open the page, then choose Done or Cancel.".to_string()),
            },
            Some(selection) => field_answer(field, selection)?,
            None => None,
        };
        let answer = answer.or_else(|| match &field["default"] {
            Value::Null => None,
            default => Some(default.clone()),
        });
        match answer {
            Some(answer) => {
                answers.insert(key.to_string(), answer);
            }
            None if field["required"] == true && is_asked(field) => {
                return Err(format!(
                    "Answer \u{201c}{}\u{201d} to continue.",
                    field_name(field)
                ));
            }
            None => {}
        }
    }
    Ok(FormReply::Answer(json!({ "answer": answers })))
}

/// One question's answer, `None` when it was left without one.
fn field_answer(
    field: &Value,
    selection: &SessionChatQuestionSelection,
) -> Result<Option<Value>, String> {
    if field["type"] == "boolean" {
        return match selection.indices.as_slice() {
            [] => Ok(None),
            [0] => Ok(Some(json!(true))),
            [1] => Ok(Some(json!(false))),
            _ => Err("Choose Yes or No.".to_string()),
        };
    }
    let mut values = Vec::new();
    for index in &selection.indices {
        let choice = &field["options"][*index];
        values.push(
            choice["value"]
                .as_str()
                .or_else(|| choice["label"].as_str())
                .ok_or_else(|| "A selected option no longer exists.".to_string())?
                .to_string(),
        );
    }
    if let Some(other) = selection
        .other
        .as_deref()
        .map(str::trim)
        .filter(|other| !other.is_empty())
    {
        values.push(other.to_string());
    }
    if values.is_empty() {
        return Ok(None);
    }
    if field["type"] == "multiselect" {
        return Ok(Some(json!(values)));
    }
    let (number, whole) = (field["type"] == "number", field["type"] == "integer");
    let joined;
    let value = match values.as_slice() {
        [value] => value,
        [_, words] if selection.indices.len() == 1 && !number && !whole => {
            let choice = &field["options"][selection.indices[0]];
            let label = choice["label"]
                .as_str()
                .or_else(|| choice["value"].as_str());
            joined = crate::session_chat_send::one_value(label.unwrap_or_default(), words);
            &joined
        }
        _ => return Err("Provide one answer for each question.".to_string()),
    };
    if !number && !whole {
        return Ok(Some(json!(value)));
    }
    serde_json::from_str::<Value>(value)
        .ok()
        .filter(|value| value.is_number() && (number || value.is_i64() || value.is_u64()))
        .map(Some)
        .ok_or_else(|| {
            format!(
                "\u{201c}{}\u{201d} needs a {}number.",
                field_name(field),
                if whole { "whole " } else { "" }
            )
        })
}
