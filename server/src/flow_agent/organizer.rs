//! The worker that keeps the lanes organized: it wakes when a chat gets its title, waits a moment
//! so chats that come together are one question, and sleeps again. It runs only while Flow
//! organizes this computer, and asks the model only when something is waiting.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::domain::DomainStateError;
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::AppState;

use super::switch::organizes;
use super::{facts, file, merge};

/// How long a new title waits for the next one.
const SETTLE: Duration = Duration::from_secs(20);
/// Before the first look at merges after a start: the connected computers have to be back.
const COMPUTERS_COME_BACK: Duration = Duration::from_secs(3 * 60);
/// A look without a reason, for projects added on another computer.
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Waits after a question that failed, the last one over and over. Nothing asks meanwhile.
const RETRY: [Duration; 3] = [
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
    Duration::from_secs(3 * 60 * 60),
];
/// Chats whose title is remembered as seen, before starting over.
const MOST_SEEN: usize = 2_000;

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// The title each chat had when it last woke the worker, so the many changes of a chat that keep
/// its title cost one look here.
static SEEN: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

pub(super) fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// Called with gxserver's start: chats may have got a title while nobody looked.
pub(crate) fn start_with_gxserver(state: &AppState) {
    if organizes(state) {
        wake(state);
    }
}

/// Called when a client reads the lanes, which is also what happens first when Flow is turned on.
pub(crate) fn notice_lanes_read(state: &AppState) {
    if !RUNNING.load(Ordering::Relaxed) && organizes(state) {
        wake(state);
    }
}

/// Called on every change of a session.
pub(crate) fn notice_session(state: &AppState, session: &Value) {
    if session.get("kind").and_then(Value::as_str) != Some("agent") {
        return;
    }
    let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let chat = format!("{}:{}", id("projectId"), id("sessionId"));
    let Some(title) = facts::own_title(session) else {
        return;
    };
    if !organizes(state) {
        return;
    }
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if seen.get(&chat) == Some(&title) {
        return;
    }
    if seen.len() >= MOST_SEEN {
        seen.clear();
    }
    seen.insert(chat, title);
    drop(seen);
    wake(state);
}

fn wake(state: &AppState) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    WAKE.notify_one();
    if !RUNNING.swap(true, Ordering::AcqRel) {
        handle.spawn(run(state.clone()));
    }
}

async fn run(state: AppState) {
    let merges_from = Instant::now() + COMPUTERS_COME_BACK;
    // A chat made while the first look still waits is a new one already.
    let from_ms = now_ms();
    let mut failures = 0;
    loop {
        tokio::time::sleep(SETTLE).await;
        if !organizes(&state) {
            break;
        }
        match look(&state, merges_from, from_ms).await {
            Ok(wait) => {
                failures = 0;
                tokio::select! {
                    () = WAKE.notified() => {}
                    () = tokio::time::sleep(wait) => {}
                }
            }
            Err(error) => {
                // Offline is no failure of the model's: it goes on when the internet is back.
                let offline = crate::network_status::is_offline();
                if !offline {
                    log(&state, LogLevel::Warn, "flowAgentFailed", Some(error), None);
                }
                let wait = RETRY[if offline {
                    0
                } else {
                    failures.min(RETRY.len() - 1)
                }];
                failures += usize::from(!offline);
                tokio::time::sleep(wait).await;
            }
        }
    }
    RUNNING.store(false, Ordering::Release);
}

/// One look at everything. Answers with how long the next one can wait.
async fn look(state: &AppState, merges_from: Instant, from_ms: u64) -> Result<Duration, String> {
    if crate::network_status::is_offline() {
        return Err("offline".to_string());
    }
    if file::file_new_chats(state, from_ms).await? {
        return Ok(Duration::ZERO);
    }
    if Instant::now() < merges_from {
        return Ok(merges_from - Instant::now());
    }
    merge::look_for_merges(state).await?;
    Ok(EVERY)
}

/// Runs `work`, which reads the database, the sidebar and other computers, off the async threads.
pub(super) async fn blocking<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce(&AppState) -> Result<T, DomainStateError> + Send + 'static,
) -> Result<T, String> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || work(&state))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.message)
}

pub(super) fn log(
    state: &AppState,
    level: LogLevel,
    event: &str,
    error: Option<String>,
    details: Option<Value>,
) {
    let _ = state.logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error,
        details,
    });
}
