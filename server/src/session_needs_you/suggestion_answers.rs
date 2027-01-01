//! A suggestion's answer from its Inbox card (a to-do style status whose kind is `suggestion`), and
//! the way every answer takes to the agent. Queue it puts the suggestion in the queue
//! (suggestion_queue.rs), Reply sends the user's words at once, and Dismiss is the status's own Seen
//! and sends nothing (api.rs `status_seen`).
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User, of a "Suggestion: Failing tests" card that only had Seen: "how to tell it i wanna apply
//! this or reply to this suggestion?????", then design B on the options page (Q786): the card's
//! foot reads Not now at the left (Dismiss and Later since 2026-12-26, gx-protocol
//! suggestion_types.rs), Reply and Do it at the right (Queue it since 2026-12-26,
//! suggestion_queue.rs); Reply opens a box in the card whose Send (or Enter) sends the words:
//! `The user replied to your suggestion "<title>": <words>`, and the card is done. The send feels
//! instant (the user's rule for answers, CDXC:SessionChat 2026-12-05 in
//! server/src/visual_pages/delivery.rs): the card is marked at once, the message goes in the
//! background with the same request id on each retry, and only a send that finally fails reaches
//! the user, as a ping saying why.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User, of a "Done: …" status card with only Seen: "i really wanna be able to reply here. need a
//! button to reply. also we need in the 3 dots the ability to mention this card or reference it or
//! reply to it in chat etc just like we have to todo cards". Every unseen status takes Reply
//! (`replyable`): the words go to the coordinator as `The user replied to the status "<title>"
//! (S3, W6, from thread "<name>"): <words>`, the card is marked seen, and the coordinator decides
//! whether to reopen the work. Queue it stays a suggestion's alone.
//! SEE-ALSO: packages/gx-chat-core/src/extras/inbox_statuses.rs (the card's buttons),
//! apps/desktop/src/app/native_chat/dock_ask_modal.rs (the desktop and web card),
//! apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx (the phone's card).

use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};

use ghostex_gx_protocol::{card_words, suggestion_types};
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_queue::set_prompt_paused;

use super::api::{bad, changed, session_of};
use super::store::{self, AnswerDelivery, NeedsYouRecord, StatusNote, RUNTIME_KEY};
use super::suggestion_queue;

/// Seconds before each retry, as a Live page's answers wait (visual_pages/delivery.rs).
const RETRY_DELAYS: [i64; 5] = [5, 10, 20, 40, 60];
const REQUEST_PREFIX: &str = "suggestion-answer-";
const NOTICE_TITLE: &str = "Reply not sent";
const QUEUE_NOTICE_TITLE: &str = "Suggestions not sent";

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// gxserver's state, for a change that starts below its handlers.
pub(super) fn app_state() -> Option<Arc<AppState>> {
    STATE.get().and_then(|(state, _)| state.upgrade())
}

/// Runs `job` on gxserver's runtime, from the synchronous handlers of this module.
/// Returns whether gxserver was there to run it.
pub(super) fn spawn<F>(job: impl FnOnce(Arc<AppState>) -> F) -> bool
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Some((state, runtime)) = STATE
        .get()
        .and_then(|(state, runtime)| Some((state.upgrade()?, runtime.clone())))
    {
        runtime.spawn(job(state));
        return true;
    }
    false
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// gxserver's state and runtime, kept at start ([`resume`]): an answer arrives in a synchronous
/// handler, and its delivery runs on.
static STATE: OnceLock<(Weak<AppState>, tokio::runtime::Handle)> = OnceLock::new();

fn type_of(note: &StatusNote) -> &'static str {
    suggestion_types::parse(&note.suggestion_type).map_or("", |kind| kind.word)
}

/// `"The list is cut off" (Bug, S12)`: how the queue's message names one. The title in quotes is
/// how a later suggestion finds the work this became (suggestion_pool.rs `came_from`).
pub(super) fn about(note: &StatusNote) -> String {
    let kind = Some(type_of(note))
        .filter(|kind| !kind.is_empty())
        .map(|kind| format!("{kind}, "))
        .unwrap_or_default();
    format!("\"{}\" ({kind}{})", note.plain_title(), note.id)
}

/// The other agents that came across it, for whoever starts the work in chat `owner`.
pub(super) fn found_by(note: &StatusNote, owner: &str) -> String {
    let threads: Vec<String> = note
        .reported_by
        .iter()
        .filter(|report| !report.name.is_empty() && report.session != owner)
        .map(|report| format!("\"{}\" ({})", report.name, report.session))
        .collect();
    match threads.as_slice() {
        [] => String::new(),
        [one] => format!("\n\nFound by {one}."),
        _ => format!(
            "\n\nFound by {} agents: {}.",
            threads.len(),
            threads.join(", ")
        ),
    }
}

/// What a Reply on `note` says in chat `owner`.
fn reply_message(note: &StatusNote, id: &str, words: &str, owner: &str) -> String {
    let title = note.plain_title();
    if !note.is_suggestion() {
        // Any other status's Reply: the words go to the coordinator with the card named (its work
        // item and thread when it has them); the coordinator decides whether to reopen the work.
        return card_words::status(title, id, &note.item, &note.thread, words);
    }
    format!(
        "{}{}",
        card_words::suggestion(title, &note.suggestion_type, &note.thread, words),
        found_by(note, owner)
    )
}

/// `op: "do" | "reply"` on a suggestion status (`/api/coordinatorBoard {item: "S3", text}`): marks
/// it seen with its answer. `do` queues it, with `text` as the user's comment and, from Queue all,
/// how long its Undo is offered (`undoMs`), or `paused` for a row that waits for the user; a reply's message is saved and its delivery starts.
pub(super) fn answer(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = (text(params, "projectId"), text(params, "sessionId"));
    let id = text(params, "item").to_ascii_uppercase();
    let op = text(params, "op");
    let words = text(params, "text");
    if op == "reply" && words.is_empty() {
        return Err(bad("Write a reply first."));
    }
    let _lock = store::write_lock();
    let session = session_of(repository, &project_id, &session_id)?;
    let mut record = NeedsYouRecord::of(&session);
    let Some(note) = record
        .statuses
        .iter_mut()
        .find(|note| note.id.eq_ignore_ascii_case(&id))
    else {
        return Err(bad(
            "This suggestion is gone. The agent may have taken it back.",
        ));
    };
    let suggestion = note.is_suggestion();
    if op != "reply" && !suggestion {
        return Err(bad("Only a suggestion can be done from here."));
    }
    if !note.seen_at.is_empty() {
        // The same answer again: the client never heard that the first one landed.
        let same = match op.as_str() {
            "do" => note.answer == suggestion_queue::QUEUED,
            _ => note.answer == format!("Replied: {words}"),
        };
        if same {
            let mut answer = json!({ "item": id, "seen": true, "answer": note.answer });
            if op == "reply" {
                // The words the chat records, which the bubble takes over (gx-chat-core
                // `settle_card_reply`). They leave the note once they are delivered.
                answer["message"] = json!(match &note.answer_delivery {
                    Some(delivery) => delivery.message.clone(),
                    None => reply_message(note, &id, &words, &format!("{project_id}:{session_id}")),
                });
            } else {
                // Queued by Handle it on another device meanwhile: the user wants it kept.
                if params.get("paused").and_then(Value::as_bool) == Some(true)
                    && !note.queued_in.is_empty()
                {
                    let row = note.queued_in.clone();
                    set_prompt_paused(db, &project_id, &session_id, &row, true)?;
                    changed(state, db, repository, &project_id, &session_id, &record);
                }
                suggestion_queue::with_queue(&mut answer, db, (&project_id, &session_id));
            }
            return Ok(answer);
        }
        return Err(bad("This suggestion was already answered."));
    }
    if op == "do" {
        note.seen_at = crate::coordinators::now_iso();
        note.queued_at = note.seen_at.clone();
        note.answer = suggestion_queue::QUEUED.to_string();
        note.comment = words;
        note.hold_until =
            suggestion_queue::held_for(params.get("undoMs").and_then(Value::as_i64).unwrap_or(0));
        note.queue_paused = params.get("paused").and_then(Value::as_bool) == Some(true);
        let handled =
            super::suggestion_cards::Handled::answered(note, &note.comment, &note.seen_at);
        record.keep_handled(handled);
        store::write(db, &project_id, &session_id, &record)?;
        // As written: with the row it waits in.
        let record = NeedsYouRecord::of(&session_of(repository, &project_id, &session_id)?);
        changed(state, db, repository, &project_id, &session_id, &record);
        let mut said = json!({ "item": id, "seen": true, "answer": suggestion_queue::QUEUED });
        suggestion_queue::with_queue(&mut said, db, (&project_id, &session_id));
        return Ok(said);
    }
    let label = format!("Replied: {words}");
    let message = reply_message(note, &id, &words, &format!("{project_id}:{session_id}"));
    note.seen_at = crate::coordinators::now_iso();
    note.answer = label.clone();
    let handled =
        suggestion.then(|| super::suggestion_cards::Handled::answered(note, &words, &note.seen_at));
    note.answer_delivery = Some(AnswerDelivery {
        message: message.clone(),
        // With its time: marked unread, the same status takes another reply, a message of its own.
        request_id: format!(
            "{REQUEST_PREFIX}{project_id}-{session_id}-{id}-{}",
            chrono::Utc::now().timestamp_millis()
        ),
        ..AnswerDelivery::default()
    });
    if let Some(handled) = handled {
        record.keep_handled(handled);
    }
    store::write(db, &project_id, &session_id, &record)?;
    changed(state, db, repository, &project_id, &session_id, &record);
    drop(_lock);
    start(project_id, session_id, id.clone());
    Ok(json!({ "item": id, "seen": true, "answer": label, "message": message }))
}

fn active() -> &'static Mutex<HashSet<(String, String, String)>> {
    static ACTIVE: OnceLock<Mutex<HashSet<(String, String, String)>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

struct Active((String, String, String));

impl Drop for Active {
    fn drop(&mut self) {
        active()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.0);
    }
}

pub(super) fn start(project_id: String, session_id: String, id: String) {
    let Some((state, runtime)) = STATE
        .get()
        .and_then(|(state, runtime)| Some((state.upgrade()?, runtime.clone())))
    else {
        return;
    };
    let job = (project_id, session_id, id);
    if !active()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(job.clone())
    {
        return;
    }
    runtime.spawn(run(state, Active(job)));
}

/// At gxserver start: keeps the state for new answers and picks up the ones still on their way.
pub(crate) fn resume(state: Arc<AppState>) {
    let _ = STATE.set((Arc::downgrade(&state), tokio::runtime::Handle::current()));
    let held = state.clone();
    tokio::task::spawn_blocking(move || {
        super::suggestions::resume(&held);
        super::suggestion_rater::soon();
        suggestion_queue::resume(&held.paths, held.metadata.server_id.as_str());
    });
    tokio::spawn(async move {
        let paths = state.paths.clone();
        let jobs = tokio::task::spawn_blocking(move || pending_jobs(&paths))
            .await
            .unwrap_or_default();
        for (project_id, session_id, id) in jobs {
            start(project_id, session_id, id);
        }
    });
}

fn pending_jobs(paths: &crate::paths::GxserverPaths) -> Vec<(String, String, String)> {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return Vec::new();
    };
    let Ok(mut statement) = db.prepare(&format!(
        "SELECT projectId, sessionId, json_extract(runtimeSettingsJson, '$.{RUNTIME_KEY}') FROM sessions WHERE runtimeSettingsJson LIKE '%answerDelivery%'"
    )) else {
        return Vec::new();
    };
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    });
    let mut jobs = Vec::new();
    for (project_id, session_id, raw) in rows.into_iter().flatten().flatten() {
        let Some(record) = raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<NeedsYouRecord>(raw).ok())
        else {
            continue;
        };
        for note in &record.statuses {
            if note
                .answer_delivery
                .as_ref()
                .is_some_and(|job| job.failure.is_none())
            {
                jobs.push((project_id.clone(), session_id.clone(), note.id.clone()));
            }
        }
    }
    jobs
}

/// The saved delivery of status `id`, `None` once it landed, failed for good or went.
fn read_job(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> Option<AnswerDelivery> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository.get_session(project_id, session_id).ok()??;
    NeedsYouRecord::of(&session)
        .statuses
        .into_iter()
        .find(|note| note.id.eq_ignore_ascii_case(id))?
        .answer_delivery
        .filter(|job| job.failure.is_none())
}

/// Saves how an attempt went: the delivery goes once it landed, waits for its next retry, or keeps
/// its failure and pings the user once no retry is left. Returns whether to try again.
fn settle(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
    result: Result<(), String>,
) -> bool {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let failure = {
        let _lock = store::write_lock();
        let Ok(session) = session_of(&repository, project_id, session_id) else {
            return false;
        };
        let mut record = NeedsYouRecord::of(&session);
        let Some(note) = record
            .statuses
            .iter_mut()
            .find(|note| note.id.eq_ignore_ascii_case(id))
        else {
            return false;
        };
        let Some(job) = note.answer_delivery.as_mut() else {
            return false;
        };
        job.attempts += 1;
        // The message of a gxserver from before the queue at the chat box, still on its way when
        // this one started: its suggestions are open again when it never arrives.
        let batch = job
            .request_id
            .starts_with(suggestion_queue::REQUEST_PREFIX)
            .then(|| {
                let mut ids = vec![id.to_string()];
                ids.extend(job.others.iter().cloned());
                ids
            });
        let failure = match result {
            Ok(()) => {
                note.answer_delivery = None;
                None
            }
            Err(reason) => match RETRY_DELAYS.get(job.attempts - 1) {
                Some(delay) => {
                    job.next_at = now_ms() + delay * 1000;
                    None
                }
                None => {
                    job.failure = Some(reason.clone());
                    Some(reason)
                }
            },
        };
        let retry = note
            .answer_delivery
            .as_ref()
            .is_some_and(|job| job.failure.is_none());
        let title = note.plain_title().to_string();
        let batch = batch.filter(|_| failure.is_some());
        if let Some(ids) = &batch {
            note.answer_delivery = None;
            suggestion_queue::bring_back(&mut record, ids);
        }
        if store::write(&db, project_id, session_id, &record).is_err() {
            return false;
        }
        if failure.is_none() {
            return retry;
        }
        if batch.is_some() {
            changed(state, &db, &repository, project_id, session_id, &record);
        }
        failure.map(|reason| (title, reason, batch.map_or(0, |ids| ids.len())))
    };
    if let Some((title, reason, queued)) = failure {
        let (notice, detail) = match queued {
            0 => (
                NOTICE_TITLE,
                format!(
                    "Your reply to \"{title}\" did not reach the agent. {reason} Send it again in the chat."
                ),
            ),
            1 => (
                QUEUE_NOTICE_TITLE,
                format!(
                    "\"{title}\" did not reach the agent. {reason} It is under Suggestions again."
                ),
            ),
            _ => (
                QUEUE_NOTICE_TITLE,
                format!(
                    "{queued} queued suggestions did not reach the agent. {reason} They are under Suggestions again."
                ),
            ),
        };
        let _ = super::api::add_ghostex_item(
            state,
            &db,
            &repository,
            project_id,
            session_id,
            notice,
            &detail,
        );
    }
    false
}

async fn run(state: Arc<AppState>, guard: Active) {
    let (project_id, session_id, id) = guard.0.clone();
    loop {
        let lookup = (
            state.clone(),
            project_id.clone(),
            session_id.clone(),
            id.clone(),
        );
        let job = tokio::task::spawn_blocking(move || {
            let (state, project_id, session_id, id) = lookup;
            read_job(&state, &project_id, &session_id, &id)
        })
        .await
        .ok()
        .flatten();
        let Some(job) = job else { return };
        let wait = job.next_at - now_ms();
        if wait > 0 {
            tokio::time::sleep(Duration::from_millis(wait as u64)).await;
            continue;
        }
        let (error, _) = crate::visual_pages::deliver_chat_message(
            &state,
            project_id.clone(),
            session_id.clone(),
            job.message,
            job.request_id,
            true,
            false,
        )
        .await;
        let result = error.map_or(Ok(()), |error| {
            Err(crate::visual_pages::plain_send_reason(&error))
        });
        let saving = (
            state.clone(),
            project_id.clone(),
            session_id.clone(),
            id.clone(),
        );
        let again = tokio::task::spawn_blocking(move || {
            let (state, project_id, session_id, id) = saving;
            settle(&state, &project_id, &session_id, &id, result)
        })
        .await
        .unwrap_or(false);
        if !again {
            return;
        }
    }
}
