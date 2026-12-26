//! What the chat says about Autopilot's work on it, from gxserver's `autopilot.card` and
//! `autopilot.actions` (server/src/autopilot/card.rs):
//!
//! - The line at the bottom of the card that waits on the user (the approval's dock row, the
//!   question card): "Autopilot is looking at this.", "Autopilot is asking its supervisor.",
//!   "Autopilot answers this at 3:42 PM if you don't." or "Autopilot won't run this: <reason>.",
//!   with "Leave it" while Autopilot has not decided.
//! - What Autopilot did, read by transcript/autopilot_runs.rs into the "Autopilot did 3 things"
//!   card.
//!
//! CDXC:Autopilot 2026-12-05 DECISION:
//! User, round 2 Autopilot page (Q523 C): the card's line uses the "Looking at this" words: while checking "Autopilot is looking at this.", while the supervisor is asked "Autopilot is asking its supervisor.", and when it won't do it "Autopilot won't run this: <reason>." "Leave it" shows while it checks and while the supervisor is asked, and is gone once Autopilot has decided. A question in its wait says when Autopilot answers it, with "Leave it" too.
//!
//! CDXC:Autopilot 2026-12-26 DECISION:
//! User (Q2991): a step Autopilot won't allow waits for them for up to 30 minutes, then the agent goes on without it (server/src/autopilot/held.rs), so its line says when: "Autopilot held this: <reason>. The agent goes on without it at 1:30 PM."
//!
//! SEE-ALSO: apps/desktop/src/app/native_chat/work_cards/ and question_card (desktop), apps/mobile/app/src/chat/native/cards/WorkCards.tsx and the phone's question card.

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// The core command "Leave it" sends.
pub const LEAVE_COMMAND: &str = "leaveAutopilotCard";

fn autopilot(state: &ChatState) -> Option<&Value> {
    state.session.autopilot.as_ref()
}

fn on_here(state: &ChatState) -> bool {
    autopilot(state).is_some_and(|autopilot| {
        autopilot["on"] == true && autopilot["covered"] == true && autopilot["offline"] != true
    })
}

/// The line under the waiting card, `{ text, leave, deciding }` (`leave` the button, or null), or `None`
/// when Autopilot says nothing about it (off, not covering this chat, an older gxserver).
pub fn line(state: &ChatState, context: &ChatContext) -> Option<Value> {
    if !on_here(state) {
        return None;
    }
    let card = autopilot(state)?.get("card")?;
    worded(card, context, json!({ "type": LEAVE_COMMAND }))
}

/// The line of a thread's card relayed to its coordinator's chat (`autopilot` on the relayed card,
/// which gxserver sends only while Autopilot covers the thread). Its "Leave it" names the
/// thread and the card (`leave_relayed`).
pub fn relayed_line(
    card: &Value,
    context: &ChatContext,
    project_id: &str,
    session_id: &str,
    key: &str,
) -> Option<Value> {
    worded(
        card.get("autopilot")?,
        context,
        json!({
            "type": LEAVE_COMMAND,
            "projectId": project_id,
            "sessionId": session_id,
            "key": key,
        }),
    )
}

/// gxserver's `{ state, reason?, at?, leave }` in words, with "Leave it" sending `command`.
fn worded(card: &Value, context: &ChatContext, command: Value) -> Option<Value> {
    let text = match card["state"].as_str()? {
        "looking" => "Autopilot is looking at this.".to_string(),
        "supervisor" => "Autopilot is asking its supervisor.".to_string(),
        "answersAt" => {
            let at = crate::jstime::parse_iso_millis_utc(card["at"].as_str()?)?;
            if at <= context.now_ms {
                "Autopilot is looking at this.".to_string()
            } else {
                format!(
                    "Autopilot answers this at {} if you don't.",
                    crate::menus::context::time::clock_time(at, context)
                )
            }
        }
        "wontRun" => {
            let reason = card["reason"].as_str().unwrap_or_default().trim();
            let goes_on = (card["goesOnAt"].as_str()).and_then(crate::jstime::parse_iso_millis_utc);
            if let Some(at) = goes_on {
                format!(
                    "Autopilot held this: {}. The agent goes on without it at {}.",
                    reason.trim_end_matches('.'),
                    crate::menus::context::time::clock_time(at, context)
                )
            } else if reason.is_empty() {
                "Autopilot won't run this.".to_string()
            } else {
                format!(
                    "Autopilot won't run this: {}.",
                    reason.trim_end_matches('.')
                )
            }
        }
        _ => return None,
    };
    let leave = (card["leave"] == true).then(|| {
        json!({
            "label": "Leave it",
            "command": command,
        })
    });
    // While it decides, not once it left the card for the user: the short Inbox row says only that.
    let deciding = matches!(card["state"].as_str(), Some("looking" | "supervisor"));
    // For the Inbox list, which may be read in another time zone: the line without its time.
    let held = (card["goesOnAt"].is_string())
        .then(|| {
            text.split(". The agent")
                .next()
                .map(|held| format!("{held}."))
        })
        .flatten();
    Some(json!({ "text": text, "leave": leave, "deciding": deciding, "held": held }))
}

/// "Leave it" on a relayed card: the line goes from that card at once and gxserver is told
/// the thread's card is the user's.
pub fn leave_relayed(
    state: &mut ChatState,
    project_id: &str,
    session_id: &str,
    key: &str,
    request_id: u64,
) -> Vec<Effect> {
    if project_id.is_empty() || session_id.is_empty() {
        return Vec::new();
    }
    let local = &mut state.extras.relayed_approvals;
    local.autopilot_left.insert(key.to_string());
    local
        .autopilot_leave_calls
        .insert(request_id, key.to_string());
    vec![Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::Autopilot,
        params: Box::new(json!({
            "op": "leaveCard",
            "projectId": project_id,
            "sessionId": session_id,
        })),
    }]
}

/// `leaveAutopilotCard`: the line goes at once and gxserver is told the card is the user's; a
/// refusal puts it back with a toast (`autopilot::settle_toggle`).
pub fn leave(state: &mut ChatState, request_id: u64) -> Vec<Effect> {
    let Some(previous) = state.session.autopilot.clone() else {
        return Vec::new();
    };
    if previous.get("card").is_none() {
        return Vec::new();
    }
    if let Some(Value::Object(autopilot)) = state.session.autopilot.as_mut() {
        autopilot.remove("card");
    }
    state.extras.panels.autopilot_request = Some((request_id, Some(previous)));
    vec![Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::Autopilot,
        params: Box::new(json!({
            "op": "leaveCard",
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
        })),
    }]
}

/// Takes gxserver's answer to [`leave_relayed`]. The card is the user's (`left`): the line stays
/// gone. Autopilot had already decided (`left: false`): the line comes back as the next frame
/// says. Refused or failed: the line comes back and a toast says so. `None` when `request_id` is
/// not such a call.
pub fn settle_leave_relayed(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<Effect>> {
    let local = &mut state.extras.relayed_approvals;
    let key = local.autopilot_leave_calls.remove(&request_id)?;
    Some(match answer {
        Ok(answer) if answer["left"] == true => Vec::new(),
        Ok(_) => {
            local.autopilot_left.remove(&key);
            Vec::new()
        }
        // A computer from before "Leave it" refuses the call with its own words, so the
        // toast keeps to plain ones.
        Err(_) => {
            local.autopilot_left.remove(&key);
            vec![Effect::Toast {
                level: "error".to_string(),
                message: "Couldn't keep this card for you. Autopilot may still answer it."
                    .to_string(),
            }]
        }
    })
}

/// One thing Autopilot did in this chat (`autopilot.actions`).
#[derive(Clone, Debug, PartialEq)]
pub struct AutopilotAction {
    pub id: String,
    pub at_ms: i64,
    /// `plane` for what it did, `block` for what it declined or left for the user.
    pub icon: String,
    pub title: String,
    pub asked: String,
    pub answer: String,
    pub why: String,
}

/// What Autopilot did in this chat, oldest first.
pub fn actions(state: &ChatState) -> Vec<AutopilotAction> {
    let Some(list) = autopilot(state)
        .and_then(|autopilot| autopilot.get("actions"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_string();
    let mut actions: Vec<AutopilotAction> = list
        .iter()
        .filter_map(|action| {
            let at = crate::jstime::parse_iso_millis_utc(action["at"].as_str()?)?;
            Some(AutopilotAction {
                id: text(action, "id"),
                at_ms: at as i64,
                icon: if action["icon"] == "block" {
                    "block".to_string()
                } else {
                    "plane".to_string()
                },
                title: text(action, "title"),
                asked: text(action, "asked"),
                answer: text(action, "answer"),
                why: text(action, "why"),
            })
        })
        .filter(|action| !action.title.is_empty())
        .collect();
    actions.sort_by_key(|action| action.at_ms);
    actions
}
