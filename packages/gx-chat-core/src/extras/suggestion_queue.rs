//! What the user queued from the suggestions (Queue it): one quiet line under the Inbox's
//! sections, "4 queued", that opens the list. Each one can be taken back, and Send now sends them
//! all. gxserver keeps the queue and sends it as one message (the user's decision is in
//! server/src/session_needs_you/suggestion_queue.rs); a click shows here at once.
//!
//! CDXC:Coordinators 2026-12-26 SEE-ALSO:
//! apps/desktop/src/app/native_chat/suggestion_queue.rs (the desktop and web line),
//! apps/mobile/app/src/chat/native/cards/SuggestionQueue.tsx (the phone's), and
//! `inbox_catch_up/items.rs` `queued` for the Inbox of every project.

use ghostex_gx_protocol::suggestion_types;
use serde_json::{json, Map, Value};

use super::inbox_statuses::{note_key, notes};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState, PendingBoardChange};

/// The answer a suggestion queued here holds until gxserver's next frame says so.
pub(super) const QUEUED: &str = suggestion_types::QUEUED;

/// What this chat did to the queue before gxserver's next frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuggestionQueueState {
    /// What waited when the list was opened under its line. It is open while any of them does, so
    /// the next ones start as one line again.
    pub open_with: Vec<String>,
    /// Send now is on its way.
    pub sending: bool,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether this gxserver has the queue; an older one sends each answer at once.
pub(super) fn queues(state: &ChatState) -> bool {
    (state.session.needs_you.as_ref()).is_some_and(|value| value["queuesSuggestions"] == true)
}

/// The word on the button that has a suggestion done.
pub(super) fn do_it_label(state: &ChatState) -> &'static str {
    if queues(state) {
        suggestion_types::QUEUE_IT
    } else {
        suggestion_types::DO_IT
    }
}

/// What was done with one, once its button was pressed.
pub(super) fn said(state: &ChatState) -> &'static str {
    if queues(state) {
        QUEUED
    } else {
        suggestion_types::DO_IT
    }
}

/// Whether `note` is in the queue: neither in the list nor under Recent.
pub(super) fn is_waiting(state: &ChatState, note: &Value) -> bool {
    let id = text(note, "id");
    let panels = &state.extras.panels;
    if panels
        .status_note_reopening
        .contains(&id.to_ascii_lowercase())
    {
        return false;
    }
    if !text(note, "queuedAt").is_empty() {
        return true;
    }
    text(note, "seenAt").is_empty()
        && panels.board_answer_for(&note_key(id), text(note, "sentAt")) == Some(QUEUED)
}

/// Queue all, `{label, hint, command}`: `null` when none of the section's `rows` can be queued. Its
/// command names them, so one that arrives meanwhile stays.
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User: "for suggestions list in the inbox at we should do 1 click dismiss all and 1 click queue all both under 3 dots in the header of 'suggestions' area in the inbox". One click each, with no question, and an Undo for a while after; both take only what the list shows at that moment.
/// SEE-ALSO: the Inbox of every project has the two in apps/desktop/src/app/gx_store/inbox/clear_all.rs and the phone's src/inbox/clearAll.ts.
pub(super) fn queue_all_action(rows: &[Value]) -> Value {
    let ids: Vec<&str> = (rows.iter())
        .filter(|row| row["suggestion"]["doIt"]["queues"] == true)
        .map(|row| text(row, "statusId"))
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() {
        return Value::Null;
    }
    let mut command = command("queueAll");
    command["statusIds"] = json!(ids);
    json!({
        "label": suggestion_types::QUEUE_ALL,
        "hint": super::inbox_hints::SUGGESTIONS_QUEUE,
        "command": command,
    })
}

/// `inboxStatuses {op: "queueAll", statusIds}`: each as its own Queue it, behind the one Undo of
/// the Inbox's bulk presses, which takes them back.
pub(super) fn queue_all(
    state: &mut ChatState,
    context: &ChatContext,
    params: &Map<String, Value>,
    next_request_id: &mut impl FnMut() -> u64,
) -> Vec<Effect> {
    let ids = params.get("statusIds").and_then(Value::as_array);
    let ids: Vec<&str> = ids
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut effects = Vec::new();
    let mut queued = Vec::new();
    for id in ids {
        let one = json!({ "id": id, "answer": "do" });
        let request_id = next_request_id();
        let one = one.as_object().cloned().unwrap_or_default();
        effects.extend(super::inbox_statuses::answer_suggestion(
            state, &one, request_id,
        ));
        // One whose call before is still on its way sends its own after that.
        if (state.extras.panels.board_change_requests).contains_key(&request_id) {
            queued.push(id.to_string());
        }
    }
    if !queued.is_empty() {
        let label = format!("{QUEUED} {}", queued.len());
        super::actions::offer_undo(state, context, next_request_id(), label, queued);
    }
    effects
}

fn command(op: &str) -> Value {
    json!({ "type": "inboxStatuses", "op": op })
}

fn send_now() -> Value {
    json!({ "label": suggestion_types::SEND_NOW, "command": command("sendQueued") })
}

fn is_waiting_id(state: &ChatState, id: &str) -> bool {
    rows(state).iter().any(|row| row["id"] == *note_key(id))
}

/// Everything that waits, the first one queued first.
fn rows(state: &ChatState) -> Vec<Value> {
    let mut waiting: Vec<Value> = notes(state)
        .into_iter()
        .filter(|note| is_waiting(state, note))
        .collect();
    // One queued here just now has no time yet, and is the last.
    waiting.sort_by_key(|note| {
        let at = text(note, "queuedAt");
        (at.is_empty(), at.to_string())
    });
    waiting
        .iter()
        .map(|note| {
            let kind = text(note, "suggestionType");
            let id = text(note, "id");
            json!({
                "id": note_key(id),
                "title": suggestion_types::plain_title(text(note, "title"), kind),
                "suggestionType": suggestion_types::parse(kind).map(|kind| json!({
                    "id": kind.id,
                    "word": kind.word,
                    "icon": kind.icon,
                })),
                "at": super::work_cards::at_ms(text(note, "queuedAt")),
                "takeBack": {
                    "label": suggestion_types::TAKE_BACK,
                    "command": { "type": "markInboxUnread", "statusId": id },
                },
            })
        })
        .collect()
}

/// The dock's `queued`: `{label, count, countLabel, hint, open, toggle, sendNow, rows}`, `null`
/// with nothing queued.
pub(super) fn dock_value(state: &ChatState) -> Value {
    let panel = &state.extras.panels.suggestion_queue;
    let rows = rows(state);
    if rows.is_empty() || panel.sending {
        return Value::Null;
    }
    let open = (rows.iter()).any(|row| panel.open_with.iter().any(|id| row["id"] == **id));
    json!({
        "label": QUEUED,
        "count": rows.len(),
        "countLabel": format!("{} queued", rows.len()),
        "hint": suggestion_types::QUEUE_HINT,
        "open": open,
        "toggle": command(if open { "closeQueue" } else { "openQueue" }),
        "sendNow": send_now(),
        "rows": rows,
    })
}

/// The rows of the line `dock` shows.
pub(super) fn rows_of(dock: &Value) -> &[Value] {
    (dock["queued"]["rows"].as_array()).map_or(&[], Vec::as_slice)
}

/// The queue's rows for the Inbox of every project, each with its own answers.
pub(super) fn items(dock: &Value) -> Vec<Value> {
    let rows = rows_of(dock).iter();
    rows.map(|row| {
        json!({
            "id": row["id"],
            "kind": "queued",
            "title": row["title"],
            "suggestionType": row["suggestionType"],
            "at": row["at"],
            "answers": [row["takeBack"], send_now()],
        })
    })
    .collect()
}

/// `inboxStatuses` ops of the queue: `openQueue`, `closeQueue` and `sendQueued`. `None` for any
/// other op.
pub(super) fn handle(
    state: &mut ChatState,
    params: &Map<String, Value>,
    next_request_id: &mut impl FnMut() -> u64,
) -> Option<Vec<Effect>> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or_default();
    match op {
        "openQueue" => {
            state.extras.panels.suggestion_queue.open_with = (rows(state).iter())
                .map(|row| text(row, "id").to_string())
                .collect();
        }
        "closeQueue" => state.extras.panels.suggestion_queue.open_with.clear(),
        "sendQueued" => {}
        _ => return None,
    }
    if op != "sendQueued" {
        state.core.request_publish();
        return Some(Vec::new());
    }
    if state.extras.panels.suggestion_queue.sending || rows(state).is_empty() {
        return Some(Vec::new());
    }
    state.extras.panels.suggestion_queue.sending = true;
    // Queue all's Undo is over: they are on their way.
    let undo = state.extras.panels.last_mark_all_read.as_ref();
    if undo.is_some_and(|undo| undo.status_ids.iter().any(|id| is_waiting_id(state, id))) {
        state.extras.panels.last_mark_all_read = None;
    }
    state.core.request_publish();
    let request_id = next_request_id();
    (state.extras.panels.board_change_requests).insert(request_id, PendingBoardChange::SendQueued);
    Some(vec![Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "op": "sendQueued",
            // The route asks for a status; the op is about all of them.
            "item": "S0",
        })),
    }])
}

/// Send now was answered: gxserver's frame says what still waits.
pub(super) fn sent(state: &mut ChatState) {
    state.extras.panels.suggestion_queue.sending = false;
    state.core.request_publish();
}
