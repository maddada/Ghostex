//! Closes a coordinator's finished workers by themselves: two hours after a worker was marked done
//! and nothing happened in it since, what it still needs from the user goes to the Inbox, then its
//! session closes. The rules, and the user's decision, are in coordinators/finished_workers.rs.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! gxserver keeps the clock, so workers close with the app closed. A worker on another computer is
//! read, checked and closed by that computer's gxserver (`/api/finishedWorkers`), which alone can see
//! its folders and transcript; one that is too old to answer keeps its workers open. The Inbox
//! question is stored before the close, so a crash between the two never loses it, and `askedFor`
//! keeps the next pass from asking twice.
//! SEE-ALSO: server/src/server/session_keep_open.rs (what keeps a worker open),
//! server/src/server/subworker_runtime.rs (a worker's own subworkers, which close under their rule).

use super::*;

use std::collections::{HashMap, HashSet};

use super::session_keep_open::KeepsWorker;
use crate::coordinators::{
    self, FinishedMark, FinishedWorker, FinishedWorkerKey, OpenPoint, SessionKey, WorkThread,
    FINISHED_WORKERS_ENDPOINT,
};
use crate::ids::create_global_session_ref;
use crate::security::Principal;

const TICK: Duration = Duration::from_secs(60);
/// After a start, sessions, hooks and other computers settle first.
const FIRST_TICK_AFTER: Duration = Duration::from_secs(120);
/// A worker that must stay is looked at again after this; one with unmerged work, which asks GitHub,
/// after the longer time.
const RETRY_MS: i64 = 5 * 60_000;
const UNMERGED_RETRY_MS: i64 = 30 * 60_000;

/// A check there runs git and asks GitHub, one after the other.
const REMOTE_LOOK_TIMEOUT: Duration = Duration::from_secs(180);
/// How many workers here one pass looks into (their folders, chat and pull requests) and closes, at
/// most, so a pile of old ones goes a few at a time.
const LOOKS_PER_PASS: usize = 8;
const CLOSES_PER_PASS: usize = 3;
const NO_ANSWER: &str = "its computer did not answer";

type RetryAt = HashMap<FinishedWorkerKey, i64>;

/// What one worker's look came to.
enum Look {
    /// Closed, now or before.
    Closed,
    NotYet,
    /// It must stay open for now, and why.
    Kept(String),
    /// It has work that is not merged: what, in words.
    Unmerged(String),
    /// It may close once these are in the Inbox.
    Ready(Vec<OpenPoint>),
}

fn mark(
    db: &rusqlite::Connection,
    worker: &FinishedWorker,
    mark: FinishedMark,
) -> Result<(), DomainStateError> {
    coordinators::mark_finished_worker(db, &worker.key, mark, &worker.done_at)
}

/// Its session is closed or gone.
fn is_closed(repository: &DomainRepository<'_>, key: &SessionKey) -> bool {
    match repository.get_session(&key.0, &key.1) {
        Ok(Some(session)) => crate::presentation::effective_lifecycle_state(&session) == "stopped",
        Ok(None) => true,
        Err(_) => false,
    }
}

pub(crate) fn start_finished_worker_runtime(state: Arc<AppState>) {
    // Apart, so a computer that answers slowly never holds up the ones here.
    for remote in [false, true] {
        let state = state.clone();
        let retry_at = Arc::new(Mutex::new(RetryAt::new()));
        let mut shutdown = state.shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut wait = FIRST_TICK_AFTER;
            loop {
                tokio::select! {
                    _ = shutdown.recv() => break,
                    _ = tokio::time::sleep(wait) => {}
                }
                wait = TICK;
                let (state, retry_at) = (state.clone(), retry_at.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    let mut retry_at = retry_at
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    tick(&state, &mut retry_at, remote)
                })
                .await;
            }
        });
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn tick(state: &AppState, retry_at: &mut RetryAt, remote: bool) -> Option<()> {
    let db = open_gxserver_database(&state.paths).ok()?;
    if !coordinators::closes_finished_workers(&state.paths) {
        return coordinators::forget_finished_since(&db).ok();
    }
    let since = coordinators::finished_since(&db).ok()?;
    if !remote {
        super::finished_worker_backlog::mark_old_workers(state, &db, &since)?;
    }
    let workers = coordinators::list_finished_workers(&db, &since).ok()?;
    retry_at.retain(|key, _| workers.iter().any(|worker| worker.key == *key));
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    // One that does not answer is not asked about its other workers in this pass.
    let mut silent = HashSet::new();
    let (mut looks, mut closes) = (0, 0);
    for worker in workers.iter().filter(|worker| worker.is_remote() == remote) {
        // Seen closed at once, so one that is opened again before it was due stays open.
        let key = worker.session_key();
        if !remote && is_closed(&repository, &key) {
            let _ = mark(&db, worker, FinishedMark::Closed);
            continue;
        }
        if retry_at.get(&worker.key).is_some_and(|at| now_ms() < *at) {
            continue;
        }
        if !remote && (looks >= LOOKS_PER_PASS || closes >= CLOSES_PER_PASS) {
            continue;
        }
        let look = match remote {
            true if silent.contains(&worker.key.0) => continue,
            true => match ask_computer(worker, false) {
                Some(Look::Closed) => Look::Closed,
                // Its last activity there may be older than the finish here.
                Some(_) if !worker.is_due(None, now_ms()) => Look::NotYet,
                Some(look) => look,
                None => {
                    silent.insert(worker.key.0.clone());
                    Look::Kept(NO_ANSWER.into())
                }
            },
            false => look_at(state, &db, &key, Some(worker)),
        };
        let look = match look {
            Look::Ready(points) => settle(state, &db, worker, points),
            other => other,
        };
        looks += usize::from(!matches!(look, Look::NotYet));
        closes += usize::from(matches!(look, Look::Closed));
        match look {
            Look::Closed => {
                let _ = mark(&db, worker, FinishedMark::Closed);
            }
            Look::NotYet if remote => {
                retry_at.insert(worker.key.clone(), now_ms() + RETRY_MS);
            }
            Look::NotYet | Look::Ready(_) => {}
            Look::Kept(reason) => {
                retry_at.insert(worker.key.clone(), now_ms() + RETRY_MS);
                log(state, "finishedWorkerKept", worker, Some(reason));
            }
            Look::Unmerged(what) => {
                tell_unmerged(&db, worker, &what);
                retry_at.insert(worker.key.clone(), now_ms() + UNMERGED_RETRY_MS);
                log(state, "finishedWorkerKept", worker, Some(what));
            }
        }
    }
    Some(())
}

/// A session on this computer: is it time, may it close, and what does it still need. `worker` is
/// its record when its coordinator is here too.
fn look_at(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &SessionKey,
    worker: Option<&FinishedWorker>,
) -> Look {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    if is_closed(&repository, key) {
        return Look::Closed;
    }
    let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
        return Look::Kept("its record can't be read".into());
    };
    let now = now_ms();
    let last_active = super::session_auto_park::auto_park_activity_ms(
        &session,
        &crate::presentation::now_iso(),
        state.client_presence.session_used_at_ms(&key.0, &key.1),
    );
    let due = match worker {
        Some(worker) => worker.is_due(last_active, now),
        // Its coordinator's computer counted from the finish.
        None => last_active.is_none_or(|at| now - at >= coordinators::CLOSE_AFTER_MS),
    };
    if !due {
        return Look::NotYet;
    }
    if let Some(reason) = protected(state, db, &repository, &session) {
        return Look::Kept(reason);
    }
    if let Some(reason) = super::session_keep_open::worker_keep_open_reason(db, &repository, key) {
        return match reason {
            KeepsWorker::State(reason) => Look::Kept(reason.into()),
            KeepsWorker::Work(what) => Look::Unmerged(what),
        };
    }
    let Some(report) = crate::notification_feed::body::last_report_markdown(&session) else {
        return Look::Kept("its last message can't be read".into());
    };
    let repo = repository
        .get_project(&key.0)
        .ok()
        .flatten()
        .and_then(|project| crate::session_links::session_repo(&project, &session));
    Look::Ready(
        coordinators::open_points(&report, repo.as_deref())
            .into_iter()
            .filter(|point| {
                !coordinators::is_settled(point, |link| {
                    super::session_keep_open::link_is_finished(&session, link)
                })
            })
            .collect(),
    )
}

/// The rules every chat Ghostex closes by itself goes through (pins, tags, automations, reminders,
/// approvals, messages on their way, …), and whether someone looks at it now.
fn protected(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Option<String> {
    let now = crate::presentation::now_iso();
    let report = crate::cleanup::inspect_session_protection(state, db, repository, session, &now);
    if !report.eligible {
        let holds = report.reasons.iter().find(|reason| {
            !matches!(
                reason.as_str(),
                // Being awake or not looked at yet is no reason to stay, and a line of work goes on
                // without its finished worker. Whether it works or asks is checked on its own.
                "activeOrUnknownLifecycle" | "activeSession:attention" | "attachedToOpenWorkItem"
            )
        });
        if let Some(reason) = holds {
            return Some(reason.clone());
        }
    }
    if crate::presentation::effective_lifecycle_state(session) == "sleeping" {
        return None;
    }
    let seen = crate::zmx::provider_zmx_session_name(session)
        .ok()
        .and_then(|name| crate::zmx::zmx_session_has_visible_client(&name));
    (seen != Some(false)).then(|| "someone has it on screen".to_string())
}

/// The coordinator's half: nothing of the worker is still asked, its open points go to the Inbox,
/// then it closes.
fn settle(
    state: &AppState,
    db: &rusqlite::Connection,
    worker: &FinishedWorker,
    points: Vec<OpenPoint>,
) -> Look {
    let thread = WorkThread {
        server_id: worker.key.0.clone(),
        project_id: worker.key.1.clone(),
        session_id: worker.key.2.clone(),
    };
    let Ok(items) = coordinators::list_work_items(db, &worker.coordinator) else {
        return Look::Kept("its coordinator's work can't be read".into());
    };
    // What it asked itself before it finished; the ones filed below come after.
    let asks = items
        .iter()
        .filter(|item| item.dropped_at.is_none())
        .flat_map(|item| &item.asks)
        .any(|ask| {
            ask.is_open()
                && ask.asked_at < worker.done_at
                && ask.from_thread.as_ref() == Some(&thread)
        });
    if asks
        || (!worker.is_remote()
            && coordinators::unshown_page_title_for_thread(
                db,
                &worker.coordinator,
                &worker.session_key(),
            )
            .is_some())
    {
        return Look::Kept("a question of it is open".into());
    }
    if worker.asked_for.as_deref() != Some(worker.done_at.as_str()) {
        let since = worker.reported_at.as_deref().unwrap_or(&worker.done_at);
        let (theirs, points): (Vec<_>, Vec<_>) = points
            .into_iter()
            .filter(|point| {
                !coordinators::is_asked_already(
                    point,
                    &items,
                    |item| item.threads.contains(&thread),
                    since,
                )
            })
            .partition(|point| point.for_coordinator);
        // Nothing from before the update fills the Inbox.
        if worker.is_old && (!theirs.is_empty() || !points.is_empty()) {
            return Look::Kept("it finished long ago and still names something to do".into());
        }
        if !file_points(state, db, worker, &thread, &points) {
            return Look::Kept("its open points could not be added to the Inbox".into());
        }
        for point in &theirs {
            coordinators::record_coordinator_digest(
                db,
                &worker.coordinator,
                &format!(
                    "Finished worker \"{}\" closed. It left this for you: {}",
                    worker.title, point.detail
                ),
            );
        }
    }
    // Picked up again while this ran.
    if coordinators::done_at_now(db, &worker.key).ok().flatten() != Some(worker.done_at.clone()) {
        return Look::NotYet;
    }
    let closed = match worker.is_remote() {
        true => matches!(ask_computer(worker, true), Some(Look::Closed)),
        false => {
            let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
            super::session_keep_open::is_still_quiet(db, &repository, &worker.session_key())
                && super::session_keep_open::close_by_itself(
                    state,
                    &worker.session_key(),
                    "workerFinished",
                    &create_global_session_ref(
                        state.metadata.server_id.as_str(),
                        &worker.coordinator.0,
                        &worker.coordinator.1,
                    ),
                )
        }
    };
    if !closed {
        return Look::Kept("it did not close".into());
    }
    log(state, "finishedWorkerClosed", worker, None);
    Look::Closed
}

/// Puts the points in the coordinator's Inbox and remembers it, all or none. Whether they are there.
fn file_points(
    state: &AppState,
    db: &rusqlite::Connection,
    worker: &FinishedWorker,
    thread: &WorkThread,
    points: &[OpenPoint],
) -> bool {
    let answer_goes = if worker.is_remote() {
        "Your answer goes to its coordinator."
    } else {
        "Your answer opens it again."
    };
    let file = || -> Result<(), DomainStateError> {
        let failed = |error: rusqlite::Error| {
            DomainStateError::corrupt_state(format!("Adding to the Inbox failed: {error}"))
        };
        db.execute_batch("SAVEPOINT finished_worker")
            .map_err(failed)?;
        for point in points {
            crate::session_needs_you::add_left_over_ask(
                db,
                &worker.coordinator,
                thread,
                &worker.title,
                &point.title,
                format!(
                    "{}\n\nFrom \"{}\", which finished and was closed. {answer_goes}",
                    point.explanation(),
                    worker.title
                )
                .trim_start(),
            )?;
        }
        mark(db, worker, FinishedMark::Asked)?;
        db.execute_batch("RELEASE finished_worker").map_err(failed)
    };
    if let Err(error) = file() {
        let _ = db.execute_batch("ROLLBACK TO finished_worker; RELEASE finished_worker");
        log(
            state,
            "finishedWorkerInboxFailed",
            worker,
            Some(error.message),
        );
        return false;
    }
    if !points.is_empty() {
        let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
        for (project_id, session_id) in coordinators::refresh_coordinator_panels(db, &repository) {
            let _ = schedule_presentation_session_delta(
                state,
                db,
                &repository,
                &project_id,
                &session_id,
            );
            coordinator_runtime::republish_session_chat(state, &project_id, &session_id);
        }
    }
    true
}

/// Its coordinator hears once, with its next message, what keeps the worker open.
fn tell_unmerged(db: &rusqlite::Connection, worker: &FinishedWorker, what: &str) {
    if worker.is_old || worker.held_for.as_deref() == Some(worker.done_at.as_str()) {
        return;
    }
    coordinators::record_coordinator_digest(
        db,
        &worker.coordinator,
        &format!("Finished worker \"{}\" stays open: {what}.", worker.title),
    );
    let _ = mark(db, worker, FinishedMark::Held);
}

/// Asks the worker's own computer: `None` when it is away, too old or without agent access.
fn ask_computer(worker: &FinishedWorker, close: bool) -> Option<Look> {
    let computer = crate::connected_computers::find(&worker.key.0)
        .filter(|computer| computer.agent_access && computer.waiting.is_none())?;
    let answer = coordinator_remote_runtime::remote_rpc_within(
        &computer,
        FINISHED_WORKERS_ENDPOINT,
        json!({ "projectId": worker.key.1, "sessionId": worker.key.2, "close": close }),
        REMOTE_LOOK_TIMEOUT,
    )?;
    Some(match answer["state"].as_str() {
        Some("closed") => Look::Closed,
        Some("notYet") => Look::NotYet,
        Some("ready") => Look::Ready(serde_json::from_value(answer["points"].clone()).ok()?),
        state => {
            let reason = answer["reason"].as_str().unwrap_or("it stays").to_string();
            match state {
                Some("unmerged") => Look::Unmerged(reason),
                _ => Look::Kept(reason),
            }
        }
    })
}

/// `/api/finishedWorkers`: BLOCKING. Looks at a worker here of a coordinator on the calling computer
/// and, with `close`, closes it when it may.
pub(super) fn answer_computer(
    state: &AppState,
    caller: &Principal,
    body: &Value,
) -> Result<Value, DomainStateError> {
    let params = crate::domain::read_domain_rpc_params(body)?;
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let key: SessionKey = (text("projectId"), text("sessionId"));
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let Some(session) = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&key.0, &key.1)?
    else {
        return Ok(json!({ "state": "closed" }));
    };
    let coordinator = Some(&session)
        .and_then(coordinators::remote_coordinator_of_session)
        .filter(|coordinator| {
            matches!(caller, Principal::Peer { server_id, .. }
                if coordinator.split(':').next() == Some(server_id.as_str()))
        })
        .ok_or_else(|| {
            DomainStateError::not_found("That session is not a worker of a coordinator there.")
        })?;
    let look = match look_at(state, &db, &key, None) {
        Look::Ready(_) if params.get("close").and_then(Value::as_bool) == Some(true) => {
            if super::session_keep_open::close_by_itself(
                state,
                &key,
                "workerFinished",
                &coordinator,
            ) {
                Look::Closed
            } else {
                Look::Kept("it did not close".into())
            }
        }
        look => look,
    };
    Ok(match look {
        Look::Closed => json!({ "state": "closed" }),
        Look::NotYet => json!({ "state": "notYet" }),
        Look::Kept(reason) => json!({ "state": "kept", "reason": reason }),
        Look::Unmerged(what) => json!({ "state": "unmerged", "reason": what }),
        Look::Ready(points) => json!({ "state": "ready", "points": points }),
    })
}

fn log(state: &AppState, event: &str, worker: &FinishedWorker, reason: Option<String>) {
    let entry = crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Info,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({
            "serverId": worker.key.0,
            "projectId": worker.key.1,
            "sessionId": worker.key.2,
            "reason": reason,
        })),
    };
    let _ = if event == "finishedWorkerKept" {
        state.logger.log_routine(
            crate::logging::DiagnosticLogScenario::ServerLifecycle,
            entry,
        )
    } else {
        // A chat that closed by itself can always be traced.
        state.logger.log_record(entry)
    };
}
