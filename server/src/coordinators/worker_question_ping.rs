//! A worker's built-in question (Claude's AskUserQuestion, Codex's request_user_input and every
//! other question card Ghostex stores) that still blocks the worker a minute after it was asked
//! becomes Pings in the Inbox of the coordinator that started the worker: one ask per question,
//! filed the way the worker's own `ghostex needs-you add` would be, with the card's choices as
//! answer buttons (a pick-several question as a pick-several ask) and its Reply for free text.
//! The user's answer there answers the worker's own card, and the worker's chat shows where it
//! came from.
//!
//! CDXC:Coordinators 2026-12-21 DECISION:
//! GitHub #1999, approved design (Q2184, Q2185): "Every worker question goes through the
//! coordinator that started that worker." The coordinator gets the waiting report at once and may
//! answer a routine question within its authority; "If the same built-in question still blocks the
//! worker after 60 seconds, show one actionable Ping in that coordinator's Inbox. An explicitly
//! forwarded question, an existing Ping or a Live page keeps its immediate path. Never duplicate
//! it." The Ping stays until the worker receives an answer or the question ends: opening a chat,
//! a finished notification or folding the workers never clears it. The answer goes to the original
//! waiting worker, only while that same card still waits there, and only the first one; a failed
//! delivery files the question again, and an early answer, a cancel, a replacement or a closed
//! worker takes back only that card's Pings. The timer never answers a question or allows
//! anything. Worker rows keep only their yellow working dot and their wait time (no pink dot).
//!
//! CDXC:Coordinators 2026-12-23 DECISION (GitHub #2069, Q1126 `all-inbox-questions`, Q1127
//! `alert-from-ask`): updates the Q2185 silence rule above so that once a worker's built-in
//! question has waited 60 seconds and lands as a Ping in its coordinator's Inbox, Ghostex fires
//! one coordinator-owned `needsInput` alert directly from the Ping (`notify_coordinator_worker_ask`,
//! coalescing multi-question cards into one alert), even while Workers is Off. The first 60
//! seconds remain silent while the coordinator has its chance to answer routine questions.
//! The minute is counted on gxserver from when it first saw the card, kept in
//! `coordinator-worker-question-pings.json`, so every client, a reconnect and a restart share it.
//! A card with the same words asked again later is a new card once the first one was seen gone.
//! SEE-ALSO: server/src/server/coordinator_runtime/tick.rs (`tick` runs [`sweep`]; the board answer
//! hook), server/src/session_needs_you/thread.rs (the ask), server/src/coordinators/relay.rs
//! (`record_inbox_answer_line`), server/src/worker_alerts.rs (the Workers setting).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock, PoisonError};

use ghostex_gx_protocol::answer_with_note;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::records::{SessionKey, ThreadRecord};
use crate::domain::{DomainRepository, DomainStateError};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::paths::GxserverPaths;
use crate::server::AppState;
use crate::session_chat::{SessionChatInteractivePrompt, SessionChatQuestion};

/// How long a worker's question waits on its coordinator before it becomes a Ping.
const PING_AFTER_MS: i64 = 60_000;
/// After an answer reached the worker, how long its card may still show before the same card is
/// counted as a new question (the hook that clears it can lag behind the answer).
const DELIVERED_GRACE_MS: i64 = 15_000;
/// How long a refused filing waits before it is tried again.
const RETRY_FILE_MS: i64 = 60_000;
/// How long a followed card that is still stored may read as something else before it ends.
const UNSURE_GRACE_MS: i64 = 30_000;
/// No Ping is filed this soon after gxserver starts: a card whose minute ran out while it was
/// down is filed once startup has cleared the cards that did not survive it (a Native chat's
/// agent starts again without its question), instead of showing for a moment and going.
const STARTUP_SETTLE_MS: i64 = 15_000;
const STATE_FILE: &str = "coordinator-worker-question-pings.json";
/// The longest answer description an ask keeps (session_needs_you/answer_details.rs).
const MAX_ANSWER_DETAIL: usize = 200;
/// The longest ask title; the rest of the question goes to its detail.
const MAX_TITLE: usize = 190;

/// What the coordinator's waiting report adds for a question that can become a Ping.
pub(crate) const WORKER_QUESTION_REPORT_NOTE: &str = "If nobody answers it within a minute, the user gets this question as a Ping in your Inbox and can answer it there; their answer goes straight to the thread. Answer the thread's card yourself only when it is within your authority.";

/// One Ping filed for one question of the card.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PingAsk {
    /// The question's place on the card.
    question: usize,
    tag: String,
    item: String,
    /// The user's answer, once given.
    answer: Option<String>,
    /// What they wrote beside it.
    note: String,
}

/// A worker's card that waits on an answer, as gxserver follows it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WaitingQuestion {
    coordinator: SessionKey,
    thread: SessionKey,
    /// The wait key the coordinator's report names (`prompt:<hash of the stored card>`).
    prompt_key: String,
    first_seen_ms: i64,
    /// When the minute counts from: first seen, when another path stopped covering the question,
    /// or when a failed delivery or a refused filing asks for it again.
    clock_from_ms: i64,
    /// Another path (an ask, a Live page) put this question in front of the user already.
    covered: bool,
    pinged_at_ms: Option<i64>,
    asks: Vec<PingAsk>,
    /// The user dismissed a Ping, or the coordinator settled one without an answer: nothing is
    /// filed again for this card.
    dismissed: bool,
    /// An answer is on its way to the worker.
    #[serde(skip)]
    delivering: bool,
    /// Since when the card, still stored, has not read as the worker's wait.
    #[serde(skip)]
    unsure_since_ms: Option<i64>,
}

#[derive(Default)]
struct Store {
    loaded: bool,
    waits: HashMap<String, WaitingQuestion>,
    /// Cards just answered from the Inbox: thread to (prompt key, until).
    delivered: HashMap<String, (String, i64)>,
    /// The first sweep since gxserver started.
    started_ms: Option<i64>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(Mutex::default)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn thread_id(key: &SessionKey) -> String {
    format!("{}\u{1f}{}", key.0, key.1)
}

fn load(paths: &GxserverPaths, store: &mut Store) {
    if store.loaded {
        return;
    }
    store.loaded = true;
    store.waits = std::fs::read_to_string(paths.app_state_dir.join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<WaitingQuestion>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|wait| (thread_id(&wait.thread), wait))
        .collect();
}

fn save(paths: &GxserverPaths, store: &Store) {
    let waits: Vec<&WaitingQuestion> = store.waits.values().collect();
    let Ok(text) = serde_json::to_string(&waits) else {
        return;
    };
    let _ = std::fs::create_dir_all(&paths.app_state_dir);
    let _ = std::fs::write(paths.app_state_dir.join(STATE_FILE), text);
}

fn log(state: &AppState, event: &str, warn: bool, details: Value) {
    let input = GxserverLogInput {
        level: if warn { LogLevel::Warn } else { LogLevel::Info },
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    };
    if warn {
        let _ = state.logger.log(input);
    } else {
        let _ = state
            .logger
            .log_routine(crate::logging::DiagnosticLogScenario::AgentActivity, input);
    }
}

/// The question card a worker's session waits on: its wait key, its questions and its call id.
struct BlockingQuestion {
    key: String,
    questions: Vec<SessionChatQuestion>,
    tool_use_id: Option<String>,
}

/// The stored question card the session shows, when that card is what its coordinator's report
/// names: not a card only the user answers or an approval (relayed at once, relay.rs), not a secret or a
/// screen wait, and only while the session runs.
fn stored_question(session: &Value) -> Option<BlockingQuestion> {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return None;
    }
    let stored = crate::agents::session_chat_prompt_setting(session)?;
    let prompt = crate::session_chat::parse_stored_session_chat_prompt(&stored)?;
    if super::is_users_card(&prompt) {
        return None;
    }
    let SessionChatInteractivePrompt::Question {
        questions,
        tool_use_id,
    } = prompt
    else {
        return None;
    };
    if questions.is_empty()
        || questions
            .iter()
            .all(|question| question.question.trim().is_empty())
    {
        return None;
    }
    if super::relay_card(session).is_some() {
        return None;
    }
    let key = format!("prompt:{}", super::thread_prompt(session)?.key);
    if super::waiting_prompt(session)?.key != key {
        return None;
    }
    Some(BlockingQuestion {
        key,
        questions,
        tool_use_id,
    })
}

/// [`stored_question`], when the worker also reads as waiting on it: what starts the minute. A
/// card already followed keeps being followed while it is stored, so one reading that flickers
/// does not take its Pings back and start the minute again.
fn blocking_question(session: &Value) -> Option<BlockingQuestion> {
    let question = stored_question(session)?;
    let as_run = super::ThreadProgress {
        resolved: false,
        has_run: true,
    };
    let now_iso = crate::presentation::now_iso();
    (super::classify_thread_session(Some(session), as_run, &now_iso, false)
        == super::ThreadState::Waiting)
        .then_some(question)
}

/// Whether the coordinator's report about this question can say it becomes a Ping.
pub(crate) fn question_can_become_ping(session: &Value) -> bool {
    blocking_question(session).is_some()
}

/// An option's label without Claude's "(recommended)" mark, and whether it had one.
fn plain_label(label: &str) -> (String, bool) {
    const MARK: &str = "(recommended)";
    let label = label.trim();
    let cut = label
        .len()
        .checked_sub(MARK.len())
        .filter(|cut| label.is_char_boundary(*cut) && label[*cut..].eq_ignore_ascii_case(MARK));
    let (label, marked) = match cut {
        Some(cut) => (label[..cut].trim(), true),
        None => (label, false),
    };
    // A trailing `*` marks the recommended answer in a stored ask, and a comma splits answers
    // only when unescaped (work.rs `split_answers`), which `mark_answer_list` handles.
    (label.trim_end_matches('*').trim().to_string(), marked)
}

/// The question's answers as the ask shows them, each with its option's place on the card.
fn ask_labels(question: &SessionChatQuestion) -> Vec<(String, usize)> {
    let mut seen = HashSet::new();
    question
        .options
        .iter()
        .enumerate()
        .filter_map(|(index, option)| {
            let (label, _) = plain_label(&option.label);
            (!label.is_empty() && seen.insert(label.to_lowercase())).then_some((label, index))
        })
        .collect()
}

/// One question as the ask Ghostex files for it.
fn ask_of(
    question: &SessionChatQuestion,
    place: usize,
    count: usize,
) -> crate::session_needs_you::NewItem {
    let words = question
        .question
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut detail = Vec::new();
    if count > 1 {
        let all = if count == 2 {
            "both".to_string()
        } else {
            format!("all {count}")
        };
        detail.push(format!(
            "Question {} of {count} the worker asked together: it gets your answers once {all} are answered.",
            place + 1
        ));
    }
    let title = if words.chars().count() > MAX_TITLE {
        detail.push(words.clone());
        let mut cut = words.chars().take(MAX_TITLE).collect::<String>();
        if let Some(space) = cut.rfind(' ') {
            cut.truncate(space);
        }
        format!("{}…", cut.trim_end())
    } else {
        words
    };
    let labels = ask_labels(question);
    let mut recommended = String::new();
    let mut answer_details = Vec::new();
    for (label, index) in &labels {
        let option = &question.options[*index];
        let (_, marked) = plain_label(&option.label);
        if recommended.is_empty() && (marked || question.recommended == Some(*index)) {
            recommended = label.clone();
        }
        if let Some(description) = option
            .description
            .as_deref()
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|text| !text.is_empty())
        {
            let short = if description.chars().count() > MAX_ANSWER_DETAIL {
                let cut: String = description.chars().take(MAX_ANSWER_DETAIL - 1).collect();
                format!("{}…", cut.trim_end())
            } else {
                description
            };
            answer_details.push(format!("{label}={short}"));
        }
    }
    let answers: Vec<String> = labels.into_iter().map(|(label, _)| label).collect();
    crate::session_needs_you::NewItem {
        title,
        detail: detail.join("\n\n"),
        command: String::new(),
        free_text: answers.is_empty(),
        answers,
        recommended,
        answer_details,
        holds: false,
        screen_target: None,
    }
}

/// The answer the worker's card takes for one question from the words the ask recorded: the
/// picked option (or options, in the order the ask joined them), else the words as typed.
fn selection_for(question: &SessionChatQuestion, answered: &str) -> Value {
    let given = answered.trim();
    let labels = ask_labels(question);
    if let Some((_, index)) = labels
        .iter()
        .find(|(label, _)| label.eq_ignore_ascii_case(given))
    {
        return json!({ "indices": [index] });
    }
    if question.multi_select {
        // The ask stores the picks joined with ", " in the order it offers them. Every way of
        // reading the words is tried, so a label that itself holds ", " is not cut in two.
        let mut indices = Vec::new();
        if split_picks(given, &labels, 0, &mut indices) && !indices.is_empty() {
            return json!({ "indices": indices });
        }
    }
    json!({ "indices": [], "other": given })
}

/// [`selection_for`] with the note the user wrote beside the answer, as the card's own typed words:
/// it takes them beside its options.
fn selection_with_note(question: &SessionChatQuestion, answered: &str, note: &str) -> Value {
    let mut selection = selection_for(question, answered);
    if !note.is_empty() {
        selection["other"] = match selection["other"].as_str() {
            Some(words) => json!(answer_with_note(words, note)),
            None => json!(note),
        };
    }
    selection
}

/// Reads `rest` as labels from `labels[from..]`, in order, joined with ", ".
pub(super) fn split_picks(
    rest: &str,
    labels: &[(String, usize)],
    from: usize,
    indices: &mut Vec<usize>,
) -> bool {
    if rest.is_empty() {
        return true;
    }
    for (place, (label, index)) in labels.iter().enumerate().skip(from) {
        if label.is_empty()
            || rest.len() < label.len()
            || !rest.is_char_boundary(label.len())
            || !rest[..label.len()].eq_ignore_ascii_case(label)
        {
            continue;
        }
        let after = &rest[label.len()..];
        let next = if after.is_empty() {
            Some(after)
        } else {
            after.strip_prefix(',').map(str::trim_start)
        };
        let Some(next) = next else {
            continue;
        };
        if !after.is_empty() && next.is_empty() {
            continue;
        }
        indices.push(*index);
        if split_picks(next, labels, place + 1, indices) {
            return true;
        }
        indices.pop();
    }
    false
}

/// Whether the card takes these words for the question: a question that offers no typed answer
/// takes only its own options.
fn takes_answer(question: &SessionChatQuestion, answered: &str) -> bool {
    question.allow_custom != Some(false) || selection_for(question, answered).get("other").is_none()
}

fn same_thread(thread: &super::WorkThread, key: &SessionKey) -> bool {
    thread.server_id.is_empty() && thread.project_id == key.0 && thread.session_id == key.1
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['?', '.', '!', ':'])
        .to_lowercase()
}

fn iso_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// Whether the question is already in front of the user another way: an open ask the worker or
/// the coordinator made for it (the same words, or about this worker since the card appeared), or
/// a question Live page the worker published since then.
fn covered(
    state: &AppState,
    db: &Connection,
    wait: &WaitingQuestion,
    items: &[super::WorkItem],
    questions: &[SessionChatQuestion],
) -> bool {
    let own: HashSet<&str> = wait.asks.iter().map(|ask| ask.tag.as_str()).collect();
    let words: Vec<String> = questions
        .iter()
        .map(|question| normalized(&question.question))
        .filter(|words| !words.is_empty())
        .collect();
    let since = wait.first_seen_ms - 5_000;
    let by_ask = items
        .iter()
        .filter(|item| item.dropped_at.is_none())
        .any(|item| {
            let attached = item
                .threads
                .iter()
                .any(|thread| same_thread(thread, &wait.thread));
            item.asks
                .iter()
                .filter(|ask| ask.is_open() && !own.contains(ask.tag.as_str()))
                .any(|ask| {
                    let text = normalized(&ask.text);
                    let same_words = words.iter().any(|words| *words == text);
                    let about_worker = attached
                        || ask
                            .from_thread
                            .as_ref()
                            .is_some_and(|from| same_thread(from, &wait.thread));
                    same_words
                        || (about_worker && iso_ms(&ask.asked_at).is_some_and(|at| at >= since))
                })
        });
    if by_ask {
        return true;
    }
    crate::session_chat_resources::read_entries(db, &wait.coordinator.0, &wait.coordinator.1)
        .into_iter()
        .filter(|entry| entry.kind == "page" && entry.status == "waiting" && !entry.awaits_seen)
        .filter(|entry| !entry.tags.is_empty() && !entry.id.trim().is_empty())
        .filter(|entry| entry.at_ms.is_some_and(|at| at >= since))
        .filter(|entry| {
            [entry.from_thread.as_ref(), entry.thread.as_ref()]
                .into_iter()
                .flatten()
                .any(|from| {
                    from.project_id.trim() == wait.thread.0
                        && from.session_id.trim() == wait.thread.1
                })
        })
        .any(|entry| {
            !crate::visual_pages::is_page_retired(&state.paths.root_dir, &entry.id)
                && !crate::visual_pages::page_answered(&state.paths.root_dir, &entry.id)
        })
}

/// Takes back the card's Pings that are still open.
fn withdraw(db: &Connection, wait: &WaitingQuestion) {
    for ask in wait.asks.iter().filter(|ask| ask.answer.is_none()) {
        let mut params = Map::new();
        params.insert("op".into(), json!("settle"));
        params.insert("item".into(), json!(ask.item));
        params.insert("ask".into(), json!(ask.tag));
        params.insert("withdraw".into(), json!(true));
        let _ = super::handle_work_request(
            db,
            &wait.coordinator,
            &super::cached_thread_rows(&wait.coordinator),
            &params,
            0,
            &Default::default(),
        );
    }
}

/// Files one Ping per question on the worker's line of work. All or nothing: a refused one takes
/// back the ones filed before it.
fn file_pings(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
    questions: &[SessionChatQuestion],
) -> Result<Vec<PingAsk>, DomainStateError> {
    let coordinator = thread.coordinator_key();
    crate::session_chat_open_questions::read_up_to_date(
        state,
        db,
        repository,
        &coordinator.0,
        &coordinator.1,
    );
    // The same title the other lines about this question give the coordinator.
    let thread_title = repository
        .get_session(&thread.project_id, &thread.session_id)
        .ok()
        .flatten()
        .map(|session| super::session_title_of(&session))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| thread.session_id.clone());
    let mut filed: Vec<PingAsk> = Vec::new();
    for (place, question) in questions.iter().enumerate() {
        let new = ask_of(question, place, questions.len());
        let multiple = question.multi_select && new.answers.len() > 1;
        let options = crate::session_needs_you::ThreadAskOptions {
            multiple,
            digest: Some(format!(
                "Thread \"{thread_title}\" has waited a minute on its question, so the user now has it as {{tag}} on {{item}} in your Inbox (Pings), and their answer goes straight to the thread's card. Answer the card yourself only when it is within your authority; the Ping then clears."
            )),
        };
        match crate::session_needs_you::add_for_thread_with(db, repository, thread, new, options) {
            Ok(added) => {
                let tag = added["tag"].as_str().unwrap_or_default().to_string();
                let item = added["item"].as_str().unwrap_or_default().to_string();
                if tag.is_empty() || item.is_empty() {
                    let wait = WaitingQuestion {
                        coordinator: coordinator.clone(),
                        asks: filed,
                        ..WaitingQuestion::default()
                    };
                    withdraw(db, &wait);
                    return Err(DomainStateError::bad_request("The Ping got no tag."));
                }
                filed.push(PingAsk {
                    question: place,
                    tag,
                    item,
                    ..PingAsk::default()
                });
            }
            Err(error) => {
                let wait = WaitingQuestion {
                    coordinator: coordinator.clone(),
                    asks: filed,
                    ..WaitingQuestion::default()
                };
                withdraw(db, &wait);
                return Err(error);
            }
        }
    }
    Ok(filed)
}

/// An answer from the Inbox on its way to the worker's card.
pub(crate) struct QuestionAnswerDelivery {
    thread: SessionKey,
    coordinator: SessionKey,
    prompt_key: String,
    answers: Vec<PingAsk>,
}

/// Reads each Ping's state off the coordinator's work items: an answer given anywhere is taken
/// as the card's, and a Ping settled without one (dismissed, withdrawn by the coordinator) ends
/// the Pings for this card.
fn read_answers(db: &Connection, wait: &mut WaitingQuestion, items: &[super::WorkItem]) -> bool {
    let mut changed = false;
    let mut ended = false;
    for ping in wait.asks.iter_mut().filter(|ping| ping.answer.is_none()) {
        let number = super::item_number_of(&ping.item);
        let ask = items
            .iter()
            .filter(|item| Some(item.number) == number)
            .flat_map(|item| item.asks.iter())
            .find(|ask| ask.tag.eq_ignore_ascii_case(&ping.tag));
        match ask {
            Some(ask) if ask.is_open() => {}
            Some(ask) if !ask.withdrawn && !ask.answered.trim().is_empty() => {
                ping.answer = Some(ask.answered.trim().to_string());
                ping.note = ask.answer_note.clone();
                changed = true;
            }
            _ => ended = true,
        }
    }
    if ended && !wait.dismissed {
        wait.dismissed = true;
        withdraw(db, wait);
        changed = true;
    }
    changed
}

fn delivery_of(wait: &mut WaitingQuestion) -> Option<QuestionAnswerDelivery> {
    if wait.dismissed
        || wait.delivering
        || wait.asks.is_empty()
        || wait.asks.iter().any(|ask| ask.answer.is_none())
    {
        return None;
    }
    wait.delivering = true;
    Some(QuestionAnswerDelivery {
        thread: wait.thread.clone(),
        coordinator: wait.coordinator.clone(),
        prompt_key: wait.prompt_key.clone(),
        answers: wait.asks.clone(),
    })
}

/// One pass over every open thread of every coordinator, on the supervisor's tick: follows each
/// worker's waiting question card, files its Pings once it has waited a minute, takes them back
/// when the card ends, and returns the answers due to go to the workers' cards.
pub(crate) fn sweep(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    sessions: &mut super::TickSessionCache<'_>,
    threads: &[(SessionKey, SessionKey)],
    now_ms: i64,
) -> Vec<QuestionAnswerDelivery> {
    let Ok(on_their_way) = crate::coordinator_move::on_their_way(db) else {
        return Vec::new();
    };
    let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
    load(&state.paths, &mut guard);
    let store = &mut *guard;
    let started_ms = *store.started_ms.get_or_insert(now_ms);
    store.delivered.retain(|_, (_, until)| *until > now_ms);
    let mut changed = false;
    let mut blocking: HashMap<String, BlockingQuestion> = HashMap::new();
    let mut coordinator_of: HashMap<String, SessionKey> = HashMap::new();
    // Threads whose session could not be read this tick keep what they have.
    let mut unread: HashSet<String> = HashSet::new();
    for (thread, coordinator) in threads {
        let id = thread_id(thread);
        // What its coordinator keeps is packed for another computer and doesn't change here.
        if on_their_way.contains(coordinator) {
            unread.insert(id);
            continue;
        }
        // A worker whose session is gone (closed) ends its card; one that failed to read keeps it.
        let session = match sessions.get_with_hash(thread) {
            super::SessionLookup::Present {
                session: Some(session),
                ..
            } => session,
            super::SessionLookup::Absent => continue,
            _ => {
                unread.insert(id);
                continue;
            }
        };
        let followed = store.waits.get(&id).map(|wait| wait.prompt_key.clone());
        let question = match stored_question(&session) {
            Some(question) if followed.as_deref() == Some(question.key.as_str()) => question,
            _ => match blocking_question(&session) {
                Some(question) => question,
                None => {
                    // The followed card is still stored, but the worker read as not running or
                    // behind its screen for a moment (a restart probing its terminal again):
                    // kept for a short while instead of taking the Ping back and starting over.
                    if let Some(wait) = store.waits.get_mut(&id) {
                        let still_stored = super::thread_prompt(&session).is_some_and(|prompt| {
                            format!("prompt:{}", prompt.key) == wait.prompt_key
                        });
                        let lifecycle = crate::presentation::effective_lifecycle_state(&session);
                        if still_stored && !matches!(lifecycle.as_str(), "stopped" | "closed") {
                            let since = *wait.unsure_since_ms.get_or_insert(now_ms);
                            if now_ms - since < UNSURE_GRACE_MS {
                                unread.insert(id);
                            }
                        }
                    }
                    continue;
                }
            },
        };
        if let Some(wait) = store.waits.get_mut(&id) {
            wait.unsure_since_ms = None;
        }
        if store
            .delivered
            .get(&id)
            .is_some_and(|(key, _)| *key == question.key)
        {
            continue;
        }
        coordinator_of.insert(id.clone(), coordinator.clone());
        blocking.insert(id, question);
    }
    // A card that ended, was replaced, or whose worker closed: its open Pings go.
    let ended: Vec<String> = store
        .waits
        .iter()
        .filter(|(id, wait)| {
            !wait.delivering
                && !unread.contains(*id)
                && blocking
                    .get(*id)
                    .is_none_or(|question| question.key != wait.prompt_key)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in ended {
        if let Some(wait) = store.waits.remove(&id) {
            withdraw(db, &wait);
            if wait.pinged_at_ms.is_some() {
                let _ = crate::server::schedule_presentation_session_delta(
                    state,
                    db,
                    repository,
                    &wait.coordinator.0,
                    &wait.coordinator.1,
                );
                crate::notification_feed::clear_coordinator_worker_ask_if_none_open(
                    state,
                    db,
                    &wait.coordinator,
                );
            }
            changed = true;
        }
    }
    for (id, question) in &blocking {
        if store.waits.contains_key(id) {
            continue;
        }
        let Some(coordinator) = coordinator_of.get(id) else {
            continue;
        };
        let Some((thread, _)) = threads.iter().find(|(thread, _)| thread_id(thread) == *id) else {
            continue;
        };
        store.waits.insert(
            id.clone(),
            WaitingQuestion {
                coordinator: coordinator.clone(),
                thread: thread.clone(),
                prompt_key: question.key.clone(),
                first_seen_ms: now_ms,
                clock_from_ms: now_ms,
                ..WaitingQuestion::default()
            },
        );
        changed = true;
    }
    let mut deliveries = Vec::new();
    let mut items_of: HashMap<SessionKey, Option<Vec<super::WorkItem>>> = HashMap::new();
    let ids: Vec<String> = store.waits.keys().cloned().collect();
    for id in ids {
        let Some(question) = blocking.get(&id) else {
            continue;
        };
        let Some(wait) = store.waits.get_mut(&id) else {
            continue;
        };
        if wait.delivering || wait.dismissed {
            continue;
        }
        if !items_of.contains_key(&wait.coordinator) {
            let items = super::list_work_items(db, &wait.coordinator).ok();
            items_of.insert(wait.coordinator.clone(), items);
        }
        // Work items that could not be read leave the Pings and answers as they are this tick.
        let Some(items) = items_of[&wait.coordinator].as_ref() else {
            continue;
        };
        if wait.pinged_at_ms.is_some() {
            changed |= read_answers(db, wait, items);
            if let Some(delivery) = delivery_of(wait) {
                deliveries.push(delivery);
            }
            continue;
        }
        if covered(state, db, wait, items, &question.questions) {
            if !wait.covered {
                wait.covered = true;
                changed = true;
            }
            continue;
        }
        if wait.covered {
            wait.covered = false;
            wait.clock_from_ms = now_ms;
            changed = true;
        }
        if now_ms - wait.clock_from_ms < PING_AFTER_MS || now_ms - started_ms < STARTUP_SETTLE_MS {
            continue;
        }
        let Ok(Some(thread)) = super::read_thread(db, &wait.thread.0, &wait.thread.1) else {
            continue;
        };
        if thread.is_resolved() || thread.coordinator_key() != wait.coordinator {
            continue;
        }
        // The card as it is now, not as the tick read it: a hook may have answered or replaced it.
        let still_waits = repository
            .get_session(&wait.thread.0, &wait.thread.1)
            .ok()
            .flatten()
            .and_then(|session| stored_question(&session))
            .is_some_and(|current| current.key == wait.prompt_key);
        if !still_waits {
            continue;
        }
        changed = true;
        match file_pings(state, db, repository, &thread, &question.questions) {
            Ok(asks) => {
                let first_tag = asks.first().map(|ask| ask.tag.clone()).unwrap_or_default();
                let titles: Vec<String> = question
                    .questions
                    .iter()
                    .enumerate()
                    .map(|(place, q)| ask_of(q, place, question.questions.len()).title)
                    .collect();
                log(
                    state,
                    "coordinator.workerQuestionPing",
                    false,
                    json!({
                        "projectId": wait.thread.0,
                        "sessionId": wait.thread.1,
                        "coordinatorSessionId": wait.coordinator.1,
                        "waitedMs": now_ms - wait.first_seen_ms,
                        "tags": asks.iter().map(|ask| ask.tag.clone()).collect::<Vec<_>>(),
                    }),
                );
                wait.asks = asks;
                wait.pinged_at_ms = Some(now_ms);
                items_of.remove(&wait.coordinator);
                let _ = crate::server::schedule_presentation_session_delta(
                    state,
                    db,
                    repository,
                    &wait.coordinator.0,
                    &wait.coordinator.1,
                );
                crate::notification_feed::notify_coordinator_worker_ask(
                    state,
                    db,
                    repository,
                    &wait.coordinator,
                    &wait.thread,
                    &first_tag,
                    &titles,
                    false,
                    // The thread waits at its question.
                    true,
                );
            }
            Err(error) => {
                log(
                    state,
                    "coordinator.workerQuestionPingRefused",
                    true,
                    json!({
                        "projectId": wait.thread.0,
                        "sessionId": wait.thread.1,
                        "error": error.message,
                    }),
                );
                wait.clock_from_ms = now_ms - PING_AFTER_MS + RETRY_FILE_MS;
            }
        }
    }
    if changed {
        save(&state.paths, store);
    }
    deliveries
}

/// Held from the check of an answer to a worker's question Ping to the end of its recording, so
/// two clients answering the same Ping at once cannot both record theirs: the second one finds it
/// answered.
pub(crate) fn worker_question_answer_lock(
    state: &AppState,
    ask: &crate::session_needs_you::ThreadAsk,
) -> Option<std::sync::MutexGuard<'static, ()>> {
    {
        let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
        load(&state.paths, &mut guard);
        ping_of(&guard, ask)?;
    }
    static ANSWERING: Mutex<()> = Mutex::new(());
    Some(ANSWERING.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The Ping an answer request names, when it is one of a worker's waiting question.
fn ping_of<'a>(
    store: &'a Store,
    ask: &crate::session_needs_you::ThreadAsk,
) -> Option<&'a WaitingQuestion> {
    store.waits.get(&thread_id(ask.thread())).filter(|wait| {
        wait.coordinator == *ask.coordinator()
            && wait
                .asks
                .iter()
                .any(|ping| ping.tag.eq_ignore_ascii_case(ask.tag()))
    })
}

fn op_of(params: &Map<String, Value>) -> &str {
    params.get("op").and_then(Value::as_str).unwrap_or_default()
}

/// Before the board records the user's answer to a worker's question Ping: refuses it when the
/// worker's card has ended or moved on (and takes the Pings back), or when the card takes only its
/// own options. `None` for every other ask.
pub(crate) fn check_worker_question_answer(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    ask: &crate::session_needs_you::ThreadAsk,
    params: &Map<String, Value>,
) -> Option<Result<(), DomainStateError>> {
    let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
    load(&state.paths, &mut guard);
    let wait = ping_of(&guard, ask)?.clone();
    if op_of(params) == "cancel" {
        return Some(Ok(()));
    }
    let session = repository
        .get_session(&ask.thread().0, &ask.thread().1)
        .ok()
        .flatten();
    let question = session.as_ref().and_then(stored_question);
    let Some(question) = question.filter(|question| question.key == wait.prompt_key) else {
        if !wait.delivering {
            withdraw(db, &wait);
            guard.waits.remove(&thread_id(ask.thread()));
            save(&state.paths, &guard);
            crate::notification_feed::clear_coordinator_worker_ask_if_none_open(
                state,
                db,
                &wait.coordinator,
            );
        }
        return Some(Err(DomainStateError::bad_request(
            "This question was already answered or ended in the worker's chat.",
        )));
    };
    let place = wait
        .asks
        .iter()
        .find(|ping| ping.tag.eq_ignore_ascii_case(ask.tag()))
        .map(|ping| ping.question)?;
    let given = params
        .get("answer")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Some(asked) = question.questions.get(place) {
        if !given.trim().is_empty() && !takes_answer(asked, given) && op_of(params) == "reply" {
            return Some(Err(DomainStateError::bad_request(
                "This question takes one of its own answers: pick one of its buttons.",
            )));
        }
        let note = params.get("note").and_then(Value::as_str);
        if asked.allow_custom == Some(false) && note.is_some_and(|note| !note.trim().is_empty()) {
            return Some(Err(DomainStateError::bad_request(
                "This question takes only its own answers, without a note.",
            )));
        }
    }
    Some(Ok(()))
}

/// After the board recorded the user's answer to a worker's question Ping: keeps it for the card
/// (sending them once every question of the card is answered), or ends the card's Pings on a
/// Dismiss. `Some(true)` when the answer goes to the worker (the board then tells the client so
/// and no message goes to the coordinator), `Some(false)` for a Dismiss, `None` for every other
/// ask.
pub(crate) fn take_worker_question_answer(
    state: &AppState,
    db: &Connection,
    ask: &crate::session_needs_you::ThreadAsk,
    params: &Map<String, Value>,
) -> Option<bool> {
    let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
    load(&state.paths, &mut guard);
    ping_of(&guard, ask)?;
    let id = thread_id(ask.thread());
    let wait = guard.waits.get_mut(&id)?;
    if op_of(params) == "cancel" {
        if !wait.dismissed {
            wait.dismissed = true;
            withdraw(db, wait);
            crate::notification_feed::clear_coordinator_worker_ask_if_none_open(
                state,
                db,
                &wait.coordinator,
            );
            let thread_title =
                crate::domain::DomainRepository::new(db, state.metadata.server_id.as_str())
                    .get_session(&wait.thread.0, &wait.thread.1)
                    .ok()
                    .flatten()
                    .map(|session| super::session_title_of(&session))
                    .unwrap_or_else(|| wait.thread.1.clone());
            super::record_coordinator_digest(
                db,
                &wait.coordinator,
                &format!(
                    "The user dismissed {} {} in the Inbox: thread \"{thread_title}\" still waits on its question card for you.",
                    ask.item_ref(),
                    ask.tag()
                ),
            );
        }
        save(&state.paths, &guard);
        return Some(false);
    }
    // Work items that could not be read now: the board recorded the answer, and the next sweep
    // reads it and sends it.
    let Ok(items) = super::list_work_items(db, &wait.coordinator) else {
        return Some(true);
    };
    read_answers(db, wait, &items);
    let answered = wait
        .asks
        .iter()
        .find(|ping| ping.tag.eq_ignore_ascii_case(ask.tag()))
        .and_then(|ping| Some(answer_with_note(ping.answer.as_deref()?, &ping.note)))
        .unwrap_or_default();
    if !answered.is_empty() {
        super::record_forwarded_ask_echo(&wait.coordinator, ask.item_ref(), ask.tag(), &answered);
    }
    let delivery = delivery_of(wait);
    save(&state.paths, &guard);
    drop(guard);
    if let Some(delivery) = delivery {
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(deliver_worker_question_answer(state.clone(), delivery));
            }
            // No runtime here: the next sweep sends it.
            Err(_) => {
                let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(wait) = guard.waits.get_mut(&id) {
                    wait.delivering = false;
                }
            }
        }
    }
    Some(true)
}

/// Sends the user's answers to the worker's card through the chat's own answer path, only while
/// that same card still waits. Applied, the worker's chat shows where the answer came from; not
/// applied while the card still waits, the question is filed again so it stays answerable.
#[crate::one_copy]
pub(crate) async fn deliver_worker_question_answer(
    state: AppState,
    delivery: QuestionAnswerDelivery,
) {
    let checking = state.clone();
    let thread = delivery.thread.clone();
    let prompt_key = delivery.prompt_key.clone();
    let read = tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database(&checking.paths).ok()?;
        let repository = DomainRepository::new(&db, checking.metadata.server_id.as_str());
        let session = repository.get_session(&thread.0, &thread.1).ok()?;
        Some(
            session
                .and_then(|session| stored_question(&session))
                .filter(|question| question.key == prompt_key),
        )
    })
    .await
    .ok()
    .flatten();
    // The card could not be read: nothing is decided, and the next sweep sends it again.
    let Some(current) = read else {
        release_delivery(&delivery.thread);
        return;
    };
    // A note the card has no place for is not left out: the question is asked again.
    let fits = |question: &BlockingQuestion| {
        delivery.answers.iter().all(|given| {
            let asked = question.questions.get(given.question);
            given.note.is_empty() || asked.is_none_or(|asked| asked.allow_custom != Some(false))
        })
    };
    let applied = match &current {
        Some(question) if !fits(question) => false,
        Some(question) => {
            let selections: Vec<Value> = question
                .questions
                .iter()
                .enumerate()
                .map(|(place, asked)| {
                    let given = delivery.answers.iter().find(|ask| ask.question == place);
                    let answer = given.and_then(|ask| ask.answer.as_deref());
                    let note = given.map(|ask| ask.note.as_str());
                    selection_with_note(asked, answer.unwrap_or_default(), note.unwrap_or_default())
                })
                .collect();
            let mut params = json!({
                "projectId": delivery.thread.0,
                "sessionId": delivery.thread.1,
                "kind": "question",
                "selections": selections,
            });
            if let Some(id) = question.tool_use_id.as_deref() {
                params["toolUseId"] = json!(id);
            }
            let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
                &state,
                None,
                "/api/answerSessionChatPrompt".to_string(),
                uuid::Uuid::new_v4().to_string(),
                &json!({ "params": params }),
            )
            .await;
            routed.response.status().is_success()
        }
        None => false,
    };
    let finishing = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        finish_delivery(&finishing, &delivery, current, applied);
    })
    .await;
}

/// Hands a card whose answer could not be settled back to the sweep.
fn release_delivery(thread: &SessionKey) {
    let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(wait) = guard.waits.get_mut(&thread_id(thread)) {
        wait.delivering = false;
    }
}

fn finish_delivery(
    state: &AppState,
    delivery: &QuestionAnswerDelivery,
    current: Option<BlockingQuestion>,
    applied: bool,
) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        // Nothing recorded: a card that still waits is sent again by the next sweep, and one that
        // ended is cleared by it.
        release_delivery(&delivery.thread);
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let id = thread_id(&delivery.thread);
    let thread_title = repository
        .get_session(&delivery.thread.0, &delivery.thread.1)
        .ok()
        .flatten()
        .map(|session| super::session_title_of(&session))
        .unwrap_or_else(|| delivery.thread.1.clone());
    let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
    load(&state.paths, &mut guard);
    let tags: Vec<String> = guard
        .waits
        .get(&id)
        .map(|wait| {
            wait.asks
                .iter()
                .map(|ask| format!("{} {}", ask.item, ask.tag))
                .collect()
        })
        .unwrap_or_default();
    let tags = tags.join(", ");
    if applied {
        guard.waits.remove(&id);
        guard.delivered.insert(
            id,
            (delivery.prompt_key.clone(), now_ms() + DELIVERED_GRACE_MS),
        );
        save(&state.paths, &guard);
        drop(guard);
        let coordinator_title = repository
            .get_session(&delivery.coordinator.0, &delivery.coordinator.1)
            .ok()
            .flatten()
            .map(|session| super::session_title_of(&session))
            .unwrap_or_default();
        let questions = current
            .map(|question| question.questions)
            .unwrap_or_default();
        for given in &delivery.answers {
            let asked = questions
                .get(given.question)
                .map(|question| question.question.as_str())
                .unwrap_or_default();
            super::record_inbox_answer_line(
                state,
                &delivery.thread,
                &delivery.coordinator,
                &coordinator_title,
                &answer_with_note(given.answer.as_deref().unwrap_or_default(), &given.note),
                asked,
            );
        }
        super::record_coordinator_digest(
            &db,
            &delivery.coordinator,
            &format!(
                "The user answered {tags} in the Inbox, and Ghostex sent it to thread \"{thread_title}\"'s question card."
            ),
        );
        log(
            state,
            "coordinator.workerQuestionAnswered",
            false,
            json!({ "projectId": delivery.thread.0, "sessionId": delivery.thread.1 }),
        );
    } else if current.is_some() {
        // The card still waits: it is filed again at once, so the user can answer it again.
        if let Some(wait) = guard.waits.get_mut(&id) {
            wait.delivering = false;
            wait.pinged_at_ms = None;
            wait.asks.clear();
            wait.clock_from_ms = now_ms() - PING_AFTER_MS;
        }
        save(&state.paths, &guard);
        drop(guard);
        super::record_coordinator_digest(
            &db,
            &delivery.coordinator,
            &format!(
                "The user's answer to {tags} did not reach thread \"{thread_title}\"'s question card, so it is asked again in the Inbox."
            ),
        );
        log(
            state,
            "coordinator.workerQuestionAnswerUndelivered",
            true,
            json!({ "projectId": delivery.thread.0, "sessionId": delivery.thread.1 }),
        );
    } else {
        // The card ended before the answer reached it.
        guard.waits.remove(&id);
        save(&state.paths, &guard);
        drop(guard);
        super::record_coordinator_digest(
            &db,
            &delivery.coordinator,
            &format!(
                "The user answered {tags} in the Inbox after thread \"{thread_title}\"'s question had already ended, so nothing was sent to it."
            ),
        );
    }
    crate::server::republish_session_chat(state, &delivery.thread.0, &delivery.thread.1);
    crate::server::republish_session_chat(state, &delivery.coordinator.0, &delivery.coordinator.1);
}
