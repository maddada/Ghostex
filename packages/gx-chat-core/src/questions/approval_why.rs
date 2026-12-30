//! An approval card's reason line for a request the chat's level asked for, and its "Stop asking in
//! this chat" button with the notice it shows first.
//!
//! gxserver says which level asked, what set it and whether the button is offered (`prompt.why`,
//! server/src/stop_asking/why.rs, which holds the DECISION); the words are here, for both apps. A
//! card without `why` keeps its own reason (`approvalReason`) and has no button.
//! SEE-ALSO: apps/desktop/src/app/native_chat/approval_why.rs, apps/mobile/app/src/chat/native/cards/ApprovalWhy.tsx.

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::{Effect, OpenTarget};
use crate::state::ChatState;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A level's name, as the Mode list and Settings > Agent Permissions show it.
pub(crate) fn level_name(level: &str) -> &'static str {
    match level {
        "auto" => "Ask for risky things",
        "auto-edits" => "Auto-edits",
        "full-access" => "Skip permissions",
        _ => "Ask for everything",
    }
}

/// "Asked because this chat is set to Ask for risky things.": what is set to it, and where to
/// change it. The apps draw the level's name in bold (`levelName`). `computer` is the chat's computer when it is another one, `agent` its agent's name.
pub(crate) fn reason_line(why: &Value, computer: Option<&str>, agent: Option<&str>) -> String {
    let level = level_name(text(why, "level"));
    let here = computer.unwrap_or("this computer");
    match text(why, "from") {
        "computer" => format!("Asked because {here} is set to {level}."),
        "project" => format!("Asked because this project is set to {level}."),
        "agent" => format!(
            "Asked because {} is set to {level} in Settings > Agents.",
            agent.unwrap_or("this agent")
        ),
        // The request waited already when the chat changed, or came in the same moment.
        "earlier" => {
            format!("Asked before this chat changed to {level}. New requests run without asking.")
        }
        _ => format!("Asked because this chat is set to {level}."),
    }
}

/// What the notice says before the chat goes to Skip permissions.
fn notice_text(why: &Value, computer: Option<&str>) -> String {
    let here = computer.unwrap_or("this computer");
    let deletes = if why.get("deletesChecked") == Some(&Value::Bool(true)) {
        "Delete commands are still checked first."
    } else {
        "That includes delete commands."
    };
    let counts = match text(why, "counts") {
        "nextMessage" => " It counts from your next message at the latest.",
        "afterReply" => " It counts once the current reply is done.",
        _ => "",
    };
    format!(
        "This chat then runs commands and edits on {here} without asking you. {deletes} At your own risk.{counts}"
    )
}

fn waiting(state: &ChatState) -> Option<(&Value, &Value)> {
    let prompt = state.session.prompt.as_ref()?;
    let why = prompt.get("why").filter(|why| why.is_object())?;
    (text(prompt, "kind") == "approval").then_some((prompt, why))
}

fn computer(state: &ChatState) -> Option<&str> {
    crate::session::computer::remote(state)
        .map(|computer| computer.name.trim())
        .filter(|name| !name.is_empty())
}

/// The chat's computer is reached through a computer link, which may not loosen permissions there
/// (server/src/stop_asking/endpoint.rs takes only the user's own devices).
pub(crate) fn by_link(state: &ChatState) -> bool {
    crate::session::computer::remote(state).is_some_and(|computer| computer.session_only)
}

/// Opens Settings > Agent Permissions for the chat's own computer.
pub(crate) fn settings_command() -> Value {
    json!({ "type": "openAgentSettings", "page": "permissions", "there": true })
}

fn offers_stop(state: &ChatState, why: &Value) -> bool {
    why.get("canStop") == Some(&Value::Bool(true)) && !by_link(state)
}

/// One card's `why` with everything its words need.
struct Shown<'a> {
    /// What [`crate::state::questions::QuestionsState::stop_asking_open`] holds while its notice shows.
    id: String,
    why: &'a Value,
    computer: Option<&'a str>,
    agent: Option<String>,
    can_stop: bool,
    /// Where to change it when this device can't: a computer reached by a link.
    elsewhere: bool,
    /// It is a worker's, in its coordinator's chat.
    thread: bool,
}

/// `{text, level, levelName, stopLabel?, stopCommand?, settingsLabel?, settingsCommand?, notice?}`, the notice being
/// `{title, text, confirmLabel, confirmCommand, cancelLabel, cancelCommand}`.
fn document(state: &ChatState, shown: Shown) -> Value {
    // The user's own Claude rule asked: the card's reason says so, and this opens their rules.
    if text(shown.why, "from") == "claudeRule" {
        let file = text(shown.why, "rulesFile");
        return match file.is_empty() || shown.elsewhere || shown.thread {
            true => Value::Null,
            false => json!({
                "stopLabel": "Open my Claude rules",
                "stopCommand": { "type": "stopAsking", "op": "rules", "id": shown.id },
            }),
        };
    }
    let press = |op: &str| json!({ "type": "stopAsking", "op": op, "id": shown.id });
    let (this, line) = (
        if shown.thread {
            "that chat"
        } else {
            "this chat"
        },
        reason_line(shown.why, shown.computer, shown.agent.as_deref()),
    );
    let level = text(shown.why, "level");
    let mut card = json!({
        "text": if shown.thread { line.replace("this chat", "that chat") } else { line },
        "level": level,
        "levelName": level_name(level),
    });
    if text(shown.why, "from") == "earlier" {
        return card;
    }
    if shown.elsewhere {
        card["text"] = json!(format!(
            "{} Change it on {}, or on your phone.",
            text(&card, "text"),
            shown.computer.unwrap_or("that computer")
        ));
        return card;
    }
    card["settingsLabel"] = json!("For all chats\u{2026}");
    card["settingsCommand"] = settings_command();
    if !shown.can_stop {
        return card;
    }
    card["stopLabel"] = json!(format!("Stop asking in {this}"));
    card["stopCommand"] = press("open");
    if state.questions.stop_asking_open.as_deref() == Some(shown.id.as_str()) {
        let words = notice_text(shown.why, shown.computer);
        card["notice"] = json!({
            "title": format!("Skip permissions in {this}?"),
            "text": if shown.thread { words.replacen("This chat", "That chat", 1) } else { words },
            "confirmLabel": "Allow and stop asking",
            "confirmCommand": press("confirm"),
            "cancelLabel": "Back",
            "cancelCommand": press("back"),
        });
    }
    card
}

fn drawn(document: Value) -> Option<Value> {
    document.is_object().then_some(document)
}

/// The `why` of the approval this chat itself waits on: `questionCard.approvalWhy`, and
/// `approvalWhy` on its Inbox row.
pub fn project(state: &ChatState) -> Option<Value> {
    // A Ghostex Collab guest never answers for the user.
    if crate::extras::collab::is_guest(state) {
        return None;
    }
    let (prompt, why) = waiting(state)?;
    drawn(document(
        state,
        Shown {
            id: text(prompt, "toolUseId").to_string(),
            why,
            computer: computer(state),
            agent: crate::extras::welcome::chat_agent_name(state, state.session.agent.as_deref()),
            can_stop: offers_stop(state, why),
            elsewhere: by_link(state),
            thread: false,
        },
    ))
}

/// The same for a worker's card in its coordinator's chat (`relayedApprovals`). A worker on
/// another computer names that computer and has no button: its own chat has it.
pub(crate) fn relayed(state: &ChatState, card: &Value) -> Option<Value> {
    let why = card["prompt"].get("why").filter(|why| why.is_object())?;
    let there = !text(card, "serverId").is_empty();
    let name = Some(text(card, "computer").trim()).filter(|name| there && !name.is_empty());
    drawn(document(
        state,
        Shown {
            id: text(card, "key").to_string(),
            why,
            computer: name.or_else(|| {
                if there {
                    Some("that computer")
                } else {
                    computer(state)
                }
            }),
            agent: None,
            can_stop: offers_stop(state, why)
                && !there
                && !text(&card["prompt"], "toolUseId").is_empty(),
            elsewhere: there || by_link(state),
            thread: true,
        },
    ))
}

/// `{type: "stopAsking", op: "open" | "back" | "confirm" | "rules", id}`. Only `confirm` sends anything, and
/// only while the notice shown is that very request's, not one that took its place.
pub fn act(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let field = |name: &str| {
        action
            .param(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let (op, id) = (field("op"), field("id"));
    let shown = state.questions.stop_asking_open.take();
    state.core.request_publish();
    if id.is_empty() || op == "back" {
        return Vec::new();
    }
    if op == "rules" {
        let file = waiting(state).map(|(_, why)| text(why, "rulesFile").to_string());
        return file
            .filter(|file| !file.is_empty())
            .map(|path| {
                Effect::Open(OpenTarget::File {
                    path,
                    line: None,
                    column: None,
                    near: Vec::new(),
                })
            })
            .into_iter()
            .collect();
    }
    let own = waiting(state)
        .is_some_and(|(prompt, why)| offers_stop(state, why) && text(prompt, "toolUseId") == id);
    let worker = crate::extras::relayed_approvals::waiting_cards(state)
        .into_iter()
        .find(|card| {
            text(card, "key") == id
                && relayed(state, card).is_some_and(|why| why["stopCommand"].is_object())
        });
    if !own && worker.is_none() {
        return Vec::new();
    }
    match (op.as_str(), worker) {
        ("open", _) => state.questions.stop_asking_open = Some(id),
        ("confirm", _) if shown.as_deref() != Some(id.as_str()) => {}
        ("confirm", None) => return crate::questions::actions::send_stop_asking(state, &id),
        ("confirm", Some(card)) => {
            return crate::extras::relayed_approvals::send_stop_asking(state, &card)
        }
        _ => {}
    }
    Vec::new()
}

/// What to say when the request was allowed but the chat still asks, or stops only later.
pub(crate) fn still_asks(result: &Value) -> Option<Effect> {
    let message = result.get("message").and_then(Value::as_str)?;
    // Saved, but the agent was busy: the chat stops asking once it is ready.
    let stops = result.get("stopped") == Some(&Value::Bool(true));
    Some(Effect::Toast {
        level: if stops { "info" } else { "warning" }.to_string(),
        message: message.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{assemble_with, AssembleCache};
    use crate::state::ChatContext;

    /// The Inbox keeps its rows until one of their inputs changes: the notice is one of them.
    #[test]
    fn the_notice_shows_on_the_inbox_row_and_goes_again() {
        let mut state = ChatState::default();
        state.identity.project_id = "p1".into();
        state.identity.session_id = "s1".into();
        state.session.agent = Some("claude".into());
        state.session.prompt = Some(json!({
            "kind": "approval", "tool": "Bash", "summary": "git push", "toolUseId": "t1",
            "why": { "level": "auto", "from": "chat", "canStop": true, "counts": "now", "deletesChecked": false },
        }));
        let press = |state: &mut ChatState, op: &str| {
            let mut action = UserAction::new(crate::action::ActionKind::StopAsking);
            action.params.insert("op".into(), json!(op));
            action.params.insert("id".into(), json!("t1"));
            act(state, &action);
        };
        let context = ChatContext::default();
        let mut cache = AssembleCache::default();
        let mut row = |state: &ChatState| {
            let document =
                serde_json::to_value(assemble_with(state, &context, &mut cache)).unwrap();
            fn find(value: &Value) -> Option<Value> {
                match value {
                    Value::Object(entries) => match entries.get("approvalWhy") {
                        Some(why) if entries.get("commandLines") == Some(&json!(true)) => {
                            Some(why.clone())
                        }
                        _ => entries.values().find_map(find),
                    },
                    Value::Array(items) => items.iter().find_map(find),
                    _ => None,
                }
            }
            find(&document["workDock"]).expect("the approval has a row in the Inbox")
        };
        assert_eq!(row(&state)["stopLabel"], "Stop asking in this chat");
        press(&mut state, "open");
        assert!(
            row(&state)["notice"].is_object(),
            "a press on the row's button shows the notice"
        );
        press(&mut state, "back");
        assert!(row(&state)["notice"].is_null());
    }
}
