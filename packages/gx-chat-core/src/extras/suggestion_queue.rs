//! What the user queued from the suggestions (Queue it): one entry in the chat's own queue, above
//! the chat box, with that queue's look and buttons. gxserver keeps the queue and sends the entry
//! as one message (the user's decision is in server/src/session_needs_you/suggestion_queue.rs); a
//! click shows here at once.
//!
//! CDXC:Coordinators 2026-12-27 SEE-ALSO:
//! apps/desktop/src/app/native_chat/{queue,queued_prompt_panel}.rs (the desktop's and the web's
//! row and its popup) and apps/mobile/app/src/chat/native/composer/QueueList.tsx (the phone's).

use ghostex_gx_protocol::suggestion_types;
use serde_json::{json, Map, Value};

use super::inbox_statuses::{note_key, notes};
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
        suggestion_types::QUEUE_IT
    } else {
        suggestion_types::DO_IT
    }
}

/// What follows a suggestion's key in the row its comment's draft is kept under.
const COMMENT_DRAFT: &str = ":comment";

/// Where the comment typed for the suggestion with row key `key` is kept until it is queued.
pub(super) fn comment_key(key: &str) -> String {
    format!("{key}{COMMENT_DRAFT}")
}

/// Whether the Reply draft row `row` is one suggestion's own (its comment, or why it is
/// dismissed), which never becomes the session's one Reply draft.
pub fn is_own_draft(row: &str) -> bool {
    row.ends_with(COMMENT_DRAFT) || row.ends_with(super::suggestion_reports::WHY_DRAFT)
}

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
        "label": suggestion_types::COMMENT_AND_QUEUE,
        // It waits in the queue, where Edit puts it in the chat box.
        "sendOnly": true,
        "sendLabel": suggestion_types::COMMENT_AND_QUEUE,
        "hint": suggestion_types::COMMENT_HINT,
        "tag": "",
        "name": super::work_cards::reply_name(title),
        "title": super::work_cards::reply_title(title),
        // Queued with a comment before and taken back.
        "words": text(note, "comment"),
        "send": { "type": "inboxStatuses", "op": "answer", "id": text(note, "id"), "answer": "do" },
    })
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
/// on the wire. One taken back here has left its entry already, and one queued here just now is in
/// the entry it will join, or in a row of its own until gxserver has one.
pub(crate) fn put_in_queue(state: &ChatState, queue: &[Value], prompts: &mut Vec<QueuedPrompt>) {
    let waiting = rows(state);
    let entry_of = |id: &str| {
        let row = queue.iter().find(|row| text(row, "id") == id)?;
        row["suggestions"].as_array().map(|items| (row, items))
    };
    let known = |id: &Value| {
        (queue.iter()).any(|row| {
            let items = row["suggestions"].as_array().into_iter().flatten();
            items
                .filter_map(|item| item["id"].as_str())
                .any(|item| *id == *note_key(item))
        })
    };
    let mut coming: Vec<Value> = (waiting.iter())
        .filter(|row| row["placed"] == false && !known(&row["id"]))
        .cloned()
        .collect();
    prompts.retain_mut(|prompt| {
        let Some((entry, items)) = entry_of(&prompt.id) else {
            return true;
        };
        let reopening = &state.extras.panels.status_note_reopening;
        let mut items: Vec<Value> = (items.iter())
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
        let takes_more = prompt.state == "queued"
            && entry["paused"] != true
            && entry["startupSend"] != true
            && text(entry, "errorMessage").is_empty();
        if takes_more {
            items.append(&mut coming);
        }
        show_entry(prompt, items);
        !prompt.suggestions.is_empty()
    });
    if !coming.is_empty() {
        let mut prompt = QueuedPrompt {
            id: format!("{QUEUEING_PROMPT_ID_PREFIX}suggestions"),
            state: "queued".to_string(),
            // gxserver has nothing yet that a button could act on.
            busy: true,
            ..Default::default()
        };
        show_entry(&mut prompt, coming);
        prompts.push(prompt);
    }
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

/// How an entry reads: one line in the queue however many are in it, all of them on a hover (a
/// press on the phone), and each with its Take back in the popup a click opens.
fn show_entry(prompt: &mut QueuedPrompt, items: Vec<Value>) {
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
