//! What agents ask gxserver itself for and only the user may allow (a higher daily limit of the
//! cloud boxes), and the steps Autopilot held for them (server/src/autopilot/held.rs): a blocked row at the top of the Inbox, with its answers on it, in the coordinator's
//! chat or the asking chat's own (server/src/owner_asks/, which holds the user's decision).
//!
//! The answer is the user's own click: the host gives it as this computer's owner or a paired phone
//! ([`answer`] hands it over), never through the chat's calls, which an agent could make too. The
//! row has no Snooze and no Dismiss. It goes at the press, and when gxserver no longer lists it:
//! answered on another device, or no longer needed.
//! SEE-ALSO: apps/desktop/src/app/owner_security/chat_asks.rs and the phone's
//! src/chat/rust/ownerAsks.ts, which give the answer.

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::ChatState;

/// How the dock's row of one is keyed.
const ROW_KEY: &str = "owner-ask:";
/// Its row's `kind`.
pub const KIND: &str = "ownerAsk";
/// What the host is asked to do, and what a button of the row sends.
const ANSWER: &str = "answerOwnerAsk";

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn rows(state: &ChatState) -> impl Iterator<Item = &Value> {
    let rows = state.session.owner_asks.as_ref();
    rows.and_then(Value::as_array).into_iter().flatten()
}

/// A frame's `ownerAsks`.
pub fn receive(state: &mut ChatState, asks: Value) {
    let listed = |id: &String| {
        let rows = asks.as_array().into_iter().flatten();
        rows.into_iter().any(|row| text(row, "id") == id)
    };
    state.extras.panels.owner_asks_answering.retain(listed);
    state.session.owner_asks = Some(asks);
}

/// Whether the app that shows the chat can give the owner's own answer; a page in a browser can't.
fn can_answer(state: &ChatState) -> bool {
    (state.session.boot_config.as_ref()).is_some_and(|config| config.answers_owner_asks)
}

/// The Inbox's rows with when each was asked, newest first, without the one just answered here.
pub fn dock_rows(state: &ChatState) -> Vec<(i64, Value)> {
    let answering = &state.extras.panels.owner_asks_answering;
    let mut rows: Vec<(i64, Value)> = rows(state)
        .filter(|ask| !answering.contains(text(ask, "id")))
        .map(|ask| {
            let id = text(ask, "id");
            let threads: Vec<&str> = (ask["threads"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .collect();
            // The agent went on without a step Autopilot held, and the row asks nothing.
            // The same for a message of an app outside Ghostex, which the chat doesn't know of.
            let action = &ask["request"]["action"];
            let held = action == "autopilotHeldStep" || action == "outsideAppMessage";
            let mut words = Vec::new();
            match threads.as_slice() {
                [] => {}
                _ if held => {}
                [one] => words.push(format!("{one} waits for it.")),
                [rest @ .., last] => {
                    words.push(format!("{} and {last} wait for it.", rest.join(", ")))
                }
            }
            // A held step has its own block, with its command as code (gxserver from before sends
            // it inside `detail`).
            let step = crate::questions::plain_step::read(&ask["request"]["step"]);
            if step.is_none() {
                words.push(text(ask, "detail").to_string());
            }
            let mut buttons = Vec::new();
            if can_answer(state) {
                for answer in ask["answers"].as_array().into_iter().flatten() {
                    let mut command = answer["command"].clone();
                    command["type"] = json!(ANSWER);
                    buttons.push(json!({
                        "label": answer["label"],
                        "tone": if answer["tone"].is_string() { answer["tone"].clone() } else { json!("plain") },
                        "command": command,
                    }));
                }
            } else {
                words.push("Answer it in the Ghostex app or on your phone.".to_string());
            }
            words.retain(|words| !words.is_empty());
            let words = words.join(" ");
            let row = json!({
                "key": format!("{ROW_KEY}{id}"),
                "kind": KIND,
                "status": "blocked",
                "title": if held {
                    text(ask, "title").to_string()
                } else {
                    format!("{}?", text(ask, "title").trim_end_matches(['.', '?']))
                },
                "body": crate::questions::approval_text::markdown_plain(&words),
                "preview": match step.as_ref().and_then(crate::questions::plain_step::line) {
                    Some(line) => line,
                    None => words,
                },
                "hasDetail": true,
                "step": step.as_ref().map(|step| {
                    crate::questions::plain_step::block(step, &step.command, &[], "")
                }),
                "thread": threads.join(", "),
                "buttons": buttons,
                "needs": true,
                "holds": true,
            });
            (ask["createdAtMs"].as_i64().unwrap_or(0), row)
        })
        .collect();
    rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    rows
}

/// Whether `row` of the Inbox is the one about the request `id`.
pub fn is_row_of(row: &Value, id: &str) -> bool {
    !id.is_empty() && text(row, "key").strip_prefix(ROW_KEY) == Some(id)
}

/// `{type: "answerOwnerAsk", id, approve, choice?}`: one press gives one answer, by the host.
pub fn answer(state: &mut ChatState, action: &UserAction) -> Option<Effect> {
    let id = action.param("id").and_then(Value::as_str)?.to_string();
    if !can_answer(state) || state.extras.panels.owner_asks_answering.contains(&id) {
        return None;
    }
    let request = rows(state).find(|ask| text(ask, "id") == id)?["request"].clone();
    state.extras.panels.owner_asks_answering.insert(id);
    Some(Effect::HostAction {
        action: ANSWER.to_string(),
        params: Box::new(json!({
            "request": request,
            "approve": action.param("approve") == Some(&Value::Bool(true)),
            "choice": action.param("choice"),
        })),
    })
}

/// `{type: "ownerAskSettled", id, taken}`: the host is done with it. One that was not taken, which
/// the host has said, is back to be answered again; a taken one stays away until gxserver's next
/// list, which may still be on its way.
pub fn settled(state: &mut ChatState, action: &UserAction) {
    if action.param("taken") == Some(&Value::Bool(true)) {
        return;
    }
    if let Some(id) = action.param("id").and_then(Value::as_str) {
        state.extras.panels.owner_asks_answering.remove(id);
    }
}
