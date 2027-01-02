//! The document's `replyCards`: what each card the user answered was, by the key its message's
//! chip carries (`pageChange.ref`, `transcript/card_reply.rs`). A message keeps only a tag or a
//! number, and what it names changes on its own (a question's text, a status that comes back), so
//! it is looked up here and not in the message's row.
//!
//! An entry is a Recent row (`recent_answers`: `key`, `title`, `readOnly` and the rest), which
//! opens as the read-only card it opens as there; or `{title, open}` for one that opens as itself
//! (a page, a form, a work item, a thread); or `{key, title}` for a card still waiting in the
//! Inbox. Unlike Recent it is not limited to a day. A key with no entry is a card this chat no
//! longer has: its chip shows the title the message holds, if any, and does not open.

use serde_json::{json, Map, Value};

use crate::document::SharedValue;
use crate::extras::work_cards::at_ms;
use crate::state::{ChatContext, ChatState};
use crate::transcript::card_reply;
use ghostex_gx_protocol::ChatRole;

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// What the cards were built from: while none of it moved, they are the same shared value.
#[derive(Clone, Debug, PartialEq)]
struct Inputs {
    wanted: Vec<(String, String)>,
    /// A question asked with answer links is read from the messages.
    messages: usize,
    threads: u64,
    own_work: u64,
    askers: u64,
    forms: u64,
    needs_you: Option<Value>,
    /// The ages the cards show ("5m") move with the clock.
    minute: i64,
}

#[derive(Clone, Debug)]
pub struct KeptReplyCards {
    inputs: Inputs,
    value: SharedValue,
}

/// The keys the user's messages in this chat name, each once, with its fallback work item.
fn wanted(state: &ChatState) -> Vec<(String, String)> {
    let mut wanted: Vec<(String, String)> = Vec::new();
    for message in state.messages.composed.iter() {
        if message.role != ChatRole::User {
            continue;
        }
        let words = crate::transcript::prose::prose_markdown(&message.blocks);
        let Some(change) = card_reply::read(&words) else {
            continue;
        };
        for (reference, item) in card_reply::references(&change) {
            if !wanted.iter().any(|(known, _)| known == reference) {
                wanted.push((reference.to_string(), item.to_string()));
            }
        }
    }
    wanted
}

pub(crate) fn project_kept(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptReplyCards>,
) -> SharedValue {
    let now_ms = context.now_millis();
    let wanted = wanted(state);
    let any = !wanted.is_empty();
    let inputs = Inputs {
        messages: if any {
            state.messages.composed.len()
        } else {
            0
        },
        threads: state.session.coordinator_threads.stamp(),
        own_work: state.session.session_work.stamp(),
        askers: state.transcript_view.askers.stamp(),
        forms: state.transcript_view.question_forms.stamp(),
        needs_you: state.session.needs_you.clone().filter(|_| any),
        minute: if any { now_ms / 60_000 } else { 0 },
        wanted,
    };
    if let Some(kept) = kept.as_ref().filter(|kept| kept.inputs == inputs) {
        return kept.value.clone();
    }
    let cards: Map<String, Value> = inputs
        .wanted
        .iter()
        .filter_map(|(reference, item)| {
            let card = card(state, now_ms, reference).or_else(|| work_item(state, item))?;
            Some((reference.clone(), card))
        })
        .collect();
    let cards = Value::Object(cards);
    let value = match kept.take() {
        Some(kept) if *kept.value == cards => kept.value,
        _ => SharedValue::from(cards),
    };
    *kept = Some(KeptReplyCards {
        inputs,
        value: value.clone(),
    });
    value
}

/// A waiting reply taken back to the chat box to edit: the user's words after the pill Reply in
/// chat box would have put there (`questions/answer_pills.rs`), so it still counts as that reply
/// when it is sent again. One whose card is not here any more, or that holds no words of the
/// user's (Do it, Approved), keeps its whole text, which the agent needs.
pub(crate) fn for_editing(state: &ChatState, text: String) -> String {
    if card_reply::is_queued(&text) {
        return text;
    }
    pill_and_words(state, &text).unwrap_or(text)
}

fn pill_and_words(state: &ChatState, text: &str) -> Option<String> {
    let change = card_reply::read(text)?;
    let reply = change.reply.as_ref().filter(|reply| !reply.pressed)?;
    let card = card(state, 0, &reply.reference);
    let title = match change.title.as_str() {
        "" => text_of(card.as_ref()?, "title"),
        title => title,
    };
    let (tags, settles) = match reply.icon {
        "question" => {
            // "W34 Q56: words" names its work item too.
            let item = text
                .trim_start()
                .split_whitespace()
                .next()
                .filter(|word| word.starts_with('W'))
                .unwrap_or_default();
            (format!("{item} {}", reply.reference), true)
        }
        "status" => (reply.reference.clone(), false),
        "suggestion" => {
            let key = text_of(card.as_ref()?, "key").to_string();
            (key.rsplit(':').next()?.to_string(), false)
        }
        _ => return None,
    };
    let pill = crate::questions::answer_pills::pill(title, &tags, settles)?;
    Some(format!("{pill}{}", change.note))
}

fn card(state: &ChatState, now_ms: i64, reference: &str) -> Option<Value> {
    if let Some(title) = reference.strip_prefix("suggestion:") {
        // The message names a suggestion without the word stored before its title ("Bug: …").
        return super::inbox_statuses::reply_card(state, now_ms, |note| {
            let stored = text_of(note, "title");
            stored == title
                || stored
                    .strip_suffix(title)
                    .is_some_and(|word| word.trim_end().ends_with(':'))
        });
    }
    if let Some(thread) = reference.strip_prefix("thread:") {
        return thread_card(state, thread);
    }
    match reference.as_bytes().first()? {
        b'S' => super::inbox_statuses::reply_card(state, now_ms, |note| {
            text_of(note, "id").eq_ignore_ascii_case(reference)
        }),
        b'W' => work_item(state, reference),
        _ => question(state, now_ms, reference),
    }
}

fn work_items(state: &ChatState) -> impl Iterator<Item = &Value> {
    super::work_source::work_of(state)
        .and_then(|work| work["items"].as_array())
        .into_iter()
        .flatten()
}

/// A work item, opened on the Work panel.
fn work_item(state: &ChatState, reference: &str) -> Option<Value> {
    let item = work_items(state).find(|item| text_of(item, "ref") == reference)?;
    let number = reference.strip_prefix('W')?;
    Some(json!({
        "title": text_of(item, "title"),
        "open": { "type": "jumpToWorkCard", "key": format!("work:{number}") },
    }))
}

/// `thread` is a global session ref (`S1u:P2alb:G6vgz`).
fn thread_card(state: &ChatState, thread: &str) -> Option<Value> {
    let mut parts = thread.rsplit(':');
    let (session, project) = (parts.next()?, parts.next()?);
    let threads = state.session.coordinator_threads.as_deref()?;
    let row = threads["threads"]
        .as_array()?
        .iter()
        .find(|row| text_of(row, "sessionId") == session && text_of(row, "projectId") == project)?;
    Some(json!({
        "title": text_of(row, "title"),
        "open": {
            "type": "openCoordinatorThread",
            "serverId": text_of(row, "serverId"),
            "projectId": project,
            "sessionId": session,
        },
    }))
}

/// The question tagged `tag`: a work item's ask, a to-do, a form's or page's question, or one
/// asked with answer links.
fn question(state: &ChatState, now_ms: i64, tag: &str) -> Option<Value> {
    let tagged = |value: &Value| text_of(value, "tag").eq_ignore_ascii_case(tag);
    for item in work_items(state) {
        let Some(ask) = item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|ask| tagged(ask))
        else {
            continue;
        };
        return Some(match at_ms(text_of(ask, "settledAt")) {
            Some(at) if ask["open"] != true => {
                super::work_cards::answered_ask_row(item, ask, at, now_ms)
            }
            _ => json!({
                "key": format!("work-ask:{}:{}", text_of(item, "ref"), text_of(ask, "tag")),
                "title": text_of(ask, "text"),
            }),
        });
    }
    if let Some(todo) = super::needs_you::reply_card(state, now_ms, tag) {
        return Some(todo);
    }
    let askers = &state.transcript_view.askers;
    if let Some((message_id, form_id)) =
        crate::questions::open_questions::newest_one_click_ask(state, tag)
    {
        let title = one_click_title(state, &message_id, tag);
        return Some(json!({
            "title": title,
            "open": { "type": "openResource", "id": form_id },
        }));
    }
    let asker = crate::transcript::open_questions::tag_target(askers, tag)?;
    let title = state
        .transcript_view
        .question_forms
        .iter()
        .filter(|form| form.id == asker.id)
        .flat_map(|form| form.questions.iter())
        .find(|question| question.tag.eq_ignore_ascii_case(tag))
        .map_or(asker.title.as_str(), |question| question.title.as_str());
    Some(json!({
        "title": crate::questions::form_links::plain_words(title),
        "open": super::work_cards::open_resource(state, asker),
    }))
}

fn one_click_title(state: &ChatState, message_id: &str, tag: &str) -> String {
    state
        .messages
        .composed
        .iter()
        .find(|message| message.id == message_id)
        .map(|message| crate::transcript::prose::prose_markdown(&message.blocks))
        .and_then(|prose| {
            crate::transcript::inline_answers::inline_questions(&prose)
                .into_iter()
                .find(|question| question.tag.eq_ignore_ascii_case(tag))
        })
        .map(|question| crate::questions::form_links::plain_words(&question.question))
        .unwrap_or_default()
}
