//! An approval card's reason line for a request the chat's level asked for, and its "Stop asking…"
//! button: a list of where to stop, with the notice each choice shows first.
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

/// The notice for every chat, in the words of Settings > Agent Permissions
/// (settings_modal/tabs/permissions.rs `render_notice`), whose level it turns on.
fn notice_text_all(computer: Option<&str>) -> String {
    let here = computer.unwrap_or("this computer");
    format!(
        "Agents on {here} will edit and copy files, trust your project folders, leave plan mode, and run commands without asking you first. Delete commands go to the supervisor model first. Chats, projects and agents with a level of their own keep it. At your own risk. You confirm this with your fingerprint, face or password."
    )
}

/// What a failed "In all chats" says when gxserver gave no word of its own: the computer was
/// raised before the call, so nothing may read as if nothing had changed.
pub(crate) fn failed_everywhere(message: &str) -> String {
    let said = [
        "Skip permissions is on for this computer",
        "This computer still asks",
    ];
    if said.iter().any(|words| message.starts_with(words)) {
        return message.to_string();
    }
    format!("Skip permissions is on for this computer now, but this request still waits: {message}")
}

/// The Skip permissions notice that is open on a card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopNotice {
    /// The card's request ([`Shown::id`]).
    pub id: String,
    /// It is about every chat on this computer, not this one.
    pub every_chat: bool,
    /// The app asks for Touch ID, Windows Hello, Face ID or the password now.
    pub asking: bool,
    /// Why the computer was not changed.
    pub error: Option<String>,
}

/// Asks the app to turn on Skip permissions for this computer as its Settings do: the system's own
/// prompt, then the level, unless no notice with `asking` for this `id` shows anymore ("Back", or
/// the request ended). It answers with `stopAsking` `raised` or `notRaised`. The core never
/// says itself that the computer changed; gxserver checks the level before it allows anything.
pub const RAISE_COMPUTER_ACTION: &str = "skipPermissionsOnThisComputer";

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

/// Whether "In all chats" is offered: gxserver says its computer still asks, and this device may
/// raise it: the desktop app its own computer, a phone each one it is paired with. A page in a
/// browser can't ask for the system's prompt.
fn offers_every_chat(state: &ChatState, why: &Value) -> bool {
    offers_stop(state, why)
        && why.get("canStopEverywhere") == Some(&Value::Bool(true))
        && (state.session.boot_config.as_ref()).is_some_and(|config| {
            config.answers_owner_asks
                && (config.raises_paired_computers
                    || crate::session::computer::remote(state).is_none())
        })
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

/// `{text, level, levelName, stopLabel?, stopMenu? | stopCommand?, notice?}`: the button opens `stopMenu` (rows `{id, label, command}` or `{separator: true}`) or runs `stopCommand`; the notice is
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
    if !shown.can_stop {
        return card;
    }
    card["stopLabel"] = json!("Stop asking\u{2026}");
    let mut menu = vec![
        json!({ "id": "stop-asking-chat", "label": format!("In {this}"), "command": press("open") }),
    ];
    if offers_every_chat(state, shown.why) {
        menu.push(json!({ "id": "stop-asking-all", "label": "In all chats", "command": press("openAll") }));
    }
    menu.push(json!({ "separator": true }));
    menu.push(json!({ "id": "stop-asking-configure", "label": "Configure", "command": settings_command() }));
    card["stopMenu"] = json!(menu);
    let open = state.questions.stop_asking_open.as_ref();
    if let Some(open) = open.filter(|open| open.id == shown.id) {
        if open.every_chat {
            let words = notice_text_all(shown.computer);
            card["notice"] = json!({
                "title": "Skip permissions in all chats?",
                "text": match &open.error {
                    Some(error) => format!("{words} {error}"),
                    None => words,
                },
                "asking": open.asking,
                "confirmLabel": if open.asking { "Waiting for you\u{2026}" } else { "Allow and stop asking" },
                "confirmCommand": press("confirm"),
                "cancelLabel": "Back",
                "cancelCommand": press("back"),
            });
            return card;
        }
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

/// "In all chats" was confirmed for a request that is over here: says so, and still tells gxserver to
/// bring the running chats that follow the computer along. `requestOver` keeps it from allowing the
/// request, which its host may still wait on while the user's own Deny is on its way.
fn ended_meanwhile(state: &mut ChatState, id: &str) -> Vec<Effect> {
    let request_id = crate::questions::actions::allocate(state);
    vec![
        Effect::Toast {
            level: "info".to_string(),
            message:
                "Skip permissions is on for this computer now. The request had ended meanwhile."
                    .to_string(),
        },
        Effect::SendRpc {
            request_id,
            method: crate::wire::ChatRpcMethod::StopAskingInChat,
            params: Box::new(json!({
                "projectId": state.identity.project_id,
                "sessionId": state.identity.session_id,
                "toolUseId": id,
                "confirmed": true,
                "everyChat": true,
                "requestOver": true,
            })),
        },
    ]
}

/// `{type: "stopAsking", op: "open" | "openAll" | "back" | "confirm" | "raised" | "notRaised" | "rules", id}`. Only
/// `confirm` and `raised` send anything, and only while the notice shown is that very request's, not
/// one that took its place. For every chat `confirm` asks the app first ([`RAISE_COMPUTER_ACTION`]).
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
                && relayed(state, card).is_some_and(|why| why["stopMenu"].is_array())
        });
    // The request ended, or another answer to it is out, while the user confirmed for every chat:
    // the computer did change. gxserver allows nothing then and brings the running chats along.
    let raised = op == "raised"
        && shown
            .as_ref()
            .is_some_and(|notice| notice.id == id && notice.every_chat && notice.asking);
    let gone = !own && worker.is_none();
    if raised && (gone || (worker.is_none() && state.questions.answer_request.is_some())) {
        return ended_meanwhile(state, &id);
    }
    if gone {
        return Vec::new();
    }
    match (op.as_str(), worker) {
        ("open" | "openAll", _) => {
            state.questions.stop_asking_open = Some(StopNotice {
                id,
                every_chat: op == "openAll",
                ..StopNotice::default()
            });
        }
        (_, worker) => {
            let Some(mut notice) = shown.filter(|notice| notice.id == id) else {
                return Vec::new();
            };
            let send = match op.as_str() {
                "confirm" => !notice.every_chat,
                "raised" => notice.every_chat && notice.asking,
                _ => false,
            };
            if send {
                let every_chat = notice.every_chat;
                return match worker {
                    None => crate::questions::actions::send_stop_asking(state, &id, every_chat),
                    Some(card) => {
                        crate::extras::relayed_approvals::send_stop_asking(state, &card, every_chat)
                    }
                };
            }
            let ask = op == "confirm" && !notice.asking;
            if ask {
                notice.asking = true;
                notice.error = None;
            } else if op == "notRaised" {
                notice.asking = false;
                notice.error = Some(field("message")).filter(|message| !message.is_empty());
            }
            state.questions.stop_asking_open = Some(notice);
            if ask {
                return vec![Effect::HostAction {
                    action: RAISE_COMPUTER_ACTION.to_string(),
                    params: Box::new(json!({ "id": id })),
                }];
            }
        }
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
        let menu = row(&state)["stopMenu"].clone();
        assert_eq!(menu[0]["label"], "In this chat");
        assert_eq!(
            menu.as_array().unwrap().last().unwrap()["label"],
            "Configure"
        );
        press(&mut state, "open");
        assert!(
            row(&state)["notice"].is_object(),
            "a press on the row's button shows the notice"
        );
        press(&mut state, "back");
        assert!(row(&state)["notice"].is_null());
    }

    /// "In all chats" asks the app for the system's prompt and sends nothing until it passed.
    #[test]
    fn all_chats_sends_nothing_before_the_app_raised_the_computer() {
        let mut state = ChatState::default();
        state.identity.project_id = "p1".into();
        state.identity.session_id = "s1".into();
        state.session.boot_config = serde_json::from_value(json!({
            "projectId": "p1", "sessionId": "s1", "answersOwnerAsks": true,
        }))
        .ok();
        assert!(state.session.boot_config.is_some());
        state.session.prompt = Some(json!({
            "kind": "approval", "tool": "Bash", "summary": "git push", "toolUseId": "t1",
            "why": { "level": "auto", "from": "computer", "canStop": true, "canStopEverywhere": true, "counts": "now", "deletesChecked": true },
        }));
        let press = |state: &mut ChatState, op: &str| {
            let mut action = UserAction::new(crate::action::ActionKind::StopAsking);
            action.params.insert("op".into(), json!(op));
            action.params.insert("id".into(), json!("t1"));
            action.params.insert("message".into(), json!("Cancelled."));
            act(state, &action)
        };
        let sends = |effects: &[Effect]| {
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::SendRpc { .. }))
        };
        assert_eq!(
            project(&state).unwrap()["stopMenu"][1]["label"],
            "In all chats"
        );
        assert!(!sends(&press(&mut state, "raised")), "no notice was open");
        press(&mut state, "openAll");
        assert!(!sends(&press(&mut state, "raised")), "nobody confirmed");
        let asked = press(&mut state, "confirm");
        assert!(!sends(&asked));
        assert!(
            matches!(&asked[..], [Effect::HostAction { action, .. }] if action == RAISE_COMPUTER_ACTION)
        );
        assert_eq!(project(&state).unwrap()["notice"]["asking"], true);
        assert!(press(&mut state, "confirm").is_empty(), "asked once");
        assert!(press(&mut state, "notRaised").is_empty());
        assert!(!sends(&press(&mut state, "raised")), "it was cancelled");
        press(&mut state, "confirm");
        let raised = press(&mut state, "raised");
        let [Effect::SendRpc { params, .. }] = &raised[..] else {
            panic!("the request goes out once the computer was raised");
        };
        assert_eq!(params["everyChat"], true);

        // The call got no answer: the computer was raised all the same, and the card says so.
        let request_id = state.questions.answer_request.as_ref().unwrap().request_id;
        crate::questions::rpc_settled(
            &mut state,
            request_id,
            &crate::wire::RpcOutcome::Err {
                message: "It timed out.".to_string(),
                code: None,
                endpoint: None,
            },
        );
        assert!(state
            .core
            .operation_error
            .as_deref()
            .unwrap()
            .starts_with("Skip permissions is on for this computer now"));

        // The request ended while the prompt was open: the computer changed, so it is said.
        press(&mut state, "openAll");
        press(&mut state, "confirm");
        let prompt = state.session.prompt.take();
        let late = press(&mut state, "raised");
        assert!(
            matches!(&late[0], Effect::Toast { message, .. } if message.starts_with("Skip permissions is on"))
        );
        let Effect::SendRpc { params, .. } = &late[1] else {
            panic!("the running chats come along all the same");
        };
        assert_eq!(params["requestOver"], true, "and nothing is allowed");
        assert!(press(&mut state, "raised").is_empty(), "once");
        state.session.prompt = prompt;

        // Without gxserver's word that the computer still asks, the choice is not there.
        state.session.prompt.as_mut().unwrap()["why"]["canStopEverywhere"] = json!(false);
        state.questions.stop_asking_open = None;
        let menu = project(&state).unwrap()["stopMenu"].clone();
        assert!(!menu.to_string().contains("In all chats"));
    }
}
