//! What a draft's agent or account switch does when it could not finish inside the running
//! terminal: the terminal is started again on the agent the draft was switched to.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex, OnceLock,
    },
};

use serde_json::{json, Map, Value};

use super::DraftAgentSwitch;
use crate::accounts::restart::TempFilesGuard;
use crate::domain::{DomainRepository, DomainStateError};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_ACTION_RETRY_START,
    SESSION_CHAT_NOTICE_AGENT_EXITED,
};
use crate::session_chat_send::{SessionChatSendStep, SessionChatStepObserver};
use crate::storage::open_gxserver_database;

type SessionKey = (String, String);

/// The switch runs from code that has no `AppState`. Set once when gxserver starts.
static STATE: OnceLock<Arc<AppState>> = OnceLock::new();

/// Switches that failed twice, and why: shown as a card until the agent is launched again.
static FAILED: LazyLock<Mutex<HashMap<SessionKey, String>>> = LazyLock::new(Default::default);

fn failed() -> std::sync::MutexGuard<'static, HashMap<SessionKey, String>> {
    FAILED.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn install_draft_switch_recovery(state: &Arc<AppState>) {
    let _ = STATE.set(state.clone());
}

/// The session's agent is being launched, or switched again: an earlier failed switch is over.
pub(crate) fn forget_failed_draft_switch(project_id: &str, session_id: &str) {
    failed().remove(&(project_id.to_string(), session_id.to_string()));
}

pub(crate) fn draft_switch_failed(project_id: &str, session_id: &str) -> bool {
    failed().contains_key(&(project_id.to_string(), session_id.to_string()))
}

/// The card's Restart: starts the agent the switch picked. `None` when the chat has no such card,
/// so its button is another failed start's. The terminal is not read first, as those do: after a
/// failed switch there may be none.
pub(crate) async fn restart_failed_draft_switch(
    state: &AppState,
    params: &Map<String, Value>,
) -> Option<Result<(), DomainStateError>> {
    let id = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or_default();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    if id("actionId") != SESSION_CHAT_NOTICE_ACTION_RETRY_START
        || !draft_switch_failed(project_id, session_id)
    {
        return None;
    }
    let restarted =
        crate::session_chat_queue_runtime::cycle_session_explained(state, project_id, session_id)
            .await;
    Some(match restarted {
        Ok(()) => {
            forget_failed_draft_switch(project_id, session_id);
            Ok(())
        }
        Err(failure) => {
            let failure = failure.to_string();
            // The launch it tried may have cleared the card.
            failed().insert((project_id.to_string(), session_id.to_string()), failure);
            Err(DomainStateError {
                code: "invalidState",
                message: "The agent still couldn't start. The card's details say why.".to_string(),
            })
        }
    })
}

/// The card of a switch that failed twice. It is a failed start (`start_failed`), so queued
/// messages wait behind it and every client's Restart reaches session_chat_agent_restart.rs.
pub(crate) fn failed_draft_switch_notice(
    project_id: &str,
    session_id: &str,
    agent_name: Option<&str>,
) -> Option<SessionChatTerminalNotice> {
    let reason = failed()
        .get(&(project_id.to_string(), session_id.to_string()))
        .cloned()?;
    Some(
        SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_AGENT_EXITED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Screen,
            format!("{} didn't start", agent_name.unwrap_or("The agent")),
        )
        .with_detail("The switch didn't finish. Press Restart to try again.")
        .with_input_blocking(true)
        .with_error_lines(Some(reason))
        .with_actions(vec![
            SessionChatTerminalNoticeAction {
                id: SESSION_CHAT_NOTICE_ACTION_RETRY_START.to_string(),
                label: "Restart".to_string(),
                kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                send: None,
            },
            SessionChatTerminalNoticeAction::switch_to_terminal("Open terminal"),
        ]),
    )
}

/// Records whether the switch got as far as typing the new agent's start command.
pub(crate) struct DraftLaunchWatch(Arc<AtomicBool>);

impl DraftLaunchWatch {
    pub(crate) fn new() -> (Self, SessionChatStepObserver) {
        let typed = Arc::new(AtomicBool::new(false));
        let observed = typed.clone();
        let observer: SessionChatStepObserver = Arc::new(move |step| {
            if matches!(step, SessionChatSendStep::RunShellCommand { .. }) {
                observed.store(true, Ordering::SeqCst);
            }
        });
        (Self(typed), observer)
    }
}

impl DraftAgentSwitch {
    /// Ends the switch once its steps ran, and gets past steps that did not. `temp_files` (the
    /// start command's script and secret) are the new agent's to delete once it runs, and are
    /// deleted here when it never will.
    ///
    /// CDXC:Drafts 2026-12-26 WHY:
    /// GitHub #2279: a new Claude chat switched to OpenCode in its first seconds stayed on Claude. The row named the new agent, the exit steps failed or were cancelled, and their result was thrown away, so nothing started the new agent or said so. A switch whose start command never ran now stops the session's terminal and starts it from the saved launch plan, as `ghostex restart-session` does; when that fails too the chat shows a card with Restart.
    pub(crate) fn finish_or_restart(
        self,
        session: &Value,
        completion: tokio::sync::oneshot::Receiver<
            Result<(), crate::session_chat_send::SessionChatSendError>,
        >,
        launch: DraftLaunchWatch,
        mut temp_files: TempFilesGuard,
    ) {
        let session = session.clone();
        tokio::spawn(async move {
            let guard = self;
            let reason = match completion.await {
                Ok(Ok(())) => {
                    temp_files.disarm();
                    return;
                }
                Ok(Err(error)) => error.message,
                Err(_) => "The switch stopped before it finished.".to_string(),
            };
            if launch.0.load(Ordering::SeqCst) && new_agent_holds_terminal(&session).await {
                temp_files.disarm();
                return;
            }
            let Some(state) = STATE.get() else {
                return;
            };
            let (project_id, session_id) = guard.key();
            if !still_switched_to(state, &session, project_id, session_id) {
                return;
            }
            let restarted = crate::session_chat_queue_runtime::cycle_session_explained(
                state, project_id, session_id,
            )
            .await;
            match restarted {
                Ok(()) => log(
                    state,
                    LogLevel::Info,
                    "draftSwitchRestarted",
                    &reason,
                    guard.key(),
                ),
                Err(failure) => {
                    let failure = format!("{reason}\n{failure}");
                    log(
                        state,
                        LogLevel::Warn,
                        "draftSwitchFailed",
                        &failure,
                        guard.key(),
                    );
                    failed().insert(guard.key().clone(), failure);
                }
            }
            let key = guard.key().clone();
            drop(guard);
            crate::session_chat_options::forget_session_chat_options(state, &key.0, &key.1);
            crate::session_chat_options::session_chat_terminal_notice_publisher(
                state, &key.0, &key.1,
            )();
        });
    }
}

/// The start command was typed, and something other than the shell holds the terminal: the exit
/// step already saw the old agent gone, so it is the new one.
async fn new_agent_holds_terminal(session: &Value) -> bool {
    let Ok(zmx_name) = crate::zmx::provider_zmx_session_name(session) else {
        return false;
    };
    tokio::task::spawn_blocking(move || {
        matches!(
            crate::accounts::exit::terminal_owner(&zmx_name),
            Ok(crate::accounts::exit::TerminalOwner::Command)
        )
    })
    .await
    .unwrap_or(false)
}

/// The session still runs, on the agent this switch picked: not closed, slept or changed since.
fn still_switched_to(
    state: &AppState,
    switched: &Value,
    project_id: &str,
    session_id: &str,
) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project_id, session_id)
        .ok()
        .flatten()
        .is_some_and(|session| {
            session["agentId"] == switched["agentId"]
                && crate::server::read_session_text(&session, "lifecycleState").as_deref()
                    == Some("running")
        })
}

fn log(state: &AppState, level: LogLevel, event: &str, error: &str, key: &SessionKey) {
    let _ = state.logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error.to_string()),
        details: Some(json!({ "projectId": key.0, "sessionId": key.1 })),
    });
}
