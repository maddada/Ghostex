//! What the user queued from the suggestions (Queue it): each a message of its own in the chat's
//! queue, above the chat box, with that queue's look and buttons. gxserver keeps the queue and sends
//! them one after the other (the user's decision is in
//! server/src/session_needs_you/suggestion_queue.rs); a click shows here at once, and the buttons of
//! its row work from then on.
//!
//! CDXC:Coordinators 2026-12-29 SEE-ALSO:
//! apps/desktop/src/app/native_chat/{queue,queued_prompt_panel}.rs (the desktop's and the web's
//! row and its popup) and apps/mobile/app/src/chat/native/composer/QueueList.tsx (the phone's).

use ghostex_gx_protocol::suggestion_types;
use ghostex_gx_protocol::suggestion_types::COMMENT_DRAFT;
use ghostex_gx_protocol::Tri;
use serde_json::{json, Map, Value};

use super::inbox_statuses::{note_key, notes};
use crate::action::{ActionKind, UserAction};
use crate::composer::document::QUEUEING_PROMPT_ID_PREFIX;
use crate::document::QueuedPrompt;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// The answer a suggestion queued here holds until gxserver's next frame says so.
pub(super) const QUEUED: &str = suggestion_types::QUEUED;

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
        suggestion_types::HANDLE_IT
    } else {
        suggestion_types::DO_IT
    }
}

/// Queue and pause for suggestion `id`: Queue it whose row waits for the user. `null` while gxserver
/// takes no `paused`: an older one would send it.
pub(super) fn pause(state: &ChatState, id: &str) -> Value {
    let takes = (state.session.needs_you.as_ref()).is_some_and(|v| v["queuesPaused"] == true);
    if !takes || !queues(state) {
        return Value::Null;
    }
    json!({
        "label": suggestion_types::QUEUE_PAUSED,
        "command": {
            "type": "inboxStatuses", "op": "answer", "id": id, "answer": "do", "paused": true,
        },
    })
}

/// Whether suggestion `id` (lowercased) was just queued here to wait paused.
fn asked_paused(state: &ChatState, id: &str) -> bool {
    let panels = &state.extras.panels;
    // One gxserver never answered waits there to go again.
    let again = (panels.board_changes_waiting.iter()).map(|(_, call, _)| call);
    (panels.board_answer_calls.values().chain(again))
        .any(|call| call["paused"] == true && text(call, "item").eq_ignore_ascii_case(id))
}

/// Where the comment typed for the suggestion with row key `key` is kept until it is queued.
pub(super) fn comment_key(key: &str) -> String {
    format!("{key}{COMMENT_DRAFT}")
}

pub use ghostex_gx_protocol::suggestion_types::is_own_draft;

/// The Reply box that queues suggestion `id` with the user's words about it, both in one message.
/// `null` while gxserver takes none: an older one would queue it and drop the words.
///
/// CDXC:Coordinators 2026-12-28 DECISION:
/// User, on issue #3085, where a comment typed in the chat box went out alone and the queued
/// suggestion followed later: "I'll add a button to not queue, but to comment + queue so your
/// comment goes out with it". The button stands beside Queue it wherever that is. Its field is
/// every card's floating Reply box (the 2026-12-08 decision in `inbox_statuses.rs`), and what was
/// typed and not queued stays with its own suggestion.
pub(super) fn comment(state: &ChatState, note: &Value, key: &str, title: &str) -> Value {
    let takes = (state.session.needs_you.as_ref()).is_some_and(|v| v["queueComments"] == true);
    if !takes || !queues(state) {
        return Value::Null;
    }
    json!({
        "key": comment_key(key),
        "label": suggestion_types::REPLY,
        // It waits in the queue, where Edit puts it in the chat box.
        "sendOnly": true,
        "sendLabel": suggestion_types::REPLY,
        "hint": suggestion_types::COMMENT_HINT,
        "tag": "",
        "name": super::work_cards::reply_name(title),
        "title": super::work_cards::reply_title(title),
        // Queued with a comment before and taken back.
        "words": text(note, "comment"),
        "send": { "type": "inboxStatuses", "op": "answer", "id": text(note, "id"), "answer": "do" },
    })
}

/// A suggestion's `answers` with its Comment + queue among them (`comment`, where it takes one), from
/// left to right as every card and both Catch ups have them. Number keys follow the places.
///
/// CDXC:Inbox 2026-12-30 DECISION:
/// User, of Catch up's two icon buttons with Queue it at the left: "let's have the words what they do", and "i want these 2 buttons to be swapped cuz usually the right one is main one in the card ... match the order in the actual card in the inbox". So Queue it, the main one, is at the right everywhere, and in Catch up both say their words beside the icon. Supersedes the 2026-12-26 "always icon" for both Catch ups.
pub fn in_card_order(mut answers: Vec<Value>, comment: Option<Value>) -> Vec<Value> {
    if let Some(comment) = comment {
        let main = (answers.iter()).position(|answer| answer["queues"] == true);
        answers.insert(main.unwrap_or(answers.len()), comment);
    }
    answers
}

/// What was done with one, once its button was pressed.
pub(super) fn said(state: &ChatState) -> &'static str {
    if queues(state) {
        QUEUED
    } else {
        suggestion_types::DO_IT
    }
}

/// Whether `note` is in the queue: neither in the Inbox's list nor under Recent.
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
    json!({
        "label": suggestion_types::QUEUE_ALL,
        "hint": super::inbox_hints::SUGGESTIONS_QUEUE,
        "command": { "type": "inboxStatuses", "op": "queueAll", "statusIds": ids },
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
        // Its row is there at once, and goes out only when the Undo is over.
        let undo_ms = super::actions::quiet_undo_ms(context);
        let one = json!({ "id": id, "answer": "do", "undoMs": undo_ms });
        let request_id = next_request_id();
        let one = one.as_object().cloned().unwrap_or_default();
        effects.extend(super::inbox_statuses::answer_suggestion(
            state, context, &one, request_id,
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

/// Every suggestion that waits, the first one queued first: `{id, title, suggestionType, takeBack}`.
pub(super) fn rows(state: &ChatState) -> Vec<Value> {
    let mut waiting: Vec<Value> = notes(state)
        .into_iter()
        .filter(|note| is_waiting(state, note))
        .collect();
    // One queued here just now has no time yet, and is the last.
    waiting.sort_by_key(|note| {
        let at = text(note, "queuedAt");
        (at.is_empty(), at.to_string())
    });
    let row = |note: &Value| {
        let mut row = row(
            text(note, "id"),
            text(note, "title"),
            text(note, "suggestionType"),
            text(note, "comment"),
        );
        // gxserver says where it waits, so its queue has the entry or has just let it go.
        row["placed"] = json!(!text(note, "queuedIn").is_empty());
        row
    };
    waiting.iter().map(row).collect()
}

fn row(id: &str, title: &str, kind: &str, comment: &str) -> Value {
    json!({
        "id": note_key(id),
        "title": suggestion_types::plain_title(title, kind),
        "suggestionType": suggestion_types::parse(kind).map(|kind| json!({
            "id": kind.id,
            "word": kind.word,
            "icon": kind.icon,
        })),
        "comment": comment,
        "takeBack": {
            "label": suggestion_types::TAKE_BACK,
            // Whether it was sent meanwhile is gxserver's to say (`settle_note`).
            "command": { "type": "markInboxUnread", "statusId": id },
        },
    })
}

/// Puts the queued suggestions into the chat box's queue: `prompts` are its rows, which `queue` are
/// on the wire. One taken back here has left it already, and one queued here just now has a row of
/// its own until gxserver has one.
pub(crate) fn put_in_queue(
    state: &ChatState,
    queue: &[Value],
    can_pause: bool,
    prompts: &mut Vec<QueuedPrompt>,
) {
    let panels = &state.extras.panels;
    let reopening = &panels.status_note_reopening;
    prompts.retain_mut(|prompt| {
        let row_of = |row: &&Value| text(row, "id") == prompt.id;
        let Some(items) = (queue.iter().find(row_of)).and_then(|row| row["suggestions"].as_array())
        else {
            return true;
        };
        let items: Vec<Value> = (items.iter())
            .filter(|item| !reopening.contains(&text(item, "id").to_ascii_lowercase()))
            .map(|item| {
                row(
                    text(item, "id"),
                    text(item, "title"),
                    text(item, "suggestionType"),
                    text(item, "comment"),
                )
            })
            .collect();
        let edited = queue
            .iter()
            .find(row_of)
            .map(|row| &row["suggestionEdited"]);
        show_entry(prompt, items, edited == Some(&Value::Bool(true)));
        !prompt.suggestions.is_empty()
    });
    for item in rows(state) {
        let id = id_of(&item);
        if item["placed"] == true
            || panels.placed_suggestions.contains(&id)
            || row_with(queue, &id).is_some()
        {
            continue;
        }
        let mut prompt = QueuedPrompt {
            id: format!("{QUEUEING_PROMPT_ID_PREFIX}{id}"),
            state: "queued".to_string(),
            can_pause,
            ..Default::default()
        };
        show_entry(&mut prompt, vec![item], false);
        // Where gxserver puts it: a paused one last, any other ahead of the paused ones.
        let is_paused = |prompt: &QueuedPrompt| prompt.paused == Tri::Value(true);
        let place = if asked_paused(state, &id) {
            prompt.paused = Tri::Value(true);
            prompts.len()
        } else {
            (prompts.iter().position(is_paused)).unwrap_or(prompts.len())
        };
        prompts.insert(place, prompt);
    }
}

/// The id of the suggestion a row of [`rows`] is, lowercased.
fn id_of(row: &Value) -> String {
    (text(row, "id").strip_prefix(&note_key("")))
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The row of `queue` that has suggestion `id` (lowercased).
fn row_with<'a>(queue: &'a [Value], id: &str) -> Option<&'a Value> {
    queue.iter().find(|row| {
        let items = row["suggestions"].as_array();
        (items.into_iter().flatten()).any(|item| text(item, "id").eq_ignore_ascii_case(id))
    })
}

/// gxserver's answer to a Queue it (`queued`) or Take back of suggestion `id` (lowercased) carries
/// the queue it changed. An older one only sends a frame.
pub(super) fn take_queue(state: &mut ChatState, id: &str, queued: bool, answer: &Value) {
    let Some(queue) = answer["queue"].as_array() else {
        return;
    };
    if queued {
        (state.extras.panels.placed_suggestions).insert(id.to_string());
    }
    let version = answer["queueVersion"].as_u64();
    if version.is_some() && state.session.queue_prompts.is_some() {
        crate::session::apply::apply_server_queue_versioned(state, queue, version, true);
    }
    state.core.request_publish();
}

/// A press on the row of a suggestion gxserver has not answered for yet. Take back needs no row and
/// goes at once; every other press runs on the real row as soon as there is one. The newest press
/// counts.
///
/// CDXC:Coordinators 2026-12-29 DECISION:
/// User, of such a row with its buttons greyed out: "when i click queue on a suggestion it gets added here but i can't do any of these actions here". On a chat of another computer that row could stand for half a minute. Its buttons are never off.
pub(crate) fn press(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let suggestion = |name: &str| {
        let id = action.param(name)?.as_str()?;
        let id = id.strip_prefix(QUEUEING_PROMPT_ID_PREFIX)?;
        (rows(state).iter().any(|row| id_of(row) == id)).then(|| id.to_string())
    };
    // A message of the user's that is still on its way has no buttons.
    let Some(id) = suggestion("promptId").or_else(|| suggestion("targetId")) else {
        return Vec::new();
    };
    (state.extras.panels.queueing_presses).retain(|(pressed, _)| *pressed != id);
    if action.kind == ActionKind::RemoveQueue && action.param("edit") != Some(&Value::Bool(true)) {
        let note = notes(state)
            .into_iter()
            .find(|note| text(note, "id").eq_ignore_ascii_case(&id));
        let mut back = UserAction::new(ActionKind::MarkInboxUnread);
        let status = note.map_or(id, |note| text(&note, "id").to_string());
        back.params.insert("statusId".to_string(), json!(status));
        return super::inbox_actions::handle(state, &back, context);
    }
    (state.extras.panels.queueing_presses).push((id, action.clone()));
    Vec::new()
}

/// Runs the presses of [`press`] whose rows gxserver has now.
pub(super) fn run_presses(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    for (id, mut action) in std::mem::take(&mut state.extras.panels.queueing_presses) {
        let mut waits = false;
        for name in ["promptId", "targetId"] {
            let named = action.param(name).and_then(Value::as_str);
            let Some(own) = named.and_then(|named| named.strip_prefix(QUEUEING_PROMPT_ID_PREFIX))
            else {
                continue;
            };
            let queue = state.session.queue_prompts.as_deref().unwrap_or(&[]);
            match row_with(queue, own).map(|row| text(row, "id").to_string()) {
                Some(row) => {
                    action.params.insert(name.to_string(), json!(row));
                }
                None => waits = true,
            }
        }
        if !waits {
            effects.extend(crate::composer::actions::handle(state, &action, context));
            state.core.request_publish();
        } else if rows(state).iter().any(|row| id_of(row) == id)
            && !state.extras.panels.placed_suggestions.contains(&id)
        {
            (state.extras.panels.queueing_presses).push((id, action));
        }
    }
    effects
}

/// The start of a comment, on one line.
fn short(comment: &str) -> String {
    const MOST: usize = 40;
    let words = comment.split_whitespace().collect::<Vec<_>>().join(" ");
    match words.chars().count() > MOST {
        true => {
            let start: String = words.chars().take(MOST - 1).collect();
            format!("{}\u{2026}", start.trim_end())
        }
        false => words,
    }
}

/// How a queued suggestion reads: its title, for the message Ghostex wrote around it, unless the
/// user `edited` that message. A row of an older gxserver can hold several: one line in the queue,
/// all of them on a hover (a press on the phone), and each with its Take back in the popup a click
/// opens.
fn show_entry(prompt: &mut QueuedPrompt, items: Vec<Value>, edited: bool) {
    if let (true, Some(item)) = (edited, items.first()) {
        prompt.preview = format!("Suggestion you edited: {}", text(item, "title"));
        prompt.more_lines = String::new();
        prompt.detail_title = "Queued suggestion".to_string();
        prompt.remove_label = suggestion_types::TAKE_BACK.to_string();
        prompt.suggestions = items;
        return;
    }
    let titles: Vec<&str> = items.iter().map(|item| text(item, "title")).collect();
    let comments: Vec<&str> = (items.iter().map(|item| text(item, "comment")))
        .filter(|comment| !comment.is_empty())
        .collect();
    (prompt.preview, prompt.full_text, prompt.detail_title) = match titles.as_slice() {
        [only] => {
            // The comment first: the line is cut at its end, and the title is the longer one.
            let (preview, full) = match comments.as_slice() {
                [] => (format!("Suggestion: {only}"), String::new()),
                [comment, ..] => (
                    format!(
                        "Suggestion with your comment \u{201c}{}\u{201d}: {only}",
                        short(comment)
                    ),
                    format!("{only}\n\nYour comment: {comment}"),
                ),
            };
            (preview, full, "Queued suggestion".to_string())
        }
        many => {
            let with = match comments.len() {
                0 => "",
                1 => " (with your comment)",
                _ => " (with your comments)",
            };
            let lines: Vec<String> = (items.iter())
                .map(|item| match text(item, "comment") {
                    "" => format!("• {}", text(item, "title")),
                    comment => format!("• {}\n   Your comment: {comment}", text(item, "title")),
                })
                .collect();
            (
                format!("{} suggestions{with}: {}", many.len(), many.join(" · ")),
                // A long title takes two lines there.
                lines.join("\n"),
                format!("{} queued suggestions", many.len()),
            )
        }
    };
    // The message the agent gets is not the user's own words: the titles stand for it.
    prompt.more_lines = String::new();
    prompt.detail_text = String::new();
    prompt.detail_markdown = String::new();
    prompt.detail_references = Vec::new();
    prompt.remove_label = suggestion_types::TAKE_BACK.to_string();
    prompt.suggestions = items;
}
