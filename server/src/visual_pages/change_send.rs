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
    user_actions::{
        bump_and_emit_chats, chats_for_page, deliver_change_once, resolve_page_target,
        CHANGE_NOTE_MAX_CHARS,
    },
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

/// Puts the request's job on the page's record, in the write that saves the request itself. A request
/// without an id gets its time as one, so that the page remembers it was asked for changes.
/// Returns any unsent change-request words replaced by this send so their notices can be cleared
/// after the write succeeds.
pub(super) fn add_job(
    record: &mut Value,
    requested_at_ms: i64,
    id: Option<&str>,
    note: &str,
    message: String,
) -> Option<Value> {
    let mut job = Delivery::new(message, true);
    job.change_note = Some(note.to_string());
    let id = id.map_or_else(|| requested_at_ms.to_string(), str::to_string);
    let mut taken = record["changeIds"].as_array().cloned().unwrap_or_default();
    taken.push(json!(id));
    let from = taken.len().saturating_sub(REMEMBERED_IDS);
    record["changeIds"] = json!(taken[from..]);
    job.change_id = Some(id);
    record["answerDeliveries"][job_key(requested_at_ms)] = json!(job);
    record
        .as_object_mut()
        .and_then(|fields| fields.remove("changeUnsent"))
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

/// Why a request whose page takes no more changes was not sent, for the words it leaves behind;
/// `None` when the page was answered, which settles it.
pub(super) fn overtaken(record: &Value) -> Option<&'static str> {
    if super::questions::answered_in(record) {
        None
    } else if replaced_by(record).is_some() {
        Some("A newer version of the page came first.")
    } else {
        Some("The agent took the page back first.")
    }
}

/// Forgets the job of a page that was answered before it went out.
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
    let ms = requested_at(key);
    deliver_change_once(state, id, title, &target, &job.message, ms).await?;
    // The thread may be gone since the request was made, and its coordinator got it instead: the
    // page waits for the one that has it.
    if record["changeRequest"]["targetRef"] != json!(target.target_ref()) {
        let (dir, id) = (state.paths.root_dir.clone(), id.to_string());
        let _ = tokio::task::spawn_blocking(move || {
            update_record(&dir, &id, |record| {
                let request = record.get_mut("changeRequest")?;
                if request["requestedAtMs"].as_i64() != Some(ms) {
                    return None;
                }
                request["targetRef"] = json!(target.target_ref());
                request["targetTitle"] = json!(target.title);
                Some(())
            })
        })
        .await;
    }
    Ok(())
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

/// The request could not be sent: the page the reader finds next waits on them with their words,
/// and takes the same request again. Safe to run twice, as after a stop halfway.
pub(super) fn put_back(state: &AppState, id: &str, key: &str, job: &Delivery, reason: &str) {
    let ms = requested_at(key);
    let dir = &state.paths.root_dir;
    let record = update_record(dir, id, |record| {
        if record["changeRequest"]["requestedAtMs"].as_i64() == Some(ms) {
            record.as_object_mut()?.remove("changeRequest");
        }
        let taken = record.get_mut("changeIds").and_then(Value::as_array_mut);
        if let (Some(id), Some(taken)) = (&job.change_id, taken) {
            taken.retain(|known| known.as_str() != Some(id));
        }
        Some(record.clone())
    });
    super::user_actions::forget_active_change_request(dir, id, Some(ms));
    if let Some((page, words)) = job
        .change_note
        .as_deref()
        .zip(newest(dir, id))
        .map(|(note, (page, _))| (page, unsent(note, reason)))
    {
        let kept = add_unsent(dir, &page, id, words);
        if page != id {
            emit(state, &page, kept);
        }
    }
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
pub(super) fn newest(gxserver_state_dir: &Path, id: &str) -> Option<(String, Value)> {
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

/// Whether the page `id` is the newer version of `older`, or the one after that.
pub(crate) fn is_newer_version(gxserver_state_dir: &Path, older: &str, id: &str) -> bool {
    let mut page = older.to_string();
    for _ in 0..MAX_REPLACEMENTS {
        let next = read_record(gxserver_state_dir, &page)
            .and_then(|record| replaced_by(&record).map(str::to_string));
        match next {
            Some(next) if next == id => return true,
            Some(next) => page = next,
            None => return false,
        }
    }
    false
}

/// Keeps the words of a request gxserver refused, on the page the reader finds next, preserving
/// any unsent words that page already holds (from an earlier version or another open tab). An
/// answered page has no box for them; the app that sent them shows them.
pub(super) fn keep_refused(gxserver_state_dir: &Path, id: &str, note: &str, reason: &str) {
    let Some((page, _)) = newest(gxserver_state_dir, id) else {
        return;
    };
    add_unsent(gxserver_state_dir, &page, id, unsent(note, reason));
}

/// Keeps the words of a request the reader took back before it went out, for the page's box. No
/// `reason`: nothing went wrong.
pub(super) fn keep_undone(gxserver_state_dir: &Path, id: &str, note: &str) {
    let note = note.trim();
    if !note.is_empty() && note.chars().count() <= CHANGE_NOTE_MAX_CHARS {
        keep_refused(gxserver_state_dir, id, note, "");
    }
}

/// The page that has these words in its box: the one the reader finds next, if it took them.
pub(super) fn page_with_unsent(
    gxserver_state_dir: &Path,
    id: &str,
    note: &str,
) -> Option<(String, Value)> {
    let sent: String = note.trim().chars().take(CHANGE_NOTE_MAX_CHARS).collect();
    newest(gxserver_state_dir, id).filter(|(_, record)| {
        !sent.is_empty()
            && still_wanted(record)
            && unsent_words(record).is_some_and(|words| {
                words["note"]
                    .as_str()
                    .is_some_and(|kept| kept.contains(sent.trim()))
            })
    })
}

/// Adds words that were never sent on `from` to the box of `page`, under any it already holds: they
/// come from another request, or from another page this one replaces. They remember the page they
/// come from, whose notice goes with them (`clear_unsent_notices`).
pub(super) fn add_unsent(
    gxserver_state_dir: &Path,
    page: &str,
    from: &str,
    mut words: Value,
) -> Option<Value> {
    update_record(gxserver_state_dir, page, |record| {
        if !still_wanted(record) {
            return None;
        }
        let kept = unsent_words(record).unwrap_or(Value::Null);
        let mut pages = [pages_of(&kept), pages_of(&words)].concat();
        if from != page {
            pages.push(from.to_string());
        }
        pages.sort();
        pages.dedup();
        let note = words["note"].as_str().unwrap_or_default().trim();
        let before = kept["note"].as_str().unwrap_or_default().trim();
        words["note"] = json!(if before.is_empty() {
            note.to_string()
        } else if note.is_empty() || before.contains(note) {
            before.to_string()
        } else if note.contains(before) {
            note.to_string()
        } else {
            format!("{before}\n\n{note}")
        });
        if words["reason"].as_str().is_none_or(str::is_empty) {
            if let Some(reason) = kept["reason"].as_str().filter(|r| !r.is_empty()) {
                words["reason"] = json!(reason);
            }
        }
        let prev_at = kept["at"].as_i64().unwrap_or(0);
        let at = words["at"]
            .as_i64()
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
        words["at"] = json!(at.max(prev_at.saturating_add(1)));
        words["from"] = json!(pages);
        record["changeUnsent"] = words;
        Some(record.clone())
    })
}

fn pages_of(words: &Value) -> Vec<String> {
    words["from"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|page| page.as_str().map(str::to_string))
        .collect()
}

/// The words of a request that was not sent, for the page's own box.
pub(super) fn unsent_words(record: &Value) -> Option<Value> {
    record
        .get("changeUnsent")
        .filter(|words| words["note"].as_str().is_some_and(|note| !note.is_empty()))
        .cloned()
}

/// Clears any failed change-job notices belonging to `words` on `id` and the pages it came from.
pub(super) fn clear_unsent_notices(state: &AppState, id: &str, words: &Value) {
    let mut pages = pages_of(words);
    pages.push(id.to_string());
    for page in pages {
        let failed = update_record(&state.paths.root_dir, &page, |record| {
            let mut failed = Vec::new();
            record["answerDeliveries"]
                .as_object_mut()?
                .retain(|key, job| {
                    let gone = is_change_job(key) && !job["failure"].is_null();
                    if gone {
                        failed.push((key.clone(), job.clone()));
                    }
                    !gone
                });
            (!failed.is_empty()).then_some(failed)
        });
        for (key, job) in failed.unwrap_or_default() {
            delivery::clear_notice(state, &page, &key, serde_json::from_value(job).ok());
        }
    }
}

/// The reader explicitly let go of what was not sent: its words and its notices go, unless newer
/// unsent words landed after the timestamp (`up_to`) the discarding tab showed.
fn forget_unsent_up_to(state: &AppState, id: &str, up_to: Option<i64>) {
    let mut kept_newer = false;
    let words = update_record(&state.paths.root_dir, id, |record| {
        if let Some(at) = up_to {
            if record["changeUnsent"]["at"]
                .as_i64()
                .is_some_and(|stored| stored > at)
            {
                kept_newer = true;
                return None;
            }
        }
        record.as_object_mut()?.remove("changeUnsent")
    });
    if !kept_newer {
        clear_unsent_notices(state, id, words.as_ref().unwrap_or(&Value::Null));
    }
}

/// `POST /visual/<id>/request-changes` `{"discard": true, "at"?: <ms>}`: Cancel on a request that
/// was not sent.
pub(super) async fn discard(state: &Arc<AppState>, id: String, up_to: Option<i64>) {
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || forget_unsent_up_to(&state, &id, up_to)).await;
}
