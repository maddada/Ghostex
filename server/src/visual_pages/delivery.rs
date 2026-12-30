use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::server::AppState;

use super::{
    change_send,
    store::{is_page_id, read_record, update_answer_delivery, visual_pages_dir},
};

const REQUEST_PREFIX: &str = "visual-page-delivery-";
const RETRY_DELAYS: [i64; 5] = [5, 10, 20, 40, 60];
pub(super) const OWNER: &str = "owner";

/// CDXC:SessionChat 2026-12-05 DECISION:
/// User: "when i click send to agent should do that instantly please (we can just assume it's going to work basically and if there's any error we keep all the user's inputs and retry and then surface to the user that it failed after some time in the pings telling him reason it failed for example". The page acknowledges the saved answers while the normal chat send runs independently. Each retry uses the same send request ID so a slow or interrupted reply cannot type the answers twice.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Delivery {
    pub message: String,
    pub as_user: bool,
    #[serde(default)]
    pub collab: bool,
    pub attempts: usize,
    pub next_at: i64,
    pub failure: Option<String>,
    #[serde(default)]
    pub notice_raised: bool,
    #[serde(default)]
    ping: Option<DeliveryPing>,
    /// Waits for `next_at` so the reader can still press Unsend (cards.rs); an older gxserver
    /// ignores this and sends the message at the same moment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// The user's words of a change request (change_send.rs), put back on the page if it can't be
    /// sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_note: Option<String>,
    /// The id its sender gave the request, free again once it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_id: Option<String>,
    /// Ends the id of its request, so the chat takes a page's second answer too (take_back.rs).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub request: String,
    /// The words of a Send that had nothing else to say (cards.rs `send_but`), put back on the page
    /// if it can't be sent: no card shows that failure.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub words: serde_json::Map<String, Value>,
    /// When the user sent it: a chat gets what was sent first, first (`earlier_sends`).
    #[serde(default)]
    pub sent_at_ms: i64,
    #[serde(skip)]
    pub delivered: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct DeliveryPing {
    project_id: String,
    session_id: String,
    tag: String,
}

/// Strictly increasing wall-clock milliseconds so two Sends made in the same millisecond (or across
/// a small clock step back) still keep the order they were made in.
fn next_sent_at_ms() -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = chrono::Utc::now().timestamp_millis();
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(last.saturating_add(1));
        match LAST.compare_exchange_weak(last, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

impl Delivery {
    pub fn new(message: String, as_user: bool) -> Self {
        Self {
            message,
            as_user,
            collab: false,
            attempts: 0,
            next_at: 0,
            failure: None,
            notice_raised: false,
            ping: None,
            held: false,
            change_note: None,
            change_id: None,
            request: String::new(),
            words: serde_json::Map::new(),
            sent_at_ms: next_sent_at_ms(),
            delivered: false,
        }
    }
}

/// Whether answers of this page are on their way to the agent, a card's own included.
pub(super) fn is_sending(record: &Value) -> bool {
    record["answerDeliveries"].as_object().is_some_and(|jobs| {
        jobs.iter().any(|(key, job)| {
            (key == OWNER || super::cards::is_card_job(key)) && job["failure"].is_null()
        })
    })
}

/// Whether the chat may have got the answers of a send that failed with `reason`.
pub(super) fn may_have_arrived(reason: &str) -> bool {
    reason.contains("could not confirm")
}

pub(super) fn log_timing(state: &AppState, event: &str, duration: Duration, details: Value) {
    let _ = state.logger.log_routine(
        crate::logging::DiagnosticLogScenario::AgentActivity,
        crate::logging::GxserverLogInput {
            level: crate::logging::LogLevel::Info,
            event: event.to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: Some(duration.as_millis()),
            error: None,
            details: Some(details),
        },
    );
}

fn active() -> &'static Mutex<HashSet<(String, String)>> {
    static ACTIVE: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

struct Active((String, String));

impl Drop for Active {
    fn drop(&mut self) {
        line().lock().unwrap().remove(&self.0);
        active().lock().unwrap().remove(&self.0);
    }
}

/// A job on its way to a chat.
struct Place {
    chat: String,
    /// When the user sent it.
    sent_at_ms: i64,
    /// Since when one try has been running; empty between two tries.
    trying_since: Option<Instant>,
}

/// The jobs on their way, by page and job id.
type Line = HashMap<(String, String), Place>;

/// A single try takes seconds. One that hangs longer than this (a chat that never takes its text)
/// holds up nobody any more.
const HANGS: Duration = Duration::from_secs(120);

fn hangs(place: &Place, now: Instant) -> bool {
    (place.trying_since).is_some_and(|since| now.saturating_duration_since(since) > HANGS)
}

fn take_place(me: &(String, String), chat: String, sent_at_ms: i64) {
    let mut line = line().lock().unwrap();
    let place = line.entry(me.clone()).or_insert(Place {
        chat: String::new(),
        sent_at_ms,
        trying_since: None,
    });
    place.chat = chat;
    place.sent_at_ms = sent_at_ms;
}

/// Notes that a try begins or is over; one that goes on keeps its first moment.
fn note_try(me: &(String, String), running: bool) {
    if let Some(place) = line().lock().unwrap().get_mut(me) {
        place.trying_since = running.then(|| place.trying_since.unwrap_or_else(Instant::now));
    }
}

/// Whether a later job still waits for `other`: one without a worker (its page could not be written)
/// or one that hangs holds up nobody.
fn holds_up(other: &(String, String)) -> bool {
    if !active().lock().unwrap().contains(other) {
        return false;
    }
    let line = line().lock().unwrap();
    !line
        .get(other)
        .is_some_and(|place| hangs(place, Instant::now()))
}

/// CDXC:LivePages 2026-12-30 DECISION:
/// PM, after two Sends to a chat out of reach arrived as "b, a": messages from pages reach the agent
/// in the order the user sent them, also after a retry. A later one waits while an earlier one to the
/// same chat is still being tried; once that one failed for good it shows as not sent, and the later
/// ones go on. Only what goes through these jobs waits, not what is typed in the chat itself.
fn line() -> &'static Mutex<Line> {
    static LINE: OnceLock<Mutex<Line>> = OnceLock::new();
    LINE.get_or_init(Default::default)
}

/// The chat a page's messages go to.
fn chat_of(record: &Value) -> String {
    super::store::reply_session_ref(record)
        .or_else(|| record["sessionRef"].as_str())
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Whether later messages wait for this one: not for a failed one, and not for a request for a Live
/// page that can still be unsent, which waits its turn in the chat's own queue anyway.
fn holds_the_line(key: &str, job: &Delivery) -> bool {
    job.failure.is_none() && !(job.held && super::card_pages::is_job(key))
}

/// What the user sent to the same chat before the job `me` and is still being tried, from this page
/// (its record knows it before its worker is in line) or another one.
fn earlier_sends(
    record: &Value,
    me: &(String, String),
    sent_at_ms: i64,
    line: &Line,
) -> Vec<(String, String)> {
    let chat = chat_of(record);
    let before = |at: i64, other: &(String, String)| (at, other) < (sent_at_ms, me);
    let here = record["answerDeliveries"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, job)| {
            let job = serde_json::from_value::<Delivery>(job.clone()).ok()?;
            let other = (me.0.clone(), key.clone());
            (holds_the_line(key, &job) && before(job.sent_at_ms, &other)).then_some(other)
        });
    let elsewhere = line
        .iter()
        .filter(|(other, place)| {
            other.0 != me.0 && place.chat == chat && before(place.sent_at_ms, other)
        })
        .map(|(other, _)| other.clone());
    here.chain(elsewhere).collect()
}

/// These answers and change requests already have a durable retry job. A failed chat card would
/// settle the send ledger as accepted and let the user retry the same words from two places.
pub(crate) fn is_retried_answer_send(params: &serde_json::Map<String, Value>) -> bool {
    params
        .get("sendRequestId")
        .and_then(Value::as_str)
        .is_some_and(|id| {
            id.starts_with(REQUEST_PREFIX)
                || id.starts_with(super::user_actions::CHANGE_DELIVERY_PREFIX)
        })
}

/// Finds submissions saved before gxserver shut down. New submissions wake their own job directly.
pub(crate) fn resume(state: Arc<AppState>) {
    tokio::spawn(async move {
        let root = state.paths.root_dir.clone();
        let jobs = tokio::task::spawn_blocking(move || {
            let mut jobs = Vec::new();
            for entry in std::fs::read_dir(visual_pages_dir(&root))
                .into_iter()
                .flatten()
                .flatten()
            {
                let name = entry.file_name();
                let Some(id) = name
                    .to_str()
                    .and_then(|name| name.strip_suffix(".json"))
                    .filter(|id| is_page_id(id))
                else {
                    continue;
                };
                let Some(record) = read_record(&root, id) else {
                    continue;
                };
                if let Some(deliveries) = record["answerDeliveries"].as_object() {
                    let chat = chat_of(&record);
                    for (key, job) in deliveries {
                        let Ok(job) = serde_json::from_value::<Delivery>(job.clone()) else {
                            continue;
                        };
                        let chat = holds_the_line(key, &job).then(|| chat.clone());
                        jobs.push((job.sent_at_ms, (id.to_string(), key.to_string()), chat));
                    }
                }
            }
            jobs
        })
        .await
        .unwrap_or_default();
        // The first sent first, each in line with its worker before the next one looks.
        let mut jobs: Vec<(i64, (String, String), Option<String>)> = jobs;
        jobs.sort();
        for (sent_at, me, chat) in jobs {
            if let Some(chat) = chat {
                take_place(&me, chat, sent_at);
            }
            start(state.clone(), me.0, me.1);
        }
    });
}

pub(super) fn start(state: Arc<AppState>, id: String, key: String) {
    let identity = (id, key);
    if !active().lock().unwrap().insert(identity.clone()) {
        return;
    }
    tokio::spawn(run(state, Active(identity)));
}

#[crate::one_copy]
async fn run(state: Arc<AppState>, guard: Active) {
    let (id, key) = guard.0.clone();
    loop {
        let lookup = (state.paths.root_dir.clone(), id.clone(), key.clone());
        let job = tokio::task::spawn_blocking(move || {
            let (root, id, key) = lookup;
            let record = read_record(&root, &id)?;
            let delivery =
                serde_json::from_value::<Delivery>(record["answerDeliveries"][&key].clone())
                    .ok()?;
            Some((record, delivery))
        })
        .await
        .ok()
        .flatten();
        let Some((record, job)) = job else { return };
        if let Some(reason) = &job.failure {
            if !job.notice_raised {
                let (state, reason) = (state.clone(), reason.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    // gxserver stopped between the failure and what follows it.
                    if change_send::is_change_job(&key) {
                        change_send::put_back(&state, &id, &key, &job, &reason);
                    }
                    super::cards::put_words_back(&state, &id, &key, &job);
                    ensure_notice(&state, &record, &id, &key, &reason)
                })
                .await;
            }
            return;
        }
        if change_send::is_change_job(&key) && !change_send::still_wanted(&record) {
            let Some(reason) = change_send::overtaken(&record) else {
                let _ =
                    tokio::task::spawn_blocking(move || change_send::drop_job(&state, &id, &key))
                        .await;
                return;
            };
            let root = state.paths.root_dir.clone();
            let (page_id, delivery_id) = (id.clone(), key.clone());
            let failed = tokio::task::spawn_blocking(move || {
                update_answer_delivery(&root, &page_id, &delivery_id, |job| {
                    job.failure = Some(reason.to_string());
                    true
                })
            })
            .await;
            if matches!(failed, Ok(Ok(Some(_)))) {
                continue;
            }
            return;
        }
        if holds_the_line(&key, &job) {
            take_place(&guard.0, chat_of(&record), job.sent_at_ms);
        } else {
            line().lock().unwrap().remove(&guard.0);
        }
        let wait = job.next_at - chrono::Utc::now().timestamp_millis();
        if wait > 0 {
            tokio::time::sleep(Duration::from_millis(wait as u64)).await;
            continue;
        }
        if job.held {
            note_try(&guard.0, true);
            end_unsend_window(&state, &id, &key).await;
            continue;
        }
        note_try(&guard.0, false);
        let earlier = earlier_sends(&record, &guard.0, job.sent_at_ms, &line().lock().unwrap());
        if earlier.iter().any(holds_up) {
            // Looked up anew each time: "Try again" gives a failed job a later place under the same
            // id, and with an old list the two would wait for each other.
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        note_try(&guard.0, true);
        let started = Instant::now();
        let result = attempt(&state, &id, &key, &record, job).await;
        note_try(&guard.0, false);
        let (saving, page_id, delivery_id) = (state.clone(), id.clone(), key.clone());
        let saved = tokio::task::spawn_blocking(move || {
            let saved =
                update_answer_delivery(&saving.paths.root_dir, &page_id, &delivery_id, |job| {
                    job.attempts += 1;
                    match result {
                        Ok(()) => job.delivered = true,
                        Err(ref reason) => match RETRY_DELAYS.get(job.attempts - 1) {
                            Some(delay) => {
                                job.next_at = chrono::Utc::now().timestamp_millis() + delay * 1000
                            }
                            None => job.failure = Some(reason.clone()),
                        },
                    }
                    true
                });
            if let Ok(Some(job)) = &saved {
                let change = change_send::is_change_job(&delivery_id);
                if let Some(reason) = &job.failure {
                    if change {
                        change_send::put_back(&saving, &page_id, &delivery_id, job, reason);
                    }
                    super::cards::put_words_back(&saving, &page_id, &delivery_id, job);
                    ensure_notice(&saving, &record, &page_id, &delivery_id, reason);
                } else if job.delivered && change {
                    change_send::note_sent(&saving, &page_id, &delivery_id);
                } else if job.delivered {
                    if super::card_pages::is_job(&delivery_id) {
                        super::card_pages::settle_delivered(&saving, &page_id);
                    }
                    refresh(&saving, &record);
                }
            }
            saved
        })
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
        let Some(job) = saved else {
            eprintln!("gxserver: could not update the saved answer delivery for page {id}");
            return;
        };
        log_timing(
            &state,
            "visualPageDeliveryAttempt",
            started.elapsed(),
            json!({
                "pageId": id, "attempt": job.attempts, "delivered": job.delivered,
            }),
        );
        if job.failure.is_some() || job.delivered {
            return;
        }
    }
}

/// The Unsend window of cards sent on their own is over: they go out on the next pass, and the page
/// counts as answered when they were its last ones.
async fn end_unsend_window(state: &Arc<AppState>, id: &str, key: &str) {
    let (worker, page_id, batch) = (state.clone(), id.to_string(), key.to_string());
    if super::card_pages::is_job(key) {
        let claimed = tokio::task::spawn_blocking(move || {
            super::card_pages::claim(&worker, &page_id, &batch)
        })
        .await;
        if !claimed.unwrap_or(false) {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        return;
    }
    let claimed =
        tokio::task::spawn_blocking(move || super::cards::claim(&worker, &page_id, &batch)).await;
    match claimed {
        Ok(super::cards::Claim::Ready) => {}
        Ok(super::cards::Claim::Settled(record, answers)) => {
            super::answers::note_answered(&record, id, false);
            super::answers::note_after_approval(state, &record, id).await;
            super::answers::refresh_after_answers(state.clone(), record, answers, id.to_string());
        }
        // The record could not be written (a full disk); the cards wait on it.
        Ok(super::cards::Claim::Failed) | Err(_) => {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

#[crate::one_copy]
async fn attempt(
    state: &Arc<AppState>,
    id: &str,
    key: &str,
    record: &Value,
    job: Delivery,
) -> Result<(), String> {
    if change_send::is_change_job(key) {
        return change_send::attempt(state, id, key, record, job).await;
    }
    let owner_ref = record["sessionRef"].as_str().unwrap_or_default().trim();
    if let Some(target) = thread_target(state, record, owner_ref).await {
        return send_to_thread(state, id, key, record, job, target).await;
    }
    let reference = owner_ref;
    let Some((server_id, _)) = reference.split_once(':') else {
        return Err("The original chat could not be found.".to_string());
    };
    let (Some(project), Some(session)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    else {
        return Err("The original chat could not be found.".to_string());
    };
    let request_id = format!("{REQUEST_PREFIX}{id}-{key}{}", job.request);
    // Its chat moved to another computer without the page, as every move did in 14.2.0.
    let moved = {
        let (worker, project, session) = (state.clone(), project.clone(), session.clone());
        tokio::task::spawn_blocking(move || {
            crate::joined_chat::moved_away::elsewhere_of(&worker, &project, &session)
        })
        .await
        .ok()
        .flatten()
        .filter(|_| server_id == state.metadata.server_id.as_str())
    };
    let (server_id, project, session) = match moved {
        Some(to) => (to.server_id, to.project_id, to.session_id),
        None => (server_id.to_string(), project, session),
    };
    let server_id = server_id.as_str();
    if server_id != state.metadata.server_id.as_str() {
        let started = Instant::now();
        let result = crate::server::deliver_remote_page_answers(
            server_id,
            &project,
            &session,
            job.message,
            &request_id,
            job.as_user,
        )
        .await;
        log_timing(
            state,
            "visualPageRemoteSend",
            started.elapsed(),
            json!({"pageId": id}),
        );
        return result;
    }
    let started = Instant::now();
    let error = deliver_here(state, key, (project, session), &job, request_id).await;
    log_timing(
        state,
        "visualPageChatSend",
        started.elapsed(),
        json!({"pageId": id}),
    );
    error.map_or(Ok(()), |error| Err(plain_reason(&error)))
}

/// Hands a job's message to a chat on this computer; a request for a Live page always waits in its
/// queue, where it can be unsent (card_pages.rs).
async fn deliver_here(
    state: &Arc<AppState>,
    key: &str,
    (project, session): crate::coordinators::SessionKey,
    job: &Delivery,
    request_id: String,
) -> Option<String> {
    let message = job.message.clone();
    if super::card_pages::is_job(key) {
        return super::answers::queue_message(
            state,
            project,
            session,
            message,
            request_id,
            job.as_user,
        )
        .await;
    }
    super::answers::deliver_message(
        state,
        project,
        session,
        message,
        request_id,
        job.as_user,
        job.collab,
    )
    .await
    .0
}

/// A coordinator thread or linked lead worker a page's answers go straight to.
struct ThreadTarget {
    thread: crate::coordinators::SessionKey,
    title: String,
    coordinator: crate::coordinators::SessionKey,
    is_lead: bool,
}

/// The thread or lead worker a page's answers go straight to (CDXC:Coordinators 2026-12-08 in
/// thread_answers.rs): the worker that published the page into its coordinator's Inbox or lead's
/// chat (`replyToSessionRef`, publish.rs), or a v2 coordinator's thread or lead worker that
/// published the page in its own chat.
async fn thread_target(
    state: &Arc<AppState>,
    record: &Value,
    owner_ref: &str,
) -> Option<ThreadTarget> {
    let (state, record, owner_ref) = (state.clone(), record.clone(), owner_ref.to_string());
    tokio::task::spawn_blocking(move || {
        let server_id = state.metadata.server_id.as_str();
        let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
        let reply_to = super::store::reply_session_ref(&record)
            .filter(|r| r.starts_with(&format!("{server_id}:")));
        let (thread, coordinator, is_lead) = match reply_to {
            Some(worker_ref) => {
                let (Some(project), Some(session)) =
                    crate::agent_hooks::probing::parse_global_session_ref(worker_ref)
                else {
                    return None;
                };
                if let Some(record) = crate::coordinators::read_thread(&db, &project, &session)
                    .ok()
                    .flatten()
                {
                    let owner_coord =
                        match crate::agent_hooks::probing::parse_global_session_ref(&owner_ref) {
                            (Some(cp), Some(cs)) => (cp, cs),
                            _ => record.coordinator_key(),
                        };
                    // Prefer the thread's current coordinator when it was re-linked after publishing
                    // so passive digest lines never leak back to the previous coordinator.
                    let coord = if record.coordinator_project_id.is_empty()
                        || record.coordinator_session_id.is_empty()
                    {
                        owner_coord
                    } else {
                        record.coordinator_key()
                    };
                    ((project, session), coord, false)
                } else if let Some(link) =
                    crate::agents::lead_links::read_lead_link(&db, &project, &session)
                        .ok()
                        .flatten()
                {
                    ((project, session), link.lead_key(), true)
                } else {
                    return None;
                }
            }
            None => {
                if let Some((thread, coord)) =
                    super::thread_answers::v2_thread(&db, server_id, &owner_ref)
                {
                    (thread, coord, false)
                } else if let Some((worker, lead)) =
                    super::thread_answers::lead_linked_worker(&db, server_id, &owner_ref)
                {
                    (worker, lead, true)
                } else {
                    return None;
                }
            }
        };
        let title = super::thread_answers::deliverable_thread_title(&db, server_id, &thread)?;
        Some(ThreadTarget {
            thread,
            title,
            coordinator,
            is_lead,
        })
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
pub(crate) async fn thread_target_session_for_test(
    state: &Arc<AppState>,
    record: &Value,
    owner_ref: &str,
) -> Option<(String, String)> {
    thread_target(state, record, owner_ref)
        .await
        .map(|target| target.thread)
}

/// Types the answers into the thread (or lead worker). For coordinator threads, reopens when
/// marked done and leaves a passive digest line on the coordinator; for lead workers, skips
/// coordinator-only reopen/digest bookkeeping.
#[crate::one_copy]
async fn send_to_thread(
    state: &Arc<AppState>,
    id: &str,
    key: &str,
    record: &Value,
    job: Delivery,
    target: ThreadTarget,
) -> Result<(), String> {
    let request_id = format!("{REQUEST_PREFIX}{id}-{key}{}", job.request);
    let started = Instant::now();
    let plan = if target.is_lead {
        None
    } else {
        crate::session_chat_send::plan_page_answer_reopen(
            state,
            &target.thread,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
    };
    let error = deliver_here(state, key, target.thread.clone(), &job, request_id.clone()).await;
    if let Some(error) = error {
        return Err(plain_reason(&error));
    }
    if target.is_lead {
        log_timing(
            state,
            "visualPageLeadWorkerDirectSend",
            started.elapsed(),
            json!({"pageId": id}),
        );
        return Ok(());
    }
    let asks_page = super::card_pages::is_job(key);
    let one_card = super::cards::is_card_job(key);
    let (pick_summary, autopilot) = if one_card {
        (super::cards::digest_words(record, key), false)
    } else if asks_page {
        (None, false)
    } else {
        summarize_answer_picks(&job.message)
    };
    let changed = super::take_back::replaced_answers(record).is_some();
    // A page with cards left still waits on the reader.
    let page_open = (one_card || asks_page) && !super::questions::answered_in(record);
    let reopened = match plan {
        Some(plan) => {
            crate::session_chat_send::apply_page_answer_reopen(state, plan, job.message, request_id)
                .await
        }
        None => false,
    };
    log_timing(
        state,
        "visualPageWorkerDirectSend",
        started.elapsed(),
        json!({"pageId": id, "reopenedThread": reopened}),
    );
    let (state, page_id, page_title) = (
        state.clone(),
        id.to_string(),
        record["title"].as_str().unwrap_or("Live page").to_string(),
    );
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            if !page_open {
                crate::coordinators::forget_unlinked_coordinator_pages(
                    &db,
                    &target.coordinator,
                    std::slice::from_ref(&page_id),
                );
            }
            let answered = if asks_page {
                "asked for a Live page about one part of Live page"
            } else if one_card {
                "sent one part of Live page"
            } else if changed {
                "changed their answer on Live page"
            } else {
                "answered Live page"
            };
            let source_note = if autopilot { ", autopilot" } else { "" };
            let reopened_note = if reopened { ", which it reopened" } else { "" };
            let summary_suffix = match pick_summary {
                Some(summary) => format!(": {summary}"),
                None => String::new(),
            };
            crate::coordinators::record_coordinator_digest(
                &db,
                &target.coordinator,
                &format!(
                    "User {answered} \"{page_title}\" (sent straight to thread \"{}\"{reopened_note}{source_note}){summary_suffix}",
                    target.title,
                ),
            );
        }
    })
    .await;
    Ok(())
}

/// Builds a compact `Qtag: pick; ...` summary from a `<ghostex-page-answers>` message so the
/// coordinator's passive digest shows what the user chose without waking it
/// (CDXC:Coordinators 2026-12-09, W151 Q1061 A).
fn summarize_answer_picks(message: &str) -> (Option<String>, bool) {
    const MAX_PAIRS: usize = 6;
    const MAX_KEY_CHARS: usize = 24;
    const MAX_VAL_CHARS: usize = 36;
    const MAX_ARRAY_CHARS: usize = 40;
    const MAX_TOTAL_CHARS: usize = 240;

    let clip = |raw: &str, max_chars: usize| -> String {
        let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut out = String::new();
        for (idx, ch) in collapsed.chars().enumerate() {
            if idx >= max_chars {
                out.push('\u{2026}');
                break;
            }
            out.push(ch);
        }
        out
    };

    let (pages, _) =
        ghostex_gx_chat_core::transcript::page_answers::split_all_page_answers(message);
    let Some(page) = pages.first() else {
        return (None, false);
    };
    let Some(obj) = page.answers.as_object() else {
        return (None, page.autopilot);
    };
    let mut pairs: Vec<String> = Vec::new();
    for (idx, (key, value)) in obj.iter().enumerate() {
        let key_trimmed = key.trim();
        if key_trimmed.eq_ignore_ascii_case("seen") && value.is_boolean() {
            continue;
        }
        let formatted_val = match value {
            Value::String(s) => {
                let c = clip(s, MAX_VAL_CHARS);
                if c.is_empty() || c.eq_ignore_ascii_case("skipped") {
                    continue;
                }
                c
            }
            Value::Array(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("skipped"))
                    .collect();
                if parts.is_empty() {
                    continue;
                }
                clip(&parts.join("+"), MAX_ARRAY_CHARS)
            }
            Value::Bool(b) => {
                if *b {
                    "yes".to_string()
                } else {
                    "no".to_string()
                }
            }
            Value::Number(n) => n.to_string(),
            Value::Null | Value::Object(_) => continue,
        };
        let label = page
            .tags
            .get(idx)
            .map(|tag| tag.trim())
            .filter(|tag| !tag.is_empty() && *tag != "-")
            .map(str::to_string)
            .unwrap_or_else(|| clip(key_trimmed, MAX_KEY_CHARS));
        if label.is_empty() {
            continue;
        }
        pairs.push(format!("{label}: {formatted_val}"));
    }
    if pairs.is_empty() {
        return (None, page.autopilot);
    }
    let mut out = String::new();
    let mut shown = 0usize;
    for pair in &pairs {
        if shown >= MAX_PAIRS {
            break;
        }
        let sep = if out.is_empty() { "" } else { "; " };
        let next_len = out.chars().count() + sep.len() + pair.chars().count();
        if !out.is_empty() && next_len > MAX_TOTAL_CHARS {
            break;
        }
        out.push_str(sep);
        out.push_str(pair);
        shown += 1;
    }
    let hidden = pairs.len().saturating_sub(shown);
    if hidden > 0 {
        out.push_str(&format!("; +{hidden} more"));
    }
    (Some(out), page.autopilot)
}

pub(crate) fn plain_reason(error: &str) -> String {
    plain_reason_for(error, "your answers")
}

/// `what` is what the chat did not get: "your answers", "your change request".
pub(super) fn plain_reason_for(error: &str, what: &str) -> String {
    let error = serde_json::from_str::<Value>(error).ok();
    let code = error
        .as_ref()
        .and_then(|body| body["error"].as_str())
        .unwrap_or_default();
    match code {
        "notFound" | "sessionNotFound" => "The original chat could not be found.",
        "composerNotReady" | "sessionStarting" => "The chat wasn't ready to receive {what}.",
        "sessionInputFailed" | "dependencyUnavailable" => {
            "Ghostex couldn't enter {what} in the chat."
        }
        "forbidden" => "The chat refused {what}.",
        "sendOutcomeUnknown" => "Ghostex could not confirm that the chat received {what}.",
        _ => "The chat could not accept {what}.",
    }
    .replace("{what}", what)
}

pub(super) fn refresh(state: &AppState, record: &Value) {
    let reference = record["sessionRef"].as_str().unwrap_or_default();
    if !reference.starts_with(&format!("{}:", state.metadata.server_id.as_str())) {
        return;
    }
    if let (Some(project), Some(session)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    {
        crate::session_chat_open_questions::refresh(state, &project, &session, None);
    }
}

/// What the notice of a send that failed says.
/// `unkept` holds the words of a change request that no page could take back.
fn notice_words(key: &str, reason: &str, unkept: Option<&str>) -> (&'static str, String) {
    if change_send::is_change_job(key) {
        let next = match unkept {
            Some(note) => format!("You wrote: \u{201c}{note}\u{201d}"),
            None => "What you wrote is kept on the page: open it and send it again.".to_string(),
        };
        return ("Change request not sent", format!("{reason} {next}"));
    }
    if super::card_pages::is_job(key) {
        return (
            "Live page not asked for",
            format!("{reason} The card is still open: ask again from the page."),
        );
    }
    (
        "Page answers not sent",
        format!("{reason} Your answers are saved and you can send them again from the page."),
    )
}

fn ensure_notice(state: &AppState, record: &Value, id: &str, key: &str, reason: &str) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session_ref = record["sessionRef"].as_str().unwrap_or_default();
    let (project, session) = crate::agent_hooks::probing::parse_global_session_ref(session_ref);
    let own_chat = project.clone().zip(session.clone());
    let target = project
        .clone()
        .zip(session.clone())
        .filter(|(project, session)| {
            session_ref.split(':').next() == Some(state.metadata.server_id.as_str())
                && repo.get_session(project, session).ok().flatten().is_some()
        })
        .or_else(|| crate::chief::chief_key(&state.paths));
    let note = record["answerDeliveries"][key]["changeNote"].as_str();
    // The page to open: the newest version, when the words went there.
    let kept = note.and_then(|note| change_send::page_with_unsent(&state.paths.root_dir, id, note));
    let unkept = note.filter(|_| kept.is_none());
    let page = kept.as_ref().map_or(id, |(page, _)| page.as_str());
    let (title, body) = notice_words(key, reason, unkept);
    let ping = target.and_then(|(project_id, session_id)| {
        // A page whose change was not sent waits in its chat's Inbox again, which hides a to-do that
        // links to a page it lists (gx-chat-core work_cards/dock.rs): this one names the page.
        let listed = change_send::is_change_job(key)
            && own_chat.as_ref() == Some(&(project_id.clone(), session_id.clone()))
            && super::questions::stored_page_asks(&state.paths.root_dir, page) == Some(true);
        let detail = if listed {
            let title = record["title"].as_str().unwrap_or("Live page");
            format!("\u{201c}{title}\u{201d}: {body}")
        } else {
            let port = state.config.listeners.local.port;
            format!("{body} [Open page](http://127.0.0.1:{port}/visual/{page})")
        };
        let tag = crate::session_needs_you::add_ghostex_item(
            state,
            &db,
            &repo,
            &project_id,
            &session_id,
            title,
            &detail,
        )
        .ok()?;
        Some(DeliveryPing {
            project_id,
            session_id,
            tag,
        })
    });
    if ping.is_none()
        && !publish_failure(state, &db, record, id, key, title, body, project, session)
    {
        return;
    }
    let saved = update_answer_delivery(&state.paths.root_dir, id, key, |job| {
        if job.failure.as_deref() != Some(reason) {
            return false;
        }
        job.notice_raised = true;
        job.ping = ping.clone();
        true
    });
    if matches!(saved, Ok(None)) {
        if let Some(ping) = &ping {
            clear_ping(state, &db, &repo, ping);
        }
    }
}

fn clear_ping(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &crate::domain::DomainRepository<'_>,
    ping: &DeliveryPing,
) {
    let _ = crate::session_needs_you::drop_ghostex_item(
        state,
        db,
        repo,
        &ping.project_id,
        &ping.session_id,
        &ping.tag,
    );
}

/// Takes back the notice of a failed send that no longer stands: its item in Pings, or the
/// ordinary notification a removed chat got.
pub(super) fn clear_notice(state: &AppState, id: &str, key: &str, job: Option<Delivery>) {
    clear_raised(state, &notice_id(id, key), job.and_then(|job| job.ping));
}

fn clear_raised(state: &AppState, event_id: &str, ping: Option<DeliveryPing>) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    if let Some(ping) = ping {
        let repo = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
        clear_ping(state, &db, &repo, &ping);
    }
    if db
        .execute(
            "DELETE FROM notification_feed WHERE attentionEventId = ?1",
            [event_id],
        )
        .unwrap_or_default()
        > 0
    {
        crate::notification_feed::api::broadcast_notification_feed_changed(state);
    }
}

/// A removed chat on a computer with no Chief still has an ordinary failed-send notification.
#[allow(clippy::too_many_arguments)]
fn publish_failure(
    state: &AppState,
    db: &rusqlite::Connection,
    record: &Value,
    id: &str,
    key: &str,
    title: &str,
    body: String,
    project_id: Option<String>,
    session_id: Option<String>,
) -> bool {
    use crate::notification_feed::store::{
        insert_row_superseding_nothing, NewNotificationFeedRow, NOTIFICATION_FEED_KIND_SEND_FAILED,
    };
    let event_id = notice_id(id, key);
    if db
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM notification_feed WHERE attentionEventId = ?1)",
            [&event_id],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
    {
        return true;
    }
    let result = insert_row_superseding_nothing(
        db,
        NewNotificationFeedRow {
            project_id: project_id.unwrap_or_else(|| "live-pages".to_string()),
            session_id: session_id.unwrap_or_else(|| id.to_string()),
            kind: NOTIFICATION_FEED_KIND_SEND_FAILED,
            title: title.to_string(),
            subtitle: record["title"].as_str().unwrap_or("Live page").to_string(),
            body,
            agent_name: None,
            attention_event_id: Some(event_id),
        },
    );
    if result.is_ok() {
        crate::notification_feed::api::broadcast_notification_feed_changed(state);
    }
    result.is_ok()
}

fn notice_id(id: &str, key: &str) -> String {
    format!("live-page-delivery:{id}:{key}")
}

pub(crate) async fn shared_status(state: &AppState, id: &str, key: uuid::Uuid) -> Option<Value> {
    let root = state.paths.root_dir.clone();
    let (id, key) = (id.to_string(), key.to_string());
    tokio::task::spawn_blocking(move || {
        let record = read_record(&root, &id)?;
        let entry = record["outsideAnswers"]
            .as_array()?
            .iter()
            .find(|entry| entry["deliveryId"].as_str() == Some(key.as_str()))?;
        let job = &record["answerDeliveries"][&key];
        Some(json!({
            "ok": true, "by": entry["by"], "answeredAt": entry["answeredAt"],
            "answers": entry["answers"], "failure": job["failure"],
            "deliveryPending": !job.is_null() && job["failure"].is_null(),
        }))
    })
    .await
    .ok()
    .flatten()
}

#[crate::one_copy]
pub(crate) async fn retry(state: Arc<AppState>, id: String, key: String) -> (StatusCode, Value) {
    let root = state.paths.root_dir.clone();
    let (page_id, delivery_id) = (id.clone(), key.clone());
    let reset = tokio::task::spawn_blocking(move || {
        let mut ping = None;
        let reset = update_answer_delivery(&root, &page_id, &delivery_id, |job| {
            if job.failure.take().is_none() {
                return false;
            }
            job.attempts = 0;
            job.next_at = 0;
            job.sent_at_ms = next_sent_at_ms();
            job.notice_raised = false;
            ping = job.ping.take();
            true
        });
        reset.map(|job| (job, ping))
    })
    .await;
    match reset {
        Ok(Ok((Some(_), ping))) => {
            // A failure can be visible while its worker is still publishing the notice.
            // Wait for that worker to leave before starting this retry and clearing its notice.
            tokio::spawn(async move {
                let guard = loop {
                    let identity = (id.clone(), key.clone());
                    if active().lock().unwrap().insert(identity.clone()) {
                        break Active(identity);
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                };
                let data = (state.clone(), notice_id(&id, &key));
                let _ =
                    tokio::task::spawn_blocking(move || clear_raised(&data.0, &data.1, ping)).await;
                run(state, guard).await;
            });
            (StatusCode::OK, json!({"ok": true, "deliveryPending": true}))
        }
        Ok(Ok((None, _))) => (
            StatusCode::CONFLICT,
            json!({"ok": false, "error": "These answers are not waiting to be sent again."}),
        ),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"ok": false, "error": "Could not send the saved answers again."}),
        ),
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;

    const PAGE: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    fn sent(at: i64) -> Delivery {
        let mut job = Delivery::new("words".into(), true);
        job.sent_at_ms = at;
        job
    }

    fn me(page: &str, key: &str) -> (String, String) {
        (page.to_string(), key.to_string())
    }

    fn waits_for(record: &Value, key: &str, at: i64, line: &Line) -> Vec<String> {
        let mut keys: Vec<String> = earlier_sends(record, &me(PAGE, key), at, line)
            .into_iter()
            .map(|(_, key)| key)
            .collect();
        keys.sort();
        keys
    }

    /// "a", then "b", to a chat out of reach: "b" waits for as long as "a" is tried.
    #[test]
    fn a_later_send_waits_until_the_earlier_one_arrived_or_failed_for_good() {
        let (mut a, b) = (sent(1), sent(2));
        a.attempts = 3;
        a.next_at = i64::MAX;
        let mut record =
            json!({"sessionRef": "S:P:G", "answerDeliveries": {"card-a": a, "card-b": b}});
        let line = Line::new();
        assert_eq!(waits_for(&record, "card-b", 2, &line), ["card-a"]);
        assert!(waits_for(&record, "card-a", 1, &line).is_empty());
        record["answerDeliveries"]["card-a"]["failure"] = json!("out of reach");
        assert!(waits_for(&record, "card-b", 2, &line).is_empty());
        // Sent in the same millisecond, only one of them waits.
        record["answerDeliveries"] = json!({"card-a": sent(1), "card-b": sent(1)});
        assert_eq!(waits_for(&record, "card-b", 1, &line), ["card-a"]);
        assert!(waits_for(&record, "card-a", 1, &line).is_empty());
    }

    /// "Try again" on the first while the second waits for it: the second goes, then the first.
    #[test]
    fn a_failed_send_that_is_tried_again_goes_behind_the_ones_that_waited_for_it() {
        let mut record = json!({
            "sessionRef": "S:P:G",
            "answerDeliveries": {"card-a": sent(1), "card-b": sent(2)},
        });
        let line = Line::new();
        assert_eq!(waits_for(&record, "card-b", 2, &line), ["card-a"]);
        record["answerDeliveries"]["card-a"] = json!(sent(3));
        assert!(waits_for(&record, "card-b", 2, &line).is_empty());
        assert_eq!(waits_for(&record, "card-a", 3, &line), ["card-b"]);
        record["answerDeliveries"] = json!({"card-a": sent(3)});
        assert!(waits_for(&record, "card-a", 3, &line).is_empty());
    }

    #[test]
    fn a_card_that_can_be_unsent_keeps_its_place_and_a_live_page_request_has_none() {
        let mut held = sent(1);
        held.held = true;
        let record = json!({
            "sessionRef": "S:P:G",
            "answerDeliveries": {"card-a": held, "explain-a": held, "card-b": sent(2)},
        });
        assert_eq!(waits_for(&record, "card-b", 2, &Line::new()), ["card-a"]);
    }

    #[test]
    fn sends_from_another_page_count_only_for_the_same_chat() {
        let record = json!({"sessionRef": "S:P:G", "answerDeliveries": {"card-b": sent(5)}});
        let place = |chat: &str, sent_at_ms: i64| Place {
            chat: chat.to_string(),
            sent_at_ms,
            trying_since: None,
        };
        let line = Line::from([
            (me(OTHER, "owner"), place("S:P:G", 3)),
            (me(OTHER, "card-later"), place("S:P:G", 7)),
            (me(OTHER, "card-else"), place("S:P:H", 1)),
            (me(PAGE, "card-b"), place("S:P:G", 5)),
        ]);
        assert_eq!(waits_for(&record, "card-b", 5, &line), ["owner"]);
    }

    /// A chat that never takes its text must not hold up what was sent later for good.
    #[test]
    fn a_try_that_hangs_holds_up_nobody_but_the_pause_between_two_tries_does() {
        let now = Instant::now();
        let mut place = Place {
            chat: "S:P:G".to_string(),
            sent_at_ms: 1,
            trying_since: Some(now),
        };
        assert!(!hangs(&place, now + HANGS));
        assert!(hangs(&place, now + HANGS + Duration::from_secs(1)));
        place.trying_since = None;
        assert!(!hangs(&place, now + HANGS * 10));
    }

    #[test]
    fn a_job_without_a_worker_holds_up_nobody() {
        let job = me(PAGE, "card-nobody-works-on");
        take_place(&job, "S:P:G".into(), 1);
        assert!(!holds_up(&job));
        active().lock().unwrap().insert(job.clone());
        assert!(holds_up(&job));
        note_try(&job, true);
        assert!(holds_up(&job));
        drop(Active(job.clone()));
        assert!(!holds_up(&job));
        assert!(!line().lock().unwrap().contains_key(&job));
    }

    /// Two Sends made in the same millisecond still keep their order.
    #[test]
    fn two_deliveries_made_together_get_increasing_sent_times() {
        let first = Delivery::new("a".into(), true);
        let second = Delivery::new("b".into(), true);
        assert!(first.sent_at_ms < second.sent_at_ms);
    }
}
