//! One gxserver warning when a native-chat turn hears nothing from its agent for a long stretch,
//! and one when the agent speaks again (or the turn ends), so a stalled model stream leaves
//! evidence in `gxserver.jsonl` after the ACP spool (24 hours) is pruned.
//!
//! CDXC:SessionChat 2026-11-29 DECISION:
//! The user, on an Antigravity post saying Google often drops the model stream silently so agy shows "working" forever: "Check our logs see if this happens and fix it if it does". Eight days of Ghostex's records showed no such hang, so the coordinator chose evidence over an auto-resume: the ACP host writes one warning when a pending turn gets nothing from the agent for 3 minutes and one when it hears from it again, with the session ref, agent, model and quiet seconds only (no prompt text, no account details). A permission or question waiting on the user and a tool call still running are not the agent going quiet, so they never count.
//! CDXC:SessionChat 2026-11-29 WHY:
//! A warning, not a Diagnostic logs area: it is written only for an abnormal stretch (in those eight days a model step after a tool result came within 20 seconds 99% of the time and never took over 50), so it stays rare and must be on disk when a user reports a hang, not only when they had a debug switch on beforehand.

use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};

/// Quiet this long inside a pending turn is written down (shortened only on a debug test server,
/// like the stall watch's rounds).
const TURN_QUIET_AFTER_MS: i64 = 3 * 60_000;
const TURN_QUIET_CHECK_EVERY: Duration = Duration::from_secs(15);

/// What the watch needs from the host's state, read under its lock.
pub(super) struct TurnQuietProbe {
    pub working: bool,
    /// A permission or question card waits on the user.
    pub waiting_on_user: bool,
    /// A tool call the agent started has not finished (its command may run for minutes).
    pub tool_running: bool,
    /// The newest message from the agent, or the turn's start when that is later.
    pub quiet_since_ms: i64,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub child_exited: bool,
}

/// A quiet stretch already written down: when it began and what the agent sent last.
struct Logged {
    quiet_since_ms: i64,
    model: Option<String>,
}

pub(super) struct TurnQuietLog {
    session_ref: String,
    agent: String,
    last_kind: Mutex<String>,
    logged: Mutex<Option<Logged>>,
}

impl TurnQuietLog {
    pub(super) fn new(session_ref: &str, agent: &str) -> Arc<Self> {
        Arc::new(Self {
            session_ref: session_ref.to_string(),
            agent: agent.to_string(),
            last_kind: Mutex::new(String::new()),
            logged: Mutex::new(None),
        })
    }

    /// Called for every message the agent writes, before the host handles it.
    pub(super) fn on_agent_message(&self, message: &Value, now_ms: i64) {
        let kind = message_kind(message);
        if let Some(logged) = self.logged.lock().ok().and_then(|mut l| l.take()) {
            self.write(
                "acpTurnQuietEnded",
                &logged.model,
                None,
                (now_ms - logged.quiet_since_ms).max(0),
                json!({ "endedBy": kind }),
            );
        }
        if let Ok(mut last) = self.last_kind.lock() {
            *last = kind;
        }
    }

    fn tick(&self, probe: &TurnQuietProbe, now_ms: i64) {
        let Ok(mut logged) = self.logged.lock() else {
            return;
        };
        if let Some(open) = logged.as_ref() {
            if !probe.working || probe.child_exited {
                let ended_by = if probe.child_exited {
                    "agentExited"
                } else {
                    "turnEnded"
                };
                self.write(
                    "acpTurnQuietEnded",
                    &open.model,
                    None,
                    (now_ms - open.quiet_since_ms).max(0),
                    json!({ "endedBy": ended_by }),
                );
                *logged = None;
            }
            return;
        }
        if !probe.working || probe.child_exited || probe.waiting_on_user || probe.tool_running {
            return;
        }
        let quiet_ms = now_ms - probe.quiet_since_ms;
        if quiet_ms < crate::coordinators::test_scaled(TURN_QUIET_AFTER_MS) {
            return;
        }
        let last_kind = self.last_kind.lock().map(|k| k.clone()).unwrap_or_default();
        self.write(
            "acpTurnQuiet",
            &probe.model,
            probe.effort.as_deref(),
            quiet_ms,
            json!({ "lastFromAgent": last_kind }),
        );
        *logged = Some(Logged {
            quiet_since_ms: probe.quiet_since_ms,
            model: probe.model.clone(),
        });
    }

    fn write(
        &self,
        event: &str,
        model: &Option<String>,
        effort: Option<&str>,
        quiet_ms: i64,
        extra: Value,
    ) {
        let mut details = json!({
            "sessionRef": self.session_ref,
            "agent": self.agent,
            "model": model,
            "quietSeconds": quiet_ms / 1000,
        });
        if let Some(effort) = effort {
            details["effort"] = json!(effort);
        }
        if let (Some(target), Value::Object(extra)) = (details.as_object_mut(), extra) {
            target.extend(extra);
        }
        static LOGGER: OnceLock<GxserverLogger> = OnceLock::new();
        let logger =
            LOGGER.get_or_init(|| GxserverLogger::new(crate::paths::get_gxserver_paths(None)));
        let _ = logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: event.to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(details),
        });
    }
}

/// The kind of an agent message, without its content: `session/update` names its update.
fn message_kind(message: &Value) -> String {
    match message.get("method").and_then(Value::as_str) {
        Some("session/update") => message
            .pointer("/params/update/sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("session/update")
            .to_string(),
        Some(method) => method.to_string(),
        None if message.get("error").is_some() => "response:error".to_string(),
        None => match message
            .pointer("/result/stopReason")
            .and_then(Value::as_str)
        {
            Some(reason) => format!("promptResult:{reason}"),
            None => "response".to_string(),
        },
    }
}

/// Checks the host's state every 15 seconds until `probe` returns `None` (the host is gone).
pub(super) fn spawn_watch(
    log: Arc<TurnQuietLog>,
    probe: impl Fn() -> Option<TurnQuietProbe> + Send + 'static,
) {
    thread::spawn(move || loop {
        thread::sleep(TURN_QUIET_CHECK_EVERY);
        let Some(probe) = probe() else {
            return;
        };
        log.tick(&probe, super::host::now_ms());
        if probe.child_exited {
            return;
        }
    });
}
