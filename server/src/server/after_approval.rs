//! "After your approval" standing rules: the user's clear yes starts them. When they hold something
//! back, the work waits on a card in the coordinator's Inbox ("Work waits for your yes") with a
//! Start button for each thing that waits; any other answer does nothing here
//! (coordinators/clear_yes.rs says which is which and holds the user's decision).
//!
//! CDXC:Coordinators 2026-12-25 WHY:
//! The card is an ordinary Inbox question, so the desktop, the web app, the CLI and phones already
//! installed show it and can start the work with nothing new in them. A coordinator has at most one
//! open card, which collects what waits, also while it is snoozed: a card per answer would fill the
//! Inbox. It makes no sound: the user has just answered.
//!
//! CDXC:Coordinators 2026-12-24 SEE-ALSO:
//! Every way to answer comes here: visual_pages/answers.rs (a Live page, whole or card by card),
//! session_needs_you/api.rs (a to-do) and coordinator_runtime/ (a work item's question).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::coordinator_active_sends::{enqueue_active_send, PendingActiveSend};
use super::coordinator_runtime::resolve_live_report_target_with_db;
use super::AppState;
use crate::coordinators::{self, Approval, RuleTrigger, SessionKey};
use crate::domain::DomainRepository;
use crate::session_needs_you::{self, GhostexQuestion};

pub(crate) const CARD_TITLE: &str = "Work waits for your yes";
/// Told to an agent that tries to answer the card or put it away.
pub(crate) const ONLY_THE_USER: &str = "Only the user starts work that waits for their approval, or puts it away. Its card is in their Inbox.";
const START_PREFIX: &str = "Start: ";
/// The card's Start buttons: what a to-do offers at most (session_needs_you/store.rs
/// `MAX_ANSWERS`). The newest ones have them; the card counts the others, which move up.
const MAX_STARTS: usize = 6;
/// What one card keeps; the oldest goes first.
const MAX_WAITING: usize = 30;
const MAX_LABEL_CHARS: usize = 60;
/// Cards remembered per coordinator, the put-away ones included, so an Undo still finds its work.
const KEPT_CARDS: usize = 20;

/// Something the user answered, by the ref its coordinator knows it by.
#[derive(Clone, Copy)]
pub(crate) struct Subject<'a> {
    /// A page's id, a to-do's tag or a work item's question ("W7 Q12").
    pub(crate) reference: &'a str,
    pub(crate) title: &'a str,
    /// Ends the id of what it starts when the user answered the same thing again (a Live page's
    /// answer taken back and changed), "" for a first answer.
    pub(crate) again: &'a str,
}

/// What an answer did to the rules that wait for the user's approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterApproval {
    /// No such rule, or an answer that neither approves nor holds back.
    None,
    Started,
    /// The user held it back: the work is on the card.
    Waits,
}

impl AfterApproval {
    /// Says so in an answer request's reply.
    pub(crate) fn note_in(self, reply: &mut Value) {
        match self {
            Self::None => {}
            Self::Started => reply["afterApprovalTriggered"] = json!(true),
            Self::Waits => reply["afterApprovalWaits"] = json!(true),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Waiting {
    /// The answered chat and the ref in it, since two chats can each have a Q5.
    key: String,
    reference: String,
    title: String,
}

/// A card and what it can start.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Card {
    tag: String,
    /// Whose rules start. The card is on its successor's chat once it handed over.
    coordinator: SessionKey,
    /// Oldest first.
    waiting: Vec<Waiting>,
}

impl Card {
    /// What has a Start button, newest first.
    fn offered(&self) -> impl Iterator<Item = &Waiting> {
        self.waiting.iter().rev().take(MAX_STARTS)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Cards {
    cards: Vec<Card>,
}

fn storage_key(chat: &SessionKey) -> String {
    format!("coordinatorAfterApprovalWaiting/v1/{}/{}", chat.0, chat.1)
}

fn read_cards(db: &rusqlite::Connection, chat: &SessionKey) -> Cards {
    coordinators::read_metadata(db, &storage_key(chat))
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn write_cards(db: &rusqlite::Connection, chat: &SessionKey, cards: &mut Cards) {
    let extra = cards.cards.len().saturating_sub(KEPT_CARDS);
    cards.cards.drain(..extra);
    if let Err(error) = coordinators::write_metadata(db, &storage_key(chat), &json!(cards)) {
        eprintln!("gxserver: could not save the work that waits for approval: {error:?}");
    }
}

/// One change to the cards at a time. Taken before the to-dos' own write lock, never inside it.
fn cards_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// BLOCKING. The user answered `subject` in `(project_id, session_id)`, a v2 coordinator or one of
/// its threads: starts the coordinator's confirmed "After your approval" rules on a clear yes, and
/// puts the work on its card when the user held it back.
pub(crate) fn note_answer(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    subject: Subject<'_>,
    approval: Approval,
) -> AfterApproval {
    if approval == Approval::Neither {
        return AfterApproval::None;
    }
    let coordinator = if coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some()
    {
        (project_id.to_string(), session_id.to_string())
    } else if let Ok(Some(thread)) = coordinators::read_thread(db, project_id, session_id) {
        thread.coordinator_key()
    } else {
        return AfterApproval::None;
    };
    if !coordinators::is_coordinator_v2(db, &coordinator) || rules_of(db, &coordinator).is_empty() {
        return AfterApproval::None;
    }
    let Some(chat) = resolve_live_report_target_with_db(state, db, &coordinator) else {
        return AfterApproval::None;
    };
    let one = Waiting {
        key: format!("{project_id}:{session_id}:{}", subject.reference.trim()),
        reference: subject.reference.trim().to_string(),
        title: subject.title.trim().to_string(),
    };
    let _lock = cards_lock();
    if approval == Approval::Yes {
        forget(state, db, &chat, &one.key);
        return if start(db, &coordinator, &chat, &one, None, subject.again) {
            AfterApproval::Started
        } else {
            AfterApproval::None
        };
    }
    keep_waiting(state, db, &coordinator, &chat, one);
    AfterApproval::Waits
}

fn rules_of(db: &rusqlite::Connection, coordinator: &SessionKey) -> Vec<String> {
    coordinators::active_rules_for_trigger(db, coordinator, RuleTrigger::AfterApproval)
        .into_iter()
        .map(|rule| rule.text)
        .collect()
}

/// Wakes the coordinator with its rules for `one`; `card` is the tag of the card whose Start button
/// the user pressed, if they did.
fn start(
    db: &rusqlite::Connection,
    coordinator: &SessionKey,
    chat: &SessionKey,
    one: &Waiting,
    card: Option<&str>,
    again: &str,
) -> bool {
    let (reference, title) = (one.reference.as_str(), one.title.as_str());
    let Some(mut message) = coordinators::standing_rules::matching_wakeup_block(
        db,
        coordinator,
        RuleTrigger::AfterApproval,
        (!reference.is_empty()).then_some(reference),
        (!title.is_empty()).then_some(title),
        None,
    ) else {
        return false;
    };
    if card.is_some() {
        // Before the last line, which the chat knows the notice by (gx-chat-core internal_wake.rs).
        if let Some((rules, last)) = message.rsplit_once('\n') {
            message = format!(
                "{rules}\nThe user pressed Start for this. That is their approval, whatever they answered before.\n{last}"
            );
        }
    }
    // A send is made once per id, and one thing can be started again from a later card.
    let how = card.map(|tag| format!(":{tag}")).unwrap_or_default();
    enqueue_active_send(
        db,
        PendingActiveSend {
            target: chat.clone(),
            remote_server_id: None,
            message,
            request_id: format!("rule-after-approval:{}{how}{again}", one.key),
            scope_sync: None,
        },
    );
    true
}

/// The words on a Start button; two things with one title are told apart by number.
fn labels(card: &Card) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for one in card.offered() {
        let title = one.title.split_whitespace().collect::<Vec<_>>().join(" ");
        let title = if title.is_empty() {
            one.reference.clone()
        } else if title.chars().count() > MAX_LABEL_CHARS {
            let cut: String = title.chars().take(MAX_LABEL_CHARS - 1).collect();
            format!("{}\u{2026}", cut.trim_end())
        } else {
            title
        };
        let base = format!("{START_PREFIX}{title}");
        let mut label = base.clone();
        let mut copy = 2;
        while labels.contains(&label) {
            label = format!("{base} ({copy})");
            copy += 1;
        }
        labels.push(label);
    }
    labels
}

fn detail(db: &rusqlite::Connection, card: &Card) -> String {
    let rules: Vec<String> = rules_of(db, &card.coordinator)
        .into_iter()
        .map(|rule| format!("- {rule}"))
        .collect();
    let more = match card.waiting.len().saturating_sub(MAX_STARTS) {
        0 => String::new(),
        1 => "\n\n1 older one waits too. It shows here once you start another.".to_string(),
        more => format!("\n\n{more} older ones wait too. They show here once you start others."),
    };
    format!(
        "You held this back, so it has not started. Press Start when you want it.{more}\n\nWhat starts:\n{}",
        rules.join("\n")
    )
}

/// Files `card` in the chat, or brings the open one up to date. Returns whether it is there.
fn show(state: &AppState, db: &rusqlite::Connection, chat: &SessionKey, card: &mut Card) -> bool {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let detail = detail(db, card);
    let answers = labels(card);
    if !card.tag.is_empty() {
        return session_needs_you::update_ghostex_question(
            state,
            db,
            &repository,
            chat,
            &card.tag,
            &detail,
            &answers,
        )
        .unwrap_or(false);
    }
    match session_needs_you::add_ghostex_question(
        state,
        db,
        &repository,
        &chat.0,
        &chat.1,
        GhostexQuestion {
            title: CARD_TITLE.to_string(),
            detail,
            answers,
            recommended: String::new(),
            answer_details: Default::default(),
            opens_chat: Vec::new(),
            from_autopilot: false,
        },
    ) {
        Ok(tag) => {
            card.tag = tag;
            true
        }
        Err(error) => {
            eprintln!("gxserver: could not show the work that waits for approval: {error:?}");
            false
        }
    }
}

fn is_open(state: &AppState, db: &rusqlite::Connection, chat: &SessionKey, tag: &str) -> bool {
    DomainRepository::new(db, state.metadata.server_id.as_str())
        .get_session(&chat.0, &chat.1)
        .ok()
        .flatten()
        .is_some_and(|session| session_needs_you::ghostex_item_open(&session, tag))
}

fn keep_waiting(
    state: &AppState,
    db: &rusqlite::Connection,
    coordinator: &SessionKey,
    chat: &SessionKey,
    one: Waiting,
) {
    let mut cards = read_cards(db, chat);
    let open = cards
        .cards
        .iter_mut()
        .rev()
        .find(|card| card.coordinator == *coordinator && is_open(state, db, chat, &card.tag));
    if let Some(card) = open {
        card.waiting.retain(|known| known.key != one.key);
        card.waiting.push(one);
        let extra = card.waiting.len().saturating_sub(MAX_WAITING);
        card.waiting.drain(..extra);
        show(state, db, chat, card);
    } else {
        let mut card = Card {
            tag: String::new(),
            coordinator: coordinator.clone(),
            waiting: vec![one],
        };
        if !show(state, db, chat, &mut card) {
            return;
        }
        cards.cards.push(card);
    }
    write_cards(db, chat, &mut cards);
}

/// Takes what `key` names off the cards: the user has now said a clear yes to it.
fn forget(state: &AppState, db: &rusqlite::Connection, chat: &SessionKey, key: &str) {
    let mut cards = read_cards(db, chat);
    let mut changed = false;
    for card in &mut cards.cards {
        let before = card.waiting.len();
        card.waiting.retain(|known| known.key != key);
        if card.waiting.len() == before {
            continue;
        }
        changed = true;
        if card.waiting.is_empty() {
            let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
            let _ = session_needs_you::drop_ghostex_item(
                state,
                db,
                &repository,
                &chat.0,
                &chat.1,
                &card.tag,
            );
        } else {
            show(state, db, chat, card);
        }
    }
    if changed {
        cards.cards.retain(|card| !card.waiting.is_empty());
        write_cards(db, chat, &mut cards);
    }
}

/// Whether the to-do `tag` of this chat is such a card, open or put away. Only the user answers it
/// or puts it away.
pub(crate) fn is_card(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
) -> bool {
    read_cards(db, &(project_id.to_string(), session_id.to_string()))
        .cards
        .iter()
        .any(|card| card.tag.eq_ignore_ascii_case(tag.trim()))
}

/// The user answered the card `tag`: a Start button starts its work, and what is left waits on a
/// new card. `None` when `tag` is no such card; `Some(false)` when they wrote something else, also
/// as a `note` beside Start, which goes to the coordinator as any reply does.
pub(crate) fn answer_card(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
    answer: &str,
    note: &str,
) -> Option<bool> {
    let chat = (project_id.to_string(), session_id.to_string());
    let _lock = cards_lock();
    let mut cards = read_cards(db, &chat);
    let at = cards
        .cards
        .iter()
        .position(|card| card.tag.eq_ignore_ascii_case(tag.trim()))?;
    let card = &cards.cards[at];
    let Some(one) = labels(card)
        .iter()
        .position(|label| label == answer.trim())
        .and_then(|picked| card.offered().nth(picked).cloned())
    else {
        return Some(false);
    };
    // Words beside Start that are no yes themselves tie it to something, so nothing starts.
    if !coordinators::note_agrees(note) {
        return Some(false);
    }
    let mut card = cards.cards.remove(at);
    card.waiting.retain(|known| known.key != one.key);
    let started = start(db, &card.coordinator, &chat, &one, Some(&card.tag), "");
    if !card.waiting.is_empty() {
        card.tag = String::new();
        if show(state, db, &chat, &mut card) {
            cards.cards.push(card);
        }
    }
    write_cards(db, &chat, &mut cards);
    Some(started)
}
