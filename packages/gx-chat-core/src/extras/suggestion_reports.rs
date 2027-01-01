//! What a suggestion's card holds beside its own words: the other agents that came across the same
//! thing ("Came up 3 times") and what belongs with it. All of it is inside the one card and its one
//! Inbox row (the user's decision is in server/src/session_needs_you/suggestion_cards.rs), each
//! with "Not the same" (or Take out), which makes it a suggestion of its own again, and an Undo for that.
//!
//! CDXC:Coordinators 2026-12-26 SEE-ALSO:
//! server/src/session_needs_you/suggestion_cards.rs `reports_json` (what is read here),
//! apps/desktop/src/app/native_chat/suggestion_reports.rs (the desktop and web card),
//! apps/mobile/app/src/chat/native/cards/SuggestionReports.tsx (the phone's).

use ghostex_gx_protocol::suggestion_types;
use ghostex_gx_protocol::suggestion_types::WHY_DRAFT;
use serde_json::{json, Value};

use super::inbox_statuses::sent_label;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use crate::transcript::native_markdown::ask_markdown;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn command(op: &str, id: &str, report: &str) -> Value {
    json!({ "type": "inboxStatuses", "op": op, "id": id, "report": report })
}

fn list(note: &Value) -> impl Iterator<Item = &Value> {
    note["reports"]["list"].as_array().into_iter().flatten()
}

/// The `reports` of a suggestion's row, `null` for a card with only its own words.
pub(super) fn of(note: &Value, context: &ChatContext) -> Value {
    if !note["reports"].is_object() {
        return Value::Null;
    }
    let id = text(note, "id");
    let one = |report: &Value| {
        let kind = suggestion_types::parse(text(report, "suggestionType"));
        let at = super::work_cards::at_ms(text(report, "at"));
        let mut from: Vec<String> = at.map(|at| sent_label(at, context)).into_iter().collect();
        if !text(report, "name").trim().is_empty() {
            from.push(text(report, "name").trim().to_string());
        }
        let own = text(report, "id");
        json!({
            "id": own,
            // "3d · Fix the sidebar"
            "from": from.join(" \u{b7} "),
            "title": text(report, "title"),
            "body": ask_markdown(text(report, "detail")),
            "word": kind.map_or("", |kind| kind.word),
            "icon": kind.map_or("", |kind| kind.icon),
            "suggestionType": kind.map_or("", |kind| kind.id),
            "apart": if own.is_empty() {
                Value::Null
            } else {
                let label = if report["related"] == true {
                    "Take out"
                } else {
                    "Not the same"
                };
                json!({ "label": label, "command": command("apart", id, own) })
            },
        })
    };
    let (related, same): (Vec<&Value>, Vec<&Value>) =
        list(note).partition(|report| report["related"] == true);
    let undo: Vec<Value> = note["reports"]["apart"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|own| {
            json!({
                "title": text(own, "title"),
                "text": "a suggestion of its own again.",
                "label": "Undo",
                "command": command("together", text(own, "id"), ""),
            })
        })
        .collect();
    json!({
        "label": if same.len() > 1 { format!("Came up {} times", same.len()) } else { String::new() },
        "same": if same.len() > 1 { same.into_iter().map(one).collect() } else { Vec::new() },
        "relatedLabel": "Belongs with it",
        "related": related.into_iter().map(one).collect::<Vec<_>>(),
        "undo": undo,
    })
}

/// "x3", "+1", "x3 +1": what the row of a card with more than its own words says left of its rating.
/// Empty for any other.
///
/// CDXC:Inbox 2026-12-29 DECISION:
/// User, of a row that ended in "P3  2 times": "please here for 2 times we need to move that to just say x2 x3 to the left of P0". The row keeps its time beside its rating.
/// SEE-ALSO: apps/desktop/src/app/native_chat/row_rest.rs `repeat_mark`, apps/mobile/app/src/inbox/RatingMark.tsx.
pub(super) fn count_label(note: &Value) -> String {
    let related = list(note)
        .filter(|report| report["related"] == true)
        .count();
    let times = note["times"].as_u64().unwrap_or(1);
    [
        (times > 1).then(|| format!("x{times}")),
        (related > 0).then(|| format!("+{related}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
}

/// The Reply box that dismisses a suggestion with the user's reason, which the next agent that
/// comes across the same thing reads. `null` while gxserver keeps none.
pub(super) fn dismiss_why(state: &ChatState, id: &str, key: &str, title: &str) -> Value {
    let keeps = state
        .session
        .needs_you
        .as_ref()
        .is_some_and(|value| value["dismissReasons"] == true);
    if !keeps {
        return Value::Null;
    }
    json!({
        "key": format!("{key}{WHY_DRAFT}"),
        // Only dismisses: it is no message to the agent, so nothing of it goes in the chat box.
        "sendOnly": true,
        "sendLabel": ghostex_gx_protocol::suggestion_types::DISMISS,
        "hint": ghostex_gx_protocol::suggestion_types::WHY_NOT,
        "tag": "",
        "name": super::work_cards::reply_name(title),
        "title": super::work_cards::reply_title(title),
        "send": { "type": "inboxStatuses", "op": "answer", "id": id, "answer": "dismiss" },
    })
}

/// "Not the same" (`op: "apart"`) and its Undo (`op: "together"`, `id` is the one taken out).
pub(super) fn handle(
    state: &mut ChatState,
    params: &serde_json::Map<String, Value>,
    request_id: u64,
) -> Option<Effect> {
    let field = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    if field("id").is_empty() {
        return None;
    }
    state
        .extras
        .panels
        .board_change_requests
        .insert(request_id, crate::state::PendingBoardChange::Generic);
    Some(Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "op": field("op"),
            "item": field("id"),
            "report": field("report"),
        })),
    })
}
