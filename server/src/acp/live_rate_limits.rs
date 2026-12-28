//! Live usage limits from a Native agent's own events, handed to gxserver as they arrive.
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! The usage meters (sidebar, titlebar, the chat's 5h/7d rows) only moved when Ghostex polled the providers' usage endpoints, every couple of minutes at best and not at all while those answered 429, and a Native chat on a login Ghostex keeps no account for showed no limits at all: the terminal statusline that feeds a Terminal chat does not run in stream-json or app-server mode. Claude Code emits `rate_limit_event` (`unifiedWindows`: every limit with `utilization` from 0 to 1 and `resetsAt` in epoch seconds; before that field, one window per frame: `rateLimitType`, `utilization`, `resetsAt`; frames repeat only when a value changes) and Codex's app-server emits `account/rateLimits/updated` (a sparse snapshot: `primary`/`secondary` with `usedPercent`, `windowDurationMins` and `resetsAt`) during a turn. The drivers pass each frame here; it is turned into one provider-neutral reading and posted on the chat channel (`action: "rateLimits"`, `accounts/live_usage.rs`), off the reader thread. Polling stays as it was and remains the fallback for everything a frame does not carry. Read are Claude's five_hour, seven_day and seven_day_overage_included (Fable's week, `7d_oi` in the answer's headers), and Codex's own `codex` limit: other models' weekly windows are not in the frames.
//! SEE-ALSO: server/src/accounts/live_usage.rs (where readings land), server/src/session_chat_options/detection.rs (the chat meter of a Native session).

use std::sync::{mpsc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use super::host::{now_ms, GxserverEndpoint};

static SENDER: OnceLock<Mutex<mpsc::Sender<Value>>> = OnceLock::new();

/// Remembers this host's gxserver endpoint (one session per `acp-host` process) and starts the
/// thread that posts readings, so a driver's stream reader never waits on HTTP.
pub(super) fn install(endpoint: &GxserverEndpoint) {
    let endpoint = endpoint.clone();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Value>();
        thread::spawn(move || {
            while let Ok(reading) = rx.recv() {
                let mut params = reading;
                params["action"] = json!("rateLimits");
                params["sessionRef"] = json!(endpoint.session_ref);
                if let Some(secret) = endpoint.channel_secret.as_deref() {
                    params["channelSecret"] = json!(secret);
                }
                let body = json!({
                    "requestId": format!("acp-rate-limits-{}", now_ms()),
                    "params": params,
                });
                // A gxserver older than this action answers 400; the reading is dropped and the
                // meters keep their polled values.
                let _ = endpoint.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
            }
        });
        Mutex::new(tx)
    });
}

fn send(reading: Value) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.lock().unwrap_or_else(|p| p.into_inner()).send(reading);
    }
}

/// A Claude Code `rate_limit_event` frame.
pub(super) fn claude_event(msg: &Value) {
    if let Some(reading) = claude_reading(msg) {
        send(reading);
    }
}

/// A Codex app-server `account/rateLimits/updated` notification's params.
pub(super) fn codex_notification(params: &Value) {
    if let Some(reading) = codex_reading(params) {
        send(reading);
    }
}

fn finite_number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn epoch_seconds(value: Option<&Value>) -> Option<i64> {
    finite_number(value)
        .filter(|n| *n > 0.0)
        .map(|n| n.round() as i64)
}

fn claude_reading(msg: &Value) -> Option<Value> {
    let info = msg.get("rate_limit_info")?;
    // Seen in 2.1.358: every limit at once, and no `utilization` beside `rateLimitType` any more.
    let windows: Vec<Value> = [
        ("five_hour", "fiveHour", 300),
        ("seven_day", "sevenDay", 10_080),
        ("seven_day_overage_included", "fable", 10_080),
    ]
    .into_iter()
    .filter_map(|(key, id, minutes)| {
        claude_window(id, minutes, info.get("unifiedWindows")?.get(key)?)
    })
    .collect();
    if !windows.is_empty() {
        return Some(json!({ "family": "claude", "windows": windows }));
    }
    let (id, minutes) = match info.get("rateLimitType").and_then(Value::as_str)? {
        "five_hour" => ("fiveHour", 300),
        "seven_day" => ("sevenDay", 10_080),
        _ => return None,
    };
    // An API-key login reports only `status`; there is no window to show.
    Some(json!({ "family": "claude", "windows": [claude_window(id, minutes, info)?] }))
}

fn claude_window(id: &str, minutes: i64, window: &Value) -> Option<Value> {
    // A fraction from 0 to 1; to a tenth of a percent, so 0.55 reads 55, not 55.00000000000001.
    let used = (finite_number(window.get("utilization"))? * 1000.0).round() / 10.0;
    Some(json!({
        "id": id,
        "usedPercent": used.clamp(0.0, 100.0),
        "windowMinutes": minutes,
        "resetsAt": epoch_seconds(window.get("resetsAt")),
    }))
}

fn codex_reading(params: &Value) -> Option<Value> {
    let snapshot = params.get("rateLimits")?;
    // A model's own limit (`limitId` other than `codex`) is not the account's main allowance.
    if snapshot
        .get("limitId")
        .and_then(Value::as_str)
        .is_some_and(|id| id != "codex")
    {
        return None;
    }
    let windows: Vec<Value> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|id| {
            let window = snapshot.get(id)?;
            let used = finite_number(window.get("usedPercent"))?;
            Some(json!({
                "id": id,
                "usedPercent": used.clamp(0.0, 100.0),
                "windowMinutes": window
                    .get("windowDurationMins")
                    .and_then(Value::as_i64)
                    .filter(|m| *m > 0),
                "resetsAt": epoch_seconds(window.get("resetsAt")),
            }))
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    Some(json!({
        "family": "codex",
        "windows": windows,
        "plan": snapshot.get("planType").and_then(Value::as_str),
    }))
}
