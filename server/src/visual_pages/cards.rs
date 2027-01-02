//! "Send this one": one card of a question page goes to the agent on its own while the rest of
//! the page stays open (`POST /visual/<id>/card`).
//!
//! What was sent is kept on the page's record under `sentCards`, by question key; the page itself
//! stays unanswered (`answeredAt` is not set) until Submit, or until its last card went out. The
//! message waits in the page's ordinary answer jobs (delivery.rs) under `card-<uuid>`, held for the
//! Unsend window; cards sent while one is held join it and go as one message.
//!
//! CDXC:LivePages 2026-12-23 DECISION:
//! User picks on the proposal page (W874, ca1453d3):
//! - Q2372 "Button on each card": every card has its own "Send this one".
//! - Q2373, on which pages: pages with 5 or more questions, until the 2026-12-30 DECISION below.
//! - Q2374 "The agent that made the page" starts a worker when a note asks for one; there is no
//!   "Start a worker" button.
//! - Shown on that page and agreed with it: 5 seconds of Unsend on a single card (cards sent within
//!   them go together), Submit sends only what was not sent
//!   yet, the first press counts across devices, Change tells the agent what is different, no
//!   second confirmation, and the Inbox keeps one row for the page.
//! - User, on taking a sent message back: "call the undo send feature "unsend" so you can unsend a
//!   message please everywhere 1 name. "unsend"". A sent card's button says Unsend for the same
//!   reason, never Undo (gx-chat-core composer/unsend.rs is the chat's).
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User: "I really want to always have the "Send this one" button there. Sometimes it's not there in
//! the triage pages that I get from you." It was missing on pages with fewer than 5 questions, so now
//! every card that asks something has it, on every page. Where one press takes all the page asks (one
//! question, or a group that is the whole page) it is the page's own Send (kit/send_one.js), which
//! takes the words in "Anything else?" along; the route refuses such a card. Supersedes Q2373.
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! A card whose Live page was asked for (card_pages.rs) and that holds only the suggested answer is
//! not answered: the reader said they don't know yet. The page's Send closes the page as ever and
//! names such questions in `open`; `send_but` then takes the other answers as cards, and the page is
//! open in the Inbox with only those left. Everything the reader typed goes along at once, a note on
//! such a card too, marked as a note: the user was annoyed by words that got lost and by a page that
//! stayed in view after Send. An answer the reader picked there themselves goes with the page.
//!
//! CDXC:LivePages 2026-12-28 DECISION:
//! User: "If I have 5 seconds' undo, I should see a toast for 5 seconds so I can undo what I just did on a live page or on something like this." A card waits as long as Unsend is set to (Settings > Chat), not always five seconds, and not at all while that is off. Submit waits too (held.rs).
//!
//! CDXC:LivePages 2026-12-23 WHY:
//! The message has a tag of its own, never `<ghostex-page-answers>`: every app and gxserver up to
//! 14.1.0 reads that one as the whole page being answered (gx-chat-core `answers_page_ids`), so one
//! sent card would have closed the page for people who had not updated. It also starts with `<`,
//! because plain words like "Q2310: merge" settle the question they name (`said_in`).
//!
//! CDXC:LivePages 2026-12-23 SEE-ALSO:
//! kit/send_one.js (the button and the folded line), packages/gx-chat-core/src/transcript/page_card.rs
//! (reads the message), packages/find/src/scan/prompt_text.rs, coordinators/brief.rs
//! (`CONTROL_MARKERS`), ghostex_cli/page.rs (`ghostex page card`), ghostex_cli/visual_guide.md and
//! coordinators/playbook_chapters.md (what the agent does with one card).

use std::{collections::HashSet, sync::Arc};

use axum::{
    body::{to_bytes, Body},
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{
    domain::{read_domain_rpc_params, DomainStateError},
    protocol::rpc_success,
    server::{domain_error_response, routed_json, AppState, RoutedResponse},
};

use super::{
    answers::{reply, too_long_for_agent, ANSWERS_BODY_MAX_BYTES, ANSWERS_TOO_LONG},
    delivery::{self, Delivery},
    questions::{answered_in, stored_page_questions, PageQuestion},
    retire,
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{is_page_id, page_exists, read_record, update_answers_record},
};

pub(crate) const VISUAL_PAGE_CARD_SUFFIX: &str = "/card";
pub const REPORT_VISUAL_PAGE_CARD_ENDPOINT: &str = "/api/reportVisualPageCard";

/// How often one card can be changed after it was sent: a page's script reaches this route without
/// a token, so it must not be able to type to the agent without end.
const MAX_CHANGES: u32 = 20;
const BATCH_PREFIX: &str = "card-";
pub(super) const RECORD_KEY: &str = "sentCards";
const REPORT_TEXT_MAX_CHARS: usize = 120;
/// How many newer versions of a page a report follows.
const REPLACED_MAX_HOPS: usize = 8;

/// One card as it was sent.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SentCard {
    tag: String,
    title: String,
    /// The card's own keys only: its pick and its notes.
    answers: Map<String, Value>,
    /// Whose answer the owner took over for it (taken.rs), or "".
    #[serde(skip_serializing_if = "String::is_empty")]
    from: String,
    at_ms: i64,
    /// The job that carries it (`answerDeliveries`).
    batch: String,
    /// What the agent already has, while a change to it can still be unsent.
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<Box<SentCard>>,
    #[serde(skip_serializing_if = "is_zero")]
    changes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<CardReport>,
}

/// How the agent says the card's work is going.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CardReport {
    /// `working`, `finished` or `left` (left open, as the user asked).
    state: String,
    /// The global ref of the session that does the work.
    #[serde(skip_serializing_if = "String::is_empty")]
    thread: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    thread_title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    link: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    text: String,
    at_ms: i64,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A page's sent cards in the order of its questions.
type Cards = Vec<(String, SentCard)>;

fn cards_in(record: &Value) -> Cards {
    record
        .get(RECORD_KEY)
        .and_then(Value::as_object)
        .map(|cards| {
            cards
                .iter()
                .filter_map(|(key, card)| {
                    Some((key.clone(), serde_json::from_value(card.clone()).ok()?))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_cards(record: &mut Value, cards: &Cards) {
    if cards.is_empty() {
        if let Some(fields) = record.as_object_mut() {
            fields.remove(RECORD_KEY);
        }
        return;
    }
    let map: Map<String, Value> = cards
        .iter()
        .map(|(key, card)| (key.clone(), json!(card)))
        .collect();
    record[RECORD_KEY] = Value::Object(map);
}

/// Whether the question under `key` was sent on its own.
pub(super) fn is_sent(record: &Value, key: &str) -> bool {
    record
        .get(RECORD_KEY)
        .is_some_and(|cards| cards.get(key).is_some())
}

/// How many of the page's questions were sent on their own.
pub(super) fn sent_count(record: &Value) -> usize {
    record
        .get(RECORD_KEY)
        .and_then(Value::as_object)
        .map_or(0, Map::len)
}

fn job_of(record: &Value, batch: &str) -> Option<Delivery> {
    serde_json::from_value(record.get("answerDeliveries")?.get(batch)?.clone()).ok()
}

fn is_held(record: &Value, card: &SentCard) -> bool {
    job_of(record, &card.batch).is_some_and(|job| job.held)
}

/// The job of a card that left its Unsend window and has not reached the agent yet.
fn on_its_way(record: &Value, card: &SentCard) -> Option<Delivery> {
    job_of(record, &card.batch).filter(|job| !job.held)
}

/// The keys of the sent cards the reader opened for a change (kit/send_one.js `reopened`).
fn reopened_keys(record: &Value) -> Vec<&str> {
    record
        .pointer("/draft/reopened")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|key| is_sent(record, key))
        .collect()
}

/// Whether the reader opened the sent card `key` for a change.
pub(super) fn is_reopened(record: &Value, key: &str) -> bool {
    reopened_keys(record).contains(&key)
}

/// The page's draft answers without those of sent cards: they are with the agent, unless the reader
/// opened a card for a change.
pub(super) fn draft_left(record: &Value) -> Map<String, Value> {
    let kit = record.pointer("/draft/kit").and_then(Value::as_object);
    let sent = cards_in(record);
    let reopened = reopened_keys(record);
    kit.into_iter()
        .flatten()
        .filter(|(answer, _)| {
            !sent
                .iter()
                .any(|(key, _)| belongs_to(answer, key) && !reopened.contains(&key.as_str()))
        })
        .map(|(answer, value)| (answer.clone(), value.clone()))
        .collect()
}

/// A question's own answers in `kit`, under the key `to`.
pub(super) fn own_answers(kit: &Map<String, Value>, key: &str, to: &str) -> Map<String, Value> {
    kit.iter()
        .filter(|(answer, value)| belongs_to(answer, key) && !value.is_null())
        .map(|(answer, value)| {
            let rest = answer.strip_prefix(key).unwrap_or_default();
            (format!("{to}{rest}"), value.clone())
        })
        .collect()
}

/// Whether two answers of the page say the same on the question `key`.
pub(super) fn same_answers_of(key: &str, was: &Value, now: &Value) -> bool {
    match (was.as_object(), now.as_object()) {
        (Some(was), Some(now)) => own_answers(was, key, key) == own_answers(now, key, key),
        _ => was == now,
    }
}

/// Whether a card opened for a change differs from what was sent, the page's own suggestion
/// included.
pub(super) fn has_unsent_change(record: &Value) -> bool {
    let Some(kit) = record.pointer("/draft/kit").and_then(Value::as_object) else {
        return false;
    };
    let reopened = reopened_keys(record);
    cards_in(record).iter().any(|(key, card)| {
        reopened.contains(&key.as_str()) && own_answers(kit, key, key) != card.answers
    })
}

/// Whether an answers key belongs to the question `key`: its pick, its note, or the note under one
/// of its choices' mockups (kit/setup.js `collect`).
pub(super) fn belongs_to(answer: &str, key: &str) -> bool {
    let note = ghostex_gx_visual::questions::NOTE_SUFFIX;
    answer.strip_prefix(key).is_some_and(|rest| {
        rest.is_empty() || rest == note || (rest.starts_with(" \u{b7} ") && rest.ends_with(note))
    })
}

/// Whether a card's answers say anything: a pick that is no Skip, or a note.
fn says_something(answers: &Map<String, Value>) -> bool {
    answers.values().any(|value| match value {
        Value::Null => false,
        Value::String(text) => {
            let text = text.trim();
            !text.is_empty() && text != ghostex_gx_visual::questions::SKIPPED
        }
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        _ => true,
    })
}

/// The questions that go together with `question` (its `together` group), itself included.
fn group_of<'a>(
    question: &'a PageQuestion,
    questions: &'a [PageQuestion],
) -> Vec<&'a PageQuestion> {
    if question.together.is_empty() {
        return vec![question];
    }
    questions
        .iter()
        .filter(|other| other.together == question.together)
        .collect()
}

/// How a question is named to the agent: its tag, else its key in quotes.
pub(super) fn name_of(key: &str, tag: &str) -> String {
    if tag.is_empty() || tag.contains(char::is_whitespace) {
        format!("\"{}\"", key.replace('"', "'"))
    } else {
        tag.to_string()
    }
}

pub(super) fn escape_attribute(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn tags_attribute(cards: &[&(String, SentCard)]) -> String {
    let from = super::taken::attribute(
        cards
            .iter()
            .map(|(key, card)| (name_of(key, &card.tag), card.from.as_str())),
    );
    if cards.iter().all(|(_, card)| card.tag.is_empty()) {
        return from;
    }
    let tags: Vec<&str> = cards
        .iter()
        .map(|(_, card)| {
            if card.tag.is_empty() || card.tag.contains(char::is_whitespace) {
                "-"
            } else {
                card.tag.as_str()
            }
        })
        .collect();
    format!(" tags=\"{}\"{from}", escape_attribute(&tags.join(" ")))
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// What the agent is told about the page's other cards.
fn others_line(sent_now: usize, open: usize) -> String {
    let sent = match sent_now {
        0 => "The user sent only these notes.".to_string(),
        1 => "The user sent only this card.".to_string(),
        _ => format!("The user sent only these {sent_now} cards."),
    };
    match open {
        0 => "Every question on the page is sent now.".to_string(),
        1 => format!("{sent} The other question on the page is still open: don't act on it, and don't retire or replace the page."),
        _ => format!("{sent} The other {open} questions on the page are still open: don't act on them, and don't retire or replace the page."),
    }
}

/// The questions the user wants explained first (card_pages.rs), all of them that go together, so the
/// agent doesn't start on half an answer.
fn waiting_line(waiting: &[String]) -> String {
    match waiting {
        [] => String::new(),
        [one] => format!("\nAsked for a Live page, no answer yet: {one}."),
        _ => format!(
            "\nAsked for a Live page, no answer yet: {}. Don't start on part of them.",
            waiting.join(", ")
        ),
    }
}

/// The unsent questions among `keys`, each with what goes together with it, in the page's order.
fn unsent_with_groups<'a>(
    record: &Value,
    keys: &[String],
    questions: &'a [PageQuestion],
) -> Vec<&'a PageQuestion> {
    let all: HashSet<&str> = questions
        .iter()
        .filter(|question| keys.contains(&question.key))
        .flat_map(|question| group_of(question, questions))
        .map(|question| question.key.as_str())
        .collect();
    questions
        .iter()
        .filter(|question| all.contains(question.key.as_str()) && !is_sent(record, &question.key))
        .collect()
}

fn names_of(questions: &[&PageQuestion]) -> Vec<String> {
    questions
        .iter()
        .map(|question| name_of(&question.key, question.tag.trim()))
        .collect()
}

/// How the agent shows on the card what happens with it; nothing for an agent on another computer,
/// whose Ghostex does not have the page.
fn report_line(id: &str, cards: &[&(String, SentCard)], reports: bool) -> String {
    let Some((key, card)) = cards.first().filter(|_| reports) else {
        return String::new();
    };
    let name = name_of(key, &card.tag);
    let each = if cards.len() > 1 {
        ", for each card"
    } else {
        ""
    };
    format!("\nThe card shows how it goes{each}: ghostex page card {id} {name} working --thread <session ref> when the work starts, then ghostex page card {id} {name} finished --link <result>.")
}

/// The message for the cards of one batch: the new ones in one block, the changed ones in another.
fn message_for(
    id: &str,
    title: &str,
    batch: &[&(String, SentCard)],
    open: usize,
    waiting: &[String],
    reports: bool,
) -> String {
    let title = escape_attribute(title);
    let (changed, fresh): (Vec<_>, Vec<_>) = batch
        .iter()
        .copied()
        .partition(|(_, card)| card.before.is_some());
    let mut blocks = Vec::new();
    if !fresh.is_empty() {
        let answers: Map<String, Value> = fresh
            .iter()
            .flat_map(|(_, card)| card.answers.clone())
            .collect();
        blocks.push(format!(
            "<ghostex-page-card page=\"{id}\" title=\"{title}\"{} open=\"{open}\">\n{}\n{}{}{}\n</ghostex-page-card>",
            tags_attribute(&fresh),
            pretty(&Value::Object(answers)),
            others_line(fresh.len(), open),
            waiting_line(waiting),
            report_line(id, &fresh, reports),
        ));
    }
    if !changed.is_empty() {
        blocks.push(change_block(id, &title, &changed, open, reports));
    }
    blocks.join("\n\n")
}

fn change_block(
    id: &str,
    escaped_title: &str,
    changed: &[&(String, SentCard)],
    open: usize,
    reports: bool,
) -> String {
    let was: Map<String, Value> = changed
        .iter()
        .filter_map(|(_, card)| card.before.as_ref())
        .flat_map(|before| before.answers.clone())
        .collect();
    let now: Map<String, Value> = changed
        .iter()
        .flat_map(|(_, card)| card.answers.clone())
        .collect();
    format!(
        "<ghostex-page-card page=\"{id}\" title=\"{escaped_title}\"{} open=\"{open}\" change=\"true\">\n{}\nThe user changed what they sent before. Adjust the work, and say what can't be undone.{}\n</ghostex-page-card>",
        tags_attribute(changed),
        pretty(&json!({"was": was, "now": now})),
        report_line(id, changed, reports),
    )
}

/// Whether the agent the page answers to runs on this computer, where `ghostex page card` finds the
/// page.
fn agent_reports_here(record: &Value, server_id: &str) -> bool {
    let reference = super::store::reply_session_ref(record)
        .or_else(|| record["sessionRef"].as_str())
        .unwrap_or_default();
    reference.starts_with(&format!("{server_id}:"))
}

pub(super) fn page_title(record: &Value) -> &str {
    record["title"].as_str().unwrap_or("Live page")
}

/// Rebuilds the message of a held batch from the cards in it now, or drops the batch when no card
/// is left in it.
fn rebuild_batch(
    record: &mut Value,
    id: &str,
    batch: &str,
    questions: &[PageQuestion],
    server_id: &str,
) {
    let cards = cards_in(record);
    let mine: Vec<&(String, SentCard)> = cards
        .iter()
        .filter(|(_, card)| card.batch == batch)
        .collect();
    if mine.is_empty() {
        if let Some(jobs) = record["answerDeliveries"].as_object_mut() {
            jobs.remove(batch);
        }
        return;
    }
    let message = message_for(
        id,
        page_title(record),
        &mine,
        questions.len().saturating_sub(cards.len()),
        &names_of(&unsent_with_groups(
            record,
            &super::card_pages::asked_keys(record),
            questions,
        )),
        agent_reports_here(record, server_id),
    );
    record["answerDeliveries"][batch]["message"] = json!(message);
}

/// Why a card could not be sent, unsent or changed: the status and the words the reader sees.
pub(super) struct Refusal(pub(super) StatusCode, pub(super) &'static str);

pub(super) const GONE: Refusal = Refusal(StatusCode::NOT_FOUND, "No such page.");
pub(super) const ALREADY_SENT: Refusal =
    Refusal(StatusCode::CONFLICT, "This card was already sent.");
const ALL_SENT: Refusal = Refusal(StatusCode::CONFLICT, "These answers were already sent.");
pub(super) const NOT_SAVED: Refusal = Refusal(
    StatusCode::INTERNAL_SERVER_ERROR,
    "The card could not be saved.",
);
const TOO_LATE: Refusal = Refusal(
    StatusCode::CONFLICT,
    "It already went to the agent. Use Change to send something different.",
);

/// Whether the page still takes single cards.
pub(super) fn check_page(record: &Value) -> Result<(), Refusal> {
    if answered_in(record) {
        return Err(ALL_SENT);
    }
    if super::take_back::changes_an_answer(record) {
        return Err(Refusal(
            StatusCode::CONFLICT,
            "You took this page's answer back. Send the whole page again.",
        ));
    }
    if record["replacedBy"]["id"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
    {
        return Err(Refusal(
            StatusCode::CONFLICT,
            "A newer version replaced this page. Open the newest one to send this card.",
        ));
    }
    if record["retiredAt"].is_string() {
        return Err(Refusal(
            StatusCode::CONFLICT,
            "This page was taken back, so nothing can be sent from it.",
        ));
    }
    if record["sessionRef"]
        .as_str()
        .is_none_or(|reference| reference.trim().is_empty())
    {
        return Err(Refusal(
            StatusCode::CONFLICT,
            "This page isn't linked to an agent, so nothing can be sent from it.",
        ));
    }
    Ok(())
}

/// The cards of a request, each with only the keys that belong to it, checked against the page.
fn read_cards(
    given: &Map<String, Value>,
    questions: &[PageQuestion],
    change: bool,
) -> Result<Vec<(String, Map<String, Value>)>, Refusal> {
    let mut cards = Vec::new();
    for question in questions {
        let Some(answers) = given.get(&question.key).and_then(Value::as_object) else {
            continue;
        };
        let answers: Map<String, Value> = answers
            .iter()
            .filter(|(key, value)| belongs_to(key, &question.key) && !value.is_null())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if !says_something(&answers) {
            return Err(Refusal(
                StatusCode::BAD_REQUEST,
                "Pick an answer or write a note first.",
            ));
        }
        let group = group_of(question, questions);
        if !change && group.len() == questions.len() {
            return Err(Refusal(
                StatusCode::BAD_REQUEST,
                "Nothing else is left on this page. Use Send.",
            ));
        }
        if group
            .iter()
            .any(|other| !given.get(&other.key).is_some_and(Value::is_object))
        {
            return Err(Refusal(
                StatusCode::BAD_REQUEST,
                "This card goes together with another one. Send both.",
            ));
        }
        cards.push((question.key.clone(), answers));
    }
    if cards.is_empty() {
        return Err(Refusal(
            StatusCode::BAD_REQUEST,
            "That card isn't on this page.",
        ));
    }
    Ok(cards)
}

/// Puts `given` on the record as sent, in the batch that is still waiting out its Unsend or in a new
/// one, and returns that batch's id; `None` when there was nothing new to send.
fn hold(
    record: &mut Value,
    id: &str,
    questions: &[PageQuestion],
    given: Vec<(String, Map<String, Value>)>,
    change: bool,
    server_id: &str,
    taken: Option<&Value>,
    unsend_ms: i64,
) -> Result<Option<String>, Refusal> {
    let mut cards = cards_in(record);
    let taken = super::taken::Taken::read(taken, record);
    let known = |cards: &Cards, key: &str| cards.iter().position(|(sent, _)| sent == key);
    // The first press counts: a card another device already sent is refused, unless this is the
    // same press arriving twice.
    let mut new = Vec::new();
    for (key, answers) in given {
        match known(&cards, &key) {
            Some(at) if cards[at].1.answers == answers => {}
            Some(_) if !change => return Err(ALREADY_SENT),
            None if change => {
                return Err(Refusal(
                    StatusCode::CONFLICT,
                    "This card wasn't sent yet, so there is nothing to change.",
                ))
            }
            // A change must never overtake the card it changes: the agent would act on the old one last.
            Some(at) if on_its_way(record, &cards[at].1).is_some() => {
                return Err(Refusal(
                    StatusCode::CONFLICT,
                    if on_its_way(record, &cards[at].1).is_some_and(|job| job.failure.is_some()) {
                        "This card hasn't reached the agent yet. Keep it as sent, then press Send again."
                    } else {
                        "This card is still on its way to the agent. Try again in a moment."
                    },
                ))
            }
            Some(at) if cards[at].1.changes >= MAX_CHANGES => {
                return Err(Refusal(
                    StatusCode::CONFLICT,
                    "This card was changed too many times. Write to the agent in the chat instead.",
                ))
            }
            _ => new.push((key, answers)),
        }
    }
    if new.is_empty() {
        return Ok(None);
    }
    let batch = cards
        .iter()
        .map(|(_, card)| card.batch.clone())
        .find(|batch| job_of(record, batch).is_some_and(|job| job.held))
        .unwrap_or_else(|| format!("{BATCH_PREFIX}{}", uuid::Uuid::new_v4().simple()));
    let now = now_ms();
    for (key, answers) in new {
        let question = questions.iter().find(|question| question.key == key);
        let mut card = SentCard {
            tag: question.map_or_else(String::new, |question| question.tag.trim().to_string()),
            title: question.map_or_else(String::new, |question| question.title.clone()),
            answers,
            from: taken.on(&key).to_string(),
            at_ms: now,
            batch: batch.clone(),
            ..SentCard::default()
        };
        match known(&cards, &key) {
            Some(at) => {
                let earlier = cards[at].1.clone();
                card.changes = earlier.changes + 1;
                // A second change inside the same Unsend window still tells the agent what it has.
                card.before = Some(match earlier.before {
                    Some(before) if earlier.batch == batch => before,
                    _ if is_held(record, &earlier) => {
                        // Not with the agent yet: it is simply sent as it is now.
                        cards[at].1 = card;
                        continue;
                    }
                    _ => Box::new(SentCard {
                        before: None,
                        ..earlier
                    }),
                });
                cards[at].1 = card;
            }
            None => cards.push((key, card)),
        }
    }
    let order = |key: &str| questions.iter().position(|question| question.key == key);
    cards.sort_by_key(|(key, _)| order(key).unwrap_or(usize::MAX));
    write_cards(record, &cards);
    let mut job = Delivery::new(String::new(), true);
    job.held = true;
    job.next_at = now + unsend_ms;
    record["answerDeliveries"][&batch] = json!(job);
    rebuild_batch(record, id, &batch, questions, server_id);
    let message = record["answerDeliveries"][&batch]["message"]
        .as_str()
        .unwrap_or_default();
    if too_long_for_agent(message) {
        return Err(Refusal(StatusCode::PAYLOAD_TOO_LARGE, ANSWERS_TOO_LONG));
    }
    Ok(Some(batch))
}

/// How long a card waits for Unsend before it goes to the agent: Settings > Chat > Unsend, five
/// seconds while that is off.
pub(super) fn unsend_ms(paths: &crate::paths::GxserverPaths) -> i64 {
    let settings = crate::session_chat_catch_up::read_settings_arc(paths);
    let nothing_set = Map::new();
    let settings = settings.as_object().unwrap_or(&nothing_set);
    ghostex_gx_chat_core::composer::unsend::answer_wait_from_settings(settings) as i64
}

/// Takes `keys` back while they are held: a new card is open again, a changed one is what the agent
/// has.
fn unsend(
    record: &mut Value,
    id: &str,
    questions: &[PageQuestion],
    keys: &[String],
    server_id: &str,
) -> Result<(), Refusal> {
    let mut cards = cards_in(record);
    let together: HashSet<&str> = questions
        .iter()
        .filter(|question| keys.contains(&question.key))
        .flat_map(|question| group_of(question, questions))
        .map(|question| question.key.as_str())
        .collect();
    let mut batches = HashSet::new();
    let mut kept = Vec::with_capacity(cards.len());
    for (key, card) in cards.drain(..) {
        if !together.contains(key.as_str()) {
            kept.push((key, card));
            continue;
        }
        if !is_held(record, &card) {
            return Err(TOO_LATE);
        }
        batches.insert(card.batch.clone());
        if let Some(before) = card.before {
            kept.push((key, *before));
        }
    }
    write_cards(record, &kept);
    for batch in batches {
        rebuild_batch(record, id, &batch, questions, server_id);
    }
    Ok(())
}

/// Whether `POST <path>` is a page's card route, `/visual/<id>/card`.
pub(crate) fn is_card_route(path: &str) -> bool {
    page_of(path).is_some()
}

fn page_of(path: &str) -> Option<&str> {
    path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)
        .and_then(|rest| rest.strip_suffix(VISUAL_PAGE_CARD_SUFFIX))
        .filter(|id| is_page_id(id))
}

/// `POST /visual/<id>/card`, answered before the auth gate like the answers route:
/// `{"op": "send" | "change", "cards": {"<question key>": {<that card's answers>}}}` or
/// `{"op": "unsend", "keys": ["<question key>"]}`; `live-page` and `unsend-live-page` are
/// card_pages.rs. Every answer carries the page's cards as they are
/// now (`public_cards`), so a page that lost the race shows what the other device sent.
pub(crate) async fn submit_http(
    state: Arc<AppState>,
    path: String,
    headers: HeaderMap,
    body: Body,
) -> RoutedResponse {
    let refuse = |Refusal(status, error): Refusal, cards: Value| {
        let answered = error == ALL_SENT.1;
        reply(
            status,
            json!({"ok": false, "error": error, "answered": answered, "cards": cards}),
        )
    };
    let Some(id) = page_of(&path)
        .filter(|id| page_exists(&state.paths.root_dir, id))
        .map(str::to_string)
    else {
        return refuse(GONE, Value::Null);
    };
    let Ok(bytes) = to_bytes(body, ANSWERS_BODY_MAX_BYTES).await else {
        return refuse(
            Refusal(StatusCode::PAYLOAD_TOO_LARGE, ANSWERS_TOO_LONG),
            Value::Null,
        );
    };
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&bytes) else {
        return refuse(
            Refusal(StatusCode::BAD_REQUEST, "The card could not be read."),
            Value::Null,
        );
    };
    let origin = crate::answer_sender_log::AnswerOrigin::from_page_http(&headers, body.get("meta"));
    if super::card_pages::is_op(&body) {
        return submit_page_request(state, id, body, origin).await;
    }
    let worker = state.clone();
    let page_id = id.clone();
    let done = tokio::task::spawn_blocking(move || {
        let (root, id) = (&worker.paths.root_dir, page_id.as_str());
        let server_id = worker.metadata.server_id.as_str();
        let questions = stored_page_questions(root, id).unwrap_or_default();
        let mut refused = None;
        let changed = update_answers_record(root, id, |record| {
            let outcome =
                check_page(record).and_then(|()| match body.get("op").and_then(Value::as_str) {
                    Some(op @ ("send" | "change")) => {
                        let empty = Map::new();
                        let given = body
                            .get("cards")
                            .and_then(Value::as_object)
                            .unwrap_or(&empty);
                        let mut cards = read_cards(given, &questions, op == "change")?;
                        if op == "change"
                            && crate::session_chat_notice::screenshot_mode_on_at(&worker.paths)
                        {
                            let sent = cards_in(record);
                            for (key, answers) in &mut cards {
                                if let Some((_, card)) = sent.iter().find(|(known, _)| known == key)
                                {
                                    super::broadcast_mask::unmask_answers(answers, &card.answers);
                                }
                            }
                        }
                        hold(
                            record,
                            id,
                            &questions,
                            cards,
                            op == "change",
                            server_id,
                            body.get("taken"),
                            unsend_ms(&worker.paths),
                        )
                    }
                    Some("unsend") => {
                        let keys: Vec<String> = body
                            .get("keys")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                        unsend(record, id, &questions, &keys, server_id).map(|()| None)
                    }
                    _ => Err(Refusal(
                        StatusCode::BAD_REQUEST,
                        "The card could not be read.",
                    )),
                });
            match outcome {
                Ok(batch) => Some((batch, record.clone())),
                Err(refusal) => {
                    refused = Some(refusal);
                    None
                }
            }
        });
        let record = match &changed {
            Some((_, record)) => Some(record.clone()),
            None => read_record(root, id),
        };
        let cards = record
            .as_ref()
            .map_or(Value::Null, |record| live_cards(&worker, record));
        if let Some((batch, record)) = &changed {
            show_in_chats(&worker, id, record);
            if batch.is_some() || body["op"] == "unsend" {
                log_card(&worker, &origin, id, record, batch.as_deref());
            }
            if batch.is_some() {
                super::card_pages::settle_answered(&worker, id);
            }
        }
        (changed.map(|(batch, _)| batch), refused, cards)
    })
    .await;
    match done {
        Ok((Some(batch), _, cards)) => {
            if let Some(batch) = batch {
                delivery::start(state, id, batch);
            }
            reply(StatusCode::OK, json!({"ok": true, "cards": cards}))
        }
        Ok((None, Some(refusal), cards)) => refuse(refusal, cards),
        _ => refuse(NOT_SAVED, Value::Null),
    }
}

/// The two presses of a card's "Live page" button (card_pages.rs). Every answer carries the page's
/// requests as they are now.
async fn submit_page_request(
    state: Arc<AppState>,
    id: String,
    body: Map<String, Value>,
    origin: crate::answer_sender_log::AnswerOrigin,
) -> RoutedResponse {
    let (worker, page) = (state.clone(), id.clone());
    let done = tokio::task::spawn_blocking(move || {
        let body = Value::Object(body);
        let outcome = super::card_pages::answer(&worker, &page, &body);
        let record = read_record(&worker.paths.root_dir, &page).unwrap_or(Value::Null);
        if outcome.is_ok() {
            let mut details = Map::new();
            details.insert("pageId".into(), json!(page));
            details.insert("pageTitle".into(), json!(page_title(&record)));
            details.insert("sessionRef".into(), record["sessionRef"].clone());
            details.insert("answerKeys".into(), json!([body["key"]]));
            let kind = if body["op"] == "live-page" {
                "live_page_card_asks_page"
            } else {
                "live_page_card_asks_page_unsend"
            };
            crate::answer_sender_log::log_answer_submitted(&worker, &origin, kind, details);
        }
        (outcome, super::card_pages::live(&worker, &page, &record))
    })
    .await;
    match done {
        Ok((Ok(job), pages)) => {
            match job {
                super::card_pages::Next::Nothing => {}
                super::card_pages::Next::Start(job) => delivery::start(state, id, job),
                super::card_pages::Next::Again(page, job) => {
                    delivery::retry(state, page, job).await;
                }
            }
            reply(StatusCode::OK, json!({"ok": true, "cardPages": pages}))
        }
        Ok((Err(Refusal(status, error)), pages)) => reply(
            status,
            json!({"ok": false, "error": error, "answered": error == ALL_SENT.1, "cardPages": pages}),
        ),
        Err(_) => reply(NOT_SAVED.0, json!({"ok": false, "error": NOT_SAVED.1})),
    }
}

fn log_card(
    state: &AppState,
    origin: &crate::answer_sender_log::AnswerOrigin,
    id: &str,
    record: &Value,
    batch: Option<&str>,
) {
    let mut details = Map::new();
    details.insert("pageId".into(), json!(id));
    details.insert("pageTitle".into(), json!(page_title(record)));
    details.insert("sessionRef".into(), record["sessionRef"].clone());
    let keys: Vec<String> = cards_in(record)
        .into_iter()
        .filter(|(_, card)| batch.is_some_and(|batch| card.batch == batch))
        .map(|(key, _)| key)
        .collect();
    details.insert("answerKeys".into(), json!(keys));
    let kind = if batch.is_some() {
        "live_page_card"
    } else {
        "live_page_card_unsend"
    };
    crate::answer_sender_log::log_answer_submitted(state, origin, kind, details);
}

/// Brings the page's Inbox row up to date in every chat that shows it ("1 of 22 sent").
fn show_in_chats(state: &AppState, id: &str, record: &Value) {
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let chats = super::user_actions::chats_for_page(&db, id, record);
        super::user_actions::bump_and_emit_chats(state, &chats);
    }
}

/// What a claimed batch did to its page.
pub(super) enum Claim {
    /// The batch is on its way, or was unsent or put off: read the job again.
    Ready,
    /// Its cards were the page's last ones and nothing else was typed, so the page is answered.
    Settled(Value, Value),
    Failed,
}

/// Ends a batch's Unsend window: from here on it goes to the agent. Its message is written now, with
/// the number of questions that are open at this moment.
pub(super) fn claim(state: &AppState, id: &str, batch: &str) -> Claim {
    let root = &state.paths.root_dir;
    let questions = stored_page_questions(root, id).unwrap_or_default();
    let claimed = update_answers_record(root, id, |record| {
        let mut job = job_of(record, batch)?;
        if !job.held || job.next_at > now_ms() {
            return Some(None);
        }
        rebuild_batch(
            record,
            id,
            batch,
            &questions,
            state.metadata.server_id.as_str(),
        );
        job.message = record["answerDeliveries"][batch]["message"]
            .as_str()?
            .to_string();
        job.held = false;
        job.next_at = 0;
        record["answerDeliveries"][batch] = json!(job);
        let mut cards = cards_in(record);
        for (_, card) in cards.iter_mut().filter(|(_, card)| card.batch == batch) {
            card.before = None;
        }
        write_cards(record, &cards);
        // Words that did not arrive keep the page open, in its box, also when an open page saved
        // its form over them.
        into_draft(record, |_| true);
        let last = !answered_in(record)
            && !questions.is_empty()
            && questions
                .iter()
                .all(|question| is_sent(record, &question.key))
            && !cards.iter().any(|(_, card)| is_held(record, card))
            && !has_unsent_change(record)
            && !has_words_beside_the_cards(record, &questions)
            && super::change_send::unsent_words(record).is_none();
        if !last {
            return Some(None);
        }
        let mut answers = Value::Object(
            cards
                .iter()
                .flat_map(|(_, card)| card.answers.clone())
                .collect(),
        );
        keep_sent_words(record, &questions, &mut answers);
        record["answers"] = answers.clone();
        record["answeredAt"] =
            json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        if let Some(fields) = record.as_object_mut() {
            fields.remove("draft");
            fields.remove("draftEditedAt");
        }
        Some(Some((record.clone(), answers)))
    });
    match claimed {
        Some(Some((record, answers))) => Claim::Settled(record, answers),
        Some(None) => Claim::Ready,
        // The job is gone when the reader pressed Unsend; anything else is a record that could not
        // be written, tried again a moment later.
        None => match read_record(root, id).and_then(|record| job_of(&record, batch)) {
            None => Claim::Ready,
            Some(_) => Claim::Failed,
        },
    }
}

/// Under which key the record keeps the words that went with a Send that left cards open: every text
/// by answer key, so that none of them goes twice.
const SENT_WORDS: &str = "sentWords";
/// Words of Sends that did not arrive ([`BackWords`]). They are in the draft as well, but an open
/// page saves its own form over that, so the next Send takes along what it doesn't hold.
const WORDS_BACK: &str = "wordsBack";
/// The failed jobs a later Send made up for, until `drop_failed_words` removed them.
const WORDS_OVER: &str = "wordsOver";
/// The Sends of that kind the page took, by the id each try of one press carries.
pub(super) const SEND_IDS: &str = "sendIds";
const REMEMBERED_SENDS: usize = 20;

pub(super) fn has_sent_words(record: &Value) -> bool {
    record[SENT_WORDS].is_object() || record[WORDS_BACK].is_array()
}

/// Whether the page is open after a Send that left cards on it (`send_but`).
pub(super) fn is_left_open(record: &Value) -> bool {
    record[SEND_IDS].is_array() && !answered_in(record)
}

/// The page's Send while the questions in `open` wait for their Live page: every other answer goes as
/// a card (a question without one as skipped), with all the reader typed, and the page stays open.
/// Answers the job to start, none when all of it went before; `None` when nothing stays open, so that
/// the page is answered as a whole.
pub(super) fn send_but(
    record: &mut Value,
    id: &str,
    answers: &Value,
    open: &[String],
    send_id: Option<&str>,
    questions: &[PageQuestion],
    server_id: &str,
    taken: Option<&Value>,
) -> Result<Option<Option<String>>, Refusal> {
    let mut taken_ids = record[SEND_IDS].as_array().cloned().unwrap_or_default();
    // The reply to an earlier try got lost. Said before anything else: the card may have been
    // answered since, and this must not answer the page as a whole then.
    if send_id.is_some_and(|id| taken_ids.iter().any(|known| known.as_str() == Some(id))) {
        return Ok(Some(None));
    }
    // The agent has an answer to this page already: it gets one message with what changed on it.
    if super::take_back::changes_an_answer(record) {
        return Ok(None);
    }
    let stay = unsent_with_groups(record, open, questions);
    let Some(given) = answers.as_object().filter(|_| !stay.is_empty()) else {
        return Ok(None);
    };
    check_page(record)?;
    let given = &words_along(record, given, questions);
    let stays = |key: &str| stay.iter().any(|question| question.key == key);
    let own = |question: &PageQuestion| -> Map<String, Value> {
        given
            .iter()
            .filter(|(key, value)| belongs_to(key, &question.key) && !value.is_null())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    };
    let taken = super::taken::Taken::read(taken, record);
    let batch = format!("{BATCH_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let now = now_ms();
    let mut cards = cards_in(record);
    for question in questions {
        if stays(&question.key) || is_sent(record, &question.key) {
            continue;
        }
        let mut answers = own(question);
        if !says_something(&answers) {
            answers.insert(
                question.key.clone(),
                json!(ghostex_gx_visual::questions::SKIPPED),
            );
        }
        let card = SentCard {
            tag: question.tag.trim().to_string(),
            title: question.title.clone(),
            answers,
            from: taken.on(&question.key).to_string(),
            at_ms: now,
            batch: batch.clone(),
            ..SentCard::default()
        };
        cards.push((question.key.clone(), card));
    }
    let order = |key: &str| questions.iter().position(|question| question.key == key);
    cards.sort_by_key(|(key, _)| order(key).unwrap_or(usize::MAX));

    // What was typed: beside the cards, and on the ones that stay open.
    let mut words: Map<String, Value> = Map::new();
    let mut shown = Map::new();
    let mut left = Map::new();
    let suffix = ghostex_gx_visual::questions::NOTE_SUFFIX;
    for (key, value) in given {
        let question = questions
            .iter()
            .find(|question| belongs_to(key, &question.key));
        let text = value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty() && *text != ghostex_gx_visual::questions::SKIPPED);
        let name = match question {
            Some(question) if stays(&question.key) => {
                left.insert(key.clone(), value.clone());
                match key.strip_suffix(suffix) {
                    Some(owner) => format!("Note on {owner}, no answer yet"),
                    None if question.text => format!("Typed on {key}, no answer yet"),
                    None => continue,
                }
            }
            Some(_) => continue,
            None => key.clone(),
        };
        let Some(text) = text else { continue };
        if !sent_texts(record, key).iter().any(|sent| sent == text) {
            words.insert(key.clone(), json!(text));
            shown.insert(name, json!(text));
        }
    }
    let mine: Vec<&(String, SentCard)> = cards
        .iter()
        .filter(|(_, card)| card.batch == batch)
        .collect();
    let mine_is_empty = mine.is_empty();
    let job = (!mine.is_empty() || !shown.is_empty()).then(|| {
        let mut said: Map<String, Value> = mine
            .iter()
            .flat_map(|(_, card)| card.answers.clone())
            .collect();
        let notes = shown.len();
        said.extend(shown);
        let marks = if notes == 0 {
            String::new()
        } else {
            format!(" notes=\"{notes}\"")
        };
        let open = questions.len().saturating_sub(cards.len());
        let typed = if words.keys().any(|key| key.ends_with(suffix) || order(key).is_some()) {
            "\nWhat they typed on those is a note, not an answer."
        } else {
            ""
        };
        format!(
            "<ghostex-page-card page=\"{id}\" title=\"{}\"{} open=\"{open}\"{marks}>\n{}\n{}{}{typed}{}\n</ghostex-page-card>",
            escape_attribute(page_title(record)),
            tags_attribute(&mine),
            pretty(&Value::Object(said)),
            others_line(mine.len(), open),
            waiting_line(&names_of(&stay)),
            report_line(id, &mine, agent_reports_here(record, server_id)),
        )
    });
    if job.as_deref().is_some_and(too_long_for_agent) {
        return Err(Refusal(StatusCode::PAYLOAD_TOO_LARGE, ANSWERS_TOO_LONG));
    }
    write_cards(record, &cards);
    if let Some(id) = send_id {
        taken_ids.push(json!(id));
        let from = taken_ids.len().saturating_sub(REMEMBERED_SENDS);
        record[SEND_IDS] = json!(taken_ids[from..]);
    }
    // No card holds these words, so the job itself does until they arrived.
    let alone = if mine_is_empty {
        words.clone()
    } else {
        Map::new()
    };
    for (key, text) in &words {
        note_sent_text(record, key, text.as_str().unwrap_or_default());
    }
    // What went is out of the draft; the open cards look as the reader left them.
    if !record["draft"].is_object() {
        record["draft"] = json!({});
    }
    record["draft"]["kit"] = Value::Object(left);
    if let Some(draft) = record["draft"].as_object_mut() {
        draft.remove("reopened");
    }
    record["draftEditedAt"] = json!(now);
    Ok(Some(job.map(|message| {
        let mut job = Delivery::new(message, true);
        job.words = alone;
        record["answerDeliveries"][&batch] = json!(job);
        batch
    })))
}

fn sent_texts(record: &Value, key: &str) -> Vec<String> {
    record[SENT_WORDS][key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|text| text.as_str().map(str::to_string))
        .collect()
}

fn note_sent_text(record: &mut Value, key: &str, text: &str) {
    let mut texts = sent_texts(record, key);
    if !texts.iter().any(|sent| sent == text) {
        texts.push(text.to_string());
        record[SENT_WORDS][key] = json!(texts);
    }
}

/// The words of one Send that did not arrive, on the page its reader finds next.
#[derive(Clone, Serialize, Deserialize)]
struct BackWords {
    /// The page and the job that failed.
    page: String,
    job: String,
    /// When they were sent.
    #[serde(default)]
    at_ms: i64,
    /// What the draft did not hold any more, by answer key.
    words: Map<String, Value>,
}

/// The first Send first, whichever failed first.
fn words_back(record: &Value) -> Vec<BackWords> {
    let mut back: Vec<BackWords> = (record.get(WORDS_BACK))
        .and_then(|list| serde_json::from_value(list.clone()).ok())
        .unwrap_or_default();
    back.sort_by_key(|one| one.at_ms);
    back
}

/// Whether `part` stands in `whole` as paragraphs of its own.
fn holds(whole: &str, part: &str) -> bool {
    format!("\n\n{whole}\n\n").contains(&format!("\n\n{part}\n\n"))
}

fn joined(first: &str, then: &str) -> String {
    match then.trim() {
        "" => first.to_string(),
        then => format!("{first}\n\n{then}"),
    }
}

/// `texts` in their order in front of what else stands in `whole`; `None` when it holds them all,
/// so that it stays as its reader arranged it.
fn in_order(whole: &str, texts: &[String]) -> Option<String> {
    if texts.iter().all(|text| holds(whole, text)) {
        return None;
    }
    let mut rest = format!("\n\n{whole}\n\n");
    for text in texts {
        rest = rest.replacen(&format!("\n\n{text}\n\n"), "\n\n", 1);
    }
    Some(joined(&texts.join("\n\n"), &rest))
}

/// Puts the words that did not arrive into the draft, in front of what was typed since: those it
/// still holds, and the ones `missing` names.
fn into_draft(record: &mut Value, missing: impl Fn(&BackWords) -> bool) {
    let mut by_key: Vec<(String, Vec<String>)> = Vec::new();
    for one in words_back(record) {
        for (key, text) in &one.words {
            let text = text.as_str().unwrap_or_default();
            let since = record["draft"]["kit"][key].as_str().unwrap_or_default();
            if !missing(&one) && !holds(since.trim(), text) {
                continue;
            }
            match by_key.iter_mut().find(|(known, _)| known == key) {
                Some((_, texts)) => texts.push(text.to_string()),
                None => by_key.push((key.clone(), vec![text.to_string()])),
            }
        }
    }
    for (key, texts) in by_key {
        let since = record["draft"]["kit"][&key].as_str().unwrap_or_default();
        let Some(text) = in_order(since.trim(), &texts) else {
            continue;
        };
        if !record["draft"].is_object() {
            record["draft"] = json!({});
        }
        record["draft"]["kit"][&key] = json!(text);
        record["draftEditedAt"] = json!(now_ms());
    }
}

/// Takes back that the words of `failed` were sent: they stand in the draft again and wait for the next Send.
/// `key_of` says where they belong here, if anywhere. False on an answered page, and the second time.
fn restore_words(
    record: &mut Value,
    page: &str,
    job: &str,
    failed: &Delivery,
    key_of: impl Fn(&str) -> Option<String>,
) -> bool {
    let mut back = words_back(record);
    if answered_in(record) || back.iter().any(|one| one.page == page && one.job == job) {
        return false;
    }
    let mut lost = Map::new();
    for (key, text) in &failed.words {
        let Some(text) = text.as_str() else { continue };
        let key = key_of(key);
        // Not sent after all, so it is no repetition when it goes the next time.
        if let Some(sent) = record[SENT_WORDS].as_object_mut() {
            for (known, texts) in sent.iter_mut() {
                if key.as_ref().is_none_or(|key| key == known) {
                    if let Some(texts) = texts.as_array_mut() {
                        texts.retain(|sent| sent.as_str() != Some(text));
                    }
                }
            }
        }
        let Some(key) = key else { continue };
        let since = record["draft"]["kit"][&key].as_str().unwrap_or_default();
        if !holds(since.trim(), text) {
            lost.insert(key, json!(text));
        }
    }
    back.push(BackWords {
        page: page.to_string(),
        job: job.to_string(),
        at_ms: failed.sent_at_ms,
        words: lost,
    });
    record[WORDS_BACK] = json!(back);
    into_draft(record, |one| one.page == page && one.job == job);
    true
}

/// What the reader sends now, with the words that did not arrive before and are not in it. Their
/// jobs are over then (`drop_failed_words`).
pub(super) fn words_along(
    record: &mut Value,
    given: &Map<String, Value>,
    questions: &[PageQuestion],
) -> Map<String, Value> {
    let mut given = given.clone();
    let back = words_back(record);
    if back.is_empty() {
        return given;
    }
    let notes = super::draft_carry::notes_key(record, questions);
    let mut over = record[WORDS_OVER].as_array().cloned().unwrap_or_default();
    let mut by_key: Vec<(String, Vec<String>)> = Vec::new();
    for one in back {
        for (key, text) in &one.words {
            let text = text.as_str().unwrap_or_default();
            // A card that was sent since takes nothing more.
            let gone = questions
                .iter()
                .any(|question| belongs_to(key, &question.key) && is_sent(record, &question.key));
            let key = if gone { &notes } else { key };
            if sent_texts(record, key).iter().any(|sent| sent == text) {
                continue;
            }
            match by_key.iter_mut().find(|(known, _)| known == key) {
                Some((_, texts)) => texts.push(text.to_string()),
                None => by_key.push((key.clone(), vec![text.to_string()])),
            }
        }
        over.push(json!({"page": one.page, "job": one.job}));
    }
    for (key, texts) in by_key {
        let now = given
            .get(&key)
            .and_then(Value::as_str)
            .filter(|text| *text != ghostex_gx_visual::questions::SKIPPED)
            .unwrap_or_default();
        if let Some(text) = in_order(now.trim(), &texts) {
            given.insert(key, json!(text));
        }
    }
    record[WORDS_OVER] = json!(over);
    if let Some(fields) = record.as_object_mut() {
        fields.remove(WORDS_BACK);
    }
    given
}

/// Words that went without a card and did not arrive are back on the page, or on the one that
/// replaced it (delivery.rs).
pub(super) fn put_words_back(state: &AppState, id: &str, key: &str, job: &Delivery) {
    if job.words.is_empty() {
        return;
    }
    let root = &state.paths.root_dir;
    let page = super::change_send::newest(root, id).map_or(id.to_string(), |(page, _)| page);
    let was = stored_page_questions(root, id).unwrap_or_default();
    let now = stored_page_questions(root, &page).unwrap_or_default();
    let back = update_answers_record(root, &page, |record| {
        let notes = super::draft_carry::notes_key(record, &now);
        let key_of = |key: &str| {
            if page == id {
                return Some(key.to_string());
            }
            // A note on a card stayed in the draft, which went along to the newer page.
            let on_a_card = was.iter().any(|question| belongs_to(key, &question.key));
            (!on_a_card).then(|| notes.clone())
        };
        restore_words(record, id, key, job, key_of).then(|| record.clone())
    });
    if let Some(record) = back {
        show_in_chats(state, &page, &record);
    }
}

/// A Send took the words of failed ones along (`words_along`): those jobs are over, with their
/// notices.
pub(super) fn drop_failed_words(state: &AppState, id: &str) {
    let root = &state.paths.root_dir;
    let over = update_answers_record(root, id, |record| {
        record.as_object_mut()?.remove(WORDS_OVER)
    });
    for one in over.iter().filter_map(Value::as_array).flatten() {
        let (Some(page), Some(key)) = (one["page"].as_str(), one["job"].as_str()) else {
            continue;
        };
        let job = update_answers_record(root, page, |record| {
            let job = record["answerDeliveries"].as_object_mut()?.remove(key)?;
            serde_json::from_value::<Delivery>(job).ok()
        });
        if let Some(job) = job {
            delivery::clear_notice(state, page, key, Some(job));
        }
    }
}

/// Takes the words that went from a page along to the one that replaces it, so that none goes twice.
pub(super) fn carry_sent_words(
    old: &Value,
    new: &mut Value,
    old_questions: &[PageQuestion],
    new_questions: &[PageQuestion],
    same: impl Fn(&str, &str, &str) -> Option<(String, String, String)>,
) -> bool {
    let mut any = false;
    let key_here = |new: &Value, key: &str| -> Option<String> {
        match (old_questions.iter()).find(|question| belongs_to(key, &question.key)) {
            Some(on) => same(&on.key, on.tag.trim(), &on.title)
                .map(|(new_key, _, _)| format!("{new_key}{}", &key[on.key.len()..])),
            None if key == super::draft_carry::notes_key(old, old_questions) => {
                Some(super::draft_carry::notes_key(new, new_questions))
            }
            None => Some(key.to_string()),
        }
    };
    let sent = old[SENT_WORDS].as_object();
    for key in sent.into_iter().flat_map(|sent| sent.keys()) {
        let Some(here) = key_here(new, key) else {
            continue;
        };
        for text in sent_texts(old, key) {
            note_sent_text(new, &here, &text);
            any = true;
        }
    }
    // What did not arrive waits for the next Send here.
    let mut back = words_back(new);
    for one in words_back(old) {
        if (back.iter()).any(|known| known.page == one.page && known.job == one.job) {
            continue;
        }
        let mut words = Map::new();
        for (key, text) in &one.words {
            let here = key_here(new, key)
                .unwrap_or_else(|| super::draft_carry::notes_key(new, new_questions));
            let text = text.as_str().unwrap_or_default();
            let both = match words.get(&here).and_then(Value::as_str) {
                Some(first) => joined(first, text),
                None => text.to_string(),
            };
            words.insert(here, json!(both));
        }
        back.push(BackWords { words, ..one });
        new[WORDS_BACK] = json!(back);
        any = true;
    }
    any
}

/// How the big Send says no. The apps and the page take a 409 there for "these answers arrived
/// before", so only a page that is answered says that.
fn refusal_of_send(Refusal(status, error): Refusal) -> Refusal {
    if status == StatusCode::CONFLICT && error != ALL_SENT.1 {
        return Refusal(StatusCode::UNPROCESSABLE_ENTITY, error);
    }
    Refusal(status, error)
}

/// Puts the words that went earlier (`send_but`) beside the answers a page is settled with.
pub(super) fn keep_sent_words(record: &Value, questions: &[PageQuestion], keep: &mut Value) {
    let (Some(words), Some(keep)) = (record[SENT_WORDS].as_object(), keep.as_object_mut()) else {
        return;
    };
    for key in words.keys() {
        let text = sent_texts(record, key).join("\n\n");
        let on_a_card = questions
            .iter()
            .any(|question| belongs_to(key, &question.key));
        let said = keep
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty());
        if !on_a_card && !said && !text.is_empty() {
            keep.insert(key.clone(), json!(text));
        }
    }
}

/// The page's Send with cards left open, from its request to the reply; `None` when nothing stays
/// open (`send_but`).
pub(super) async fn submit_but(
    state: &Arc<AppState>,
    id: &str,
    answers: &Value,
    open: Vec<String>,
    send_id: Option<&str>,
    questions: &[PageQuestion],
    taken: Option<&Value>,
    origin: &crate::answer_sender_log::AnswerOrigin,
) -> Option<RoutedResponse> {
    let (worker, page, answers) = (state.clone(), id.to_string(), answers.clone());
    let (questions, taken, origin) = (questions.to_vec(), taken.cloned(), origin.clone());
    let send_id = send_id.map(str::to_string);
    let done = tokio::task::spawn_blocking(move || {
        let mut refused = None;
        let mut whole = false;
        let sent = update_answers_record(&worker.paths.root_dir, &page, |record| {
            let server_id = worker.metadata.server_id.as_str();
            match send_but(
                record,
                &page,
                &answers,
                &open,
                send_id.as_deref(),
                &questions,
                server_id,
                taken.as_ref(),
            ) {
                Ok(Some(job)) => Some((job, record.clone())),
                Ok(None) => {
                    whole = true;
                    None
                }
                Err(refusal) => {
                    refused = Some(refusal_of_send(refusal));
                    None
                }
            }
        });
        if let Some((job, record)) = &sent {
            show_in_chats(&worker, &page, record);
            if job.is_some() {
                log_card(&worker, &origin, &page, record, job.as_deref());
            }
            super::card_pages::settle_answered(&worker, &page);
            drop_failed_words(&worker, &page);
        }
        // The page could not be written (a full disk): nothing went, and the page must not be
        // answered as a whole instead.
        if sent.is_none() && !whole && refused.is_none() {
            let there = read_record(&worker.paths.root_dir, &page).is_some();
            refused = Some(if there { NOT_SAVED } else { GONE });
        }
        let sent = sent.map(|(job, record)| (job, !answered_in(&record)));
        (sent, refused)
    })
    .await;
    match done {
        Ok((None, None)) => None,
        Ok((Some((job, left_open)), _)) => {
            let pending = job.is_some();
            if let Some(job) = job {
                delivery::start(state.clone(), id.to_string(), job);
            }
            Some(reply(
                StatusCode::OK,
                json!({"ok": true, "leftOpen": left_open, "queued": false, "delivered": true, "deliveryPending": pending}),
            ))
        }
        Ok((None, Some(Refusal(status, error)))) => {
            Some(reply(status, json!({"ok": false, "error": error})))
        }
        Err(_) => Some(reply(
            NOT_SAVED.0,
            json!({"ok": false, "error": NOT_SAVED.1}),
        )),
    }
}

/// Whether the reader's draft holds words that no card carries ("Anything else?"), which only
/// Submit sends.
fn has_words_beside_the_cards(record: &Value, questions: &[PageQuestion]) -> bool {
    record
        .pointer("/draft/kit")
        .and_then(Value::as_object)
        .and_then(|kit| kit.get(&super::draft_carry::notes_key(record, questions)))
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty())
}

/// A whole-page submission with the cards that were already sent taken out.
pub(super) struct Rest {
    /// What the agent gets now.
    pub(super) send: Value,
    /// What the page's record keeps: every answer, the sent cards' as they were sent.
    pub(super) keep: Value,
    /// Changes still waiting out their Unsend, which go along with the rest.
    changes: Option<String>,
    /// The cards the agent already has, by name.
    already: Vec<String>,
}

impl Rest {
    /// Nothing is left to tell the agent: every card was sent on its own.
    pub(super) fn is_empty(&self) -> bool {
        self.changes.is_none()
            && !self.already.is_empty()
            && self.send.as_object().is_some_and(|left| {
                left.values().all(|value| match value {
                    Value::Null => true,
                    Value::String(text) => text.trim().is_empty(),
                    _ => false,
                })
            })
    }

    /// `message` (the ordinary answers message of `send`) with a note naming the cards it leaves
    /// out, and the changes behind it.
    pub(super) fn finish(&self, message: String) -> String {
        let mut message = message;
        if !self.already.is_empty() {
            if let Some(end) = message.find('>') {
                let note = escape_attribute(&format!(
                    "{}: sent on their own before, not repeated here",
                    self.already.join(", ")
                ));
                message.insert_str(end, &format!(" already-sent=\"{note}\""));
            }
        }
        if let Some(changes) = &self.changes {
            message.push_str("\n\n");
            message.push_str(changes);
        }
        message
    }
}

/// Takes a whole-page submission apart: a card that already went to the agent stays as it was sent,
/// whatever this device has on it (the first press counts); one still waiting out its Unsend goes with
/// the rest. Changes `record`'s cards and jobs to match; the caller stores the answers.
pub(super) fn take_rest(
    record: &mut Value,
    id: &str,
    answers: &Value,
    questions: &[PageQuestion],
) -> Rest {
    let cards = cards_in(record);
    let Some(given) = answers.as_object().filter(|_| !cards.is_empty()) else {
        return Rest {
            send: answers.clone(),
            keep: answers.clone(),
            changes: None,
            already: Vec::new(),
        };
    };
    let held: Vec<bool> = cards
        .iter()
        .map(|(_, card)| is_held(record, card))
        .collect();
    let mut send = Map::new();
    let mut keep = Map::new();
    let mut left = given.clone();
    for question in questions {
        let own: Vec<String> = left
            .keys()
            .filter(|key| belongs_to(key, &question.key))
            .cloned()
            .collect();
        let own: Vec<(String, Value)> = own
            .into_iter()
            .filter_map(|key| left.remove(&key).map(|value| (key, value)))
            .collect();
        match cards.iter().position(|(key, _)| *key == question.key) {
            None => {
                keep.extend(own.clone());
                send.extend(own);
            }
            Some(at) => {
                let (_, card) = &cards[at];
                if held[at] && card.before.is_none() {
                    send.extend(card.answers.clone());
                }
                keep.extend(card.answers.clone());
            }
        }
    }
    keep.extend(left.clone());
    send.extend(left);
    let changed: Vec<&(String, SentCard)> = cards
        .iter()
        .zip(&held)
        .filter(|((_, card), held)| **held && card.before.is_some())
        .map(|(card, _)| card)
        .collect();
    let changes = (!changed.is_empty()).then(|| {
        change_block(
            id,
            &escape_attribute(page_title(record)),
            &changed,
            0,
            false,
        )
    });
    let already = cards
        .iter()
        .zip(&held)
        .filter(|((_, card), held)| !**held || card.before.is_some())
        .map(|((key, card), _)| name_of(key, &card.tag))
        .collect();
    // The cards that went along were not sent on their own after all.
    let batches: Vec<String> = cards
        .iter()
        .zip(&held)
        .filter(|(_, held)| **held)
        .map(|((_, card), _)| card.batch.clone())
        .collect();
    if let Some(jobs) = record["answerDeliveries"].as_object_mut() {
        for batch in &batches {
            jobs.remove(batch);
        }
    }
    let kept: Cards = cards
        .into_iter()
        .zip(held)
        .filter(|((_, card), held)| !*held || card.before.is_some())
        .map(|((key, card), _)| {
            (
                key,
                SentCard {
                    before: None,
                    ..card
                },
            )
        })
        .collect();
    write_cards(record, &kept);
    Rest {
        send: Value::Object(send),
        keep: Value::Object(keep),
        changes,
        already,
    }
}

/// The page's sent cards as the page shows them, by question key: `{state, answers, atMs}` and what
/// goes with the state. `held` (with `untilMs` and `leftMs`), `sent`, `working`, `finished`, `left`
/// or `failed` (with `failure` and `delivery`, what Send again names). `None` when none was sent.
pub(super) fn public_cards(record: &Value) -> Option<Value> {
    let cards = cards_in(record);
    if cards.is_empty() {
        return None;
    }
    let now = now_ms();
    let shown: Map<String, Value> = cards
        .into_iter()
        .map(|(key, card)| {
            let job = job_of(record, &card.batch);
            let mut out = json!({
                "state": "sent",
                "answers": card.answers,
                "atMs": card.at_ms,
                "changed": card.changes > 0,
            });
            if let Some(job) = job.as_ref().filter(|job| job.held) {
                out["state"] = json!("held");
                out["untilMs"] = json!(job.next_at);
                out["leftMs"] = json!((job.next_at - now).max(0));
            } else if let Some(reason) = job.and_then(|job| job.failure) {
                out["state"] = json!("failed");
                out["failure"] = json!(reason);
                out["delivery"] = json!(card.batch);
            } else if let Some(report) = &card.report {
                out["state"] = json!(report.state);
                if !report.thread.is_empty() {
                    out["thread"] = json!({
                        "title": report.thread_title,
                        "url": ghostex_gx_protocol::session_page_url(&report.thread),
                    });
                    out["threadRef"] = json!(report.thread);
                }
                if !report.link.is_empty() {
                    out["link"] = json!(report.link);
                }
                if !report.text.is_empty() {
                    out["text"] = json!(report.text);
                }
            }
            (key, out)
        })
        .collect();
    Some(Value::Object(shown))
}

/// [`public_cards`] as the page is served with them: only what the record says, since the served
/// page is kept until the record changes (serve_lane.rs). The page asks for the rest right away.
pub(super) fn served_cards(record: &Value) -> Option<Value> {
    let mut cards = public_cards(record)?;
    for card in cards.as_object_mut().into_iter().flat_map(Map::values_mut) {
        if let Some(fields) = card.as_object_mut() {
            fields.remove("leftMs");
            fields.remove("threadRef");
        }
    }
    Some(cards)
}

/// [`public_cards`] with each working thread looked up: its title now, and Finished once its
/// coordinator marked it done. `Null` when no card was sent.
pub(super) fn live_cards(state: &AppState, record: &Value) -> Value {
    let Some(mut cards) = public_cards(record) else {
        return Value::Null;
    };
    let db = crate::storage::open_gxserver_database(&state.paths).ok();
    let server_id = state.metadata.server_id.as_str();
    for card in cards.as_object_mut().into_iter().flat_map(Map::values_mut) {
        let Some(reference) = card["threadRef"].as_str().map(str::to_string) else {
            continue;
        };
        if let Some(fields) = card.as_object_mut() {
            fields.remove("threadRef");
        }
        let Some(thread) = db
            .as_ref()
            .and_then(|db| look_up_thread(db, server_id, &reference))
        else {
            continue;
        };
        if !thread.title.is_empty() {
            card["thread"]["title"] = json!(thread.title);
        }
        if thread.done && card["state"] == "working" {
            card["state"] = json!("finished");
        }
    }
    if crate::session_chat_notice::screenshot_mode_on_at(&state.paths) {
        super::broadcast_mask::mask_cards(&mut cards);
    }
    cards
}

struct Thread {
    title: String,
    done: bool,
}

fn look_up_thread(db: &rusqlite::Connection, server_id: &str, reference: &str) -> Option<Thread> {
    let (Some(project), Some(session)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    else {
        return None;
    };
    let server = reference.split(':').next().unwrap_or_default();
    if server != server_id {
        let key = (server.to_string(), project, session);
        let thread = crate::coordinators::read_remote_thread(db, &key)
            .ok()
            .flatten()?;
        return Some(Thread {
            title: thread.title,
            done: thread.resolved_at.is_some(),
        });
    }
    let row = crate::domain::DomainRepository::new(db, server_id)
        .get_session(&project, &session)
        .ok()
        .flatten();
    let title = row
        .as_ref()
        .and_then(|row| row["title"].as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    let done = crate::coordinators::read_thread(db, &project, &session)
        .ok()
        .flatten()
        .is_some_and(|thread| thread.is_resolved());
    Some(Thread { title, done })
}

/// What the page's owner reads in its digest when a thread got a card straight from the page.
pub(super) fn digest_words(record: &Value, batch: &str) -> Option<String> {
    let names: Vec<String> = cards_in(record)
        .iter()
        .filter(|(_, card)| card.batch == batch)
        .map(|(key, card)| {
            let pick = card
                .answers
                .get(key)
                .map(|value| match value {
                    Value::String(text) => text.clone(),
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("+"),
                    other => other.to_string(),
                })
                .filter(|pick| pick != ghostex_gx_visual::questions::SKIPPED)
                .unwrap_or_else(|| "a note".to_string());
            let pick = super::store::clip_chars(
                &pick.split_whitespace().collect::<Vec<_>>().join(" "),
                40,
            );
            format!("{}: {pick}", name_of(key, &card.tag))
        })
        .collect();
    (!names.is_empty()).then(|| names.join("; "))
}

/// Whether an answer job carries single cards.
pub(super) fn is_card_job(delivery_id: &str) -> bool {
    delivery_id.starts_with(BATCH_PREFIX)
}

/// Copies the cards the agent already has from a page to the one that replaces it, onto the same
/// questions, so they stay sent there; `same` gives the new page's question for an old one.
pub(super) fn carry_sent(
    old: &Value,
    new: &mut Value,
    same: impl Fn(&str, &str, &str) -> Option<(String, String, String)>,
) -> bool {
    if answered_in(new) {
        return false;
    }
    let mut cards = cards_in(new);
    let before = cards.len();
    for (key, card) in cards_in(old) {
        let Some((new_key, tag, title)) = same(&key, &card.tag, &card.title) else {
            continue;
        };
        if cards.iter().any(|(known, _)| *known == new_key) {
            continue;
        }
        let answers = card
            .answers
            .iter()
            .map(|(answer, value)| {
                let rest = answer.strip_prefix(key.as_str()).unwrap_or_default();
                (format!("{new_key}{rest}"), value.clone())
            })
            .collect();
        cards.push((
            new_key,
            SentCard {
                tag,
                title,
                answers,
                before: None,
                batch: String::new(),
                ..card
            },
        ));
    }
    if cards.len() == before {
        return false;
    }
    write_cards(new, &cards);
    true
}

/// `/api/reportVisualPageCard` `{page, card, state, thread?, link?, text?}`: the agent says how the
/// work of one sent card goes (`ghostex page card`, `ghostex coordinator start-thread --card`).
/// `card` is the question's tag, name or title.
pub(crate) fn handle_report_http(
    state: &AppState,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    match report(state, caller, body) {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

fn report(
    state: &AppState,
    caller: &crate::security::Principal,
    body: &Value,
) -> Result<Value, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let id = text("page")
        .and_then(|page| retire::page_id_of(&page))
        .ok_or_else(|| DomainStateError::bad_request("Name the Live page by its id or address."))?;
    let wanted = text("card")
        .ok_or_else(|| DomainStateError::bad_request("Name the card by its tag, such as Q12."))?;
    let status = text("state")
        .filter(|status| matches!(status.as_str(), "working" | "finished" | "left"))
        .ok_or_else(|| {
            DomainStateError::bad_request("A card is reported as working, finished or left.")
        })?;
    let root = &state.paths.root_dir;
    let record = read_record(root, &id).ok_or_else(|| {
        DomainStateError::not_found("No such Live page on this computer.".to_string())
    })?;
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
    if !retire::may_manage_page(state, &db, caller, &id, &record) {
        return Err(DomainStateError {
            code: "forbidden",
            message: "This Live page belongs to another session. Only the agent that made it, its coordinator or that coordinator's threads can report on its cards.".to_string(),
        });
    }
    let thread = text("thread");
    if let Some(reference) = &thread {
        if ghostex_gx_protocol::parse_global_session_ref(reference).is_none() {
            return Err(DomainStateError::bad_request(format!(
                "{reference} is not a session ref (they look like S1u:P2:G3; ghostex sessions lists them)."
            )));
        }
    }
    let link = text("link");
    if link
        .as_ref()
        .is_some_and(|link| !link.starts_with("https://") && !link.starts_with("http://"))
    {
        return Err(DomainStateError::bad_request(
            "The link must start with https:// or http://.",
        ));
    }
    let words = text("text").map(|words| super::store::clip_chars(&words, REPORT_TEXT_MAX_CHARS));
    let thread_title = thread
        .as_ref()
        .and_then(|reference| look_up_thread(&db, state.metadata.server_id.as_str(), reference))
        .map(|thread| thread.title)
        .unwrap_or_default();
    let mut found = false;
    let mut told = false;
    let mut name: Option<(i64, String, String, String)> = None;
    let mut page = Some(id.clone());
    // The agent knows a card by the page it was sent from. When a newer version replaced that page,
    // the card went along (`carry_sent`), and that is the one the reader looks at.
    for _ in 0..REPLACED_MAX_HOPS {
        let Some(at_page) = page.take() else { break };
        let mut next = None;
        let done = update_answers_record(root, &at_page, |record| {
            next = record["replacedBy"]["id"]
                .as_str()
                .filter(|next| is_page_id(next) && *next != at_page)
                .map(str::to_string);
            let mut cards = cards_in(record);
            let at = cards.iter().position(|(key, card)| match &name {
                None => {
                    card.tag.eq_ignore_ascii_case(&wanted)
                        || key.eq_ignore_ascii_case(&wanted)
                        || card.title.eq_ignore_ascii_case(&wanted)
                }
                Some((at_ms, known, tag, title)) => {
                    card.at_ms == *at_ms
                        && ((!tag.is_empty() && card.tag == *tag)
                            || (!title.is_empty() && card.title == *title)
                            || key == known)
                }
            })?;
            found = true;
            let (key, card) = &mut cards[at];
            name.get_or_insert_with(|| {
                (
                    card.at_ms,
                    key.clone(),
                    card.tag.clone(),
                    card.title.clone(),
                )
            });
            // While a change can still be unsent, the agent talks about the card it has.
            let card = if card.before.is_some() {
                card.before.as_deref_mut()?
            } else {
                card
            };
            let earlier = card.report.take().unwrap_or_default();
            card.report = Some(CardReport {
                state: status.clone(),
                // Finished keeps the thread it was working in unless it names another.
                thread_title: if thread.is_some() {
                    thread_title.clone()
                } else {
                    earlier.thread_title
                },
                thread: thread.clone().unwrap_or(earlier.thread),
                link: link.clone().unwrap_or_default(),
                text: words.clone().unwrap_or_default(),
                at_ms: now_ms(),
            });
            write_cards(record, &cards);
            Some(())
        });
        told |= done.is_some();
        page = next;
    }
    if !told {
        return Err(if found {
            DomainStateError::bad_request("The card could not be saved. Try again.")
        } else {
            DomainStateError::not_found(format!(
                "{wanted} was not sent on its own from \"{}\", so there is no card to report on.",
                page_title(&record)
            ))
        });
    }
    Ok(json!({"pageId": id, "card": wanted, "state": status}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";
    const SERVER: &str = "S1u";

    fn questions() -> Vec<PageQuestion> {
        (1..=6)
            .map(|n| PageQuestion {
                key: format!("#{n}"),
                tag: format!("Q{n}"),
                title: format!("Question {n}"),
                multiple: false,
                text: false,
                choices: Vec::new(),
                together: if n > 4 { "pair".into() } else { String::new() },
            })
            .collect()
    }

    fn page() -> Value {
        json!({"id": ID, "title": "Triage", "sessionRef": "S1u:P2:G3"})
    }

    fn card(key: &str, pick: &str) -> Vec<(String, Map<String, Value>)> {
        let mut answers = Map::new();
        answers.insert(key.to_string(), json!(pick));
        vec![(key.to_string(), answers)]
    }

    fn send(record: &mut Value, key: &str, pick: &str) -> String {
        hold(
            record,
            ID,
            &questions(),
            card(key, pick),
            false,
            SERVER,
            None,
            5_000,
        )
        .ok()
        .flatten()
        .expect("sent")
    }

    fn deliver(record: &mut Value, batch: &str) {
        let mut cards = cards_in(record);
        for (_, card) in cards.iter_mut() {
            card.before = None;
        }
        write_cards(record, &cards);
        record["answerDeliveries"]
            .as_object_mut()
            .unwrap()
            .remove(batch);
    }

    fn message(record: &Value, batch: &str) -> String {
        record["answerDeliveries"][batch]["message"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Every version up to 14.1.0 closes a page on `<ghostex-page-answers page=…>`, and settles a
    /// tag on a line such as "Q1: merge".
    #[test]
    fn a_sent_card_never_reads_as_the_page_or_a_question_being_answered() {
        let mut record = page();
        let batch = send(&mut record, "#1", "merge");
        let text = message(&record, &batch);
        assert!(text.starts_with("<ghostex-page-card "), "{text}");
        assert!(!text.contains("ghostex-page-answers"));
        assert!(ghostex_gx_chat_core::transcript::page_answers::answers_page_ids(&text).is_empty());
        assert!(
            ghostex_gx_chat_core::transcript::open_questions::tags_answered_in_words(&text)
                .is_empty()
        );
        assert!(record["answeredAt"].is_null());
        assert!(text.contains("The other 5 questions on the page are still open"));
    }

    #[test]
    fn a_card_waiting_for_its_live_page_is_named_as_not_answered() {
        let mut record = page();
        record["cardPages"] = json!({"#2": {"ask": "explain-a", "tag": "Q2", "title": "Two"}});
        let batch = send(&mut record, "#1", "merge");
        let text = message(&record, &batch);
        assert!(
            text.contains("\nAsked for a Live page, no answer yet: Q2."),
            "{text}"
        );
        assert!(record["answeredAt"].is_null());
        // Answered by the reader after all: it goes as an answer, and nothing waits any more.
        let batch = send(&mut record, "#2", "close");
        let text = message(&record, &batch);
        assert!(text.contains("close"), "{text}");
        assert!(!text.contains("no answer yet"), "{text}");
    }

    fn send_rest(record: &mut Value, given: &Value, open: &[&str]) -> Option<Option<String>> {
        let open: Vec<String> = open.iter().map(|key| key.to_string()).collect();
        send_but(record, ID, given, &open, None, &questions(), SERVER, None)
            .ok()
            .expect("taken")
    }

    #[test]
    fn a_send_with_a_waiting_card_sends_all_else_and_every_word_and_stays_open() {
        let mut record = page();
        let given = json!({"#1": "merge", "#2": "yes", "#2 (note)": "why?", "#3": "skipped",
            "#5": "a", "#6": "b", "Additional notes": "be quick"});
        let batch = send_rest(&mut record, &given, &["#2"])
            .flatten()
            .expect("sent");
        let text = message(&record, &batch);
        assert!(record["answeredAt"].is_null());
        assert!(!is_sent(&record, "#2"));
        assert_eq!(sent_count(&record), 5);
        for part in [
            "\"#1\": \"merge\"",
            "\"#3\": \"skipped\"",
            "\"#4\": \"skipped\"",
            "\"Additional notes\": \"be quick\"",
            "\"Note on #2, no answer yet\": \"why?\"",
            "Asked for a Live page, no answer yet: Q2.",
            "is a note, not an answer",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains("\"#2\""), "{text}");
        assert!(ghostex_gx_chat_core::transcript::page_answers::answers_page_ids(&text).is_empty());
        // Only that card is left in the draft, and nothing goes twice.
        assert_eq!(
            record["draft"]["kit"],
            json!({"#2": "yes", "#2 (note)": "why?"})
        );
        assert_eq!(send_rest(&mut record, &given, &["#2"]), Some(None));
        // The card is answered at last: the page keeps the words that went before.
        let rest = take_rest(&mut record, ID, &json!({"#2": "no"}), &questions());
        assert_eq!(rest.send, json!({"#2": "no"}));
        let mut keep = rest.keep;
        keep_sent_words(&record, &questions(), &mut keep);
        assert_eq!(keep["Additional notes"], "be quick");
        assert_eq!(keep["#1"], "merge");
    }

    /// The apps take a 409 on `/answers` for "it arrived before" and would say nothing.
    #[test]
    fn a_send_the_page_refuses_is_no_conflict_unless_it_was_answered() {
        for field in ["replacedBy", "retiredAt"] {
            let mut record = page();
            record[field] = match field {
                "replacedBy" => json!({"id": "fedcba9876543210fedcba9876543210"}),
                _ => json!("2026-12-30T08:00:00Z"),
            };
            let open = ["#2".to_string()];
            let given = json!({"#1": "merge"});
            let Err(refusal) = send_but(
                &mut record,
                ID,
                &given,
                &open,
                None,
                &questions(),
                SERVER,
                None,
            ) else {
                panic!("{field}: taken");
            };
            assert_eq!(refusal_of_send(refusal).0, StatusCode::UNPROCESSABLE_ENTITY);
        }
        assert_eq!(refusal_of_send(ALL_SENT).0, StatusCode::CONFLICT);
        assert_eq!(refusal_of_send(NOT_SAVED).0, NOT_SAVED.0);
    }

    /// No card shows that such a Send failed.
    #[test]
    fn words_that_went_alone_are_back_on_the_page_when_they_did_not_arrive() {
        let mut record = page();
        let first = json!({"#1": "merge", "#2": "yes", "#3": "x"});
        assert!(send_rest(&mut record, &first, &["#2"]).flatten().is_some());
        let mut given = first.clone();
        given["Notes"] = json!("be quick");
        let key = send_rest(&mut record, &given, &["#2"]).flatten().unwrap();
        let job: Delivery =
            serde_json::from_value(record["answerDeliveries"][&key].clone()).unwrap();
        assert_eq!(job.words.get("Notes"), Some(&json!("be quick")), "{record}");
        assert!(record["draft"]["kit"].get("Notes").is_none());
        let mut newer = json!({"id": ID});
        let nowhere = |_: &str, _: &str, _: &str| None;
        assert!(carry_sent_words(
            &record,
            &mut newer,
            &questions(),
            &questions(),
            nowhere
        ));
        assert_eq!(sent_texts(&newer, "Notes"), ["be quick"]);

        record["draft"]["kit"]["Notes"] = json!("and careful");
        assert!(fail(&mut record, &key));
        assert_eq!(record["draft"]["kit"]["Notes"], "be quick\n\nand careful");
        assert!(!fail(&mut record, &key), "once");
        // Sent again, they go again, and once.
        given["Notes"] = json!("be quick\n\nand careful");
        let key = send_rest(&mut record, &given, &["#2"]).flatten().unwrap();
        let text = message_of(&record, &key);
        assert_eq!(text.matches("be quick").count(), 1, "{text}");
        assert!(record.get(WORDS_BACK).is_none());
        assert_eq!(record[WORDS_OVER].as_array().map(Vec::len), Some(1));
    }

    /// The job's failure, as delivery.rs hands it over.
    fn fail(record: &mut Value, key: &str) -> bool {
        let job: Delivery =
            serde_json::from_value(record["answerDeliveries"][key].clone()).unwrap();
        restore_words(record, ID, key, &job, |key| Some(key.to_string()))
    }

    fn message_of(record: &Value, key: &str) -> String {
        record["answerDeliveries"][key]["message"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// The chat can't be reached: two Sends with only words wait, and the first gives up last. The
    /// open page saves its form over the draft meanwhile.
    #[test]
    fn no_words_are_lost_when_two_sends_fail_and_the_page_saves_over_the_draft() {
        let mut record = page();
        let mut given = json!({"#1": "merge", "#2": "yes"});
        assert!(send_rest(&mut record, &given, &["#2"]).flatten().is_some());
        given["Notes"] = json!("a");
        let first = send_rest(&mut record, &given, &["#2"]).flatten().unwrap();
        given["Notes"] = json!("b");
        let second = send_rest(&mut record, &given, &["#2"]).flatten().unwrap();
        assert!(fail(&mut record, &second));
        assert!(fail(&mut record, &first));
        assert_eq!(record["draft"]["kit"]["Notes"], "a\n\nb");
        // Typed on the open page, which knew nothing of the two.
        record["draft"]["kit"] = json!({"#2": "yes", "Notes": "c"});
        given["Notes"] = json!("c");
        // They go along to a newer page as well.
        let mut newer = json!({"id": ID});
        let nowhere = |_: &str, _: &str, _: &str| None;
        assert!(carry_sent_words(
            &record,
            &mut newer,
            &questions(),
            &questions(),
            nowhere
        ));
        assert_eq!(words_back(&newer).len(), 2);
        let mut whole = record.clone();

        let key = send_rest(&mut record, &given, &["#2"]).flatten().unwrap();
        let text = message_of(&record, &key);
        assert!(text.contains(r#""Notes": "a\n\nb\n\nc""#), "{text}");
        assert!(record.get(WORDS_BACK).is_none());
        assert_eq!(record[WORDS_OVER].as_array().map(Vec::len), Some(2));
        // The page's ordinary Send takes them as well.
        let all = words_along(&mut whole, given.as_object().unwrap(), &questions());
        assert_eq!(all["Notes"], "a\n\nb\n\nc");
    }

    /// "Do this first" must not come after "then that": the order of the Sends counts, and not which
    /// of them failed first.
    #[test]
    fn words_that_did_not_arrive_keep_the_order_they_were_sent_in() {
        let failed = |text: &str, at: i64| {
            let mut job = Delivery::new(String::new(), true);
            job.words.insert("Notes".into(), json!(text));
            job.sent_at_ms = at;
            job
        };
        let own = |key: &str| Some(key.to_string());
        let (a, b) = (failed("a", 1), failed("b", 2));
        for first_fails_first in [true, false] {
            let mut record = page();
            record["draft"]["kit"]["Notes"] = json!("c");
            let mut both = [("card-a", &a), ("card-b", &b)];
            if !first_fails_first {
                both.reverse();
            }
            for (key, job) in both {
                assert!(restore_words(&mut record, ID, key, job, own));
            }
            assert_eq!(record["draft"]["kit"]["Notes"], "a\n\nb\n\nc");
            let given = json!({"Notes": "c"});
            let all = words_along(&mut record, given.as_object().unwrap(), &questions());
            assert_eq!(all["Notes"], "a\n\nb\n\nc");
        }
        // What the reader arranged stays; what is missing is put in its place.
        let texts = ["a".to_string(), "b".to_string()];
        assert_eq!(in_order("c\n\nb\n\na", &texts), None);
        assert_eq!(in_order("b\n\nc", &texts).as_deref(), Some("a\n\nb\n\nc"));
    }

    /// The page is not settled by its last card while words wait that nobody got.
    #[test]
    fn words_that_did_not_arrive_are_put_into_the_box_again() {
        let mut record = page();
        let mut job = Delivery::new(String::new(), true);
        job.words.insert("Notes".into(), json!("a"));
        let own = |key: &str| Some(key.to_string());
        assert!(restore_words(&mut record, ID, "card-x", &job, own));
        record["draft"]["kit"] = json!({"Notes": "b"});
        into_draft(&mut record, |_| false);
        assert_eq!(record["draft"]["kit"]["Notes"], "b");
        into_draft(&mut record, |_| true);
        into_draft(&mut record, |_| true);
        assert_eq!(record["draft"]["kit"]["Notes"], "a\n\nb");
        assert!(holds("a\n\nb", "b") && !holds("ab", "b"));
        // Never on a page that is answered.
        let mut answered = page();
        answered["answeredAt"] = json!("2026-12-30T08:00:00Z");
        assert!(!restore_words(&mut answered, ID, "card-x", &job, own));
    }

    #[test]
    fn a_page_taken_back_before_its_agent_had_it_still_leaves_the_waiting_card_open() {
        let given = json!({"#1": "merge", "#2": "yes"});
        let mut record = page();
        record["takenBack"] = json!({"atMs": 1, "answers": given, "reached": false});
        assert!(send_rest(&mut record, &given, &["#2"]).flatten().is_some());
        assert!(!is_sent(&record, "#2"));
        // Its agent has the answer: the whole page goes, as one change.
        record = page();
        record["takenBack"] = json!({"atMs": 1, "answers": given, "reached": true});
        assert_eq!(send_rest(&mut record, &given, &["#2"]), None);
    }

    /// The reply got lost and the app posts the same body again.
    #[test]
    fn the_same_send_twice_makes_one_message_even_when_the_card_was_answered_since() {
        let mut record = page();
        let given = json!({"#1": "merge", "#2": "yes", "Additional notes": "be quick"});
        let post = |record: &mut Value| {
            send_but(
                record,
                ID,
                &given,
                &["#2".to_string()],
                Some("press-1"),
                &questions(),
                SERVER,
                None,
            )
            .ok()
            .expect("taken")
        };
        assert!(!is_left_open(&record));
        assert!(post(&mut record).flatten().is_some());
        assert_eq!(post(&mut record), Some(None));
        // The app shows the page as open again, until it was answered since.
        assert!(is_left_open(&record));
        let mut answered = record.clone();
        answered["answeredAt"] = json!("2026-12-30T08:00:00Z");
        assert_eq!(post(&mut answered), Some(None));
        assert!(!is_left_open(&answered));
        send(&mut record, "#2", "close");
        let before = record.clone();
        // Not `None`, which would answer the page as a whole.
        assert_eq!(post(&mut record), Some(None));
        assert_eq!(record, before);
    }

    #[test]
    fn cards_that_go_together_wait_together_and_are_all_named() {
        let mut record = page();
        let given = json!({"#1": "merge", "#5": "a", "#6": "b"});
        let batch = send_rest(&mut record, &given, &["#5"])
            .flatten()
            .expect("sent");
        let text = message(&record, &batch);
        assert!(
            text.contains("no answer yet: Q5, Q6. Don't start on part of them."),
            "{text}"
        );
        assert!(!is_sent(&record, "#6") && !text.contains("\"#6\""));
        // Nothing waits: the page is answered as a whole.
        assert_eq!(send_rest(&mut page(), &given, &[]), None);
    }

    #[test]
    fn submit_sends_only_what_was_not_sent() {
        let mut record = page();
        let batch = send(&mut record, "#1", "merge");
        deliver(&mut record, &batch);
        let held = send(&mut record, "#2", "close");
        let given =
            json!({"#1": "close", "#2": "skipped", "#3": "yes", "Additional notes": "thanks"});
        let rest = take_rest(&mut record, ID, &given, &questions());
        assert_eq!(
            rest.send,
            json!({"#2": "close", "#3": "yes", "Additional notes": "thanks"})
        );
        assert_eq!(rest.keep["#1"], "merge");
        assert!(record["answerDeliveries"][&held].is_null());
        let text = rest.finish(ghostex_gx_visual::questions::page_answers_message(
            ID, "Triage", &rest.send,
        ));
        assert!(text.contains("already-sent=\"Q1: sent on their own before"));
        assert_eq!(
            ghostex_gx_chat_core::transcript::page_answers::answers_page_ids(&text),
            vec![ID.to_string()]
        );
    }
}
