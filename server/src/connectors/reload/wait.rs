//! A chat's connectors reload: at once while it is idle, else once its current reply ends. While
//! it waits, `RELOAD_KEY` says so on the chat's frames, which the chat shows as a card while it
//! works. The reload restarts the agent on its own conversation (send_heal.rs `cycle_session`), so
//! it never cuts into work: it waits while the agent works, compacts or asks something, while
//! messages wait in the queue, while background tasks run that a restart would end, and while a chat
//! Ghostex moved or continued has not answered yet (accounts/carry_on.rs).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_chat_compacting::SessionChatCompactingPublisher;
use crate::storage::open_gxserver_database;

use super::RELOAD_KEY;

/// How often a waiting reload looks at the agent at first.
const POLL: Duration = Duration::from_secs(2);
/// How often a waiting reload looks after the reply has been running for a while.
const SLOW_POLL: Duration = Duration::from_secs(15);
/// When to switch from `POLL` to `SLOW_POLL`.
const SLOW_AFTER: Duration = Duration::from_secs(120);

/// Why `reload_when_idle` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReloadOutcome {
    /// Reloaded, or no longer needed (session gone or not running): clear any waiting mark.
    Done,
    /// gxserver is shutting down: leave `RELOAD_KEY` in place so `resume_waiting_reloads` picks it
    /// up on the next start.
    Stopping,
}

/// What a reload request did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Requested {
    /// The chat isn't running: its next start loads the connectors as they are then.
    NotRunning,
    /// Started (at once when idle, after the reply when busy).
    Started,
}

fn running() -> &'static Mutex<HashSet<String>> {
    static RUNNING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    RUNNING.get_or_init(Mutex::default)
}

fn read_session(state: &AppState, project_id: &str, session_id: &str) -> Result<Option<Value>, ()> {
    let db = open_gxserver_database(&state.paths).map_err(|_| ())?;
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project_id, session_id)
        .map_err(|_| ())
}

fn set_waiting(state: &AppState, project_id: &str, session_id: &str, waiting: bool) {
    let publisher = SessionChatCompactingPublisher::new(state);
    if waiting {
        publisher.replace_marker(
            project_id,
            session_id,
            RELOAD_KEY,
            &json!({ "pending": true }).to_string(),
            false,
        );
    } else {
        publisher.publish_marker(project_id, session_id, RELOAD_KEY, None);
    }
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
}

fn is_waiting(session: &Value) -> bool {
    super::connectors_reload_state(session).pending
}

/// Reloads the chat's connectors: at once when it is idle, after its reply when it is busy.
pub(super) fn request(state: &AppState, project_id: &str, session_id: &str) -> Requested {
    let running_now = read_session(state, project_id, session_id)
        .ok()
        .flatten()
        .is_some_and(|session| session["lifecycleState"].as_str() == Some("running"));
    if !running_now {
        return Requested::NotRunning;
    }
    spawn(state, project_id, session_id);
    Requested::Started
}

struct RunningGuard(String);

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if let Ok(mut running) = running().lock() {
            running.remove(&self.0);
        }
    }
}

fn spawn(state: &AppState, project_id: &str, session_id: &str) {
    let key = format!("{project_id}|{session_id}");
    if !running()
        .lock()
        .is_ok_and(|mut running| running.insert(key.clone()))
    {
        return;
    }
    let state = state.clone();
    let (project_id, session_id) = (project_id.to_string(), session_id.to_string());
    tokio::spawn(async move {
        let _running_guard = RunningGuard(key);
        match reload_when_idle(&state, &project_id, &session_id).await {
            Ok(ReloadOutcome::Stopping) => {
                return;
            }
            Ok(ReloadOutcome::Done) => {}
            Err(why) => {
                let state_rec = state.clone();
                let project_rec = project_id.clone();
                let session_rec = session_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    crate::session_chat_send_diagnostics::record_send_recovery(
                        &state_rec,
                        "sessionConnectorsReloadFailed",
                        &project_rec,
                        &session_rec,
                        &why,
                        &[],
                    );
                })
                .await;
            }
        }
        let state_clear = state.clone();
        let project_clear = project_id.clone();
        let session_clear = session_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if read_session(&state_clear, &project_clear, &session_clear)
                .ok()
                .flatten()
                .is_some_and(|session| is_waiting(&session))
            {
                set_waiting(&state_clear, &project_clear, &session_clear, false);
            }
        })
        .await;
    });
}

/// gxserver start: the reloads that were waiting when it stopped wait again.
pub(crate) fn resume_waiting_reloads(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(mut statement) = db.prepare(
        "SELECT projectId, sessionId FROM sessions WHERE json_extract(runtimeSettingsJson, ?1) IS NOT NULL",
    ) else {
        return;
    };
    let waiting: Vec<(String, String)> = statement
        .query_map([format!("$.{RELOAD_KEY}")], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default();
    for (project_id, session_id) in waiting {
        spawn(state, &project_id, &session_id);
    }
}

async fn reload_when_idle(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<ReloadOutcome, String> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    let mut shutdown = state.shutdown_tx.subscribe();
    let started = std::time::Instant::now();
    loop {
        let poll = if started.elapsed() >= SLOW_AFTER {
            SLOW_POLL
        } else {
            POLL
        };
        let session = {
            let state = state.clone();
            let project_id = project_id.to_string();
            let session_id = session_id.to_string();
            tokio::task::spawn_blocking(move || read_session(&state, &project_id, &session_id))
                .await
                .unwrap_or(Err(()))
        };
        let session = match session {
            Ok(Some(session)) => session,
            Ok(None) => return Ok(ReloadOutcome::Done),
            Err(()) => {
                tokio::select! {
                    _ = shutdown.recv() => return Ok(ReloadOutcome::Stopping),
                    () = tokio::time::sleep(poll) => continue,
                }
            }
        };
        // A chat that went to sleep loads its connectors fresh when it wakes.
        if session["lifecycleState"].as_str() != Some("running") {
            return Ok(ReloadOutcome::Done);
        }
        let target = {
            let state = state.clone();
            let params = params.clone();
            tokio::task::spawn_blocking(move || {
                crate::session_chat_send::resolve_session_chat_send_target(
                    &state,
                    &params,
                    "connectorsReload",
                )
            })
            .await
            .map_err(|error| error.to_string())?
        };
        let target = match target {
            Ok(target) => target,
            Err(error) if error.code == "internalError" => {
                tokio::select! {
                    _ = shutdown.recv() => return Ok(ReloadOutcome::Stopping),
                    () = tokio::time::sleep(poll) => continue,
                }
            }
            Err(_) => return Ok(ReloadOutcome::Done),
        };
        if !crate::session_chat_queue_runtime::has_conversation_to_resume(&target.session).await {
            return Err("The agent has nothing to come back to yet, so its connectors load with its first message.".to_string());
        }
        let has_queue = {
            let paths = state.paths.clone();
            let project_id = project_id.to_string();
            let session_id = session_id.to_string();
            tokio::task::spawn_blocking(move || {
                open_gxserver_database(&paths).is_ok_and(|db| {
                    crate::session_chat_queue::session_has_pending_session_chat_queue(
                        &db,
                        &project_id,
                        &session_id,
                    )
                })
            })
            .await
            .unwrap_or(false)
        };
        let busy = crate::accounts::carry_on::unanswered(&target.session).await
            || crate::session_chat_queue_runtime::agent_is_busy(&target.session).await
            || has_queue
            || crate::session_chat_queue_runtime::background_tasks_a_restart_would_end(&target)
                .await
                .is_some();
        if !busy {
            return restart(state, project_id, session_id)
                .await
                .map(|()| ReloadOutcome::Done);
        }
        if !is_waiting(&session) {
            let state = state.clone();
            let project_id = project_id.to_string();
            let session_id = session_id.to_string();
            let _ = tokio::task::spawn_blocking(move || {
                set_waiting(&state, &project_id, &session_id, true);
            })
            .await;
        }
        tokio::select! {
            _ = shutdown.recv() => return Ok(ReloadOutcome::Stopping),
            () = tokio::time::sleep(poll) => {}
        }
    }
}

async fn restart(state: &AppState, project_id: &str, session_id: &str) -> Result<(), String> {
    crate::session_chat_queue_runtime::cycle_session_explained(state, project_id, session_id)
        .await
        .map_err(|failure| format!("Ghostex couldn't reload the agent's connectors: {failure}"))?;
    crate::session_chat_agent_restart::note_agent_restarted(state, project_id, session_id);
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "sessionConnectorsReloaded",
        project_id,
        session_id,
        "Restarted the agent on its own conversation so it loads its connectors again.",
        &[],
    );
    Ok(())
}
