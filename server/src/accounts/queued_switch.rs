//! A switch to another saved account that waits for the agent's task to finish: the chat's
//! "Switch when finished" on a busy chat (`select` with `whenIdle: true`). The session keeps
//! working on its account; once it stops working the switch runs through the same manual `select`
//! a pick on an idle chat takes, so it restarts on the new account without sending anything.
//!
//! The wait is `runtimeSettings.accountSwitchQueued` on the session (`{ accountId, accountName,
//! provider, requestedAt }`, plus `failed` and `failedAt` once it could not happen), so it
//! survives a gxserver restart and reaches every chat through the chat state's
//! `accountSwitchQueued` key (session_chat_queue.rs). A switch picked now, Cancel switch
//! (`cancelQueuedSwitch`) or a closed chat drops it; removing or turning off its account, or an
//! account that cannot be used when the task ends, leaves `failed` for the chat to show until the
//! user closes it.
//!
//! CDXC:AgentProviders 2026-12-12 SEE-ALSO: packages/gx-chat-core/src/menus/busy_switch.rs (the
//! user's decision and the chat's cards), server/src/accounts/endpoint.rs (`select`,
//! `cancelQueuedSwitch`), server/src/server/agent_http.rs (`turn_ended` on a hook's working to
//! idle).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::{endpoint, launch, model::*};
use crate::domain::{
    repository::kept_session::{json_setting, read_frame_session},
    DomainRepository, DomainStateError,
};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// Runtime-settings key of the waiting switch.
pub(crate) const KEY: &str = "accountSwitchQueued";
/// Why a waiting switch was dropped when its account was removed.
pub(crate) const REMOVED: &str = "That account was removed from Ghostex.";
/// Why a waiting switch was dropped when its account was turned off.
pub(crate) const TURNED_OFF: &str = "That account was turned off in Settings.";
/// How often a waiting switch looks at the agent again when no hook woke it.
const POLL: Duration = Duration::from_secs(2);
/// The refusal `select` gives while the agent works: the task started again before the switch.
const STILL_WORKING: &str = "Stop the current turn before switching accounts.";

/// The session's waiting switch for the chat state, or `None`.
pub(crate) fn read(runtime: &Value) -> Option<Value> {
    json_setting(runtime, KEY)
}

fn runtime_of(session: &Value) -> Map<String, Value> {
    session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default()
}

/// Records a switch to `account_id` (or this computer's own login when `None`) for when the
/// session's task ends, refusing the accounts an immediate switch refuses. Picking the account the
/// session is already on drops the wait.
pub(crate) fn queue(
    repository: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    session: &Value,
    account_id: Option<&str>,
) -> Result<(), DomainStateError> {
    crate::agentbox::refuse_for_agentbox_session(session, "Switching the account")?;
    if launch::session_uses_own_login(provider, session) {
        return Err(DomainStateError::bad_request(
            endpoint::OWN_LOGIN_SWITCH_REFUSED,
        ));
    }
    let current = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty());
    let mut runtime = runtime_of(session);
    match account_id {
        Some(account_id) => {
            let account = endpoint::switch_target(registry, snapshot, provider, account_id)?;
            if current == Some(account_id) {
                runtime.remove(KEY);
            } else {
                runtime.insert(
                    KEY.into(),
                    json!({
                        "accountId": account.id,
                        "accountName": account.name,
                        "provider": provider,
                        "requestedAt": chrono::Utc::now().to_rfc3339(),
                    }),
                );
            }
        }
        None => {
            if current.is_none() {
                runtime.remove(KEY);
            } else {
                runtime.insert(
                    KEY.into(),
                    json!({
                        "useOwnLogin": true,
                        "accountName": "This computer's login",
                        "provider": provider,
                        "requestedAt": chrono::Utc::now().to_rfc3339(),
                    }),
                );
            }
        }
    }
    endpoint::update_session_members(repository, session, &runtime, &[KEY])?;
    Ok(())
}

/// Drops the session's waiting switch (or the note that it failed). `true` when there was one.
pub(crate) fn clear(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Result<bool, DomainStateError> {
    let stored = repository.get_session(
        session["projectId"].as_str().unwrap_or_default(),
        session["sessionId"].as_str().unwrap_or_default(),
    )?;
    if stored
        .as_ref()
        .and_then(|row| row.pointer(&format!("/runtimeSettings/{KEY}")))
        .is_none_or(Value::is_null)
    {
        return Ok(false);
    }
    let mut runtime = runtime_of(session);
    runtime.remove(KEY);
    endpoint::update_session_members(repository, session, &runtime, &[KEY])?;
    Ok(true)
}

/// Marks the waiting switch failed with `reason`, which the chat shows until the user closes it.
fn mark_failed(
    repository: &DomainRepository<'_>,
    session: &Value,
    reason: &str,
) -> Result<bool, DomainStateError> {
    let mut runtime = runtime_of(session);
    let Some(record) = runtime.get_mut(KEY).and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    if record.contains_key("failed") {
        return Ok(false);
    }
    record.insert("failed".into(), json!(reason));
    record.insert("failedAt".into(), json!(chrono::Utc::now().to_rfc3339()));
    endpoint::update_session_members(repository, session, &runtime, &[KEY])?;
    Ok(true)
}

/// The account was removed or turned off: every switch waiting for it fails with `reason`. Returns
/// the sessions changed, for the caller to publish.
pub(crate) fn drop_for_account(
    repository: &DomainRepository<'_>,
    account_id: &str,
    reason: &str,
) -> Result<Vec<Value>, DomainStateError> {
    let keys: Vec<(String, String)> = {
        let mut statement = repository
            .db
            .prepare_cached(
                "SELECT projectId, sessionId FROM sessions WHERE json_extract(runtimeSettingsJson, '$.accountSwitchQueued.accountId') = ?1",
            )
            .map_err(super::store::error)?;
        let rows = statement
            .query_map([account_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(super::store::error)?;
        rows.filter_map(Result::ok).collect()
    };
    let mut changed = Vec::new();
    for (project, session_id) in keys {
        if let Some(session) = repository.get_session(&project, &session_id)? {
            if mark_failed(repository, &session, reason)? {
                changed.push(session);
            }
        }
    }
    Ok(changed)
}

fn running_waiters() -> &'static Mutex<HashSet<(String, String)>> {
    static RUNNING: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    RUNNING.get_or_init(Mutex::default)
}

fn wake() -> &'static tokio::sync::Notify {
    static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();
    WAKE.get_or_init(tokio::sync::Notify::new)
}

/// A hook reported the agent's working state changed: waiting switches look at once instead of at
/// their next poll, so the switch lands before a queued message starts the next task.
pub(crate) fn turn_ended(project_id: &str, session_id: &str) {
    let key = (project_id.to_string(), session_id.to_string());
    let waiting = running_waiters()
        .lock()
        .is_ok_and(|running| running.contains(&key));
    if waiting {
        wake().notify_waiters();
    }
}

/// gxserver start: the switches that were waiting when it stopped wait again.
pub(crate) fn resume_waiting(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(mut statement) = db.prepare(
        "SELECT projectId, sessionId FROM sessions WHERE json_type(runtimeSettingsJson, '$.accountSwitchQueued') = 'object' AND json_extract(runtimeSettingsJson, '$.accountSwitchQueued.failed') IS NULL",
    ) else {
        return;
    };
    let waiting: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default();
    for (project_id, session_id) in waiting {
        spawn_waiter(state, &project_id, &session_id);
    }
}

/// Starts the wait for this session's switch, once per session.
pub(crate) fn spawn_waiter(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let key = (project_id.to_string(), session_id.to_string());
    if !running_waiters()
        .lock()
        .is_ok_and(|mut running| running.insert(key.clone()))
    {
        return;
    }
    let state = state.clone();
    runtime.spawn(async move {
        loop {
            switch_when_idle(&state, &key.0, &key.1).await;
            // A replacement could have arrived between our last read and retirement. Retire
            // under the same lock as queue(), or keep watching the replacement.
            let (owned, project, session) = (state.clone(), key.0.clone(), key.1.clone());
            let done = tokio::task::spawn_blocking(move || {
                let _gate = owned.accounts.mutation_gate();
                let pending = open_gxserver_database(&owned.paths)
                    .ok()
                    .and_then(|db| read_frame_session(&db, &project, &session, None))
                    .and_then(|session| read(&session["runtimeSettings"]))
                    .is_some_and(|q| {
                        (q.get("accountId").is_some()
                            || q.get("useOwnLogin").and_then(Value::as_bool) == Some(true))
                            && q.get("failed").is_none()
                    });
                if !pending {
                    if let Ok(mut running) = running_waiters().lock() {
                        running.remove(&(project, session));
                    }
                }
                !pending
            })
            .await
            .unwrap_or(true);
            if done {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
    });
}

enum Step {
    Wait,
    Done,
    /// Switch to this account (`None` for this computer's own login) now; the stored wait, to put
    /// back with a reason if it fails.
    Switch(Option<String>, Value),
}

/// What the waiting switch does now, read from the session as stored.
fn next_step(state: &AppState, project_id: &str, session_id: &str) -> Step {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Step::Wait;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let session = match repository.get_session(project_id, session_id) {
        Ok(Some(session)) => session,
        Ok(None) => return Step::Done,
        Err(_) => return Step::Wait,
    };
    let Some(record) = session
        .pointer(&format!("/runtimeSettings/{KEY}"))
        .and_then(Value::as_object)
    else {
        return Step::Done;
    };
    if record.contains_key("failed") {
        return Step::Done;
    }
    let use_own_login = record.get("useOwnLogin").and_then(Value::as_bool) == Some(true);
    let target = if use_own_login {
        None
    } else if let Some(account_id) = record.get("accountId").and_then(Value::as_str) {
        Some(account_id.to_string())
    } else {
        return Step::Done;
    };
    // A chat that was closed has no task to wait for and no agent to move.
    let lifecycle = crate::presentation::effective_lifecycle_state(&session);
    if !matches!(lifecycle.as_str(), "running" | "sleeping") {
        let _gate = state.accounts.mutation_gate();
        let Ok(Some(current)) = repository.get_session(project_id, session_id) else {
            return Step::Done;
        };
        if !matches!(
            crate::presentation::effective_lifecycle_state(&current).as_str(),
            "running" | "sleeping"
        ) && current.pointer("/runtimeSettings/accountSwitchQueued")
            == session.pointer("/runtimeSettings/accountSwitchQueued")
            && clear(&repository, &current).unwrap_or(false)
        {
            let _ = endpoint::publish(state, &repository, &session);
        }
        return Step::Done;
    }
    let working =
        crate::presentation::presentation_activity(&session, &chrono::Utc::now().to_rfc3339())
            == "working";
    // An agent asleep on a usage limit inside its turn switches now, as a pick would (endpoint.rs).
    if working && !super::reset_used::waits_at_usage_limit(state, &session) {
        return Step::Wait;
    }
    Step::Switch(target, Value::Object(record.clone()))
}

/// Waits until the agent stops working, then switches. A refusal leaves `failed` on the session.
async fn switch_when_idle(state: &AppState, project_id: &str, session_id: &str) {
    loop {
        let (owned, project, session) = (
            state.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        let step = tokio::task::spawn_blocking(move || next_step(&owned, &project, &session)).await;
        let (target, record) = match step {
            Ok(Step::Done) => return,
            Ok(Step::Switch(target, record)) => (target, record),
            Ok(Step::Wait) | Err(_) => {
                let notified = wake().notified();
                tokio::select! {
                    _ = notified => {}
                    _ = tokio::time::sleep(POLL) => {}
                }
                continue;
            }
        };
        let (owned, project, session) = (
            state.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        let expected = record.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            let mut params = Map::new();
            params.insert("operation".into(), json!("select"));
            params.insert("projectId".into(), json!(project));
            params.insert("sessionId".into(), json!(session));
            match target {
                Some(account_id) => {
                    params.insert("accountId".into(), json!(account_id));
                }
                None => {
                    params.insert("useOwnLogin".into(), json!(true));
                    params.insert(super::usage_only::USER_ASKED.into(), json!(true));
                }
            }
            endpoint::dispatch_checked(&owned, &params, Some(&expected)).map(|_| ())
        })
        .await;
        match outcome {
            Ok(Ok(())) => return,
            // The next task started between the look and the switch: wait for it too.
            Ok(Err(error)) if error.message == STILL_WORKING => {
                tokio::time::sleep(POLL).await;
            }
            Ok(Err(error)) => {
                let (owned, project, session) = (
                    state.clone(),
                    project_id.to_string(),
                    session_id.to_string(),
                );
                let _ = tokio::task::spawn_blocking(move || {
                    fail(&owned, &project, &session, record, &error.message)
                })
                .await;
                return;
            }
            Err(_) => return,
        }
    }
}

/// The switch could not happen: the session keeps its account and the chat says why.
fn fail(state: &AppState, project_id: &str, session_id: &str, record: Value, reason: &str) {
    let _gate = state.accounts.mutation_gate();
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    if session.pointer("/runtimeSettings/accountSwitchQueued") != Some(&record) {
        return;
    }
    if mark_failed(&repository, &session, reason).unwrap_or(false) {
        let _ = endpoint::publish(state, &repository, &session);
    }
}
