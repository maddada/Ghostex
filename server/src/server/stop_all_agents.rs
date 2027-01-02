//! Quit All Agents keeps the app and this server up. Use the ordinary explicit Sleep path so
//! teardown, account recovery, Native hosts and sidebar updates agree about the stop.
use super::{
    blocking_section, domain_error_response, handle_zmx_lifecycle_http, routed_json, AppState,
    RoutedResponse,
};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::storage::open_gxserver_database;
use axum::http::StatusCode;
use futures_util::{stream, StreamExt};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

const HOLD: &str = "quitAllAgents";
static STOPPING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

struct Stop(String);
impl Drop for Stop {
    fn drop(&mut self) {
        STOPPING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

pub(crate) fn stopping(repo: &DomainRepository<'_>) -> bool {
    STOPPING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(repo.db.path().unwrap_or(&repo.server_id))
}

pub(crate) fn held(row: &Value) -> bool {
    row["runtimeSettings"][HOLD] == true
}

fn local_agent(row: &Value) -> bool {
    row["kind"] == "agent"
        && !crate::agentbox::is_agentbox_session(row)
        && crate::claude_cloud::session_cloud_record(row).is_none()
}

pub(crate) fn check_start(
    repo: &DomainRepository<'_>,
    row: &Value,
) -> Result<(), DomainStateError> {
    if held(row) || (stopping(repo) && local_agent(row)) {
        return Err(DomainStateError::bad_request(
            "You quit all agents. Resume this chat to start it again.",
        ));
    }
    Ok(())
}

fn set_hold(repo: &DomainRepository<'_>, row: &Value, hold: bool) -> Result<(), DomainStateError> {
    if held(row) != hold {
        let mut settings = serde_json::Map::new();
        if hold {
            settings.insert(HOLD.into(), json!(true));
        }
        crate::accounts::endpoint::update_session_members(repo, row, &settings, &[HOLD])?;
    }
    Ok(())
}

// Only a direct request from the user's client releases a chat. Background jobs also call
// handle_zmx_lifecycle_http and the send handler, so those handlers cannot decide this.
pub(super) async fn resume(
    state: &AppState,
    caller: &Principal,
    path: &str,
    body: &Value,
) -> Result<(), DomainStateError> {
    if !caller.is_users_own_caller()
        && !matches!(
            caller,
            Principal::Peer {
                user_acted: Some(true),
                ..
            }
        )
    {
        return Ok(());
    }
    let params = &body["params"];
    let explicit = match path {
        "/api/wakeSession" => params["asleep"] != true && params["workspaceRestore"] != true,
        "/api/sendSessionChatMessage" => params["key"].is_null(),
        "/api/queueSessionChatPrompt" => params["comesBack"] != true,
        "/api/updateSessionChatQueuedPrompt" => params["retry"] == true,
        "/api/startSessionChatFirstMessage"
        | "/api/sendSessionChatQueuedPrompt"
        | "/api/answerSessionChatPrompt"
        | "/api/reloadSessionAgent"
        | "/api/switchSessionAgent"
        | "/api/switchDraftAgent"
        | "/api/switchSessionAcpToCli"
        | "/api/switchSessionCliToAcp" => true,
        "/api/agentAccounts" => matches!(
            params["operation"].as_str(),
            Some("switchSession" | "select" | "retryNow" | "continueWithModel" | "resumeRecovery")
        ),
        _ => false,
    };
    if !explicit {
        return Ok(());
    }
    let (Some(project), Some(session)) = (
        body["params"]["projectId"].as_str(),
        body["params"]["sessionId"].as_str(),
    ) else {
        return Ok(());
    };
    let (state, project, session) = (state.clone(), project.to_owned(), session.to_owned());
    blocking_section(move || {
        let db = open_gxserver_database(&state.paths).map_err(db_error)?;
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        resume_chat(&repo, &project, &session)
    })
    .await
}

// A card addressed to a coordinator can actually send the answer to its worker.
// Release only the recipient, once an authenticated user action has selected it.
pub(crate) fn resume_chat(
    repo: &DomainRepository<'_>,
    project: &str,
    session: &str,
) -> Result<(), DomainStateError> {
    if let Some(row) = repo.get_session(project, session)? {
        if held(&row) && stopping(repo) {
            return Err(DomainStateError::bad_request(
                "Agents are still stopping. Try again in a moment.",
            ));
        }
        set_hold(repo, &row, false)?;
    }
    Ok(())
}

fn db_error(e: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("Could not read chats. {e}"),
    }
}

// Recording Escape can settle the stored activity before the agent has actually
// stopped. Check the Native host, or the local terminal transcript, as well.
pub(super) async fn working(row: &Value) -> bool {
    let row = row.clone();
    blocking_section(move || {
        let project = row["projectId"].as_str().unwrap_or_default();
        let session = row["sessionId"].as_str().unwrap_or_default();
        if crate::acp::channel::live(project, session, "state").is_some() {
            // An unresponsive host is not proof that its turn has ended.
            return crate::acp::channel::channel_state_fresh(project, session)
                .and_then(|state| state["working"].as_bool())
                .unwrap_or(true);
        }
        crate::agents::stored_activity_is_working(&row)
            || crate::presentation::presentation_activity(&row, &chrono::Utc::now().to_rfc3339())
                == "working"
            || crate::session_chat_queue_runtime::SessionChatTranscriptGate::default()
                .is_working_local(&row)
    })
    .await
}

struct Target {
    project: String,
    session: String,
    coordinator: bool,
}

impl Target {
    fn body(&self) -> Value {
        json!({"params":{"projectId":self.project,"sessionId":self.session}})
    }
    fn name(&self) -> String {
        format!("{}:{}", self.project, self.session)
    }
}

fn targets(state: &AppState) -> Result<(Vec<Target>, Vec<String>), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(db_error)?;
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut targets = Vec::new();
    let mut failed = Vec::new();
    for row in repo
        .list_sessions_excluding_stopped(None)?
        .into_iter()
        .filter(local_agent)
    {
        let (Some(project), Some(session)) = (row["projectId"].as_str(), row["sessionId"].as_str())
        else {
            continue;
        };
        let live = crate::presentation::effective_lifecycle_state(&row) == "running"
            || crate::zmx::sleeping_row_still_runs(&row);
        // A reminder or another chat can enqueue work later, even for an empty sleeping chat.
        if set_hold(&repo, &row, true).is_err() {
            failed.push(format!("{project}:{session}"));
            continue;
        }
        if live {
            targets.push(Target {
                project: project.to_owned(),
                session: session.to_owned(),
                coordinator: row["runtimeSettings"]
                    .as_object()
                    .is_some_and(crate::agents::session_is_coordinator),
            });
        }
    }
    targets.sort_by_key(|t| !t.coordinator);
    Ok((targets, failed))
}

async fn current(state: &AppState, target: &Target) -> Option<Value> {
    let (state, project, session) = (
        state.clone(),
        target.project.clone(),
        target.session.clone(),
    );
    blocking_section(move || {
        let db = open_gxserver_database(&state.paths).ok()?;
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        repo.get_session(&project, &session).ok()?
    })
    .await
}

// A Native host can outlive the daemon's teardown, especially when force
// ends a frozen host's shell. Do not release the hold while it is exiting.
async fn stopped_after_teardown(state: &AppState, target: &Target, row: &Value) -> bool {
    let Ok(name) = crate::zmx::provider_zmx_session_name(row) else {
        return false;
    };
    let (state, project, session) = (
        state.clone(),
        target.project.clone(),
        target.session.clone(),
    );
    blocking_section(move || {
        crate::zmx::wait_for_pending_teardown(&name);
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return false;
        };
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let Ok(Some(row)) = repo.get_session(&project, &session) else {
                return false;
            };
            if row["lifecycleState"] != "sleeping" || !row["providerState"]["killError"].is_null() {
                return false;
            }
            if !crate::zmx::sleeping_row_still_runs(&row) {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })
    .await
}

pub(super) fn can_sleep(working: bool, attempted: bool, force: bool) -> bool {
    !working || (attempted && force)
}

// Leave a failed stop usable. In particular, Attach and the normal queue must still work
// for a busy agent whose terminal the user needs to inspect.
pub(super) async fn release_running(state: &AppState, project: String, session: String) {
    let state = state.clone();
    blocking_section(move || {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        if let Ok(Some(row)) = repo.get_session(&project, &session) {
            if crate::presentation::effective_lifecycle_state(&row) == "running"
                || crate::zmx::sleeping_row_still_runs(&row)
            {
                let _ = set_hold(&repo, &row, false);
            }
        }
    })
    .await;
}

async fn interrupt(state: &AppState, target: &Target, row: &Value) -> bool {
    let (project, session) = (&target.project, &target.session);
    if let Some(host) = crate::acp::channel::live(project, session, "state") {
        // Older hosts only offer abort, which can restart a hung process. Leave
        // them listed unless the user has explicitly requested forced sleep.
        if !host.supports("interrupt_only") {
            return false;
        }
        crate::autopilot::note_user_interrupt(project, session);
        crate::session_chat_send::cancel_session_chat_sends(project, session);
        return crate::acp::channel::request(
            project,
            session,
            "interrupt_only",
            json!({}),
            Duration::from_secs(7),
        )
        .await
        .is_ok();
    }
    if crate::acp::session_is_acp(row) {
        return false;
    }
    tokio::time::timeout(
        Duration::from_secs(5),
        crate::session_chat_send::handle_interrupt_session_chat_http(
            state,
            "/api/interruptSessionChat".into(),
            uuid::Uuid::new_v4().to_string(),
            &target.body(),
        ),
    )
    .await
    .is_ok_and(|result| result.response.status().is_success())
}

async fn quit(state: &AppState, target: &Target, force: bool) -> bool {
    let body = target.body();
    let Some(initial) = current(state, target).await else {
        return false;
    };
    if !local_agent(&initial) || !held(&initial) {
        return false;
    }
    let busy = working(&initial).await;
    let sent = busy && interrupt(state, target, &initial).await;
    // A timed out or refused interrupt is precisely when the CLI may need force.
    if busy && !sent && !force {
        return false;
    }
    if sent {
        let until = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let Some(row) = current(state, target).await else {
                return false;
            };
            if !working(&row).await {
                break;
            }
        }
    }
    let Some(row) = current(state, target).await else {
        return false;
    };
    if !local_agent(&row) || !held(&row) {
        return false;
    }
    // A chat that became busy after the snapshot hasn't been interrupted. Never force it.
    if !can_sleep(working(&row).await, busy, force) {
        return false;
    }
    let slept = handle_zmx_lifecycle_http(
        state,
        "/api/sleepSession".into(),
        uuid::Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if !slept.response.status().is_success() {
        return false;
    }
    stopped_after_teardown(state, target, &row).await
}

/// CDXC:SessionSleep 2027-01-02 DECISION:
/// User: Quit All Agents leaves Ghostex open so the user can resume the chats they want one by one.
async fn run(state: &AppState, force: bool) -> Result<Value, DomainStateError> {
    let scan = state.clone();
    let server = blocking_section(move || {
        let db = open_gxserver_database(&scan.paths).map_err(db_error)?;
        Ok::<_, DomainStateError>(db.path().unwrap_or(&scan.metadata.server_id).to_owned())
    })
    .await?;
    if !STOPPING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(server.clone())
    {
        return Err(DomainStateError::bad_request(
            "Agents are already stopping.",
        ));
    }
    let _stop = Stop(server);
    let scan = state.clone();
    let (mut targets, mut remaining) = blocking_section(move || targets(&scan)).await?;
    let mut stopped = 0;
    let split = targets.partition_point(|t| t.coordinator);
    let others = targets.split_off(split);
    for group in [targets, others] {
        let mut results = stream::iter(group)
            .map(|target| async move {
                let name = target.name();
                let done = quit(state, &target, force).await;
                if !done {
                    release_running(state, target.project, target.session).await;
                }
                (name, done)
            })
            .buffer_unordered(12);
        while let Some((name, done)) = results.next().await {
            if done {
                stopped += 1;
            } else {
                remaining.push(name);
            }
        }
    }
    remaining.sort();
    Ok(json!({"stopped":stopped,"stillRunning":remaining}))
}

pub(super) async fn handle(
    state: &AppState,
    caller: &Principal,
    path: String,
    id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(e) => return domain_error_response(path, id, e),
    };
    // As for page clicks, an unnamed token file stands in for an owner only on a
    // computer with no owner device. Require a separate confirmation from the menu.
    let click = state.security.makes_owner_clicks(caller)
        && (matches!(caller, Principal::Owner { .. })
            || (matches!(caller, Principal::LocalAgent)
                && params.get("confirmedInMenu") == Some(&Value::Bool(true))));
    // The words prevent accidental use. They do not authenticate a human: a process
    // running as this OS user could read the shared token and omit its session header.
    // The CLI requires a TTY. Session credentials and named panes never qualify here.
    let terminal = matches!(caller, Principal::LocalAgent)
        && caller.is_users_own_caller()
        && params.get("terminalConfirmation").and_then(Value::as_str) == Some("quit all agents");
    if !(click || terminal) {
        let error = DomainStateError {
            code: "forbidden",
            message:
                "Choose Quit All Agents in Ghostex or confirm in your own terminal outside Ghostex."
                    .into(),
        };
        return domain_error_response(path, id, error);
    }
    let force = terminal && params.get("force") == Some(&Value::Bool(true));
    // Keep the stop and its launch guard alive when a client times out or closes.
    let state = state.clone();
    let scope = crate::audit::current_caller();
    let result = tokio::spawn(crate::audit::within_caller(scope, async move {
        run(&state, force).await
    }))
    .await
    .unwrap_or_else(|_| {
        Err(DomainStateError {
            code: "internalError",
            message: "Could not finish stopping agents.".into(),
        })
    });
    match result {
        Ok(value) => routed_json(Some(path), StatusCode::OK, rpc_success(id, value)),
        Err(e) => domain_error_response(path, id, e),
    }
}
