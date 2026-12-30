//! Taking an answer back: a page the user already answered is open again, with everything they
//! picked, wrote and added still in it, and no agent hears of it. Sending it again tells the same
//! agent what is different (answer_changes.rs).
//!
//! The answers move from the record's `answers` to its draft and are kept under `takenBack` until
//! the page is answered again. The chat's transcript still holds the first answers message, which
//! settles the page for every reader of it, so the pages taken back are listed in one file
//! ([`is_taken_back`]) that those readers ask.
//!
//! CDXC:LivePages 2026-12-26 DECISION:
//! User: "allow me to also unanswer a page which just takes it out of answered state (doesn't take
//! agent anything) then i do my edits and send it againt othat agent and it reaches him again but
//! with my edits clarified so he knows what i changed about my answer and he adjusts". Taking back
//! tells, wakes and stops nobody.
//!
//! CDXC:LivePages 2026-12-26 SEE-ALSO:
//! session_chat_open_questions/ (the ledger), packages/gx-chat-core/src/questions/resource_index.rs
//! (`taken_back_at_ms`), kit/setup.js (`takenBack`), packages/gx-chat-core/src/extras/page_menu.rs
//! (its row in every menu of a page).

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::{
    domain::{read_domain_rpc_params, DomainStateError},
    protocol::rpc_success,
    server::{domain_error_response, routed_json, AppState, RoutedResponse},
};

use super::{
    answer_changes::{changes, Changes},
    delivery::{self, Delivery},
    questions::{answered_in, stored_page_questions, PageQuestion},
    retire,
    store::{read_record, update_answers_record},
};

pub(crate) const TAKE_BACK_ENDPOINT: &str = "/api/takeBackVisualPageAnswers";
/// On the page's record while its answers are taken back:
/// `{answers, answeredAt, atMs, reached, unsent?, sentCards?, retiredAt?, from?}`.
pub(super) const RECORD_KEY: &str = "takenBack";
/// The answers a page sent before the ones it holds, oldest first.
const EARLIER_KEY: &str = "earlierAnswers";
/// The message of answers that never reached the agent, in [`RECORD_KEY`].
const UNSENT_KEY: &str = "unsent";
const EARLIER_MAX: usize = 20;
/// What the reader had changed when they pressed Undo, for the next time they take the page back.
const UNDONE_KEY: &str = "takenBackDraft";
const LIST_FILE: &str = "taken-back-pages.json";

fn conflict(message: &str) -> DomainStateError {
    DomainStateError {
        code: "conflict",
        message: message.to_string(),
    }
}

// The list of pages that are taken back.

type Lists = HashMap<PathBuf, Arc<HashSet<String>>>;

fn lists() -> &'static Mutex<Lists> {
    static LISTS: OnceLock<Mutex<Lists>> = OnceLock::new();
    LISTS.get_or_init(Default::default)
}

fn list_in<'a>(lists: &'a mut Lists, root: &Path) -> &'a mut Arc<HashSet<String>> {
    lists.entry(root.to_path_buf()).or_insert_with(|| {
        Arc::new(
            std::fs::read(root.join(LIST_FILE))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
                .into_iter()
                .flatten()
                .collect(),
        )
    })
}

/// Keeps the list true to a record that was just written (store.rs).
pub(super) fn note_written(root: &Path, id: &str, record: &Value) {
    let taken = record.get(RECORD_KEY).is_some_and(Value::is_object);
    let mut lists = lists()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = list_in(&mut lists, root);
    if list.contains(id) == taken {
        return;
    }
    let mut next = HashSet::clone(list);
    if taken {
        next.insert(id.to_string());
    } else {
        next.remove(id);
    }
    // A page whose files are gone is not taken back any more.
    next.retain(|known| known == id || super::store::page_exists(root, known));
    let mut ids: Vec<&String> = next.iter().collect();
    ids.sort();
    let temporary = root.join(format!("{LIST_FILE}.tmp"));
    let _ = serde_json::to_vec(&ids)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(&temporary, bytes))
        .and_then(|()| std::fs::rename(&temporary, root.join(LIST_FILE)));
    *list = Arc::new(next);
}

/// The pages whose answers are taken back and not sent again yet.
pub(crate) fn taken_back_pages(root: &Path) -> Arc<HashSet<String>> {
    let mut lists = lists()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    list_in(&mut lists, root).clone()
}

pub(crate) fn is_taken_back(root: &Path, id: &str) -> bool {
    taken_back_pages(root).contains(&id.to_ascii_lowercase())
}

/// When the page's answers were taken back (epoch ms), while they are.
pub(super) fn taken_back_at(record: &Value) -> Option<i64> {
    record.get(RECORD_KEY)?.get("atMs")?.as_i64()
}

/// Where the reader's answer is, for the page's own menu: `sent` when it can be taken back,
/// `takenBack` while it is, else `None`.
pub(super) fn answer_state(record: &Value, asks: bool) -> Option<&'static str> {
    if !answered_in(record) {
        return taken_back_at(record).map(|_| "takenBack");
    }
    refusal(record, asks).is_none().then_some("sent")
}

/// What a taken-back page is told: the answers its agent has, when it has any.
pub(super) fn page_state(record: &Value) -> Option<Value> {
    let kept = record.get(RECORD_KEY).filter(|kept| kept.is_object())?;
    let known = known_answer(record);
    let shown = known.unwrap_or(kept);
    Some(json!({
        "answers": shown["answers"],
        "answeredAt": shown["answeredAt"],
        "atMs": kept["atMs"],
        "reached": known.is_some(),
        "moved": shown["from"].is_string(),
    }))
}

/// Whether the page is open for a change to an answer its agent has. One card can't go on its own
/// then: the agent gets one message that says what is different on the whole page.
pub(super) fn changes_an_answer(record: &Value) -> bool {
    record[RECORD_KEY].is_object() && known_answer(record).is_some()
}

/// The last answer of a taken-back page that its agent has: the one taken back now or, when that one
/// never went out, the last before it that did.
fn known_answer(record: &Value) -> Option<&Value> {
    let kept = &record[RECORD_KEY];
    if kept["reached"] != json!(false) {
        return Some(kept);
    }
    last_that_reached(record)
}

fn last_that_reached(record: &Value) -> Option<&Value> {
    (record.get(EARLIER_KEY)?.as_array()?.iter()).rfind(|sent| sent["reached"] != json!(false))
}

/// `POST /api/takeBackVisualPageAnswers` `{pageId, undo?}`: opens an answered page again, or with
/// `undo` puts its answers back as sent. The user's own callers only (security_gates.rs).
pub(crate) async fn handle_http(
    state: &Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let given = super::user_actions::page_id_from_rpc(body).and_then(|id| {
        let undo = read_domain_rpc_params(body)?
            .get("undo")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok((id, undo))
    });
    let (id, undo) = match given {
        Ok(given) => given,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let worker = state.clone();
    let done = tokio::task::spawn_blocking(move || {
        if undo {
            put_back(&worker, &id)
        } else {
            take_back(&worker, &id)
        }
    })
    .await
    .unwrap_or_else(|_| {
        Err(DomainStateError {
            code: "internalError",
            message: "The answer could not be changed.".to_string(),
        })
    });
    match done {
        Ok(payload) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, payload),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// Why this record's answers can't be taken back, or `None`.
fn refusal(record: &Value, asks: bool) -> Option<&'static str> {
    if !answered_in(record) {
        return Some("This page isn't answered.");
    }
    if record["replacedBy"]["id"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
    {
        return Some("A newer version replaced this page. Change your answer there.");
    }
    if record["withdrawn"].is_object() {
        return Some("This page was withdrawn.");
    }
    // A page that was only marked as read has no answer: Mark as unread brings it back.
    if !asks && super::answers::is_seen_only_answers(&record["answers"]) {
        return Some("This page has no answer to take back.");
    }
    None
}

fn take_back(state: &AppState, id: &str) -> Result<Value, DomainStateError> {
    let root = &state.paths.root_dir;
    let Some(existing) = read_record(root, id) else {
        return Err(DomainStateError {
            code: "notFound",
            message: "No such page.".to_string(),
        });
    };
    // Pressed twice, or on two devices.
    if let Some(at) = taken_back_at(&existing).filter(|_| !answered_in(&existing)) {
        return Ok(json!({"pageId": id, "takenBack": true, "atMs": at}));
    }
    let asks = stored_page_questions(root, id).is_some_and(|questions| !questions.is_empty());
    if let Some(why) = refusal(&existing, asks) {
        return Err(conflict(why));
    }
    // An answer that still waits for its turn in the chat's queue never went out.
    let queued = waiting_in_queue(state, id, &existing);
    let now = chrono::Utc::now().timestamp_millis();
    let mut on_its_way = false;
    let mut failed_job = None;
    let taken = update_answers_record(root, id, |record| {
        if refusal(record, asks).is_some() {
            return None;
        }
        let job =
            serde_json::from_value::<Delivery>(record["answerDeliveries"][delivery::OWNER].clone())
                .ok();
        // Typing it into the chat may have begun: it can't be stopped any more.
        if delivery::is_sending(record) {
            on_its_way = true;
            return None;
        }
        let failure = job.as_ref().and_then(|job| job.failure.as_deref());
        // The message the agent did not get, which Undo sends after all.
        let unsent = match failure {
            Some(reason) if !delivery::may_have_arrived(reason) => {
                job.as_ref().map(|job| job.message.clone())
            }
            Some(_) => None,
            None => queued.as_ref().map(|(_, _, prompt)| prompt.text.clone()),
        };
        let reached = unsent.is_none();
        failed_job = job;
        let answers = record["answers"].take();
        let mut kept = json!({
            "answers": answers,
            "answeredAt": record["answeredAt"].take(),
            "atMs": now,
            "reached": reached,
        });
        if let Some(message) = unsent {
            kept[UNSENT_KEY] = json!(message);
        }
        let fields = record.as_object_mut()?;
        for key in ["answers", "answeredAt", "queuedAt", "deliveryError"] {
            fields.remove(key);
        }
        if let Some(at) = fields.remove("retiredAt") {
            kept["retiredAt"] = at;
        }
        // Cards sent on their own stay sent while the rest of the page never went out.
        if reached {
            if let Some(cards) = fields.remove(super::cards::RECORD_KEY) {
                kept[super::cards::RECORD_KEY] = cards;
            }
        }
        if let Some(jobs) = fields
            .get_mut("answerDeliveries")
            .and_then(Value::as_object_mut)
        {
            jobs.remove(delivery::OWNER);
        }
        // What the reader had already changed before an Undo is still theirs.
        let undone = fields
            .remove(UNDONE_KEY)
            .filter(|undone| undone["answeredAt"] == kept["answeredAt"])
            .map(|undone| undone["draft"].clone());
        let draft = undone.unwrap_or_else(|| draft_of(&answers, fields.get("answeredThumbs")));
        fields.insert("draft".to_string(), draft);
        fields.insert("draftEditedAt".to_string(), json!(now));
        fields.insert("thumbnailOutdated".to_string(), json!(true));
        fields.insert(RECORD_KEY.to_string(), kept);
        Some(record.clone())
    });
    let Some(record) = taken else {
        return Err(conflict(if on_its_way {
            "Your answer is still on its way to the agent. Try again in a moment."
        } else {
            "This page's answer could not be taken back."
        }));
    };
    if failed_job.is_some() {
        delivery::clear_notice(state, id, delivery::OWNER, failed_job);
    }
    if let Some((project_id, session_id, prompt)) =
        queued.filter(|_| record[RECORD_KEY][UNSENT_KEY].is_string())
    {
        if crate::session_chat_queue::drop_queued_prompt(
            &state.paths,
            &project_id,
            &session_id,
            &prompt.id,
        ) {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state,
                &project_id,
                &session_id,
            );
        } else {
            // Its turn came in the meantime, so the agent has it.
            update_answers_record(root, id, |record| {
                let kept = record.get_mut(RECORD_KEY)?.as_object_mut()?;
                kept.remove(UNSENT_KEY);
                kept.insert("reached".to_string(), json!(true));
                Some(())
            });
        }
    }
    let since = record[RECORD_KEY]["answeredAt"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    show(state, id, &record, Some(&since));
    Ok(json!({"pageId": id, "takenBack": true, "atMs": now}))
}

/// The draft that shows `answers` again, each of them the reader's own.
fn draft_of(answers: &Value, thumbs: Option<&Value>) -> Value {
    let mut draft = json!({"kit": answers});
    if let Some(answers) = answers.as_object() {
        let touched: Vec<&String> = answers
            .iter()
            .filter(|(_, value)| {
                value.as_str() != Some(ghostex_gx_visual::questions::SKIPPED) && !value.is_null()
            })
            .map(|(key, _)| key)
            .collect();
        draft["touched"] = json!(touched);
    }
    if let Some(thumbs) = thumbs.filter(|thumbs| thumbs.is_object()) {
        draft["thumbs"] = thumbs.clone();
    }
    draft
}

/// Undo: the page is answered again, as it was, and nobody is told. An answer that was still on its
/// way when it was taken back goes on its way again.
fn put_back(state: &Arc<AppState>, id: &str) -> Result<Value, DomainStateError> {
    let root = &state.paths.root_dir;
    let put = update_answers_record(root, id, |record| {
        if answered_in(record) || record[RECORD_KEY]["from"].is_string() {
            return None;
        }
        let kept = record.get(RECORD_KEY)?.clone();
        let draft = record["draft"].take();
        settle_as_before(record)?;
        if draft.is_object() {
            record[UNDONE_KEY] = json!({"answeredAt": kept["answeredAt"], "draft": draft});
        }
        if let Some(message) = kept[UNSENT_KEY].as_str() {
            let mut job = Delivery::new(message.to_string(), true);
            job.request = format!("-again-{}", kept["atMs"]);
            record["answerDeliveries"][delivery::OWNER] = json!(job);
        }
        Some(record.clone())
    });
    let Some(record) = put else {
        return Err(conflict("This page's answer was already sent again."));
    };
    settled_again(state, id, &record);
    if delivery::is_sending(&record) {
        delivery::start(state.clone(), id.to_string(), delivery::OWNER.to_string());
    }
    Ok(json!({"pageId": id, "takenBack": false}))
}

/// The page counts as answered again, with what it was answered with.
pub(super) fn settled_again(state: &AppState, id: &str, record: &Value) {
    if record["retiredAt"].is_string() {
        retire::retire(state, &[id.to_string()]);
    }
    super::answers::note_answered(record, id, false);
    show(state, id, record, None);
}

/// Puts the taken-back answers on the record as if they had never been taken back.
fn settle_as_before(record: &mut Value) -> Option<()> {
    let fields = record.as_object_mut()?;
    let mut kept = fields.remove(RECORD_KEY)?;
    for key in [
        "answers",
        "answeredAt",
        super::cards::RECORD_KEY,
        "retiredAt",
    ] {
        let value = kept[key].take();
        if !value.is_null() {
            fields.insert(key.to_string(), value);
        }
    }
    fields.remove("draft");
    fields.remove("draftEditedAt");
    Some(())
}

/// Brings every chat that shows the page up to date. `reopened_since` is when the answer that was
/// taken back was sent: what it settled is open again.
fn show(state: &AppState, id: &str, record: &Value, reopened_since: Option<&str>) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let mut chats = super::user_actions::chats_for_page(&db, id, record);
    if let Some((Some(project), Some(session))) = super::store::reply_session_ref(record)
        .map(crate::agent_hooks::probing::parse_global_session_ref)
    {
        if !chats.contains(&(project.clone(), session.clone())) {
            chats.push((project, session));
        }
    }
    if let Some(since) = reopened_since {
        crate::session_chat_resources::forget_page_answered_immediately(id);
        retire::forget_retired(id);
        let tags = super::questions::stored_page_tags(&state.paths.root_dir, id);
        let mut coordinators: Vec<(String, String)> = Vec::new();
        for (project_id, session_id) in &chats {
            let ids = [id.to_string()];
            crate::session_chat_open_questions::take_back_answers_sent(
                state, project_id, session_id, &ids,
            );
            let _ = retire::unnote_retired_in_session(&db, project_id, session_id, id);
            let _ = crate::session_chat_open_questions::unset_removed(
                state, project_id, session_id, id,
            );
            crate::session_chat_resources::reopen_answered_page(&db, project_id, session_id, id);
            let own = (project_id.clone(), session_id.clone());
            let lead = crate::coordinators::read_thread(&db, project_id, session_id)
                .ok()
                .flatten()
                .map(|thread| thread.coordinator_key());
            for key in std::iter::once(own).chain(lead) {
                if !coordinators.contains(&key) {
                    coordinators.push(key);
                }
            }
        }
        let mut reopened = false;
        for key in &coordinators {
            reopened |=
                crate::coordinators::reopen_page_asks(&db, key, &tags, since).unwrap_or(false);
        }
        if reopened {
            let repository =
                crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
            for (project_id, session_id) in
                crate::coordinators::refresh_coordinator_panels(&db, &repository)
            {
                crate::server::republish_session_chat(state, &project_id, &session_id);
            }
        }
    }
    for (project_id, session_id) in &chats {
        crate::session_chat_open_questions::refresh(state, project_id, session_id, None);
    }
    super::user_actions::bump_and_emit_chats(state, &chats);
}

/// The page's answers in the queue of the chat they go to (the setting that waits until the agent
/// is idle), with that chat.
fn waiting_in_queue(
    state: &AppState,
    id: &str,
    record: &Value,
) -> Option<(
    String,
    String,
    crate::session_chat_queue::SessionChatQueuedPrompt,
)> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    for reference in [
        super::store::reply_session_ref(record),
        record["sessionRef"].as_str(),
    ]
    .into_iter()
    .flatten()
    {
        let (Some(project), Some(session)) =
            crate::agent_hooks::probing::parse_global_session_ref(reference)
        else {
            continue;
        };
        let waiting = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db, &project, &session,
        );
        for prompt in waiting.queue {
            let mine =
                ghostex_gx_chat_core::transcript::page_answers::answers_page_ids(&prompt.text)
                    .iter()
                    .any(|page| page.eq_ignore_ascii_case(id));
            if mine && prompt.state == "queued" {
                return Some((project, session, prompt));
            }
        }
    }
    None
}

/// What sending a taken-back page again comes to.
pub(super) enum Again {
    /// The page was not taken back, or the agent never got its first answers: a first answer.
    First,
    /// Nothing is different: the page is answered as it was, and the agent hears nothing.
    Unchanged,
    /// What to add to the answers message, and what was sent before.
    Changed(Change),
}

/// What an answer that replaces an earlier one brings along.
pub(super) struct Change {
    note: String,
    sent_at: String,
    /// The cards sent on their own whose answer is still the same.
    cards: serde_json::Map<String, Value>,
}

impl Change {
    /// `message` as a second answer: the time of the one it replaces on its envelope, for the
    /// chat's card, and the note after it.
    ///
    /// CDXC:LivePages 2026-12-26 WHY:
    /// The note travels as a `<ghostex-system>` block because every app since 11.2.1 leaves those
    /// out of the user's own bubble; in any other wrapping a phone that has not updated would show
    /// it as words the user typed.
    pub(super) fn finish(&self, message: String) -> String {
        let mut message = message;
        if let Some(end) = message.find('>') {
            message.insert_str(end, &format!(" replaces=\"{}\"", self.sent_at));
        }
        let note = self.note.replace('<', "\u{2039}");
        format!("{message}\n\n<ghostex-system>\n{note}\n</ghostex-system>")
    }

    pub(super) fn keep_cards(self, record: &mut Value) {
        if !self.cards.is_empty() {
            record[super::cards::RECORD_KEY] = Value::Object(self.cards);
        }
    }
}

/// What tells this answer's send apart from the page's earlier ones, whose request a chat takes
/// only once: empty for the first.
pub(super) fn request_of(record: &Value) -> String {
    match record[EARLIER_KEY].as_array().map_or(0, Vec::len) {
        0 => String::new(),
        _ => format!("-{}", chrono::Utc::now().timestamp_millis()),
    }
}

/// The answers an answered page's agent had before the ones it has now, if it had any.
pub(super) fn replaced_answers(record: &Value) -> Option<&Value> {
    last_that_reached(record).map(|sent| &sent["answers"])
}

/// Settles `record`'s taken-back state for `answers`, which are about to be stored on it.
pub(super) fn send_again(record: &mut Value, answers: &Value, questions: &[PageQuestion]) -> Again {
    let Some(kept) = record
        .get(RECORD_KEY)
        .filter(|kept| kept.is_object())
        .cloned()
    else {
        return Again::First;
    };
    let reached = kept["reached"] != json!(false);
    let change = known_answer(record).map(|known| {
        let changes = changes(&known["answers"], answers, questions);
        (known.clone(), changes)
    });
    if let Some((known, changes)) = &change {
        if !known["from"].is_string() && changes.lines.is_empty() {
            if !reached {
                record[RECORD_KEY]["answers"] = known["answers"].clone();
                record[RECORD_KEY]["answeredAt"] = known["answeredAt"].clone();
            }
            settle_as_before(record);
            return Again::Unchanged;
        }
    }
    let Some(fields) = record.as_object_mut() else {
        return Again::First;
    };
    fields.remove(RECORD_KEY);
    fields.remove(UNDONE_KEY);
    // A card that shows how its own work goes keeps doing so while its answer is the same.
    let sent_cards = match (reached, &change) {
        (true, _) => kept[super::cards::RECORD_KEY].clone(),
        (false, Some(_)) => fields.remove(super::cards::RECORD_KEY).unwrap_or_default(),
        (false, None) => Value::Null,
    };
    let cards: serde_json::Map<String, Value> = sent_cards
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| super::cards::same_answers_of(key, &kept["answers"], answers))
        .map(|(key, card)| (key.clone(), card.clone()))
        .collect();
    let earlier = fields.entry(EARLIER_KEY).or_insert_with(|| json!([]));
    if let Some(earlier) = earlier.as_array_mut() {
        earlier.push(json!({
            "answers": kept["answers"],
            "answeredAt": kept["answeredAt"],
            "from": kept["from"],
            "reached": reached,
        }));
        let extra = earlier.len().saturating_sub(EARLIER_MAX);
        earlier.drain(..extra);
    }
    let Some((known, changes)) = change else {
        return Again::First;
    };
    let sent_at = known["answeredAt"].as_str().unwrap_or_default().to_string();
    Again::Changed(Change {
        note: note_for(&sent_at, &changes, known["from"].is_string()),
        sent_at,
        cards,
    })
}

/// What the agent is told under a second answer.
fn note_for(sent_at: &str, changes: &Changes, newer_version: bool) -> String {
    let when = chrono::DateTime::parse_from_rfc3339(sent_at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%-d %b %Y, %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| "before".to_string());
    let page = if newer_version {
        "an earlier version of this page"
    } else {
        "this page"
    };
    let mut note = format!(
        "The user changed an answer they had already sent. These answers replace the ones they sent from {page} on {when}.\n"
    );
    if changes.lines.is_empty() {
        note.push_str("Nothing in the answers themselves is different.\n");
    } else {
        note.push_str("Changed:\n");
        for line in &changes.lines {
            note.push_str("- ");
            // A blank line would end the note for its readers.
            note.push_str(
                &line
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join(" / "),
            );
            note.push('\n');
        }
    }
    if !changes.unchanged.is_empty() {
        note.push_str("Unchanged (don't do these again):\n");
        for name in &changes.unchanged {
            note.push_str(&format!("- {name}\n"));
        }
    }
    note.push_str(
        "Adjust what you already did to match. If something can't be undone any more (for example it is already merged), say so.",
    );
    note
}

/// `from`'s taken-back answers go along to the page that replaces it, so its answer still says
/// what it replaces.
pub(super) fn carry(root: &Path, from: &str, to: &str) {
    let Some(record) = read_record(root, from).filter(|record| record[RECORD_KEY].is_object())
    else {
        return;
    };
    let Some(mut kept) = known_answer(&record).cloned() else {
        return;
    };
    if let Some(fields) = kept.as_object_mut() {
        fields.insert("atMs".to_string(), record[RECORD_KEY]["atMs"].clone());
        fields.remove(super::cards::RECORD_KEY);
        fields.remove("retiredAt");
        fields.insert("from".to_string(), json!(from));
    }
    let _ = super::store::update_record(root, to, |record| {
        if answered_in(record) || record.get(RECORD_KEY).is_some() {
            return None;
        }
        record[RECORD_KEY] = kept;
        Some(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken_back(answers: Value, reached: bool, earlier: Value) -> Value {
        json!({
            RECORD_KEY: {"answers": answers, "answeredAt": "2026-12-26T07:00:00Z", "atMs": 1, "reached": reached},
            EARLIER_KEY: earlier,
        })
    }

    /// The agent has the first answer, never got the second, and the user sends a third: it hears
    /// what is different from the one it has.
    #[test]
    fn an_answer_that_never_arrived_is_not_what_the_agent_is_told_it_had() {
        let first = json!([{"answers": {"Merge it?": "Merge"}, "answeredAt": "2026-12-26T06:00:00Z", "reached": true}]);
        let mut record = taken_back(json!({"Merge it?": "Not yet"}), false, first.clone());
        let Again::Changed(change) = send_again(&mut record, &json!({"Merge it?": "Later"}), &[])
        else {
            panic!("a changed answer");
        };
        let message =
            change.finish("<ghostex-page-answers page=\"p\">\n{}\n</ghostex-page-answers>".into());
        assert!(
            message.contains("replaces=\"2026-12-26T06:00:00Z\""),
            "{message}"
        );
        assert!(message.contains("was “Merge”, now “Later”"), "{message}");

        let mut record = taken_back(json!({"Merge it?": "Not yet"}), false, first);
        assert!(matches!(
            send_again(&mut record, &json!({"Merge it?": "Merge"}), &[]),
            Again::Unchanged
        ));
        assert_eq!(record["answers"], json!({"Merge it?": "Merge"}));
        assert!(record.get(RECORD_KEY).is_none());
    }

    /// An answer the agent never got is not lost as "nothing changed" when it is sent again.
    #[test]
    fn an_answer_that_never_arrived_is_sent_again_as_it_was() {
        let answers = json!({"Merge it?": "Merge"});
        let mut record = taken_back(answers.clone(), false, json!([]));
        assert!(matches!(
            send_again(&mut record, &answers, &[]),
            Again::First
        ));
    }
}
