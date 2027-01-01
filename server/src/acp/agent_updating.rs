//! A Native agent that refuses to start because it is updating itself.
//!
//! Hermes fences its gateway while `hermes update` runs (about five minutes) and answers every
//! client with `Gateway draining: update_paused` until the update ends. That is not a failed
//! start: `ghostex acp-host` stays up, reports the wait to gxserver (`agentUpdating` on
//! `/api/agentChatChannel`) and starts the agent again every [`UPDATE_RETRY_EVERY`], so the
//! message the user sent stays queued in gxserver with "Waiting for Hermes to finish updating" on
//! its row (desktop and phone draw that row from the same queue). Only after [`UPDATE_WAIT_MAX`]
//! does the host give up and report a failed start, whose card says Hermes is still updating.
//!
//! CDXC:AgentProviders 2026-12-15 DECISION:
//! GitHub #1648, user: while Hermes is self-updating, "gxserver holds the message, the chat shows
//! 'Waiting for Hermes to finish updating', and the message is sent automatically once the update
//! finishes (with a sensible timeout and a clear error if it never comes back)". Desktop and phone
//! show the same waiting state.
//! SEE-ALSO: host/entry.rs `run` (the retry loop), pi_chat_channel.rs `agent_updating` (the report),
//! session_chat_queue_runtime/scheduler.rs and wait_reason.rs (`WaitReason::AgentUpdating`),
//! startup_error.rs (the card after the timeout).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long the host waits between starts while the agent updates.
pub(crate) const UPDATE_RETRY_EVERY: Duration = Duration::from_secs(10);

/// How long the host keeps waiting for an update before it reports a failed start. Hermes updates
/// took about five minutes in GitHub #1648; four times that covers a slow download.
pub(crate) const UPDATE_WAIT_MAX: Duration = Duration::from_secs(20 * 60);

/// How long gxserver trusts one `agentUpdating` report. The host sends one after every failed
/// try, and a try can take the host's whole `initialize` timeout (30 s) before the
/// [`UPDATE_RETRY_EVERY`] pause, so this covers two tries; a host that died stops counting as
/// "updating" soon after.
const REPORT_FRESH_FOR: Duration = Duration::from_secs(90);

/// How the failed-start message of an agent that never finished updating starts:
/// `startup_error_notice` and `failed_start_reason` key their words on it.
pub(crate) const UPDATE_TIMED_OUT_LEAD: &str = "Still updating after";

/// Whether `message`, a Native agent's start failure, says the agent is updating and will take
/// clients again once it is done.
pub(crate) fn is_update_pause(family: &str, message: &str) -> bool {
    family == "hermes" && message.to_ascii_lowercase().contains("gateway draining")
}

/// What the host does with a start that failed with `message`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StartFailure {
    /// The agent is updating and the wait has time left: stop and start again later.
    WaitForUpdate,
    /// Report this as the failed start.
    Report(String),
}

/// Decides what a failed start becomes, `waited` after the host's first start.
pub(crate) fn on_start_failure(family: &str, message: &str, waited: Duration) -> StartFailure {
    if !is_update_pause(family, message) {
        return StartFailure::Report(message.to_string());
    }
    if waited < UPDATE_WAIT_MAX {
        return StartFailure::WaitForUpdate;
    }
    StartFailure::Report(timed_out_message(message))
}

/// The failed start of an agent still updating after [`UPDATE_WAIT_MAX`]: the lead the card keys
/// on, then what the agent said.
fn timed_out_message(said: &str) -> String {
    format!(
        "{UPDATE_TIMED_OUT_LEAD} {} minutes.\n{}",
        UPDATE_WAIT_MAX.as_secs() / 60,
        said.trim()
    )
}

/// Whether a recorded failed start is an update that never finished.
pub(crate) fn timed_out(message: &str) -> bool {
    message.starts_with(UPDATE_TIMED_OUT_LEAD)
}

/// The card's words, and the failed message's reason, for an agent that never finished updating.
pub(crate) fn timed_out_detail(label: &str) -> String {
    format!(
        "{label} was still updating after {} minutes, so your message was not sent. Try again once the update is done.",
        UPDATE_WAIT_MAX.as_secs() / 60
    )
}

/// Native sessions whose host reported that its agent is updating: the agent family and when the
/// host last said so.
static UPDATING: LazyLock<Mutex<HashMap<(String, String), (String, Instant)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// How many sessions `UPDATING` keeps.
const UPDATING_MAX: usize = 512;

/// Records the host's report that the agent of a session is updating. Answers whether this is the
/// first report of the wait (for one log line per wait).
pub(crate) fn note(project_id: &str, session_id: &str, family: &str) -> bool {
    let Ok(mut map) = UPDATING.lock() else {
        return false;
    };
    let key = (project_id.to_string(), session_id.to_string());
    let first = map
        .get(&key)
        .is_none_or(|(_, at)| at.elapsed() >= REPORT_FRESH_FOR);
    if map.len() >= UPDATING_MAX && !map.contains_key(&key) {
        map.retain(|_, (_, at)| at.elapsed() < REPORT_FRESH_FOR);
        if map.len() >= UPDATING_MAX {
            map.clear();
        }
    }
    map.insert(key, (family.trim().to_string(), Instant::now()));
    first
}

/// The agent family of a session whose host said recently that its agent is updating.
pub(crate) fn updating(project_id: &str, session_id: &str) -> Option<String> {
    let map = UPDATING.lock().ok()?;
    map.get(&(project_id.to_string(), session_id.to_string()))
        .filter(|(_, at)| at.elapsed() < REPORT_FRESH_FOR)
        .map(|(family, _)| family.clone())
}

/// Forgets the wait: the host came up, gave up, or the session slept or closed.
pub(crate) fn clear(project_id: &str, session_id: &str) {
    if let Ok(mut map) = UPDATING.lock() {
        map.remove(&(project_id.to_string(), session_id.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAINING: &str = "Gateway draining: update_paused";

    #[test]
    fn hermes_update_pause_waits_until_the_timeout() {
        assert_eq!(
            on_start_failure("hermes", DRAINING, Duration::ZERO),
            StartFailure::WaitForUpdate
        );
        assert_eq!(
            on_start_failure(
                "hermes",
                &format!("{DRAINING}\nHermes Agent stopped before it started (exit status: 1)"),
                UPDATE_WAIT_MAX - Duration::from_secs(1)
            ),
            StartFailure::WaitForUpdate
        );
        let StartFailure::Report(message) = on_start_failure("hermes", DRAINING, UPDATE_WAIT_MAX)
        else {
            panic!("a pause past the timeout is reported");
        };
        assert!(timed_out(&message), "{message}");
        assert!(message.ends_with(DRAINING), "{message}");
    }

    #[test]
    fn other_failures_and_other_agents_are_reported_at_once() {
        assert_eq!(
            on_start_failure("hermes", "No API key found", Duration::ZERO),
            StartFailure::Report("No API key found".to_string())
        );
        assert_eq!(
            on_start_failure("codex", DRAINING, Duration::ZERO),
            StartFailure::Report(DRAINING.to_string())
        );
        assert!(!timed_out(DRAINING));
    }

    #[test]
    fn a_report_counts_until_cleared_and_only_the_first_is_new() {
        let (project, session) = ("P-agent-updating-test", "S-agent-updating-test");
        assert_eq!(updating(project, session), None);
        assert!(note(project, session, "hermes"));
        assert!(!note(project, session, "hermes"));
        assert_eq!(updating(project, session).as_deref(), Some("hermes"));
        clear(project, session);
        assert_eq!(updating(project, session), None);
    }

    #[test]
    fn the_timed_out_words_name_the_agent_and_what_to_do() {
        let detail = timed_out_detail("Hermes Agent");
        assert!(detail.starts_with("Hermes Agent was still updating after 20 minutes"));
        assert!(detail.contains("Try again"));
    }
}
