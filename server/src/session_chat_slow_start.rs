//! A message that waits for a Native agent which is slow to start: when the chat says so
//! (`slowStart` on its queue row, drawn as "Claude is slow to start" with Retry), and Retry itself.
//!
//! SEE-ALSO: packages/gx-chat-core/src/composer/delivery_card.rs (the card, on every client),
//! acp/driver_claude/start.rs (how long a start may take before it is given up).

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::acp::startup_error;
use crate::domain::DomainStateError;
use crate::server::AppState;
use crate::session_chat_send::resolve_session_chat_send_target;

/// CDXC:SessionChat 2026-12-28 DECISION:
/// User, on the page "New chats that never open" (Q3254 C, "Sooner, with a way out"): a message waiting for an agent that is still starting gets its card after 15 seconds instead of a minute, says the agent is slow to start, and has a button. "Let's call it retry instead of start again cuz start again is weird." Every other wait keeps the minute (the 2026-10-29 DECISION in session_chat_queue_runtime/scheduler.rs).
const SLOW_START_AFTER: Duration = Duration::from_secs(15);

/// The id of the card's Retry. It rides the `restartAgent` answer every client already sends.
pub(crate) const ACTION_RETRY_SLOW_START: &str = "retrySlowStart";

/// Sessions whose agent Retry is starting again right now.
static RETRYING: LazyLock<Mutex<HashSet<(String, String)>>> = LazyLock::new(Default::default);

/// Whether Retry is starting this session's agent again, so the queue neither wakes the session
/// in the middle nor hands the message to the agent being stopped.
pub(crate) fn retrying(project_id: &str, session_id: &str) -> bool {
    RETRYING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&(project_id.to_string(), session_id.to_string()))
}

struct RetryGuard((String, String));

impl RetryGuard {
    fn enter(project_id: &str, session_id: &str) -> Self {
        let key = (project_id.to_string(), session_id.to_string());
        RETRYING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.clone());
        Self(key)
    }
}

impl Drop for RetryGuard {
    fn drop(&mut self) {
        RETRYING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.0);
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
}

/// The agent's name for the card, once its start and the message's wait for it (`waited`) both
/// last longer than [`SLOW_START_AFTER`].
pub(crate) fn slow_agent(project_id: &str, session_id: &str, waited: Duration) -> Option<String> {
    if waited < SLOW_START_AFTER {
        return None;
    }
    let (started, family) = startup_error::launch(project_id, session_id)?;
    (started >= SLOW_START_AFTER).then(|| startup_error::agent_short_name(&family).to_string())
}

/// Retry on the card: stops the agent that is still starting and starts it again. The message
/// stays in the queue and goes out once the new start is ready.
///
/// CDXC:SessionChat 2026-12-28 WHY:
/// The agent can answer in the moment Retry is pressed, and the queue then hands it the message; a restart after that would end the turn with the message in it, and sending it again could double it. So Retry holds the lock every send takes (`session_switch_lock`) and does nothing once the agent has answered, or when another client's Retry has just started it again.
pub(crate) async fn retry(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target = resolve_session_chat_send_target(state, params, ACTION_RETRY_SLOW_START)?;
    let (project_id, session_id) = (target.project_id, target.session_id);
    let sends = crate::acp::channel::session_switch_lock(&project_id, &session_id);
    let _sends_wait = sends.lock().await;
    let still_slow = startup_error::launch(&project_id, &session_id)
        .is_some_and(|(started, _)| started >= SLOW_START_AFTER);
    if !still_slow || crate::acp::channel::live(&project_id, &session_id, "send").is_some() {
        return Ok(());
    }
    let _retrying = RetryGuard::enter(&project_id, &session_id);
    // Counts from now, so the card is gone at once and comes back only if this start is slow too.
    startup_error::restart_launch_clock(&project_id, &session_id);
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    crate::session_chat_queue_runtime::cycle_session_explained(state, &project_id, &session_id)
        .await
        .map_err(|failure| DomainStateError {
            code: "invalidState",
            message: format!("Ghostex could not restart this session: {failure}."),
        })
}
