//! Throttled user-interaction pings and live focused-window viewed-session reports from Ghostex
//! (desktop and GPUI web) to its local gxserver, so gxserver knows both when you are actively
//! using Ghostex (`quietPhoneWhileActive`, CDXC:Notifications 2026-12-06) and which chat(s) are
//! currently visible in a focused window so finished replies in that open chat stay quiet
//! (CDXC:Notifications 2026-12-07, GitHub #1312, server/src/client_presence.rs).
//!
//! Web-ready: `gx_rpc`, `ghostex_gx_core`, and `gpui` only; compiled by both `apps/desktop` and
//! `apps/gpui-web`.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, Once, OnceLock, PoisonError};
use std::time::Duration;

#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

use ghostex_gx_core::SessionKey;
use gpui::WindowId;
use serde_json::{Value, json};

use crate::app::gx_store::gx_rpc;

/// Minimum spacing between `/api/reportClientActivity` pings while input continues (well inside
/// gxserver's 2-minute active window, never per keystroke).
const ACTIVITY_PING_INTERVAL: Duration = Duration::from_secs(25);
/// Renewal interval for focused-window viewed sessions (well inside gxserver's 90 s safety lease).
const VIEWED_RENEW_INTERVAL: Duration = Duration::from_secs(30);

const REPORT_CLIENT_ACTIVITY_ENDPOINT: &str = "/api/reportClientActivity";

fn last_ping_at() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

fn last_interaction_at() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

/// Time elapsed since the last recorded user keystroke, click, or window activation.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn last_user_interaction_elapsed() -> Option<Duration> {
    let at = *last_interaction_at()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    at.map(|at| Instant::now().saturating_duration_since(at))
}

#[derive(Default)]
struct ViewedPresenceState {
    /// Currently focused windows in this process and the sessions visible inside each.
    windows: HashMap<WindowId, BTreeSet<SessionKey>>,
    /// Last `(focused, local_sessions)` reported to local gxserver.
    last_reported: Option<(bool, Vec<(String, String)>)>,
    /// When the last viewed-session report went out (for periodic renewal while focused).
    last_reported_at: Option<Instant>,
    /// Stable holder id for this desktop process or web tab.
    holder_id: Option<String>,
    /// Whether the periodic renewal loop has been started.
    renewing: bool,
}

fn viewed_state() -> &'static Mutex<ViewedPresenceState> {
    static STATE: OnceLock<Mutex<ViewedPresenceState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ViewedPresenceState::default()))
}

fn source_label() -> &'static str {
    if cfg!(target_family = "wasm") {
        "web"
    } else {
        "desktop"
    }
}

fn make_holder_id() -> String {
    #[cfg(not(target_family = "wasm"))]
    {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        format!("desktop-{:x}-{:x}", std::process::id(), nanos)
    }
    #[cfg(target_family = "wasm")]
    {
        format!(
            "web-{}",
            crate::app::helpers::gpui_random_uuid_string().unwrap_or_else(|_| "tab".to_string())
        )
    }
}

/// Watches every keystroke across all Ghostex windows in this process, once per process.
pub(crate) fn watch_keystrokes(cx: &mut gpui::App) {
    static WATCHING: Once = Once::new();
    WATCHING.call_once(|| {
        cx.intercept_keystrokes(|_event, _window, cx| {
            note_user_interaction(cx);
        })
        .detach();
    });
}

/// Notes typing, clicking or focusing Ghostex and sends a throttled ping to gxserver.
/// If a ping fails (for example before gxserver is connected), the throttle slot is cleared so
/// the next interaction retries immediately.
pub(crate) fn note_user_interaction(cx: &gpui::App) {
    let now = Instant::now();
    *last_interaction_at()
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(now);
    {
        let mut last = last_ping_at()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.is_some_and(|at| now.saturating_duration_since(at) < ACTIVITY_PING_INTERVAL) {
            return;
        }
        *last = Some(now);
    }
    cx.background_executor()
        .spawn(async move {
            if gx_rpc(
                None,
                REPORT_CLIENT_ACTIVITY_ENDPOINT,
                json!({ "source": source_label() }),
            )
            .await
            .is_err()
            {
                let mut last = last_ping_at()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if *last == Some(now) {
                    *last = None;
                }
            }
        })
        .detach();
}

/// Updates the set of sessions visible in `window_id` while it is focused (or removes `window_id`
/// when it is unfocused) and reports any change to local gxserver immediately with
/// `interaction: false`, so blurring or keeping a window open never extends `quietPhoneWhileActive`.
pub(crate) fn update_window_viewed_sessions(
    window_id: WindowId,
    focused: bool,
    sessions: BTreeSet<SessionKey>,
    cx: &gpui::App,
) {
    let now = Instant::now();
    let (should_start_renewal, report) = {
        let mut state = viewed_state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if focused {
            state.windows.insert(window_id, sessions);
        } else {
            state.windows.remove(&window_id);
        }
        let start_renewal = if !state.renewing {
            state.renewing = true;
            true
        } else {
            false
        };
        let next = current_local_report(&state);
        let report = if state.last_reported.as_ref() != Some(&next) {
            state.last_reported = Some(next.clone());
            state.last_reported_at = Some(now);
            let holder_id = state.holder_id.get_or_insert_with(make_holder_id).clone();
            Some((holder_id, next))
        } else {
            None
        };
        (start_renewal, report)
    };
    if should_start_renewal {
        start_viewed_renewal_loop(cx);
    }
    if let Some((holder_id, (window_focused, local_sessions))) = report {
        spawn_viewed_report(holder_id, window_focused, local_sessions, cx);
    }
}

/// Clears `window_id` from the process's focused-window table (on blur or close).
pub(crate) fn clear_window_viewed_sessions(window_id: WindowId, cx: &gpui::App) {
    update_window_viewed_sessions(window_id, false, BTreeSet::new(), cx);
}

/// Whether `session` is currently visible inside the process's live focused window (for desktop's
/// local notification gate: covers remote sessions and any sub-millisecond race right after
/// switching into a chat).
#[allow(dead_code)]
pub(crate) fn is_session_viewed_in_focused_window(session: &SessionKey, cx: &gpui::App) -> bool {
    let Some(active_window_id) = cx.active_window().map(|window| window.window_id()) else {
        return false;
    };
    let state = viewed_state()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    state
        .windows
        .get(&active_window_id)
        .is_some_and(|sessions| sessions.contains(session))
}

fn current_local_report(state: &ViewedPresenceState) -> (bool, Vec<(String, String)>) {
    let focused = !state.windows.is_empty();
    let local_sessions: BTreeSet<(String, String)> = state
        .windows
        .values()
        .flat_map(|sessions| sessions.iter())
        .filter(|key| key.machine.is_local())
        .map(|key| (key.project_id.clone(), key.session_id.clone()))
        .collect();
    (focused, local_sessions.into_iter().collect())
}

fn start_viewed_renewal_loop(cx: &gpui::App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(VIEWED_RENEW_INTERVAL).await;
            let report = cx.update(|cx| {
                let active_window_id = cx.active_window().map(|window| window.window_id());
                let now = Instant::now();
                let mut state = viewed_state()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                // Self-heal if the OS ever dropped a deactivation event while no Ghostex window
                // is active anymore.
                if active_window_id.is_none() && !state.windows.is_empty() {
                    state.windows.clear();
                } else if let Some(active_id) = active_window_id {
                    state.windows.retain(|id, _| *id == active_id);
                }
                let next = current_local_report(&state);
                let changed = state.last_reported.as_ref() != Some(&next);
                let renewal_due = next.0
                    && state.last_reported_at.is_none_or(|at| {
                        now.saturating_duration_since(at) >= VIEWED_RENEW_INTERVAL
                    });
                if changed || renewal_due {
                    state.last_reported = Some(next.clone());
                    state.last_reported_at = Some(now);
                    let holder_id = state.holder_id.get_or_insert_with(make_holder_id).clone();
                    Some((holder_id, next))
                } else {
                    None
                }
            });
            if let Some((holder_id, (window_focused, local_sessions))) = report {
                send_viewed_report(holder_id, window_focused, local_sessions).await;
            }
        }
    })
    .detach();
}

fn spawn_viewed_report(
    holder_id: String,
    window_focused: bool,
    local_sessions: Vec<(String, String)>,
    cx: &gpui::App,
) {
    cx.background_executor()
        .spawn(send_viewed_report(
            holder_id,
            window_focused,
            local_sessions,
        ))
        .detach();
}

async fn send_viewed_report(
    holder_id: String,
    window_focused: bool,
    local_sessions: Vec<(String, String)>,
) {
    let viewed: Vec<Value> = local_sessions
        .iter()
        .map(|(project_id, session_id)| json!({ "projectId": project_id, "sessionId": session_id }))
        .collect();
    let expected = (window_focused, local_sessions);
    if gx_rpc(
        None,
        REPORT_CLIENT_ACTIVITY_ENDPOINT,
        json!({
            "source": source_label(),
            "holderId": holder_id,
            "interaction": false,
            "windowFocused": window_focused,
            "viewedSessions": viewed,
        }),
    )
    .await
    .is_err()
    {
        let mut state = viewed_state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if state.last_reported.as_ref() == Some(&expected) {
            state.last_reported = None;
        }
    }
}
