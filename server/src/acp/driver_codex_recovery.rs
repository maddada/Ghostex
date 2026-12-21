//! Continuing a failed Native Codex turn on its existing thread.
use super::{CodexActivityReporter, CodexProcess, CodexState, CODEX_RPC_TIMEOUT};
use serde_json::{json, Map, Value};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) struct Recovery {
    options: Map<String, Value>,
    recorded: bool,
    capacity: u32,
    late_interrupt: bool,
    due: Option<Instant>,
}

impl Recovery {
    fn new(params: &Map<String, Value>) -> Self {
        // Codex already has the conversation. Retain only settings, never the
        // prompt or attachments, even for a large first request.
        let mut options: Map<_, _> = params
            .iter()
            .filter(|(k, _)| k.as_str() != "input")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        options.insert("input".into(), json!([]));
        Self {
            options,
            recorded: false,
            capacity: 0,
            late_interrupt: false,
            due: None,
        }
    }

    pub(super) fn waiting(&self) -> bool {
        self.due.is_some()
    }

    pub(super) fn record_input(&mut self) {
        self.recorded = true;
    }

    pub(super) fn schedule(&mut self, code: &str, message: &str) -> bool {
        let seconds = match code {
            "serverOverloaded" if self.capacity < 5 => {
                self.capacity += 1;
                (1u64 << self.capacity).min(30)
            }
            "other" if self.recorded && !self.late_interrupt && late_interrupt(message) => {
                self.late_interrupt = true;
                2
            }
            _ => return false,
        };
        self.due = Some(Instant::now() + Duration::from_secs(seconds));
        true
    }
}

fn late_interrupt(message: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(message) else {
        return false;
    };
    value["type"] == "error"
        && value["status"] == 400
        && value["error"]["type"] == "invalid_request_error"
        && value["error"]["message"] == "no active upstream websocket for response.interrupt"
}

pub(super) fn policy_message(error: &str) -> Option<&'static str> {
    let error = error.lines().next()?;
    if let Some((_, value)) = error.split_once("invalid value for `") {
        if (value.starts_with("approval_policy`: `") || value.starts_with("sandbox_mode`: `"))
            && value.contains("` is not in the allowed set ")
        {
            return Some(
                "Codex policy blocks this permission level. Choose one your administrator allows.",
            );
        }
    }
    let (_, rest) = error.split_once("managed requirements do not allow `")?;
    let (profile, _) = rest.split_once('`')?;
    let name = profile.strip_prefix(':').unwrap_or(profile);
    if !(1..=64).contains(&name.len())
        || !name.as_bytes()[0].is_ascii_alphabetic()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    Some(match profile {
        ":danger-full-access" | "ghostex-full" => {
            "Codex policy blocks Full permissions. Choose a permission level your administrator allows."
        }
        _ => "Codex policy blocks this permission level. Choose one your administrator allows.",
    })
}

/// Called on the command loop so Stop and permission changes stay available
/// during backoff. The stdout reader must stay free to deliver the RPC reply.
pub(super) fn poll(
    proc: &CodexProcess,
    state: &Mutex<CodexState>,
    activity: &CodexActivityReporter,
) {
    let params = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if !s
            .recovery
            .as_ref()
            .and_then(|r| r.due)
            .is_some_and(|at| Instant::now() >= at)
        {
            return;
        }
        if !s.working
            || s.last_turn_interrupted
            || s.active_turn_id.is_some()
            || s.child_exited
            || s.fatal_error.is_some()
            || s.pending_profile_reload
            || !s.pending_requests.is_empty()
            || s.recovery
                .as_ref()
                .and_then(|r| r.options.get("threadId")?.as_str())
                != s.thread_id.as_deref()
        {
            s.recovery = None;
            if s.active_turn_id.is_none() {
                s.working = false;
                s.last_turn_stop_error = Some("error".into());
                s.last_error = Some((
                    None,
                    "Codex could not continue after the chat changed. Try again.".into(),
                ));
            }
            drop(s);
            activity.sync();
            return;
        }
        let recovery = s.recovery.as_mut().unwrap();
        recovery.due = None;
        let mut options = recovery.options.clone();
        if let Some(fast) = s.turn_options.fast_mode {
            options.insert(
                "serviceTier".into(),
                if fast { json!("fast") } else { Value::Null },
            );
        }
        s.awaiting_turn_start = true;
        s.retry_started_at = Some(Instant::now());
        options
    };
    let _ = start(proc, state, activity, params, true);
}

pub(super) fn start(
    proc: &CodexProcess,
    state: &Mutex<CodexState>,
    activity: &CodexActivityReporter,
    params: Map<String, Value>,
    continuing: bool,
) -> Result<(), String> {
    if !continuing {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.unprompted = false;
        s.recovery = Some(Recovery::new(&params));
        s.working = true;
        s.compacting = false;
        s.compacting_started_at = None;
        s.last_turn_interrupted = false;
        s.last_turn_stop_error = None;
        s.last_error = None;
        s.awaiting_turn_start = true;
        s.active_turn_id = None;
        s.clear_live_turn_output();
        s.notices.start_turn();
    }
    activity.sync();
    let result = proc
        .transport
        .call("turn/start", Value::Object(params), CODEX_RPC_TIMEOUT);
    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
    s.awaiting_turn_start = false;
    match &result {
        Ok(res) => {
            if let Some(id) = res.pointer("/turn/id").and_then(Value::as_str) {
                if !s.completed_turn_ids.iter().any(|c| c == id) && s.active_turn_id.is_none() {
                    s.active_turn_id = Some(id.to_string());
                }
            }
        }
        Err(err)
            if s.active_turn_id.is_none()
                && !s.recovery.as_ref().is_some_and(Recovery::waiting) =>
        {
            s.working = false;
            s.recovery = None;
            s.retry_started_at = None;
            if continuing {
                s.last_turn_stop_error = Some("error".into());
                s.last_error = Some((None, super::shown_codex_error(err)));
            } else {
                s.last_turn_interrupted = true;
            }
        }
        _ => {}
    }
    drop(s);
    activity.sync();
    result
        .map(|_| ())
        .map_err(|err| policy_message(&err).map(str::to_owned).unwrap_or(err))
}
