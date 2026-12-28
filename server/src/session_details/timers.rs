//! The timers a Claude chat set for itself (`/loop`, a scheduled task, a planned wake-up), read
//! from its transcript.
//!
//! CDXC:SessionSleep 2026-12-28 WHY:
//! Claude's own process fires these, so a chat whose agent was stopped never wakes: a check every 5 minutes ran while an idle Native chat was kept for 10, and would have ended with the first pause once it was kept for 2 (session_native_release.rs). A chat with a timer still to come therefore counts as one with background work, for as long as that holds a chat (4 hours without anything happening in it). Claude sets the timers of a conversation again when it is resumed, so a new process does not end them here.

use std::collections::HashMap;

use serde_json::Value;

/// Words one of which stands in every record this reads.
pub(super) const MARKERS: [&str; 3] = ["\"CronCreate\"", "\"CronDelete\"", "\"ScheduleWakeup\""];
/// A result names only the call, so its record is recognized by one of these.
pub(super) const RESULT_MARKERS: [&str; 1] = ["\"nextFireAt\""];

/// How long Claude keeps a repeating task whose result does not say.
const REPEATING_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// How late a timer may fire.
const GRACE_MS: i64 = 2 * 60 * 1000;

#[derive(Clone, Debug, Default)]
pub(super) struct Timers {
    /// Scheduled tasks by Claude's id, with the time each is over.
    tasks: HashMap<String, i64>,
    /// When the planned wake-up is over. A chat has one: planning another replaces it.
    wakeup: Option<i64>,
}

impl Timers {
    /// Whether a timer is still to fire at `now_ms`.
    pub(super) fn any_ahead(&self, now_ms: i64) -> bool {
        self.wakeup.is_some_and(|over| now_ms < over)
            || self.tasks.values().any(|over| now_ms < *over)
    }

    /// A call the agent made at `at`.
    pub(super) fn call(&mut self, name: &str, input: Option<&Value>, at: i64) {
        let field = |key: &str| input.and_then(|input| input.get(key));
        match name {
            "ScheduleWakeup" => {
                self.wakeup = field("delaySeconds")
                    .and_then(Value::as_f64)
                    .filter(|_| field("stop") != Some(&Value::Bool(true)))
                    .map(|seconds| at + (seconds * 1000.0) as i64 + GRACE_MS);
            }
            "CronDelete" => {
                if let Some(id) = field("id").and_then(Value::as_str) {
                    self.tasks.remove(id);
                }
            }
            _ => {}
        }
    }

    /// The structured result of a call, at `at`: only a new scheduled task's says when it fires.
    pub(super) fn result(&mut self, result: &Value, at: i64) {
        let (Some(id), Some(next)) = (
            result.get("id").and_then(Value::as_str),
            result.get("nextFireAt").and_then(Value::as_f64),
        ) else {
            return;
        };
        let over = if result.get("recurring") == Some(&Value::Bool(true)) {
            at + result
                .get("maxAgeMs")
                .and_then(Value::as_i64)
                .unwrap_or(REPEATING_MAX_AGE_MS)
        } else {
            next as i64 + GRACE_MS
        };
        self.tasks.insert(id.to_string(), over);
    }
}
