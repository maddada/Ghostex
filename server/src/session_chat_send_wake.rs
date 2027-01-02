//! A chat message sent to a session whose agent is asleep or still starting.

use ghostex_paths::missing_folder::{diagnose_missing_folder, MissingFolderCause};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::session_chat_options::SessionChatTerminalDetection;
use crate::session_chat_send::SessionChatSendTarget;
use crate::storage::open_gxserver_database;

/// Refusal code the composer send raises for a session that is not up yet; the HTTP handler turns
/// it into a delivery that waits for the agent instead of an error.
pub(crate) const SESSION_CHAT_SESSION_STARTING: &str = "sessionStarting";

/// Refusal code when a running Native agent cannot accept another message until its current reply
/// ends (or an earlier message is already queued ahead of it while working).
pub(crate) const SESSION_CHAT_AGENT_BUSY: &str = "agentBusy";

/// An incoming report found the user typing in the terminal. Unlike a busy Native reply,
/// this has no Stop hook to wake the queue when the input becomes free.
pub(crate) const SESSION_CHAT_TERMINAL_DRAFT: &str = "terminalDraft";

/// The first line the restore script prints before it runs the agent's resume command
/// (`wrap_restored_terminal_resume_command` in agents/helpers.rs).
const RESTORE_BANNER: &str = "Restoring session...";

/// CDXC:SessionChat 2026-09-25 DECISION:
/// User: pressing Enter in the chat must always send, even when the session "wasn't attached, or it wasn't awake". Sends that found no zmx daemon, or found the agent still printing its restore banner, came back as "input box is not accepting input" or "could not be cleared". Now the send wakes a sleeping session itself, and a session that is still starting takes the message as a startup send: the chat shows it at once and the queue types it the moment the input box appears, as a new chat already does (2026-09-09 decision).
/// WHY: only a daemon that `zmx` reports missing is woken. A screen counts as starting when it shows the restore banner or nothing at all with no input box (`screen_shows_agent_starting`); since 2026-10-11 any other missing input box is held too (`holds_until_agent_takes_input`), because the queue types only into an input box it has seen, so a dialog cannot eat the message.
pub(crate) async fn starting_session_refusal(
    state: &AppState,
    target: &SessionChatSendTarget,
    detection: &SessionChatTerminalDetection,
) -> Option<DomainStateError> {
    // No screen could be read: find out whether the daemon is gone before waking anything. A held
    // message too old to wake for is marked Not sent first, so this wake never types it.
    let missing = !detection.captured
        && provider_missing(state, &target.project_id, &target.session_id).await;
    if missing {
        retire_stale_startup_sends(state, &target.project_id, &target.session_id);
    }
    // A message already held for this session goes first; typing the next one now would put it
    // ahead of the one the user sent earlier. A session that is not up (an earlier wake that did
    // not stick) is woken again by this send.
    if startup_send_pending(state, target) {
        if missing {
            wake_session_holding_startup_send(state, &target.project_id, &target.session_id, None);
        }
        return Some(starting(
            "An earlier message is waiting for the agent to start.",
        ));
    }
    if detection.captured {
        let booting = detection.composer.is_not_ready()
            && !detection.composer.should_dismiss()
            && detection.notice.is_none()
            && screen_shows_agent_starting(&detection.composer.screen_tail);
        if !booting {
            return None;
        }
        crate::session_chat_send_diagnostics::record_send_recovery(
            state,
            "sessionChatSendHeldForStartingAgent",
            &target.project_id,
            &target.session_id,
            detection.composer.reason.as_deref().unwrap_or_default(),
            &detection.composer.screen_tail,
        );
        return Some(starting("The agent is still starting."));
    }
    if !missing {
        return None;
    }
    // CDXC:SessionChat 2026-11-10 WHY: waking a closed session resumes its agent, which on a slow
    // computer outlasted the 15 seconds `ghostex agents send` waits for this answer: the send printed
    // no status, the coordinator sent again, and the message was held twice (GitHub #531). The send
    // waits for the wake up to `SEND_WAKE_WAIT`; a wake still going then finishes on its own while
    // the message is held for the starting agent (a failure is retried by the queue scheduler).
    let (wake_state, project_id, session_id) = (
        state.clone(),
        target.project_id.clone(),
        target.session_id.clone(),
    );
    let mut wake = tokio::spawn(async move {
        let outcome = wake_session(&wake_state, &project_id, &session_id).await;
        record_wake(
            &wake_state,
            &project_id,
            &session_id,
            &outcome,
            "The session's zmx daemon was not running when the message was sent.",
        );
        outcome
    });
    match tokio::time::timeout(SEND_WAKE_WAIT, &mut wake).await {
        Ok(Ok(outcome)) => Some(wake_refusal(outcome)),
        Ok(Err(_)) | Err(_) => Some(starting(
            "The session is waking up; Ghostex types the message once its agent is ready.",
        )),
    }
}

/// Native (`acp-host`) counterpart to [`starting_session_refusal`]: when a message is sent to a
/// Native session whose channel is not open, check whether its `zmx` daemon is missing (sleeping
/// or resolved/closed) and wake it synchronously up to [`SEND_WAKE_WAIT`], or if the daemon is
/// alive with an exited `acp-host`, kick start-heal immediately instead of waiting on the
/// scheduler's 10-second backoff.
pub(crate) async fn wake_missing_acp_session(
    state: &AppState,
    target: &SessionChatSendTarget,
) -> Option<DomainStateError> {
    if crate::acp::channel::is_switching(&target.project_id, &target.session_id) {
        return None;
    }
    if provider_missing(state, &target.project_id, &target.session_id).await {
        retire_stale_startup_sends(state, &target.project_id, &target.session_id);
        let (wake_state, project_id, session_id) = (
            state.clone(),
            target.project_id.clone(),
            target.session_id.clone(),
        );
        let mut wake = tokio::spawn(async move {
            let outcome = wake_session(&wake_state, &project_id, &session_id).await;
            record_wake(
                &wake_state,
                &project_id,
                &session_id,
                &outcome,
                "The Native session's zmx daemon was not running when the message was sent.",
            );
            outcome
        });
        return match tokio::time::timeout(SEND_WAKE_WAIT, &mut wake).await {
            Ok(Ok(outcome)) => Some(wake_refusal(outcome)),
            Ok(Err(_)) | Err(_) => Some(starting(
                "The session is waking up; Ghostex delivers the message once its agent is ready.",
            )),
        };
    }
    if crate::acp::channel::live(&target.project_id, &target.session_id, "send").is_none() {
        if !host_runs_or_comes(&target.project_id, &target.session_id, &target.zmx_name).await {
            let (heal_state, project_id, session_id) = (
                state.clone(),
                target.project_id.clone(),
                target.session_id.clone(),
            );
            tokio::spawn(async move {
                let _ = crate::session_chat_agent_restart::heal_failed_start(
                    &heal_state,
                    &project_id,
                    &session_id,
                )
                .await;
            });
            return Some(starting(
                "The agent is restarting; Ghostex delivers the message once it is ready.",
            ));
        }
    }
    None
}

/// How long a send waits for the session it wakes before holding the message.
const SEND_WAKE_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// What a send that woke the session answers. A wake that failed for a reason time can fix holds
/// the message like a starting agent: the queue scheduler wakes the session again until it is up
/// (`wake_session_holding_startup_send`).
fn wake_refusal(outcome: WakeOutcome) -> DomainStateError {
    match outcome {
        WakeOutcome::Blocked(reason) => DomainStateError {
            code: "dependencyUnavailable",
            message: format!("{WAKE_REFUSED_PREFIX}{reason}), so nothing was sent."),
        },
        WakeOutcome::Woke => starting("The session was asleep and is starting now."),
        WakeOutcome::AlreadyWaking | WakeOutcome::Failed(_) => {
            starting("The session is asleep; Ghostex keeps waking it until it starts.")
        }
    }
}

/// Prefix stamped on held rows when [`MAX_FAILED_HELD_MESSAGE_WAKES`] consecutive wakes failed.
pub(crate) const WAKE_RETRIES_EXHAUSTED_PREFIX: &str = "The session could not be started after ";
/// Prefix stamped on held rows when a wake was blocked (e.g. missing folder).
pub(crate) const WAKE_BLOCKED_PREFIX: &str = "The session cannot be woken: ";
/// Prefix of the error a send gets when the wake it began was blocked.
pub(crate) const WAKE_REFUSED_PREFIX: &str = "The session is asleep and cannot be woken (";
/// Prefix stamped on held rows retired after waiting over [`STARTUP_SEND_WAKE_MAX_AGE_HOURS`].
pub(crate) const WAKE_STALE_RETIRE_PREFIX: &str = "It waited more than ";

/// CDXC:SessionChat 2026-10-29 DECISION:
/// User: "a chat session's terminal was sleeping, and i answered inline html fully then sent to agent. but nothing happened. it stayed sleeping and my answer wasn't sent (until i woke that terminal up manually by switching to terminal and clicking resume). pls fix this and other similar cases". Every way of sending to a sleeping session wakes it and delivers, not only Enter in the chat (2026-09-25 decision above): answers from a page or a ```questions form, a queued message, `ghostex agents send --queue`, Send now and Retry on a row. Those go into the chat queue as ordinary rows, and the queue scheduler left an ordinary row in a sleeping session waiting for a stop that never came; only a startup send woke it. Now the scheduler turns the head row of a sleeping session into a startup send (drawn in the transcript as on its way) and wakes the session; the row goes out once the woken agent's input box is up, and a wake that cannot succeed marks it Not sent with the reason, keeping its text for Retry. A queue delivery that finds the daemon gone wakes it the same way (`queued_delivery_wake_refusal`), and Retry wakes at once (`wake_for_retried_message`). Rows older than `STARTUP_SEND_WAKE_MAX_AGE_HOURS` (2026-10-12 WHY below) and the rows of a closed session do not wake it on their own; Retry still does.
/// SEE-ALSO: session_chat_queue_runtime/scheduler.rs (the sleeping-session branch), session_chat_queue_runtime/send.rs (queue deliveries), session_chat_queue_runtime/endpoints.rs (Retry).
pub(crate) fn prompt_wakes_sleeping_session(
    prompt: &crate::session_chat_queue::SessionChatQueuedPrompt,
) -> bool {
    let cutoff = chrono::Utc::now() - chrono::Duration::hours(STARTUP_SEND_WAKE_MAX_AGE_HOURS);
    crate::session_chat_wake_recovery::prompt_wake_freshness(prompt)
        .is_some_and(|fresh| fresh >= cutoff)
}

/// A queued row's delivery (the scheduler, Send now, a Slack request) that finds the session's zmx
/// daemon gone wakes it; `None` when the daemon is up or its screen was read.
pub(crate) async fn queued_delivery_wake_refusal(
    state: &AppState,
    target: &SessionChatSendTarget,
    detection: &SessionChatTerminalDetection,
) -> Option<DomainStateError> {
    if detection.captured || !provider_missing(state, &target.project_id, &target.session_id).await
    {
        return None;
    }
    let outcome = wake_session(state, &target.project_id, &target.session_id).await;
    record_wake(
        state,
        &target.project_id,
        &target.session_id,
        &outcome,
        "The session's zmx daemon was not running when a queued message was delivered.",
    );
    Some(wake_refusal(outcome))
}

/// Retry on a Not sent row of a session whose daemon is gone: the row waits as a startup send and
/// the session is woken now, whatever the row's age, because the user just asked again.
pub(crate) fn wake_for_retried_message(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) {
    let state = state.clone();
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    let prompt_id = prompt_id.to_string();
    crate::session_chat_queue_runtime::forget_repeated_restarts(&project_id, &session_id);
    tokio::spawn(async move {
        if !provider_missing(&state, &project_id, &session_id).await {
            return;
        }
        if crate::session_chat_queue::hold_queued_prompt_for_wake(
            &state.paths,
            &project_id,
            &session_id,
            &prompt_id,
        ) {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                &state,
                &project_id,
                &session_id,
            );
        }
        let outcome = wake_session(&state, &project_id, &session_id).await;
        record_wake(
            &state,
            &project_id,
            &session_id,
            &outcome,
            "A message was retried while the session's zmx daemon was not running.",
        );
        if let WakeOutcome::Blocked(reason) = outcome {
            fail_held_message(
                &state,
                &project_id,
                &session_id,
                &prompt_id,
                &format!("{WAKE_BLOCKED_PREFIX}{reason}."),
            );
        }
    });
}

/// What one `/api/wakeSession` from this module came to.
pub(crate) enum WakeOutcome {
    Woke,
    /// Another wake of the same session from this module is still running.
    AlreadyWaking,
    /// The session cannot be restored until something changes (its folder is gone).
    Blocked(String),
    /// Anything else; worth trying again later.
    Failed(String),
}

/// Sessions this module is waking right now, so the send, the queue scheduler's retry and a
/// queued command never start the same session's daemon twice at once.
static WAKING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// One wake in [`WAKING`], until it is dropped: a request that is cut off drops the wake it runs,
/// and a mark left behind would keep the chat from changing its agent ([`wake_is_over`]).
struct UnderWay(String);

impl UnderWay {
    /// None while another wake of the chat is under way.
    fn begin(project_id: &str, session_id: &str) -> Option<UnderWay> {
        let key = format!("{project_id}\u{1f}{session_id}");
        let is_first = WAKING
            .lock()
            .is_ok_and(|mut waking| waking.insert(key.clone()));
        is_first.then(|| UnderWay(key))
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        if let Ok(mut waking) = WAKING.lock() {
            waking.remove(&self.0);
        }
    }
}

/// How long a chat that is about to be put to sleep or moved waits for a wake to end.
const WAKE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// Waits until no wake of the chat is under way. For a change that holds the chat's send lock,
/// before it reads the chat.
///
/// CDXC:SessionSleep 2026-12-29 WHY: a wake outlasts the lock of whoever began it (a draft lets go after 4 seconds, a send after 8). On a slow computer a change of agent then found the chat asleep, wrote the new agent, and the wake started the old one beside it.
pub(crate) async fn wake_is_over(
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    wake_is_over_within(project_id, session_id, WAKE_WAIT).await
}

async fn wake_is_over_within(
    project_id: &str,
    session_id: &str,
    limit: std::time::Duration,
) -> Result<(), DomainStateError> {
    let key = format!("{project_id}\u{1f}{session_id}");
    let began = std::time::Instant::now();
    while WAKING.lock().is_ok_and(|waking| waking.contains(&key)) {
        if began.elapsed() >= limit {
            return Err(DomainStateError {
                code: "dependencyUnavailable",
                message: "The chat is still starting. Try again in a moment.".to_string(),
            });
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Ok(())
}

/// Whether the host of a Native session that has no channel yet runs or is still to come: a wake is
/// under way, or its terminal was told to run it moments ago and no start error came back.
///
/// CDXC:SessionSleep 2026-12-28 WHY:
/// A chat's agent now starts while the user types, so the message often arrives while the login shell still reads its startup files. zsh, fish and PowerShell show no `acp-host` in any process until then; the send took that for a dead agent and started it a second time.
pub(crate) async fn host_runs_or_comes(project_id: &str, session_id: &str, zmx_name: &str) -> bool {
    let waking = WAKING
        .lock()
        .is_ok_and(|waking| waking.contains(&format!("{project_id}\u{1f}{session_id}")));
    if waking {
        return true;
    }
    let zmx_name = zmx_name.to_string();
    let host_running =
        tokio::task::spawn_blocking(move || crate::acp::host_process_running(&zmx_name))
            .await
            .unwrap_or(true);
    let launched_ago = crate::acp::startup_error::launched_ago(project_id, session_id);
    host_running
        || launched_ago.is_some()
            && !crate::acp::startup_error::host_is_gone(
                false,
                crate::acp::startup_error::get(project_id, session_id).is_some(),
                launched_ago,
            )
}

#[crate::one_copy]
pub(crate) async fn wake_session(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> WakeOutcome {
    wake(state, project_id, session_id, &[]).await
}

/// [`wake_session`] for a start nobody asked for: a chat closed by now stays closed.
pub(crate) async fn wake_sleeping_session(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> WakeOutcome {
    wake(state, project_id, session_id, &["unlessClosed"]).await
}

/// [`wake_sleeping_session`] for a compaction Ghostex starts on its own: the chat's finished turn
/// stays as unread as it is (`keepActivity` in zmx/endpoint.rs).
pub(crate) async fn wake_for_compaction(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> WakeOutcome {
    wake(
        state,
        project_id,
        session_id,
        &["unlessClosed", "keepActivity"],
    )
    .await
}

/// `switches`: the params of `/api/wakeSession` set to true.
async fn wake(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    switches: &[&str],
) -> WakeOutcome {
    let Some(under_way) = UnderWay::begin(project_id, session_id) else {
        return WakeOutcome::AlreadyWaking;
    };
    let mut body = json!({ "params": { "projectId": project_id, "sessionId": session_id } });
    for switch in switches {
        body["params"][*switch] = json!(true);
    }
    #[cfg(test)]
    if let Some(outcome) = stand_in::wake(state, session_id, switches).await {
        return outcome;
    }
    let routed = crate::server::handle_zmx_lifecycle_http(
        state,
        "/api/wakeSession".to_string(),
        uuid::Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    let success = routed.response.status().is_success();
    let bytes = axum::body::to_bytes(routed.response.into_body(), 1024 * 1024)
        .await
        .unwrap_or_default();
    drop(under_way);
    let reply: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !success {
        let message = reply
            .pointer("/error/message")
            .or_else(|| reply.get("message"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| String::from_utf8_lossy(&bytes).chars().take(300).collect());
        return WakeOutcome::Failed(message);
    }
    match reply.pointer("/result/attach/restoreBlocked") {
        Some(blocked)
            if blocked.get("reason").and_then(Value::as_str) == Some("readOnlyImport") =>
        {
            WakeOutcome::Blocked(
                "it is an imported chat that continues once you send it a message in its chat"
                    .to_string(),
            )
        }
        Some(blocked) => WakeOutcome::Blocked(folder_away_reason(
            blocked.get("cwd").and_then(Value::as_str),
        )),
        None => WakeOutcome::Woke,
    }
}

/// Why a chat whose folder is not there can't wake. The card reads the folder out of it
/// (`folder_away` in packages/gx-chat-core/src/composer/delivery_words.rs), and
/// [`FOLDER_AWAY_ERRORS`] finds the messages that failed for it.
fn folder_away_reason(cwd: Option<&str>) -> String {
    let Some(cwd) = cwd else {
        return "its folder can't be reached".to_string();
    };
    let drive = diagnose_missing_folder(cwd)
        .is_some_and(|diagnosis| diagnosis.cause == MissingFolderCause::Drive);
    if drive {
        format!("its folder {cwd} can't be reached because its drive isn't connected")
    } else {
        format!("its folder {cwd} can't be reached")
    }
}

/// The errors (SQL `LIKE`) of failed messages whose chat could not wake for [`folder_away_reason`].
pub(crate) const FOLDER_AWAY_ERRORS: &str = "%be woken%its folder %can't be reached%";

fn record_wake(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    outcome: &WakeOutcome,
    reason: &str,
) {
    let (event, detail) = match outcome {
        WakeOutcome::Woke => ("sessionChatSendWokeSession", None),
        WakeOutcome::AlreadyWaking => return,
        WakeOutcome::Blocked(why) | WakeOutcome::Failed(why) => {
            ("sessionChatSendWakeFailed", Some(why.as_str()))
        }
    };
    let reason = match detail {
        Some(detail) => format!("{reason} Wake failed: {detail}"),
        None => reason.to_string(),
    };
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        event,
        project_id,
        session_id,
        &reason,
        &[],
    );
}

/// CDXC:SessionChat 2026-10-12 WHY:
/// A message sent to a sleeping session is held as a startup send and the send wakes the session once (2026-09-25 decision above), but nothing checked afterwards that it stayed up: on 2026-10-12 an orchestrator's message to a sleeping Windows thread was held, that one wake did not leave a running agent behind, the queue scheduler skipped the row for as long as the session was not running, and the next send only queued behind it, so the message waited over an hour until someone ran `ghostex wake` by hand. Now, while a session holds a startup send and its daemon is gone, the queue scheduler calls this on a backoff (every 10 s, settling at every 60 s, for as long as the row waits) and it wakes the session the way `ghostex wake` does; a session whose daemon is up is never woken. A wake that cannot succeed until something changes (the session's folder is gone) marks the row Not sent with that reason instead, which tells an agent sender through the queue's undelivered report.
/// SEE-ALSO: session_chat_queue_runtime/scheduler.rs (when it is called); server/src/ghostex_cli/coordinator/threads.rs (`orchestrator reopen` wakes a sleeping thread too).
pub(crate) fn wake_session_holding_startup_send(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt_id: Option<String>,
) {
    let state = state.clone();
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        if !provider_missing(&state, &project_id, &session_id).await {
            // The daemon is up but the agent never took input: a start that failed is healed or
            // shown (CDXC:SessionChat 2026-10-14 in session_chat_agent_restart.rs), for a held
            // message young enough to wake for.
            if prompt_id.as_deref().is_some_and(|prompt_id| {
                held_message_young_enough(&state, &project_id, &session_id, prompt_id)
            }) {
                if let Some(reason) = crate::session_chat_agent_restart::heal_failed_start(
                    &state,
                    &project_id,
                    &session_id,
                )
                .await
                {
                    // GitHub #456 and #782: no later check could start it, so the message stops
                    // waiting and becomes a failed message with the reason and Retry.
                    fail_held_message(
                        &state,
                        &project_id,
                        &session_id,
                        prompt_id.as_deref().unwrap_or_default(),
                        &reason,
                    );
                }
            }
            return;
        }
        // The scheduler's call is for a held message: once the stale ones are retired, wake only
        // if one is left. The send's own call (no prompt id) is for the message it is sending.
        retire_stale_startup_sends(&state, &project_id, &session_id);
        let outcome = match prompt_id.as_deref() {
            Some(prompt_id) => {
                match wake_for_waiting_message(&state, &project_id, &session_id, prompt_id).await {
                    Some(outcome) => outcome,
                    None => return,
                }
            }
            None => wake_session(&state, &project_id, &session_id).await,
        };
        record_wake(
            &state,
            &project_id,
            &session_id,
            &outcome,
            "A message was held for the session while its zmx daemon was not running.",
        );
        let Some(prompt_id) = prompt_id else {
            return;
        };
        let reason = match outcome {
            WakeOutcome::Blocked(reason) => format!("{WAKE_BLOCKED_PREFIX}{reason}."),
            WakeOutcome::Failed(detail) => {
                if detail.contains("was removed from Ghostex")
                    || crate::accounts::removed_account::blocks_without_replacement_for_state(
                        &state,
                        &open_gxserver_database(&state.paths)
                            .ok()
                            .and_then(|db| {
                                DomainRepository::new(&db, state.metadata.server_id.as_str())
                                    .get_session(&project_id, &session_id)
                                    .ok()
                                    .flatten()
                            })
                            .unwrap_or(Value::Null),
                    )
                {
                    return;
                }
                if !held_wake_failures_exhausted(&project_id, &session_id) {
                    return;
                }
                forget_held_wake_failures(&project_id, &session_id);
                // Every message it holds stops waiting, or the next one would start the count
                // over and launch it again.
                let mut held = waiting_message_ids(&state, &project_id, &session_id);
                if !held.contains(&prompt_id) {
                    held.push(prompt_id);
                }
                fail_held_messages_batch(
                    &state,
                    &project_id,
                    &session_id,
                    &held,
                    &format!(
                        "{WAKE_RETRIES_EXHAUSTED_PREFIX}{MAX_FAILED_HELD_MESSAGE_WAKES} tries: {detail}"
                    ),
                    None,
                    true,
                );
                return;
            }
            WakeOutcome::Woke => {
                forget_held_wake_failures(&project_id, &session_id);
                return;
            }
            WakeOutcome::AlreadyWaking => return,
        };
        forget_held_wake_failures(&project_id, &session_id);
        fail_held_message(&state, &project_id, &session_id, &prompt_id, &reason);
    });
}

/// CDXC:SessionChat 2026-12-06 WHY:
/// The held-message wake above retried a wake that failed (a daemon that would not start) every 10 to 60 seconds for as long as the message was younger than a day: up to about 1,400 launch attempts per message, each one counted as `session_launch_failed`, while the chat only showed the message waiting. The December 2026 PostHog audit found macOS installs failing a launch every 5 minutes (the telemetry throttle) for days. Now a session gets this many failed wakes in a row for its held messages; the next failure marks the message Not sent with the error and Retry, which tells an agent sender through the queue's undelivered report, and no more launches are tried until the user retries or sends again. A successful wake starts the count over. Supersedes "for as long as the row waits" in the 2026-10-12 comment on `wake_session_holding_startup_send`.
const MAX_FAILED_HELD_MESSAGE_WAKES: u32 = 5;

/// Failed held-message wakes in a row per session, keyed like [`WAKING`].
static FAILED_HELD_WAKES: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Default::default);

/// Counts one more failed held-message wake of the session: true once it reached
/// [`MAX_FAILED_HELD_MESSAGE_WAKES`].
fn held_wake_failures_exhausted(project_id: &str, session_id: &str) -> bool {
    let mut failures = FAILED_HELD_WAKES
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let count = failures
        .entry(format!("{project_id}\u{1f}{session_id}"))
        .or_insert(0);
    *count += 1;
    *count >= MAX_FAILED_HELD_MESSAGE_WAKES
}

/// The queue's wake of a chat whose daemon is gone: for a held message, or for the queued one at its
/// head, which is held first. None when the chat is left alone.
///
/// CDXC:SessionChat 2026-12-29 WHY:
/// A change of agent, a move and Retry on a slow start stop the daemon of a "running" chat for a moment while they hold its send lock. A wake then would start the old agent in place of the new one, so every try takes that lock too, looks again whether the daemon is gone, and leaves the chat alone while another holds it; the queue asks again. A chat closed meanwhile stays closed for a queued message; one sent with Enter may open it again. The lock is let go before a send gives up on it, as in session_draft_start.rs.
async fn wake_for_waiting_message(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Option<WakeOutcome> {
    let sends_wait = crate::acp::channel::session_switch_lock(project_id, session_id)
        .try_lock_owned()
        .ok()?;
    if crate::acp::channel::is_switching(project_id, session_id)
        || !provider_missing(state, project_id, session_id).await
    {
        return None;
    }
    let was_held = startup_send_held(state, project_id, session_id);
    if !was_held && !hold_queued_head_for_wake(state, project_id, session_id, prompt_id) {
        return None;
    }
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let switches: &[&str] = if was_held { &[] } else { &["unlessClosed"] };
    let mut wake =
        tokio::spawn(async move { wake(&state, &project_id, &session_id, switches).await });
    let in_time = tokio::time::timeout(crate::session_draft_start::HOLD_SENDS, &mut wake).await;
    drop(sends_wait);
    match in_time {
        Ok(outcome) => outcome.ok(),
        Err(_) => wake.await.ok(),
    }
}

/// CDXC:SessionChat 2026-12-29 WHY:
/// A Native chat whose daemon ended without the chat being put to sleep (a crash, a computer that restarted) stays "running", so the scheduler's sleeping branch never saw it. It called the wake above for the head row all the same, and that wake left because no startup send was held: messages queued with Tab or `--queue` and queued suggestions waited until the next message sent with Enter, with no backstop. Such a head row now becomes a startup send first, as a sleeping session's does (2026-10-29 above), under the same limits: not in a chat closed meanwhile, not when paused or taken back meanwhile, and not a row older than [`STARTUP_SEND_WAKE_MAX_AGE_HOURS`]. Seen on Windows before 15.0.0.
fn hold_queued_head_for_wake(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> bool {
    let may_wake = open_gxserver_database(&state.paths).is_ok_and(|db| {
        let running = DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(project_id, session_id)
            .ok()
            .flatten()
            .is_some_and(|session| session["lifecycleState"] == "running");
        running
            && crate::session_chat_queue::read_session_chat_queue_snapshot_with(
                &db, project_id, session_id,
            )
            .deliverable_head()
            .is_some_and(|head| head.id == prompt_id && prompt_wakes_sleeping_session(head))
    });
    if !may_wake
        || !crate::session_chat_queue::hold_queued_prompt_for_wake(
            &state.paths,
            project_id,
            session_id,
            prompt_id,
        )
    {
        return false;
    }
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
    true
}

/// The session's messages that wait for its agent to start: the held ones, and the queued ones
/// that would each be held next. Paused ones wait for the user.
fn waiting_message_ids(state: &AppState, project_id: &str, session_id: &str) -> Vec<String> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(&db, project_id, session_id)
        .queue
        .into_iter()
        .filter(|prompt| {
            (prompt.startup_send || !prompt.paused)
                && prompt.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_QUEUED
        })
        .map(|prompt| prompt.id)
        .collect()
}

pub(crate) fn forget_held_wake_failures(project_id: &str, session_id: &str) {
    FAILED_HELD_WAKES
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&format!("{project_id}\u{1f}{session_id}"));
}

/// Wakes a sleeping session that has waiting messages right after an explicit unblock (such as
/// clicking "Use this computer's login" on a removed-account chat), regardless of the head row's
/// age, so waiting messages go out once each without waiting for the user to send again.
pub(crate) fn wake_for_unblocked_messages(state: &AppState, project_id: &str, session_id: &str) {
    let head_id = open_gxserver_database(&state.paths).ok().and_then(|db| {
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let session = repo.get_session(project_id, session_id).ok()??;
        if session["lifecycleState"].as_str() != Some("sleeping") {
            return None;
        }
        let snapshot = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db, project_id, session_id,
        );
        let head = snapshot.deliverable_head()?;
        Some((head.id.clone(), head.startup_send))
    });
    let Some((prompt_id, already_startup)) = head_id else {
        return;
    };
    if !already_startup
        && crate::session_chat_queue::hold_queued_prompt_for_wake(
            &state.paths,
            project_id,
            session_id,
            &prompt_id,
        )
    {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state, project_id, session_id,
        );
    }
    forget_held_wake_failures(project_id, session_id);
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let state = state.clone();
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        let outcome = wake_session(&state, &project_id, &session_id).await;
        record_wake(
            &state,
            &project_id,
            &session_id,
            &outcome,
            "Waiting messages were unblocked after switching to this computer's login.",
        );
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    });
}

/// CDXC:SessionChat 2026-10-12 WHY:
/// A held message wakes its session only while it is younger than this. On the day the wake retry above was added, the user's machine held 6 messages on closed sessions, 58 to 666 hours old (test pings, briefs to threads long since finished), and the first gxserver start would have woken all six agents and typed each stale message into them. A day still covers a machine that was off overnight; an older message is marked Not sent with the reason below, which tells an agent sender through the queue's undelivered report, and the user can still Retry it from the chat. This only gates waking: a held message in a session that is already up keeps waiting for its input box (2026-10-11 decision above).
pub(crate) const STARTUP_SEND_WAKE_MAX_AGE_HOURS: i64 = 24;

/// Whether the held message `prompt_id` is younger than `STARTUP_SEND_WAKE_MAX_AGE_HOURS`
/// (measuring from the fresher of `createdAt` and `updatedAt`, so Retry refreshes the window).
fn held_message_young_enough(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let cutoff = chrono::Utc::now() - chrono::Duration::hours(STARTUP_SEND_WAKE_MAX_AGE_HOURS);
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(&db, project_id, session_id)
        .queue
        .iter()
        .any(|prompt| {
            prompt.id == prompt_id
                && crate::session_chat_wake_recovery::prompt_wake_freshness(prompt)
                    .is_some_and(|fresh| fresh >= cutoff)
        })
}

/// Marks Not sent every held startup send of this session too old to wake for.
fn retire_stale_startup_sends(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let cutoff = chrono::Utc::now() - chrono::Duration::hours(STARTUP_SEND_WAKE_MAX_AGE_HOURS);
    let stale: Vec<String> = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        &db, project_id, session_id,
    )
    .queue
    .into_iter()
    .filter(|prompt| {
        prompt.startup_send
            && prompt.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_QUEUED
            && crate::session_chat_wake_recovery::prompt_wake_freshness(prompt)
                .is_some_and(|fresh| fresh < cutoff)
    })
    .map(|prompt| prompt.id)
    .collect();
    drop(db);
    fail_held_messages_batch(
        state,
        project_id,
        session_id,
        &stale,
        &format!(
            "{WAKE_STALE_RETIRE_PREFIX}{STARTUP_SEND_WAKE_MAX_AGE_HOURS} hours for the session to wake, so Ghostex stopped waking the session for it. Send it again if it is still needed."
        ),
        None,
        true,
    );
}

/// What waits in a chat being closed for its next stop is paused, so opening the chat again does
/// not send it (`pause_waiting_messages`). The messages it holds are marked Not sent instead.
fn pause_other_waiting(state: &AppState, project_id: &str, session_id: &str) {
    let paused = open_gxserver_database(&state.paths).is_ok_and(|db| {
        crate::session_chat_queue_stranded::pause_waiting_messages(&db, project_id, session_id)
            .unwrap_or_else(|error| {
                eprintln!(
                    "Could not pause a closed chat's messages: {}",
                    error.message
                );
                false
            })
    });
    if paused {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state, project_id, session_id,
        );
    }
}

/// Reason stamped on held startup sends retired because the session itself was closed.
pub(crate) const CLOSED_SESSION_RETIRE_REASON: &str = "The session was closed before its agent took this message, so Ghostex stopped waking it. Send it again if it is still needed.";

/// CDXC:SessionChat 2026-10-14 WHY:
/// Closing a session ends the messages it still holds for its agent. A held message wakes its session on the queue scheduler's backoff (2026-10-12 above), and nothing told it the session had been closed meanwhile: on 2026-10-14 a test agent created a throwaway Claude session whose agent could not start, sent it a message (held), then closed it with `ghostex kill`; 50 seconds later the wake retry brought it back as a running, untitled "Claude Session", and every time the user closed it again it came back. Closing (`/api/killSession`, the Close transition, from any client, the CLI or a cleanup sweep) now marks those messages Not sent, which also tells an agent sender through the queue's undelivered report (unless the sender or its coordinator closed/resolved the session itself), without raising a red send-failure dot on the session that was just closed. A message sent to a session after it was closed is a new ask and still wakes it.
/// SEE-ALSO: server/src/server/zmx_http.rs (`dispatch_zmx_lifecycle_http_blocking` calls this after a close).
pub(crate) fn retire_held_messages_of_closed_session(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) {
    retire_held_messages_of_closed_session_with_actor(state, project_id, session_id, None);
}

pub(crate) fn retire_held_messages_of_closed_session_with_actor(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    close_actor: Option<&crate::session_chat_queue_undelivered::CloseActor>,
) {
    crate::session_chat_send_failure::clear_send_failure(state, project_id, session_id);
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let held_prompts: Vec<(String, String)> =
        crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db, project_id, session_id,
        )
        .queue
        .into_iter()
        .filter(|prompt| {
            prompt.startup_send
                && prompt.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_QUEUED
        })
        .map(|prompt| (prompt.id, prompt.text))
        .collect();
    drop(db);
    pause_other_waiting(state, project_id, session_id);
    let held: Vec<String> = held_prompts.iter().map(|(id, _)| id.clone()).collect();
    // When a coordinator resolves/closes a finished thread, drop retired held rows and any old
    // `failed` ("Not delivered") rows from its queue table instead of leaving zombie failed rows
    // that would resurface if the thread is later reopened. Still notify any external senders.
    let resolved_thread_close = close_actor.is_some_and(|actor| {
        matches!(
            actor.close_source.as_str(),
            "server.threadMarkedDone" | "server.coordinatorClosed" | "server.workerFinished"
        )
    });
    if resolved_thread_close {
        let removed = crate::session_chat_queue::drop_resolved_thread_queue_rows(
            &state.paths,
            project_id,
            session_id,
            &held,
        );
        if !removed.is_empty() {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state, project_id, session_id,
            );
        }
        if !held_prompts.is_empty() {
            let batch: Vec<crate::session_chat_queue_undelivered::UndeliveredPrompt<'_>> =
                held_prompts
                    .iter()
                    .map(|(prompt_id, text)| {
                        crate::session_chat_queue_undelivered::UndeliveredPrompt {
                            prompt_id,
                            text,
                            reason: CLOSED_SESSION_RETIRE_REASON,
                        }
                    })
                    .collect();
            for (sender_project, sender_session) in
                crate::session_chat_queue_undelivered::notify_senders_of_undelivered_agent_messages(
                    &state.paths,
                    state.metadata.server_id.as_str(),
                    project_id,
                    session_id,
                    &batch,
                    close_actor,
                )
            {
                crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                    state,
                    &sender_project,
                    &sender_session,
                );
            }
        }
        return;
    }
    fail_held_messages_batch(
        state,
        project_id,
        session_id,
        &held,
        CLOSED_SESSION_RETIRE_REASON,
        close_actor,
        false,
    );
}

/// Marks a batch of held messages Not sent with `reason`, coalescing sender notices per target and
/// suppressing notices when `close_actor` says the sender or its coordinator closed the session.
fn fail_held_messages_batch(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt_ids: &[String],
    reason: &str,
    close_actor: Option<&crate::session_chat_queue_undelivered::CloseActor>,
    report_send_failure: bool,
) {
    if prompt_ids.is_empty() {
        return;
    }
    let mut failed: Vec<(String, String)> = Vec::new();
    for prompt_id in prompt_ids {
        let failed_result = if report_send_failure {
            crate::session_chat_queue::fail_session_chat_queued_prompt(
                &state.paths,
                project_id,
                session_id,
                prompt_id,
                reason,
            )
        } else {
            crate::session_chat_queue::fail_session_chat_queued_prompt_quiet(
                &state.paths,
                project_id,
                session_id,
                prompt_id,
                reason,
            )
        };
        let Ok(snapshot) = failed_result else {
            continue;
        };
        if let Some(prompt) = snapshot.queue.iter().find(|prompt| prompt.id == *prompt_id) {
            failed.push((prompt.id.clone(), prompt.text.clone()));
        }
    }
    if failed.is_empty() {
        return;
    }
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
    let batch: Vec<crate::session_chat_queue_undelivered::UndeliveredPrompt<'_>> = failed
        .iter()
        .map(
            |(prompt_id, text)| crate::session_chat_queue_undelivered::UndeliveredPrompt {
                prompt_id,
                text,
                reason,
            },
        )
        .collect();
    for (sender_project, sender_session) in
        crate::session_chat_queue_undelivered::notify_senders_of_undelivered_agent_messages(
            &state.paths,
            state.metadata.server_id.as_str(),
            project_id,
            session_id,
            &batch,
            close_actor,
        )
    {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state,
            &sender_project,
            &sender_session,
        );
    }
}

/// Marks a held message Not sent with `reason` and tells its sender when another agent sent it.
fn fail_held_message(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    reason: &str,
) {
    fail_held_messages_batch(
        state,
        project_id,
        session_id,
        &[prompt_id.to_string()],
        reason,
        None,
        true,
    );
}

/// The message waiting at the head of a session's queue fails with the reason and Retry, because
/// self-heal gave up on its agent with no conversation to come back on, or on a Native host that
/// failed at startup each time, so nothing will start it.
///
/// CDXC:SessionChat 2026-11-27 WHY:
/// GitHub #782: a Codex Native chat whose agent failed at startup logged `sessionSelfHealGaveUp
/// reason=NothingToResume` and left the first message at "Waiting to send" on the desktop and the
/// phone, though no later check could start that agent. The message is the user's to send again:
/// it fails here with the agent's own startup error when the host reported one, and Retry on its
/// card starts the agent again and sends it.
/// A start whose own card keeps the message (`startup_error::keeps_message`) is left alone.
pub(crate) fn fail_waiting_message_after_heal_gave_up(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) {
    let failed = crate::acp::startup_error::get(project_id, session_id);
    if failed
        .as_ref()
        .is_some_and(crate::acp::startup_error::keeps_message)
    {
        return;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let snapshot = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        &db, project_id, session_id,
    );
    let Some(prompt_id) = snapshot.deliverable_head().map(|head| head.id.clone()) else {
        return;
    };
    let reason = match failed {
        Some(failed) => crate::acp::startup_error::failed_start_reason(&failed),
        None => "The agent stopped before it started a conversation, and Ghostex had nothing to restart it on, so the message was not sent.".to_string(),
    };
    fail_held_message(state, project_id, session_id, &prompt_id, &reason);
}

/// CDXC:SessionChat 2026-10-11 WHY:
/// On a Windows machine whose every new PowerShell hung for minutes, a new session's screen stayed blank while the shell loaded, and the send read that as "the agent is gone": it refused the message and tried to restart the session, which would have killed the shell that was still starting. Nothing on screen yet is what a starting agent looks like (an exited agent leaves its shell prompt or its exit text), so a blank screen counts as starting, like the restore banner. `screen_tail` holds only non-blank lines.
/// CDXC:SessionChat 2026-10-14 WHY: the restore banner stays on screen when the resume fails and the script drops to the shell (cswap's "Account-5 has no stored credentials" left "Restoring session..." above the prompt of session G7v5a), so the banner counts as starting only while no shell prompt has come back after it; otherwise a send to a dead start was held as "still starting" for good.
pub(crate) fn screen_shows_agent_starting(screen_tail: &[String]) -> bool {
    screen_tail.is_empty()
        || (screen_tail.iter().any(|line| line.trim() == RESTORE_BANNER)
            && !crate::session_chat_notice::session_chat_screen_ends_at_shell(
                &screen_tail.join("\n"),
            ))
}

/// CDXC:SessionChat 2026-10-11 DECISION:
/// User: "due to the lag due to M drive when i just started a session and tried to send chat message there it goes in chat transcript then back to composer after few seconds. this shouldn't actually happen we should just keep it in chat and keep trying every X seconds until it does get posted. imagine the user sent it then went away. we need to self heal as i said many times before!! … doesn't matter the reason we need to have best self heal for all situations". A chat message refused because the agent's input box is not there yet (still starting, a shell still loading, a resume, a repaint, a panel) is never handed back to the composer: gxserver keeps it as a startup send in the session's queue, the chat draws it in the transcript as waiting, and the queue scheduler types it the moment the input box appears, retrying every 2 s and backing off to every 15 s for as long as the session lives (`session_chat_queue_undelivered.rs`). It survives closed clients and gxserver restarts because the queue is in SQLite. It ends up Not sent (with its reason, Retry and Remove) only when retrying cannot help: a question or dialog only the user can answer, or a refusal that is not about the input box. Pictures wait with the text (session_chat_queue_attachments.rs).
/// SEE-ALSO: packages/gx-chat-core/src/session/startup_sends.rs draws the held row in the transcript; apps/desktop/src/app/native_chat/startup_delivery.rs and message_actions.rs, and apps/mobile/app/src/chat/native/transcript/MessageActions.tsx, show its waiting state with Edit and Delete.
pub(crate) fn holds_until_agent_takes_input(error: &DomainStateError) -> bool {
    (error.code == "composerNotReady"
        && !error.message.ends_with("Answer it in chat before sending."))
        || error.code == crate::session_chat_send::SESSION_CHAT_PROMPT_WAITING_CODE
}

pub(crate) fn has_pending_startup_send(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> bool {
    startup_send_held(state, project_id, session_id)
}

fn startup_send_pending(state: &AppState, target: &SessionChatSendTarget) -> bool {
    startup_send_held(state, &target.project_id, &target.session_id)
}

fn startup_send_held(state: &AppState, project_id: &str, session_id: &str) -> bool {
    open_gxserver_database(&state.paths).is_ok_and(|db| {
        crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db, project_id, session_id,
        )
        .queue
        .iter()
        .any(|prompt| prompt.startup_send && prompt.state != "failed")
    })
}

fn starting(message: &str) -> DomainStateError {
    DomainStateError {
        code: SESSION_CHAT_SESSION_STARTING,
        message: message.to_string(),
    }
}

pub(crate) async fn provider_missing(state: &AppState, project_id: &str, session_id: &str) -> bool {
    #[cfg(test)]
    if let Some(missing) = stand_in::missing(state, session_id) {
        return missing;
    }
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let lifecycle = crate::zmx::LifecycleParams {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        crate::zmx::probe_and_cache_session_provider(&repository, &lifecycle)
            .ok()
            .map(|(probe, ..)| probe.lifecycle_state == "missing")
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// CDXC:SessionTitles 2026-09-27 WHY:
/// An agent rename is typed into the agent's own input box, and a sleeping session has none: the direct write to its missing zmx daemon was lost after the new title was already saved, so the agent's older title replaced it on the next wake. A command for a session whose daemon is gone waits in the queue as a startup send and wakes the session, the same way a chat message sent to a sleeping session does (2026-09-25 decision above).
pub(crate) fn queue_startup_command_and_wake(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    command: &str,
) -> Result<(), DomainStateError> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    params.insert("text".to_string(), json!(command));
    params.insert("startupSend".to_string(), json!(true));
    crate::session_chat_queue::handle_session_chat_queue_endpoint(
        &state.paths,
        state.metadata.server_id.as_str(),
        "/api/queueSessionChatPrompt",
        &params,
    )?;
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
    let state = state.clone();
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        let outcome = wake_session(&state, &project_id, &session_id).await;
        record_wake(
            &state,
            &project_id,
            &session_id,
            &outcome,
            "The session's zmx daemon was not running when a command was queued for it.",
        );
    });
    Ok(())
}

/// CDXC:Drafts 2026-10-06 WHY:
/// A draft's agent is started by the client that opens it (the desktop's attach, the phone's background attach), so a draft created with `ghostex create-agent --defer-start` that no client opened had no zmx daemon, and a chat message sent to it waited in the queue forever. The first message to such a draft wakes it, as a send to a sleeping session does (2026-09-25 decision); a draft whose daemon is already up is left alone.
pub(crate) fn start_draft_agent_if_missing(state: &AppState, target: &SessionChatSendTarget) {
    let state = state.clone();
    let target = SessionChatSendTarget {
        project_id: target.project_id.clone(),
        session_id: target.session_id.clone(),
        zmx_name: target.zmx_name.clone(),
        session: Value::Null,
    };
    tokio::spawn(async move {
        if !provider_missing(&state, &target.project_id, &target.session_id).await {
            return;
        }
        let outcome = wake_session(&state, &target.project_id, &target.session_id).await;
        record_wake(
            &state,
            &target.project_id,
            &target.session_id,
            &outcome,
            "The draft's agent was not running when its first message was queued.",
        );
    });
}

/// A send accepted now and typed by the queue once the agent's input box appears; the chat draws
/// it in the transcript, not in the queue strip. The row keeps the send's `imagePaths` too.
/// A chat box send that failed for good stays in the thread as a failed row, in the place a held
/// message would be, with the reason on it. The draft goes with it, as for any queued message, so
/// Retry can never send it twice.
pub(crate) fn queue_failed_composer_send(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
    target: &SessionChatSendTarget,
    text: &str,
    error: DomainStateError,
) -> RoutedResponse {
    let mut startup_params = params.clone();
    startup_params.insert("startupSend".to_string(), json!(true));
    let queued = crate::session_chat_queue::handle_session_chat_queue_endpoint(
        &state.paths,
        state.metadata.server_id.as_str(),
        "/api/queueSessionChatPrompt",
        &startup_params,
    );
    let prompt_id = queued.ok().and_then(|result| {
        result
            .value
            .pointer("/prompt/id")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let Some(prompt_id) = prompt_id.filter(|prompt_id| {
        crate::session_chat_queue::fail_session_chat_queued_prompt(
            &state.paths,
            &target.project_id,
            &target.session_id,
            prompt_id,
            &error.message,
        )
        .is_ok()
    }) else {
        return domain_error_response(endpoint_path, request_id, error);
    };
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state,
        &target.project_id,
        &target.session_id,
    );
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "queued": true,
                "textBytes": text.len(),
                "queuedPromptId": prompt_id,
                "notSent": true,
            }),
        ),
    )
}

/// The same failed row for a message that has no send call left to answer: it was typed into an
/// agent that then died and could not be restarted, or a Native agent never recorded it.
/// `sent_at_ms` is when it was sent, which Retry's transcript check starts from.
pub(crate) fn queue_failed_send(
    state: &AppState,
    target: &SessionChatSendTarget,
    text: &str,
    image_paths: &[String],
    sent_at_ms: Option<i64>,
    reason: &str,
) -> Result<(), DomainStateError> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(target.project_id));
    params.insert("sessionId".to_string(), json!(target.session_id));
    params.insert("text".to_string(), json!(text));
    params.insert("startupSend".to_string(), json!(true));
    if !image_paths.is_empty() {
        params.insert("imagePaths".to_string(), json!(image_paths));
    }
    let queued = crate::session_chat_queue::handle_session_chat_queue_endpoint(
        &state.paths,
        state.metadata.server_id.as_str(),
        "/api/queueSessionChatPrompt",
        &params,
    )?;
    let prompt_id = queued
        .value
        .pointer("/prompt/id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Some(sent_at_ms) = sent_at_ms {
        crate::session_chat_queue::date_session_chat_queued_prompt(
            &state.paths,
            prompt_id,
            sent_at_ms,
        )?;
    }
    crate::session_chat_queue::fail_session_chat_queued_prompt(
        &state.paths,
        &target.project_id,
        &target.session_id,
        prompt_id,
        reason,
    )?;
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state,
        &target.project_id,
        &target.session_id,
    );
    Ok(())
}

pub(crate) fn queue_startup_send(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
    target: &SessionChatSendTarget,
    text: &str,
) -> RoutedResponse {
    queue_startup_send_with_reason(state, endpoint_path, request_id, params, target, text, None)
}

struct StartupQueueOptions<'a> {
    reason: Option<&'a str>,
    rewind_failure_gen_before_send: Option<u64>,
}

pub(crate) fn queue_startup_send_with_reason(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
    target: &SessionChatSendTarget,
    text: &str,
    queued_reason: Option<&str>,
) -> RoutedResponse {
    queue_startup_send_inner(
        state,
        endpoint_path,
        request_id,
        params,
        target,
        text,
        StartupQueueOptions {
            reason: queued_reason,
            rewind_failure_gen_before_send: None,
        },
    )
}

/// Same as `queue_startup_send_with_reason` for a composer send held because a rewind was in
/// flight: if that rewind failed late between the send refusal and this insert, pauses the queued
/// row BEFORE broadcasting/kicking the scheduler so it can never be sent into the un-rewound chat.
pub(crate) fn queue_startup_send_for_rewind(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
    target: &SessionChatSendTarget,
    text: &str,
    rewind_failure_gen_before_send: u64,
) -> RoutedResponse {
    queue_startup_send_inner(
        state,
        endpoint_path,
        request_id,
        params,
        target,
        text,
        StartupQueueOptions {
            reason: Some("agentBusy"),
            rewind_failure_gen_before_send: Some(rewind_failure_gen_before_send),
        },
    )
}

fn pause_if_late_rewind_failed(
    state: &AppState,
    target: &SessionChatSendTarget,
    expected_gen: Option<u64>,
) {
    let Some(expected_gen) = expected_gen else {
        return;
    };
    if crate::session_chat_rewind::native::late_failure_generation(
        &target.project_id,
        &target.session_id,
    ) == expected_gen
    {
        return;
    }
    if let Ok(db) = open_gxserver_database(&state.paths) {
        if let Ok(paused) = crate::session_chat_queue::pause_queued_prompts_for_session(
            &db,
            &target.project_id,
            &target.session_id,
        ) {
            if paused > 0 {
                crate::session_chat_rewind::native::note_late_failure_paused(
                    &target.project_id,
                    &target.session_id,
                );
            }
        }
    }
}

fn queue_startup_send_inner(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
    target: &SessionChatSendTarget,
    text: &str,
    options: StartupQueueOptions<'_>,
) -> RoutedResponse {
    // CDXC:SessionChat 2026-11-10 WHY: an agent that resends a message while the first copy still
    // waits for the starting agent (GitHub #531: a coordinator whose send printed no status) gets the
    // held copy back instead of a second one. The chat box (a `draftVersion`) is left alone: a
    // person may mean to send the same words twice.
    // An agent can intentionally send the same words again after another message.
    // The send ledger already deduplicates retries carrying the same request id.
    let identified_agent_send = crate::session_chat_send_requests::client_named_send()
        && crate::coordinators::split_agent_message(text).is_some();
    if !identified_agent_send && params.get("draftVersion").is_none_or(Value::is_null) {
        if let Some(held) = held_startup_send_with_text(state, target, text) {
            pause_if_late_rewind_failed(state, target, options.rewind_failure_gen_before_send);
            let mut payload = json!({
                "queued": true,
                "textBytes": text.len(),
                "queuedPromptId": held,
                "alreadyHeld": true,
            });
            if let Some(reason) = options.reason {
                payload["queuedReason"] = json!(reason);
            }
            return routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, payload),
            );
        }
    }
    let mut startup_params = params.clone();
    startup_params.insert("startupSend".to_string(), json!(true));
    match crate::session_chat_queue::with_pause_if_late_rewind_after(
        options.rewind_failure_gen_before_send,
        || {
            crate::session_chat_queue::handle_session_chat_queue_endpoint(
                &state.paths,
                state.metadata.server_id.as_str(),
                "/api/queueSessionChatPrompt",
                &startup_params,
            )
        },
    ) {
        Ok(result) => {
            pause_if_late_rewind_failed(state, target, options.rewind_failure_gen_before_send);
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state,
                &target.project_id,
                &target.session_id,
            );
            let mut payload = json!({
                "queued": true,
                "textBytes": text.len(),
                "queuedPromptId": result.value.pointer("/prompt/id"),
            });
            if let Some(reason) = options.reason {
                payload["queuedReason"] = json!(reason);
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, payload),
            )
        }
        // This path has not tried the terminal. A failed insert rolled back both
        // the new message and the release of its predecessors. Allow the same id again.
        Err(error)
            if options.reason == Some(crate::session_chat_queue::BEHIND_EARLIER)
                && error.code == "internalError" =>
        {
            domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "dependencyUnavailable",
                    message: error.message,
                },
            )
        }
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// The id of a message with exactly this text already held for the session's starting agent.
fn held_startup_send_with_text(
    state: &AppState,
    target: &SessionChatSendTarget,
    text: &str,
) -> Option<String> {
    let db = open_gxserver_database(&state.paths).ok()?;
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        &db,
        &target.project_id,
        &target.session_id,
    )
    .queue
    .into_iter()
    .find(|prompt| {
        prompt.startup_send
            && prompt.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_QUEUED
            && prompt.text == text
    })
    .map(|prompt| prompt.id)
}

/// A stand-in for a session's zmx daemon, for tests: gone until a wake brings it up.
#[cfg(test)]
pub(crate) mod stand_in {
    use super::*;
    use std::time::Duration;

    #[derive(Clone, Default)]
    pub(crate) struct Daemon {
        pub(crate) up: bool,
        /// Wakes that got as far as starting it.
        pub(crate) wakes: u32,
        /// How long a start takes.
        pub(crate) slow: Duration,
        pub(crate) cannot_start: bool,
        /// The switches of the last wake.
        pub(crate) switches: Vec<String>,
    }

    /// By database folder and session: every test has a folder of its own.
    static DAEMONS: LazyLock<Mutex<HashMap<String, Daemon>>> = LazyLock::new(Default::default);

    fn key(state: &AppState, session_id: &str) -> String {
        format!("{}|{session_id}", state.paths.app_state_dir.display())
    }

    pub(crate) fn set(state: &AppState, session_id: &str, daemon: Daemon) {
        DAEMONS
            .lock()
            .unwrap()
            .insert(key(state, session_id), daemon);
    }

    pub(crate) fn get(state: &AppState, session_id: &str) -> Option<Daemon> {
        DAEMONS
            .lock()
            .unwrap()
            .get(&key(state, session_id))
            .cloned()
    }

    pub(super) fn missing(state: &AppState, session_id: &str) -> Option<bool> {
        get(state, session_id).map(|daemon| !daemon.up)
    }

    pub(super) async fn wake(
        state: &AppState,
        session_id: &str,
        switches: &[&str],
    ) -> Option<WakeOutcome> {
        let daemon = get(state, session_id)?;
        tokio::time::sleep(daemon.slow).await;
        let mut daemons = DAEMONS.lock().unwrap();
        let daemon = daemons.get_mut(&key(state, session_id))?;
        daemon.wakes += 1;
        daemon.switches = switches.iter().map(|name| name.to_string()).collect();
        if daemon.cannot_start {
            return Some(WakeOutcome::Failed("no such program".to_string()));
        }
        daemon.up = true;
        open_gxserver_database(&state.paths)
            .unwrap()
            .execute(
                "UPDATE sessions SET lifecycleState = 'running' WHERE sessionId = ?1 AND lifecycleState = 'sleeping'",
                [session_id],
            )
            .unwrap();
        Some(WakeOutcome::Woke)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const LIMIT: Duration = Duration::from_millis(120);

    #[tokio::test]
    async fn a_change_waits_for_a_wake_that_is_under_way() {
        assert!(wake_is_over("Pwait", "S1").await.is_ok());
        let under_way = UnderWay::begin("Pwait", "S1").unwrap();
        // A second wake leaves the mark of the first alone.
        assert!(UnderWay::begin("Pwait", "S1").is_none());
        assert!(wake_is_over_within("Pwait", "S1", LIMIT).await.is_err());
        assert!(wake_is_over_within("Pwait", "S2", LIMIT).await.is_ok());

        let waits = tokio::spawn(async { wake_is_over("Pwait", "S1").await.is_ok() });
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!waits.is_finished());
        drop(under_way);
        assert!(waits.await.unwrap());
    }

    #[tokio::test]
    async fn a_wake_that_is_cut_off_leaves_no_mark() {
        let request = tokio::spawn(async {
            let _under_way = UnderWay::begin("Pcut", "S1").unwrap();
            std::future::pending::<()>().await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(wake_is_over_within("Pcut", "S1", LIMIT).await.is_err());
        request.abort();
        let _ = request.await;
        assert!(wake_is_over_within("Pcut", "S1", LIMIT).await.is_ok());
    }
}
