//! Rewind in a Native chat, where the agent runs inside `ghostex acp-host` instead of a terminal.
//!
//! CDXC:SessionChat 2026-11-24 DECISION:
//! User (Q102): build Rewind for Native chats for Claude Code, Codex and Antigravity where possible. Claude Code goes back by restarting at the message before the prompt (acp/driver_claude_rewind.rs), Codex through its app-server's `thread/revert` (acp/driver_codex_rewind.rs); both leave files as they are, like Terminal's rewind. Antigravity's `agy acp` (1.5.16) has no way to go back (no fork, truncate or rewind method, no rewind in the CLI), so its chats keep Rewind hidden (`agent_supports_rewind` in packages/gx-chat-core/src/transcript/presentation.rs).

use super::codex;
use super::*;
use crate::domain::DomainRepository;
use crate::pi_chat_channel::ChannelError;
use crate::session_chat_send::SessionChatSendTarget;
use crate::storage::open_gxserver_database;

/// Restarting Claude Code (or reading Codex's turn pages) can take a while on a long chat.
const NATIVE_REWIND_TIMEOUT: Duration = Duration::from_secs(90);
/// How long rewind waits for a stopped Native agent to start and connect its host channel.
const NATIVE_REWIND_WAKE_TIMEOUT: Duration = Duration::from_secs(45);
const NATIVE_REWIND_WAKE_POLL: Duration = Duration::from_millis(150);
/// How long the HTTP request waits for the detached rewind task before returning an in-progress
/// answer (below older desktop clients' 60 s timeout and phone clients' 75 s timeout). The task
/// keeps running until the host answers, adopting the new identity and resnapshotting the chat.
const NATIVE_REWIND_RESPONSE_WAIT: Duration = Duration::from_secs(55);

#[cfg(test)]
pub(crate) mod test_response_wait {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    use std::time::Duration;

    static OVERRIDES: LazyLock<Mutex<HashMap<(String, String), Duration>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    pub(crate) fn set(project_id: &str, session_id: &str, wait: Duration) {
        OVERRIDES
            .lock()
            .unwrap()
            .insert((project_id.to_string(), session_id.to_string()), wait);
    }

    pub(crate) fn clear(project_id: &str, session_id: &str) {
        OVERRIDES
            .lock()
            .unwrap()
            .remove(&(project_id.to_string(), session_id.to_string()));
    }

    pub(super) fn get(project_id: &str, session_id: &str) -> Option<Duration> {
        OVERRIDES
            .lock()
            .ok()?
            .get(&(project_id.to_string(), session_id.to_string()))
            .copied()
    }
}

#[cfg(test)]
fn response_wait(project_id: &str, session_id: &str) -> Duration {
    test_response_wait::get(project_id, session_id).unwrap_or(NATIVE_REWIND_RESPONSE_WAIT)
}

#[cfg(not(test))]
fn response_wait(_project_id: &str, _session_id: &str) -> Duration {
    NATIVE_REWIND_RESPONSE_WAIT
}

#[derive(Clone)]
struct LateRewindFailure {
    title: String,
    detail: String,
    detected_at: String,
    paused_any: bool,
}

type LateFailureMap = Mutex<HashMap<(String, String), LateRewindFailure>>;
type LateFailureGenMap = Mutex<HashMap<(String, String), u64>>;

static LATE_REWIND_FAILURES: std::sync::LazyLock<LateFailureMap> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static LATE_REWIND_FAILURE_GENERATIONS: std::sync::LazyLock<LateFailureGenMap> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Monotonic per-session counter incremented whenever a detached rewind fails late, BEFORE
/// pausing queued messages or withdrawing in-flight sends. Used by queue delivery and composer
/// sends to detect a late failure that landed while a delivery or enqueue was racing it.
pub(crate) fn late_failure_generation(project_id: &str, session_id: &str) -> u64 {
    LATE_REWIND_FAILURE_GENERATIONS
        .lock()
        .ok()
        .and_then(|map| {
            map.get(&(project_id.to_string(), session_id.to_string()))
                .copied()
        })
        .unwrap_or(0)
}

fn bump_late_failure_generation(project_id: &str, session_id: &str) {
    let mut map = LATE_REWIND_FAILURE_GENERATIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let entry = map
        .entry((project_id.to_string(), session_id.to_string()))
        .or_insert(0);
    *entry = entry.saturating_add(1);
}

fn record_late_failure(
    project_id: &str,
    session_id: &str,
    title: String,
    detail: String,
) -> String {
    let detected_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if let Ok(mut map) = LATE_REWIND_FAILURES.lock() {
        map.insert(
            (project_id.to_string(), session_id.to_string()),
            LateRewindFailure {
                title,
                detail,
                detected_at: detected_at.clone(),
                paused_any: false,
            },
        );
    }
    detected_at
}

fn update_late_failure_after_pause(
    project_id: &str,
    session_id: &str,
    detected_at: &str,
    base_error: &str,
    paused_count: usize,
    pause_failed: bool,
) {
    if let Ok(mut map) = LATE_REWIND_FAILURES.lock() {
        let key = (project_id.to_string(), session_id.to_string());
        if let Some(entry) = map.get_mut(&key) {
            if entry.detected_at != detected_at {
                return;
            }
            let paused_any = entry.paused_any || paused_count > 0;
            entry.paused_any = paused_any;
            entry.detail = if pause_failed {
                format!(
                    "{base_error} Queued messages could not all be paused and may go out. Check the chat before sending more."
                )
            } else if paused_any {
                format!(
                    "{base_error} Queued messages were paused so nothing was sent before you check."
                )
            } else {
                base_error.to_string()
            };
        }
    }
}

/// Notes that a racing queued or in-flight message was paused for the active late rewind failure
/// so the failure card tells the user queued messages were paused.
pub(crate) fn note_late_failure_paused(project_id: &str, session_id: &str) {
    if let Ok(mut map) = LATE_REWIND_FAILURES.lock() {
        let key = (project_id.to_string(), session_id.to_string());
        if let Some(entry) = map.get_mut(&key) {
            entry.paused_any = true;
            if !entry.detail.contains("Queued messages") {
                entry.detail = format!(
                    "{} Queued messages were paused so nothing was sent before you check.",
                    entry.detail
                );
            }
        }
    }
}

pub(crate) fn clear_late_failure(project_id: &str, session_id: &str) {
    if let Ok(mut map) = LATE_REWIND_FAILURES.lock() {
        map.remove(&(project_id.to_string(), session_id.to_string()));
    }
}

pub(crate) fn dismiss_late_failure(project_id: &str, session_id: &str, detected_at: &str) -> bool {
    let Ok(mut map) = LATE_REWIND_FAILURES.lock() else {
        return false;
    };
    let key = (project_id.to_string(), session_id.to_string());
    if map
        .get(&key)
        .is_some_and(|failure| failure.detected_at == detected_at)
    {
        map.remove(&key);
        return true;
    }
    false
}

async fn pause_queued_for_late_failure(
    paths: &crate::paths::GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> (usize, bool) {
    async fn try_pause(
        paths: &crate::paths::GxserverPaths,
        project_id: &str,
        session_id: &str,
        attempts: usize,
    ) -> Result<usize, ()> {
        for attempt in 0..attempts {
            let paths = paths.clone();
            let pid = project_id.to_string();
            let sid = session_id.to_string();
            let res = tokio::task::spawn_blocking(move || {
                open_gxserver_database(&paths).ok().and_then(|db| {
                    crate::session_chat_queue::pause_queued_prompts_for_session(&db, &pid, &sid)
                        .ok()
                })
            })
            .await
            .ok()
            .flatten();
            if let Some(count) = res {
                return Ok(count);
            }
            if attempt + 1 < attempts {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Err(())
    }

    let mut total_paused = 0usize;
    let mut pause_failed = false;
    match try_pause(paths, project_id, session_id, 5).await {
        Ok(n) => total_paused += n,
        Err(()) => pause_failed = true,
    }

    // While `RewindInFlightGuard` is still held, wait for any in-flight `sending` row to settle
    // without ever marking a `sending` row paused (a message already handed over must never show
    // as paused while going out; one that hasn't been handed over yet aborts on the bumped
    // `late_failure_generation` / `rewind_in_flight` / `withdraw_unwanted` and flips atomically
    // from `sending` to `queued` + `paused = 1`). Pause any newly queued rows during the wait.
    let wait_started = std::time::Instant::now();
    let mut settled = false;
    while wait_started.elapsed() < Duration::from_secs(3) {
        let paths_check = paths.clone();
        let pid = project_id.to_string();
        let sid = session_id.to_string();
        let still_sending = tokio::task::spawn_blocking(move || {
            open_gxserver_database(&paths_check).ok().and_then(|db| {
                crate::session_chat_queue::has_sending_prompts_for_session(&db, &pid, &sid).ok()
            })
        })
        .await
        .ok()
        .flatten();
        if still_sending == Some(false) {
            settled = true;
            break;
        }
        if let Ok(n) = try_pause(paths, project_id, session_id, 1).await {
            total_paused += n;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if !settled {
        pause_failed = true;
    }

    match try_pause(paths, project_id, session_id, 3).await {
        Ok(n) => total_paused += n,
        Err(()) => pause_failed = true,
    }
    (total_paused, pause_failed)
}

/// Non-blocking chat notice explaining a detached rewind that failed after the HTTP request
/// already returned in-progress.
pub(crate) fn late_failure_notice(
    project_id: &str,
    session_id: &str,
) -> Option<crate::session_chat_notice::SessionChatTerminalNotice> {
    let failure = LATE_REWIND_FAILURES
        .lock()
        .ok()?
        .get(&(project_id.to_string(), session_id.to_string()))?
        .clone();
    let mut notice = crate::session_chat_notice::SessionChatTerminalNotice::new(
        crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_NOTE,
        crate::session_chat_notice::SessionChatTerminalNoticeSeverity::Error,
        crate::session_chat_notice::SessionChatTerminalNoticeSource::Watchdog,
        failure.title,
    )
    .with_detail(failure.detail)
    .with_input_blocking(false);
    notice.detected_at = failure.detected_at;
    Some(notice)
}

/// CDXC:SessionChat 2026-12-29 WHY:
/// GitHub #3118: a Native chat whose process stopped (idle auto-stop or Ghostex restart) failed
/// `/api/rewindSessionChat` immediately with `"Claude Code isn't connected yet. Try again in a
/// moment."` because nothing woke the stopped agent. Rewind now validates the target message first
/// (so an un-rewindable pre-compaction message fails fast without spinning up a process), then runs
/// wake + host rewind + identity adoption + resnapshot in a detached task that owns
/// `RewindInFlightGuard`. The HTTP request waits at most 55 s before returning an in-progress
/// answer; even if it returns early or the client disconnects, the task finishes cleanly with the
/// full 90 s host timeout instead of rolling back a rewind the host already started or dropping
/// identity adoption. If the detached task fails after the request already returned in-progress,
/// it pauses any messages queued during the rewind BEFORE releasing `RewindInFlightGuard` and
/// records a chat notice so nothing is sent into the un-rewound conversation.
pub(super) async fn rewind(
    state: &AppState,
    target: SessionChatSendTarget,
    message_id: &str,
    agent: &str,
) -> Result<Value, DomainStateError> {
    let label = match agent {
        "codex" => "Codex",
        "opencode" => "OpenCode",
        "pi" => "Pi Agent",
        _ => "Claude Code",
    };
    let Some(guard) = RewindInFlightGuard::claim(&target.project_id, &target.session_id) else {
        return Err(agent_busy("A rewind is already running for this session."));
    };
    clear_late_failure(&target.project_id, &target.session_id);
    not_working(&target.session, label)?;
    // Validate transcript-level eligibility before waking a stopped agent so messages from before
    // a compaction or unknown prompts return their exact error without starting a process.
    let check_session = target.session.clone();
    let check_message_id = message_id.to_string();
    let check_agent = agent.to_string();
    crate::server::blocking_section(move || {
        validate_before_wake(&check_session, &check_message_id, &check_agent)
    })
    .await?;

    let wait = response_wait(&target.project_id, &target.session_id);
    let task_state = state.clone();
    let task_message_id = message_id.to_string();
    let task_agent = agent.to_string();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let responder = std::sync::Arc::new(Mutex::new(Some(tx)));
    let task_responder = responder.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let project_id = target.project_id.clone();
        let session_id = target.session_id.clone();
        let outcome =
            run_detached_rewind(&task_state, target, &task_message_id, &task_agent, label).await;
        let succeeded = outcome.is_ok();
        let sender = task_responder
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let undelivered = match sender {
            Some(tx) => tx.send(outcome).err(),
            None => Some(outcome),
        };
        if let Some(Err(error)) = undelivered {
            // The HTTP caller already returned in-progress (or disconnected): bump the failure
            // generation and withdraw any unpicked channel sends BEFORE pausing queued rows and
            // waiting for `sending` rows to settle (all while `_guard` is still held) so nothing
            // sends into the un-rewound chat and nothing actively being handed over is shown as
            // paused.
            bump_late_failure_generation(&project_id, &session_id);
            let detected_at = record_late_failure(
                &project_id,
                &session_id,
                format!("{label} couldn't go back"),
                error.message.clone(),
            );
            crate::pi_chat_channel::withdraw_unwanted(&project_id, &session_id);
            let (paused_count, pause_failed) =
                pause_queued_for_late_failure(&task_state.paths, &project_id, &session_id).await;
            update_late_failure_after_pause(
                &project_id,
                &session_id,
                &detected_at,
                &error.message,
                paused_count,
                pause_failed,
            );
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                &task_state,
                &project_id,
                &session_id,
            );
            crate::session_chat_options::forget_session_chat_options(
                &task_state,
                &project_id,
                &session_id,
            );
            crate::session_chat_options::schedule_session_chat_option_redetect(
                &task_state,
                &project_id,
                &session_id,
                Some(&task_agent),
            );
            crate::session_chat_follower::request_session_chat_resnapshot(
                &task_state,
                &project_id,
                &session_id,
            );
            log_session_chat_rewind(
                LogLevel::Warn,
                "sessionChatRewindFailed",
                json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "targetMessageId": task_message_id,
                    "agent": task_agent,
                    "native": true,
                    "error": error.code,
                    "pausedQueued": paused_count,
                    "pauseFailed": pause_failed,
                }),
                Some(error.message),
            );
        }
        drop(_guard);
        if succeeded {
            crate::session_chat_queue_runtime::kick_session_chat_queue();
        }
    });

    match tokio::time::timeout(wait, &mut rx).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => Err(session_not_running(format!(
            "{label} rewind stopped before it finished. Check the chat before trying again."
        ))),
        Err(_) => {
            let took = responder.lock().unwrap_or_else(|e| e.into_inner()).take();
            if took.is_none() {
                // The detached task already took the sender and is about to send (or just sent)
                // its outcome; await it directly so a delivered outcome is never reported as
                // in-progress.
                return match rx.await {
                    Ok(outcome) => outcome,
                    Err(_) => Err(session_not_running(format!(
                        "{label} rewind stopped before it finished. Check the chat before trying again."
                    ))),
                };
            }
            Ok(json!({
                "ok": true,
                "inProgress": true,
                "warning": format!(
                    "{label} is still going back to that message. The chat will update as soon as it finishes."
                ),
                "targetMessageId": message_id,
                "leafId": null,
            }))
        }
    }
}

async fn run_detached_rewind(
    state: &AppState,
    target: SessionChatSendTarget,
    message_id: &str,
    agent: &str,
    label: &str,
) -> Result<Value, DomainStateError> {
    let target = ensure_connected(state, target, label).await?;
    idle(&target.session, label)?;
    let result = match agent {
        "codex" => rewind_codex(state, &target, message_id).await?,
        "opencode" => ask_host(&target, json!({ "messageId": message_id }), "OpenCode").await?,
        "pi" => rewind_pi(state, &target, message_id).await?,
        _ => rewind_claude(state, &target, message_id).await?,
    };
    crate::session_chat_follower::request_session_chat_resnapshot(
        state,
        &target.project_id,
        &target.session_id,
    );
    // Force an immediate screen-state refresh so clearing `last_error` on rewind drops any stale
    // error card right away instead of waiting for the 5-second detector cache TTL.
    crate::session_chat_options::schedule_session_chat_option_redetect(
        state,
        &target.project_id,
        &target.session_id,
        Some(agent),
    );
    log_session_chat_rewind(
        LogLevel::Info,
        "sessionChatRewound",
        json!({
            "projectId": target.project_id,
            "sessionId": target.session_id,
            "targetMessageId": message_id,
            "agent": agent,
            "native": true,
        }),
        None,
    );
    Ok(result)
}

fn not_working(session: &Value, label: &str) -> Result<(), DomainStateError> {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return Ok(());
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if crate::presentation::presentation_activity(session, &now) == "working" {
        return Err(agent_busy(format!(
            "{label} is still working. Wait for it to finish, or stop it, and then rewind."
        )));
    }
    Ok(())
}

fn validate_before_wake(
    session: &Value,
    message_id: &str,
    agent: &str,
) -> Result<(), DomainStateError> {
    match agent {
        "claude" | "openclaude" => {
            let path = claude_transcript_path(session)?;
            let _ = resolve_rewind_target(&path, message_id, None, None)?;
            Ok(())
        }
        "codex" => {
            let thread_id = read_runtime_text(session, "agentSessionId")
                .ok_or_else(|| message_not_found("This session has no Codex transcript yet."))?;
            let path = crate::session_chat::resolve_session_chat_transcript_path(
                SessionChatTranscriptAgent::Codex,
                Some(&thread_id),
                read_runtime_text(session, "agentSessionPath").as_deref(),
            )
            .ok_or_else(|| message_not_found("This session has no Codex transcript yet."))?;
            let prompts = codex::prompts(&path)?;
            if !prompts.iter().any(|(id, _)| id == message_id) {
                return Err(message_not_found(
                    "That message is not an active user prompt of this conversation.",
                ));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn older_ghostex_error(label: &str) -> DomainStateError {
    DomainStateError {
        code: "unsupportedAgent",
        message: format!(
            "{label} was started by an older Ghostex, so it can't go back yet. Rewind works here after {label} restarts."
        ),
    }
}

#[cfg(test)]
pub(crate) mod test_wake {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex};

    type WakeFn = Arc<dyn Fn() -> crate::session_chat_send_wake::WakeOutcome + Send + Sync>;

    static HOOKS: LazyLock<Mutex<HashMap<(String, String), WakeFn>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    pub(crate) fn set(
        project_id: &str,
        session_id: &str,
        hook: impl Fn() -> crate::session_chat_send_wake::WakeOutcome + Send + Sync + 'static,
    ) {
        HOOKS.lock().unwrap().insert(
            (project_id.to_string(), session_id.to_string()),
            Arc::new(hook),
        );
    }

    pub(crate) fn clear(project_id: &str, session_id: &str) {
        HOOKS
            .lock()
            .unwrap()
            .remove(&(project_id.to_string(), session_id.to_string()));
    }

    pub(super) fn invoke(
        project_id: &str,
        session_id: &str,
    ) -> Option<crate::session_chat_send_wake::WakeOutcome> {
        let hook = HOOKS
            .lock()
            .ok()?
            .get(&(project_id.to_string(), session_id.to_string()))
            .cloned()?;
        Some(hook())
    }
}

fn reload_target(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<SessionChatSendTarget, DomainStateError> {
    let mut reload_params = Map::new();
    reload_params.insert("projectId".to_string(), json!(project_id));
    reload_params.insert("sessionId".to_string(), json!(session_id));
    resolve_session_chat_send_target(state, &reload_params, "rewindSessionChat")
}

/// Ensures the Native host for `target` is running and connected with the `"rewind"` capability,
/// waking a stopped session or healing an exited host first when needed.
async fn ensure_connected(
    state: &AppState,
    target: SessionChatSendTarget,
    label: &str,
) -> Result<SessionChatSendTarget, DomainStateError> {
    let (pid, sid) = (target.project_id.clone(), target.session_id.clone());
    // Re-read the row fresh after `validate_before_wake` so a concurrent wake (a send or another
    // device) that already brought the session to `running` with a live host is never treated as
    // sleeping.
    let target = reload_target(state, &pid, &sid)?;
    let running = crate::presentation::effective_lifecycle_state(&target.session) == "running";
    if running && crate::acp::channel::live(&pid, &sid, "rewind").is_some() {
        return Ok(target);
    }
    if running && crate::acp::channel::live(&pid, &sid, "state").is_some() {
        return Err(older_ghostex_error(label));
    }
    if crate::acp::channel::is_switching(&pid, &sid) {
        return Err(agent_busy(
            "This chat is switching between Terminal and Native mode. Try again in a moment.",
        ));
    }
    // Forget any cached channel without banning its instance: if a fresh host just registered
    // concurrently it will reconnect on its next poll, while a sleeping session proceeds to wake.
    if !running {
        crate::pi_chat_channel::close_for_session(&pid, &sid);
    }
    #[cfg(test)]
    let hooked = test_wake::invoke(&pid, &sid);
    #[cfg(not(test))]
    let hooked: Option<crate::session_chat_send_wake::WakeOutcome> = None;

    if let Some(outcome) = hooked {
        crate::acp::startup_error::clear(&pid, &sid);
        match outcome {
            crate::session_chat_send_wake::WakeOutcome::Woke => {
                crate::pi_chat_channel::forget_for_session(&pid, &sid);
            }
            crate::session_chat_send_wake::WakeOutcome::AlreadyWaking => {}
            crate::session_chat_send_wake::WakeOutcome::Blocked(reason) => {
                return Err(session_not_running(format!(
                    "This chat is stopped and couldn't start ({reason})."
                )));
            }
            crate::session_chat_send_wake::WakeOutcome::Failed(reason) => {
                return Err(session_not_running(format!(
                    "Couldn't start {label} to rewind: {reason}"
                )));
            }
        }
    } else if crate::session_chat_send_wake::provider_missing(state, &pid, &sid).await {
        crate::acp::startup_error::clear(&pid, &sid);
        match crate::session_chat_send_wake::wake_session(state, &pid, &sid).await {
            crate::session_chat_send_wake::WakeOutcome::Woke => {
                // Teardown is over once wake finishes; forget any unbanned dying channel (e.g.
                // from an internal cycle) without banning or clearing a startup error the new
                // host may already have reported.
                crate::pi_chat_channel::forget_for_session(&pid, &sid);
            }
            crate::session_chat_send_wake::WakeOutcome::AlreadyWaking => {}
            crate::session_chat_send_wake::WakeOutcome::Blocked(reason) => {
                return Err(session_not_running(format!(
                    "This chat is stopped and couldn't start ({reason})."
                )));
            }
            crate::session_chat_send_wake::WakeOutcome::Failed(reason) => {
                return Err(session_not_running(format!(
                    "Couldn't start {label} to rewind: {reason}"
                )));
            }
        }
    } else {
        let zmx_name = target.zmx_name.clone();
        let host_running =
            tokio::task::spawn_blocking(move || crate::acp::host_process_running(&zmx_name))
                .await
                .unwrap_or(true);
        if !host_running {
            crate::acp::startup_error::clear(&pid, &sid);
            if let Some(reason) =
                crate::session_chat_agent_restart::heal_failed_start(state, &pid, &sid).await
            {
                return Err(session_not_running(reason));
            }
        }
    }
    let started = std::time::Instant::now();
    loop {
        if crate::acp::channel::live(&pid, &sid, "rewind").is_some() {
            let reloaded = reload_target(state, &pid, &sid)?;
            if crate::presentation::effective_lifecycle_state(&reloaded.session) == "running" {
                return Ok(reloaded);
            }
        } else if crate::acp::channel::live(&pid, &sid, "state").is_some()
            && reload_target(state, &pid, &sid).is_ok_and(|reloaded| {
                crate::presentation::effective_lifecycle_state(&reloaded.session) == "running"
            })
        {
            return Err(older_ghostex_error(label));
        }
        if let Some(err) = crate::acp::startup_error::get(&pid, &sid) {
            return Err(session_not_running(err.message));
        }
        if started.elapsed() >= NATIVE_REWIND_WAKE_TIMEOUT {
            return Err(session_not_running(format!(
                "{label} didn't finish starting in time to rewind. Try again, or send a message to start the chat first."
            )));
        }
        tokio::time::sleep(NATIVE_REWIND_WAKE_POLL).await;
    }
}

fn idle(session: &Value, label: &str) -> Result<(), DomainStateError> {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return Err(session_not_running(format!("{label} is not running.")));
    }
    not_working(session, label)
}

async fn ask_host(
    target: &SessionChatSendTarget,
    params: Value,
    label: &str,
) -> Result<Value, DomainStateError> {
    crate::acp::channel::request(
        &target.project_id,
        &target.session_id,
        "rewind",
        params,
        NATIVE_REWIND_TIMEOUT,
    )
    .await
    .map_err(|error| host_error(error, label))
}

fn host_error(error: ChannelError, label: &str) -> DomainStateError {
    match error {
        ChannelError::Failed(message) => match message.as_str() {
            "ACP_AGENT_BUSY" => agent_busy(format!(
                "{label} is still working. Wait for it to finish, or stop it, and then rewind."
            )),
            "REWIND_NOT_FOUND" => message_not_found(
                "That message is not a user prompt of this conversation, so there is nothing to rewind to.",
            ),
            "REWIND_STEER" => DomainStateError {
                code: "rewindRejected",
                message: "Codex can't go back to a message sent while it was already working. Pick the message that started that reply instead. Nothing was changed.".to_string(),
            },
            detail if detail.starts_with("REWIND_UNSUPPORTED") => {
                eprintln!("[gxserver] native rewind unsupported: {detail}");
                DomainStateError {
                    code: "unsupportedAgent",
                    message: format!("This version of {label} can't go back in this chat. Update {label}, then try again."),
                }
            }
            detail => {
                eprintln!("[gxserver] native rewind failed: {detail}");
                DomainStateError {
                    code: "rewindFailed",
                    message: format!("{label} couldn't go back to that message, so nothing changed. Try again."),
                }
            }
        },
        ChannelError::Unsupported(_) => DomainStateError {
            code: "unsupportedAgent",
            message: format!("{label} was started by an older Ghostex, so it can't go back yet. Rewind works here after {label} restarts."),
        },
        ChannelError::Unavailable(_) => session_not_running(format!(
            "{label} isn't connected right now. Try again in a moment."
        )),
        ChannelError::NoAnswer => DomainStateError {
            code: "timeout",
            message: format!("{label} didn't confirm that it went back. Check the chat before you try again."),
        },
    }
}

/// Claude Code: record the rewind for the chat readers first (the restarted process reads the
/// same record), then have the host restart Claude at the row before the prompt.
async fn rewind_claude(
    state: &AppState,
    target: &SessionChatSendTarget,
    message_id: &str,
) -> Result<Value, DomainStateError> {
    let path = claude_transcript_path(&target.session)?;
    // No start time: a restarted Claude Code loads only what follows the latest compaction, so a
    // prompt above one is refused (`beforeCompaction`) instead of a resume point Claude can't find.
    let rewind_target = resolve_rewind_target(&path, message_id, None, None)?;
    let warning = rewind_claude_to(state, target, &path, rewind_target.leaf_id.clone()).await?;
    Ok(json!({
        "ok": true,
        "warning": warning,
        "targetMessageId": rewind_target.message_id,
        "leafId": rewind_target.leaf_id,
    }))
}

/// How long a turn that was just ended may take to settle before Claude goes back.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(20);

/// Whether this chat is going back right now: a message sent into it waits until it has.
pub(crate) fn rewind_in_flight(project_id: &str, session_id: &str) -> bool {
    let key = format!("{project_id}|{session_id}");
    REWINDS_IN_FLIGHT
        .get()
        .and_then(|in_flight| in_flight.lock().ok())
        .is_some_and(|in_flight| in_flight.contains(&key))
}

/// Ends what a Native Claude chat waits on with `end_turn`, then makes Claude forget everything
/// after the row `leaf_id` (`None`: everything). For a stop by a safety check
/// (model_switch_question/take_back.rs), where the row can lie inside a turn.
pub(crate) async fn go_back_to(
    state: &AppState,
    target: &SessionChatSendTarget,
    leaf_id: Option<String>,
    end_turn: impl std::future::Future<Output = Result<(), DomainStateError>>,
) -> Result<(), DomainStateError> {
    let path = claude_transcript_path(&target.session)?;
    let Some(_guard) = RewindInFlightGuard::claim(&target.project_id, &target.session_id) else {
        return Err(agent_busy("This chat is already going back."));
    };
    end_turn.await?;
    let started = std::time::Instant::now();
    let warning = loop {
        match rewind_claude_to(state, target, &path, leaf_id.clone()).await {
            Err(error) if error.code == "agentBusy" && started.elapsed() < SETTLE_TIMEOUT => {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            other => break other?,
        }
    };
    crate::session_chat_follower::request_session_chat_resnapshot(
        state,
        &target.project_id,
        &target.session_id,
    );
    log_session_chat_rewind(
        LogLevel::Info,
        "sessionChatRewound",
        json!({
            "projectId": target.project_id,
            "sessionId": target.session_id,
            "leafId": leaf_id,
            "warning": warning,
            "agent": "claude",
            "native": true,
        }),
        None,
    );
    Ok(())
}

/// Restarts Claude at the row `leaf_id`; the answer is a warning for the user, if any.
async fn rewind_claude_to(
    state: &AppState,
    target: &SessionChatSendTarget,
    path: &Path,
    leaf_id: Option<String>,
) -> Result<Option<String>, DomainStateError> {
    let previous = session_chat_pending_rewind(path);
    let record = |path: &Path| -> Result<(), DomainStateError> {
        let cutoff_offset = std::fs::metadata(path)
            .map_err(|error| {
                session_not_running(format!(
                    "The session's Claude transcript could not be read: {error}"
                ))
            })?
            .len();
        set_session_chat_pending_rewind(
            path,
            SessionChatPendingRewind {
                leaf_id: leaf_id.clone(),
                cutoff_offset,
                set_at_ms: chrono::Utc::now().timestamp_millis(),
            },
        );
        Ok(())
    };
    record(path)?;
    let answer = match ask_host(target, json!({ "leafId": leaf_id }), "Claude Code").await {
        Ok(answer) => answer,
        Err(error) => {
            match previous {
                Some(previous) => set_session_chat_pending_rewind(path, previous),
                None => crate::session_chat_rewind_state::clear_session_chat_pending_rewind(path),
            }
            return Err(error);
        }
    };
    let mut warning = None;
    if leaf_id.is_some() {
        // Anything Claude wrote while loading is not an answer to the rewind; only the next
        // prompt is.
        record(path)?;
    } else {
        // Before the first prompt there is no row to resume at: the host started an empty
        // conversation under a new id, which the chat follows from here.
        let adopted = answer
            .get("sessionId")
            .and_then(Value::as_str)
            .zip(read_runtime_text(&target.session, "agentSessionId"))
            .map(|(fresh, previous)| {
                adopt_identity(
                    state,
                    target,
                    &previous,
                    fresh,
                    "",
                    answer.get("childPid").and_then(Value::as_i64),
                )
            })
            .transpose()?
            .unwrap_or(false);
        if !adopted {
            warning = Some(
                "Claude Code went back, but this chat couldn't catch up. Reopen the chat to see where it is now."
                    .to_string(),
            );
        }
    }
    Ok(warning)
}

/// Codex: `thread/revert` writes a replacement rollout under the same thread id; check it holds
/// exactly the prompts before the target, then move the chat onto it.
async fn rewind_codex(
    state: &AppState,
    target: &SessionChatSendTarget,
    message_id: &str,
) -> Result<Value, DomainStateError> {
    let thread_id = read_runtime_text(&target.session, "agentSessionId")
        .ok_or_else(|| message_not_found("This session has no Codex transcript yet."))?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        SessionChatTranscriptAgent::Codex,
        Some(&thread_id),
        read_runtime_text(&target.session, "agentSessionPath").as_deref(),
    )
    .ok_or_else(|| message_not_found("This session has no Codex transcript yet."))?;
    let prompts = codex::prompts(&path)?;
    let index = prompts
        .iter()
        .position(|(id, _)| id == message_id)
        .ok_or_else(|| {
            message_not_found("That message is not an active user prompt of this conversation.")
        })?;
    let kept = prompts[index + 1..].to_vec();
    let answer = ask_host(target, json!({ "messageId": message_id }), "Codex").await?;
    let new_path = answer
        .get("transcriptPath")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let holds_kept = new_path
        .as_deref()
        .is_some_and(|path| codex::prompts(path).is_ok_and(|now| now == kept));
    let adopted = match (&new_path, holds_kept) {
        (Some(new_path), true) => adopt_identity(
            state,
            target,
            &thread_id,
            answer
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or(&thread_id),
            &new_path.to_string_lossy(),
            answer.get("childPid").and_then(Value::as_i64),
        )?,
        _ => {
            eprintln!(
                "[gxserver] native Codex rewind of {message_id}: the reverted rollout {:?} does not hold the {} prompts before it",
                new_path,
                kept.len()
            );
            false
        }
    };
    let warning = (!adopted).then(|| {
        "Codex went back, but this chat couldn't catch up. Reopen the chat to see where it is now."
            .to_string()
    });
    Ok(json!({
        "ok": true,
        "warning": warning,
        "targetMessageId": message_id,
        "leafId": null,
    }))
}

/// Pi Agent: `fork { entryId }` writes a branched session file containing entries before the
/// chosen user message and switches the live RPC host onto it; adopt that new session identity.
async fn rewind_pi(
    state: &AppState,
    target: &SessionChatSendTarget,
    message_id: &str,
) -> Result<Value, DomainStateError> {
    let previous_id = read_runtime_text(&target.session, "agentSessionId").unwrap_or_default();
    let answer = ask_host(target, json!({ "messageId": message_id }), "Pi Agent").await?;
    let next_id = answer
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let next_path = answer
        .get("transcriptPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let adopted = match next_id {
        Some(next_id) => adopt_identity(
            state,
            target,
            &previous_id,
            next_id,
            next_path,
            answer.get("childPid").and_then(Value::as_i64),
        )?,
        None => false,
    };
    let warning = (!adopted).then(|| {
        "Pi Agent went back, but this chat couldn't catch up. Reopen the chat to see where it is now."
            .to_string()
    });
    Ok(json!({
        "ok": true,
        "warning": warning,
        "targetMessageId": message_id,
        "leafId": null,
    }))
}

/// Move the session onto the conversation the agent now holds, through the same verified path a
/// Terminal Codex rewind uses, so the live-process scan does not put the old one back.
fn adopt_identity(
    state: &AppState,
    target: &SessionChatSendTarget,
    previous_id: &str,
    next_id: &str,
    next_path: &str,
    child_pid: Option<i64>,
) -> Result<bool, DomainStateError> {
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| session_not_running(error.to_string()))?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let adopted = crate::agents::apply_verified_rewind_session_identity(
        &repository,
        &target.project_id,
        &target.session_id,
        previous_id,
        next_id,
        next_path,
        child_pid.filter(|pid| *pid > 0).unwrap_or_default(),
    )?;
    crate::zmx::invalidate_zmx_process_identity_cache();
    Ok(adopted)
}
