//! Sends an "Ask for a change" to the agent once the page has its reply: a job among the page's
//! answer deliveries (delivery.rs), so it is retried, survives a restart and never goes out twice.
//! When it can't be sent the page waits on the user again with their words kept on it.
//!
//! CDXC:LivePages 2026-12-24 DECISION:
//! User: "I wanted to optimistically update and just close the live page instantly. Please, I don't want to have to wait for it to actually send the message and take its time. No, it has to literally instantly close as soon as I click Send to Agent or I do Command-Enter on the "Ask for a change" box, then it should update right away." The page closes on the press; the app that shows it posts the request (or the page does, where nothing can close it), gxserver answers once it is saved, and this job does the slow part.

use std::{path::Path, sync::Arc};

use serde_json::{json, Value};

use super::{
    delivery::{self, Delivery},
    store::{is_page_id, read_record, update_record},
    user_actions::{bump_and_emit_chats, chats_for_page, deliver_change_once, resolve_page_target},
};
use crate::server::AppState;

const JOB_PREFIX: &str = "change-";
/// The change requests a page remembers by the id its sender gave them, so one that is posted again
/// (a lost reply, a second press) is not sent again.
const REMEMBERED_IDS: usize = 12;
const CHANGE_ID_MAX_CHARS: usize = 64;
/// How many replacements the words of a request are followed through.
const MAX_REPLACEMENTS: usize = 20;

/// Whether an answer job carries a change request.
pub(super) fn is_change_job(key: &str) -> bool {
    key.starts_with(JOB_PREFIX)
}

fn job_key(requested_at_ms: i64) -> String {
    format!("{JOB_PREFIX}{requested_at_ms}")
}

fn requested_at(key: &str) -> i64 {
    key.strip_prefix(JOB_PREFIX)
        .and_then(|ms| ms.parse().ok())
        .unwrap_or(0)
}

/// The id a sender gave its request, when it is one gxserver can keep.
pub(super) fn change_id(given: Option<&Value>) -> Option<String> {
    given
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.chars().count() <= CHANGE_ID_MAX_CHARS)
        .map(str::to_string)
}

/// Whether this page already took the request with this id.
pub(super) fn already_taken(record: &Value, id: Option<&str>) -> bool {
    let (Some(id), Some(taken)) = (id, record["changeIds"].as_array()) else {
        return false;
    };
    taken.iter().any(|known| known.as_str() == Some(id))
}

/// Puts the request's job on the page's record, in the write that saves the request itself.
pub(super) fn add_job(
    record: &mut Value,
    requested_at_ms: i64,
    id: Option<&str>,
    note: &str,
    message: String,
) {
    let mut job = Delivery::new(message, true);
    job.change_note = Some(note.to_string());
    record["answerDeliveries"][job_key(requested_at_ms)] = json!(job);
    if let Some(id) = id {
        let mut taken = record["changeIds"].as_array().cloned().unwrap_or_default();
        taken.push(json!(id));
        let from = taken.len().saturating_sub(REMEMBERED_IDS);
        record["changeIds"] = json!(taken[from..]);
    }
    if let Some(fields) = record.as_object_mut() {
        fields.remove("changeUnsent");
    }
}

pub(super) fn start(state: Arc<AppState>, id: &str, requested_at_ms: i64) {
    delivery::start(state, id.to_string(), job_key(requested_at_ms));
}

/// Whether the request made at `requested_at_ms` is still on its way to the agent.
pub(super) fn is_on_its_way(record: &Value, requested_at_ms: i64) -> bool {
    let job = &record["answerDeliveries"][job_key(requested_at_ms)];
    !job.is_null() && job["failure"].is_null()
}

/// Whether the page still takes a change: answered, replaced and withdrawn pages don't.
pub(super) fn still_wanted(record: &Value) -> bool {
    !super::questions::answered_in(record)
        && record.get("retiredAt").is_none()
        && replaced_by(record).is_none()
}

fn replaced_by(record: &Value) -> Option<&str> {
    record["replacedBy"]["id"]
        .as_str()
        .filter(|id| is_page_id(id))
}

/// Forgets a job whose page moved on before it went out.
pub(super) fn drop_job(state: &AppState, id: &str, key: &str) {
    let _ = update_record(&state.paths.root_dir, id, |record| {
        record["answerDeliveries"]
            .as_object_mut()?
            .remove(key)
            .map(|_| ())
    });
}

pub(super) async fn attempt(
    state: &Arc<AppState>,
    id: &str,
    key: &str,
    record: &Value,
    job: Delivery,
) -> Result<(), String> {
    let (worker, page) = (state.clone(), record.clone());
    let target = tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database(&worker.paths).ok()?;
        resolve_page_target(&db, worker.metadata.server_id.as_str(), &page)
            .filter(|target| target.can_ask_for_changes)
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| "The original chat is closed.".to_string())?;
    let title = record["title"].as_str().unwrap_or("Live page");
    deliver_change_once(state, id, title, &target, &job.message, requested_at(key)).await
}

/// The agent has the request: the page's card stops saying it waits for a computer or a wake.
pub(super) fn note_sent(state: &AppState, id: &str, key: &str) {
    let ms = requested_at(key);
    let record = update_record(&state.paths.root_dir, id, |record| {
        let request = record.get_mut("changeRequest")?.as_object_mut()?;
        if request.get("requestedAtMs").and_then(Value::as_i64) != Some(ms) {
            return None;
        }
        request.insert("targetState".to_string(), json!("sent"));
        Some(record.clone())
    });
    emit(state, id, record);
}

/// The request could not be sent: the page waits on the user again, with their words.
pub(super) fn put_back(state: &AppState, id: &str, key: &str, note: Option<&str>, reason: &str) {
    let ms = requested_at(key);
    let record = update_record(&state.paths.root_dir, id, |record| {
        if record["changeRequest"]["requestedAtMs"].as_i64() == Some(ms) {
            record.as_object_mut()?.remove("changeRequest");
        }
        if let Some(note) = note {
            record["changeUnsent"] = unsent(note, reason);
        }
        Some(record.clone())
    });
    if let (Some(record), Ok(db)) = (
        &record,
        crate::storage::open_gxserver_database(&state.paths),
    ) {
        let title = record["title"].as_str().unwrap_or("Live page");
        for chat in chats_for_page(&db, id, record) {
            crate::coordinators::drop_page_update(&db, &chat, title);
        }
    }
    emit(state, id, record);
}

fn unsent(note: &str, reason: &str) -> Value {
    json!({"note": note, "reason": reason, "at": chrono::Utc::now().timestamp_millis()})
}

fn emit(state: &AppState, id: &str, record: Option<Value>) {
    if let (Some(record), Ok(db)) = (record, crate::storage::open_gxserver_database(&state.paths)) {
        bump_and_emit_chats(state, &chats_for_page(&db, id, &record));
    }
}

/// The page the reader finds next: the one asked about, or its newest replacement.
fn newest(gxserver_state_dir: &Path, id: &str) -> Option<(String, Value)> {
    let mut page = id.to_string();
    for _ in 0..MAX_REPLACEMENTS {
        let record = read_record(gxserver_state_dir, &page)?;
        match replaced_by(&record).map(str::to_string) {
            Some(next) => page = next,
            None => return Some((page, record)),
        }
    }
    None
}

/// Keeps the words of a request gxserver refused, on the page the reader finds next. An answered
/// page has no box for them; the app that sent them shows them.
pub(super) fn keep_refused(gxserver_state_dir: &Path, id: &str, note: &str, reason: &str) {
    let Some((page, _)) = newest(gxserver_state_dir, id) else {
        return;
    };
    update_record(gxserver_state_dir, &page, |record| {
        if !still_wanted(record) {
            return None;
        }
        record["changeUnsent"] = unsent(note, reason);
        Some(())
    });
}

/// Whether the page the reader finds next has these words in its box.
pub(super) fn has_unsent(gxserver_state_dir: &Path, id: &str, note: &str) -> bool {
    newest(gxserver_state_dir, id).is_some_and(|(_, record)| {
        unsent_words(&record).is_some_and(|words| {
            words["note"]
                .as_str()
                .is_some_and(|kept| !kept.is_empty() && note.starts_with(kept))
        })
    })
}

/// Moves words that were never sent onto the page that replaces the one they were written on.
pub(super) fn carry_unsent(gxserver_state_dir: &Path, words: Value, new: &str) {
    update_record(gxserver_state_dir, new, |record| {
        if record.get("changeUnsent").is_some() {
            return None;
        }
        record["changeUnsent"] = words;
        Some(())
    });
}

/// The words of a request that was not sent, for the page's own box.
pub(super) fn unsent_words(record: &Value) -> Option<Value> {
    record
        .get("changeUnsent")
        .filter(|words| words["note"].as_str().is_some_and(|note| !note.is_empty()))
        .cloned()
}

/// The reader sent, answered or let go of what was not sent: its words and its notice go.
pub(super) fn forget_unsent(state: &AppState, id: &str) {
    let dropped = update_record(&state.paths.root_dir, id, |record| {
        let had = record.as_object_mut()?.remove("changeUnsent").is_some();
        let mut failed = Vec::new();
        if let Some(jobs) = record["answerDeliveries"].as_object_mut() {
            jobs.retain(|key, job| {
                let gone = is_change_job(key) && !job["failure"].is_null();
                if gone {
                    failed.push((key.clone(), job.clone()));
                }
                !gone
            });
        }
        (had || !failed.is_empty()).then_some(failed)
    });
    for (key, job) in dropped.unwrap_or_default() {
        delivery::clear_notice(state, id, &key, serde_json::from_value(job).ok());
    }
}

/// `POST /visual/<id>/request-changes` `{"discard": true}`: Cancel on a request that was not sent.
pub(super) async fn discard(state: &Arc<AppState>, id: String) {
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || forget_unsent(&state, &id)).await;
}
