//! A coordinator suggestion's answer from its Inbox card (a to-do style status whose kind is
//! `suggestion`): Do it and Reply send the coordinator the user's answer and mark the card seen;
//! Dismiss is the status's own Seen and sends nothing (api.rs `status_seen`).
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User, of a "Suggestion: Failing tests" card that only had Seen: "how to tell it i wanna apply
//! this or reply to this suggestion?????", then design B on the options page (Q786): the card's
//! foot reads Not now at the left (Dismiss and Later since 2026-12-26, gx-protocol
//! suggestion_types.rs), Reply and Do it at the right; Reply opens a box in the card
//! whose Send (or Enter) sends the words. Do it sends `The user said Do it to your suggestion
//! "<title>": <detail>`, Reply sends `The user replied to your suggestion "<title>": <words>`, and
//! both mark the card done. The send feels instant (the user's rule for answers, CDXC:SessionChat
//! 2026-12-05 in server/src/visual_pages/delivery.rs): the card is marked at once, the message
//! goes in the background with the same request id on each retry, and only a send that finally
//! fails reaches the user, as a ping saying why.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User, of a "Done: …" status card with only Seen: "i really wanna be able to reply here. need a
//! button to reply. also we need in the 3 dots the ability to mention this card or reference it or
//! reply to it in chat etc just like we have to todo cards". Every unseen status takes Reply
//! (`replyable`): the words go to the coordinator as `The user replied to the status "<title>"
//! (S3, W6, from thread "<name>"): <words>`, the card is marked seen, and the coordinator decides
//! whether to reopen the work. Do it stays a suggestion's alone.
//! SEE-ALSO: packages/gx-chat-core/src/extras/inbox_statuses.rs (the card's buttons),
//! apps/desktop/src/app/native_chat/dock_ask_modal.rs (the desktop and web card),
//! apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx (the phone's card).

use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};

use ghostex_gx_protocol::suggestion_types;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

use super::api::{bad, changed, session_of};
use super::store::{self, AnswerDelivery, NeedsYouRecord, StatusNote, RUNTIME_KEY};

/// Seconds before each retry, as a Live page's answers wait (visual_pages/delivery.rs).
const RETRY_DELAYS: [i64; 5] = [5, 10, 20, 40, 60];
const REQUEST_PREFIX: &str = "suggestion-answer-";
const NOTICE_TITLE: &str = "Reply not sent";
/// How much of a suggestion's detail the Do it message repeats.
const MAX_DETAIL_CHARS: usize = 4_000;

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Runs `job` on gxserver's runtime, from the synchronous handlers of this module.
pub(super) fn spawn<F>(job: impl FnOnce(Arc<AppState>) -> F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Some((state, runtime)) = STATE
        .get()
        .and_then(|(state, runtime)| Some((state.upgrade()?, runtime.clone())))
    {
        runtime.spawn(job(state));
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// gxserver's state and runtime, kept at start ([`resume`]): an answer arrives in a synchronous
/// handler, and its delivery runs on.
static STATE: OnceLock<(Weak<AppState>, tokio::runtime::Handle)> = OnceLock::new();

/// How an answer names the suggestion: the agent's own, or one a thread sent it did not see.
fn named(note: &StatusNote, title: &str) -> String {
    let kind = suggestion_types::parse(&note.suggestion_type)
        .map(|kind| format!(" ({})", kind.word))
        .unwrap_or_default();
    if note.thread.is_empty() {
        format!("your suggestion \"{title}\"{kind}")
    } else {
        format!("a thread's suggestion \"{title}\"{kind}")
    }
}

/// The other agents that came across it, for whoever starts the work in chat `owner`.
fn seen_by(note: &StatusNote, owner: &str) -> String {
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

/// `op: "do" | "reply"` on a suggestion status (`/api/coordinatorBoard {item: "S3", text}`):
/// marks it seen with its answer, saves the message, and starts its delivery.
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
        return Err(bad("This suggestion was already answered."));
    }
    let title = note.plain_title().to_string();
    let owner = format!("{project_id}:{session_id}");
    let (label, message) = if !suggestion {
        // Any other status's Reply: the words go to the coordinator with the card named (its work
        // item and thread when it has them); the coordinator decides whether to reopen the work.
        let mut about = vec![id.clone()];
        if !note.item.is_empty() {
            about.push(note.item.clone());
        }
        if !note.thread.is_empty() {
            about.push(format!("from thread \"{}\"", note.thread));
        }
        (
            format!("Replied: {words}"),
            format!(
                "The user replied to the status \"{title}\" ({}): {words}",
                about.join(", ")
            ),
        )
    } else if op == "do" {
        let detail: String = (note.whole_detail().chars())
            .take(MAX_DETAIL_CHARS)
            .collect();
        let mut message = format!("The user said Do it to {}", named(note, &title));
        if detail.is_empty() {
            message.push('.');
        } else {
            message.push_str(&format!(": {detail}"));
        }
        message.push_str(&seen_by(note, &owner));
        ("Do it".to_string(), message)
    } else {
        (
            format!("Replied: {words}"),
            format!(
                "The user replied to {}: {words}{}",
                named(note, &title),
                seen_by(note, &owner)
            ),
        )
    };
    note.seen_at = crate::coordinators::now_iso();
    note.answer = label.clone();
    let handled =
        suggestion.then(|| super::suggestion_cards::Handled::answered(note, &words, &note.seen_at));
    note.answer_delivery = Some(AnswerDelivery {
        message,
        request_id: format!("{REQUEST_PREFIX}{project_id}-{session_id}-{id}"),
        ..AnswerDelivery::default()
    });
    if let Some(handled) = handled {
        record.keep_handled(handled);
    }
    store::write(db, &project_id, &session_id, &record)?;
    changed(state, db, repository, &project_id, &session_id, &record);
    drop(_lock);
    start(project_id, session_id, id.clone());
    Ok(json!({ "item": id, "seen": true, "answer": label }))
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

fn start(project_id: String, session_id: String, id: String) {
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
    tokio::task::spawn_blocking(move || super::suggestions::resume(&held));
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
        if store::write(&db, project_id, session_id, &record).is_err() {
            return false;
        }
        if failure.is_none() {
            return retry;
        }
        record
            .statuses
            .iter()
            .find(|note| note.id.eq_ignore_ascii_case(id))
            .map(|note| (note.plain_title().to_string(), failure.unwrap_or_default()))
    };
    if let Some((title, reason)) = failure {
        let detail = format!(
            "Your reply to \"{title}\" did not reach the coordinator. {reason} Send it again in the chat."
        );
        let _ = super::api::add_ghostex_item(
            state,
            &db,
            &repository,
            project_id,
            session_id,
            NOTICE_TITLE,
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
