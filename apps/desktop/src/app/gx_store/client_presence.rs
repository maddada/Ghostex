//! Throttled user-interaction pings and live focused-window viewed-session reports from Ghostex
//! (desktop and GPUI web) to its local gxserver, so gxserver knows both when you are actively
//! using Ghostex (`quietPhoneWhileActive`, CDXC:Notifications 2026-12-06) and which chat(s) are
//! currently visible in a focused window so finished replies in that open chat stay quiet
//! (CDXC:Notifications 2026-12-07, GitHub #1312, server/src/client_presence.rs). The same report
//! says whether somebody is really there (`userPresent`, gx-core `user_presence`): a chat left open
//! on an unattended computer is on screen, but nobody sees it (GitHub #1816).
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
use ghostex_gx_core::user_presence::{ComputerPresence, user_is_present};
use gpui::WindowId;
use serde_json::{Value, json};

use crate::app::gx_store::{computer_presence, gx_rpc};

/// Minimum spacing between `/api/reportClientActivity` pings while input continues (well inside
/// gxserver's 2-minute active window, never per keystroke).
const ACTIVITY_PING_INTERVAL: Duration = Duration::from_secs(25);
/// Renewal interval for focused-window viewed sessions (well inside gxserver's 90 s safety lease).
const VIEWED_RENEW_INTERVAL: Duration = Duration::from_secs(30);
/// How often the computer is asked whether somebody is there, while a window is focused.
const COMPUTER_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// A reading older than this says nothing any more (no window was focused since).
const COMPUTER_READING_LIFETIME: Duration = Duration::from_secs(15);

const REPORT_CLIENT_ACTIVITY_ENDPOINT: &str = "/api/reportClientActivity";

fn last_ping_at() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

fn last_interaction_at() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

static LAST_KEY: Mutex<Option<Instant>> = Mutex::new(None);

/// A key was pressed in one of Ghostex's windows or a page in it.
pub(crate) fn note_key() {
    *LAST_KEY.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
}

/// Whether somebody pressed a key in Ghostex within `within`.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn typed_within(within: Duration) -> bool {
    let at = *LAST_KEY.lock().unwrap_or_else(PoisonError::into_inner);
    at.is_some_and(|at| Instant::now().saturating_duration_since(at) < within)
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
    /// What the computer last said about its user, and when.
    computer: Option<(ComputerPresence, Instant)>,
    /// Last report sent to local gxserver.
    last_reported: Option<ViewedReport>,
    /// When the last viewed-session report went out (for periodic renewal while focused).
    last_reported_at: Option<Instant>,
    /// Stable holder id for this desktop process or web tab.
    holder_id: Option<String>,
    /// Whether the periodic renewal loop has been started.
    renewing: bool,
    /// The chats with a pane in Ghostex Flow, for the dot on the phone's rows
    /// (CDXC:Mobile 2027-01-02 in server/src/client_presence.rs).
    open_panes: BTreeSet<String>,
    /// When gxserver was last told of them; `None` when it has yet to hear the present ones.
    open_panes_reported_at: Option<Instant>,
}

/// What gxserver is told about this process's focused window.
#[derive(Clone, PartialEq)]
struct ViewedReport {
    focused: bool,
    /// Somebody is at the computer; always false without a focused window.
    user_present: bool,
    local_sessions: Vec<(String, String)>,
}

impl ViewedPresenceState {
    fn user_present(&self) -> bool {
        let computer = self
            .computer
            .filter(|(_, at)| {
                Instant::now().saturating_duration_since(*at) < COMPUTER_READING_LIFETIME
            })
            .map(|(reading, _)| reading);
        user_is_present(computer, last_user_interaction_elapsed())
    }

    /// The open panes to report now: new ones at once, the same ones again before they lapse.
    fn take_open_panes(&mut self) -> Option<(String, BTreeSet<String>)> {
        let now = Instant::now();
        let due = match self.open_panes_reported_at {
            None => true,
            Some(at) => {
                !self.open_panes.is_empty()
                    && now.saturating_duration_since(at) >= VIEWED_RENEW_INTERVAL
            }
        };
        if !due {
            return None;
        }
        self.open_panes_reported_at = Some(now);
        let holder_id = self.holder_id.get_or_insert_with(make_holder_id).clone();
        Some((holder_id, self.open_panes.clone()))
    }

    /// The report to send now, when it differs from the last one or `renew_after` has passed.
    fn take_report(&mut self, renew_after: Option<Duration>) -> Option<(String, ViewedReport)> {
        let now = Instant::now();
        let next = current_local_report(self);
        let renewal_due = next.focused
            && renew_after.is_some_and(|after| {
                self.last_reported_at
                    .is_none_or(|at| now.saturating_duration_since(at) >= after)
            });
        if self.last_reported.as_ref() == Some(&next) && !renewal_due {
            return None;
        }
        self.last_reported = Some(next.clone());
        self.last_reported_at = Some(now);
        let holder_id = self.holder_id.get_or_insert_with(make_holder_id).clone();
        Some((holder_id, next))
    }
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
            note_key();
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
    // Somebody came back to a window that stayed focused: gxserver hears it with the input, not at
    // the next check.
    let returned = {
        let mut state = viewed_state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let was_away = state
            .last_reported
            .as_ref()
            .is_some_and(|report| report.focused && !report.user_present);
        was_away.then(|| state.take_report(None)).flatten()
    };
    if let Some((holder_id, report)) = returned {
        spawn_viewed_report(holder_id, report, cx);
    }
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
        (start_renewal, state.take_report(None))
    };
    if should_start_renewal {
        start_viewed_renewal_loop(cx);
    }
    if let Some((holder_id, report)) = report {
        spawn_viewed_report(holder_id, report, cx);
    }
}

/// Tells gxserver which chats have a pane in Ghostex Flow, each named by `flow_chat_ref`.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn update_open_panes(panes: BTreeSet<String>, cx: &gpui::App) {
    let (start_renewal, report) = {
        let mut state = viewed_state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if state.open_panes == panes {
            return;
        }
        state.open_panes = panes;
        state.open_panes_reported_at = None;
        let start_renewal = !std::mem::replace(&mut state.renewing, true);
        (start_renewal, state.take_open_panes())
    };
    if start_renewal {
        start_viewed_renewal_loop(cx);
    }
    if let Some((holder_id, panes)) = report {
        cx.background_executor()
            .spawn(send_open_panes(holder_id, panes))
            .detach();
    }
}

async fn send_open_panes(holder_id: String, panes: BTreeSet<String>) {
    if gx_rpc(
        None,
        REPORT_CLIENT_ACTIVITY_ENDPOINT,
        json!({
            "source": source_label(),
            "holderId": holder_id,
            "interaction": false,
            "openPanes": &panes,
        }),
    )
    .await
    .is_err()
    {
        let mut state = viewed_state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if state.open_panes == panes {
            state.open_panes_reported_at = None;
        }
    }
}

/// Clears `window_id` from the process's focused-window table (on blur or close).
pub(crate) fn clear_window_viewed_sessions(window_id: WindowId, cx: &gpui::App) {
    update_window_viewed_sessions(window_id, false, BTreeSet::new(), cx);
}

/// Whether somebody is looking at Ghostex: one of its windows is focused, and the computer is in use.
#[allow(dead_code)]
pub(crate) fn user_is_at_ghostex(cx: &gpui::App) -> bool {
    cx.active_window().is_some()
        && viewed_state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .user_present()
}

/// Whether `session` is currently visible inside the process's live focused window with somebody
/// there to see it (for desktop's local notification gate: covers remote sessions and any
/// sub-millisecond race right after switching into a chat).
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
        && state.user_present()
}

/// The chats the user has in front of them: on screen in the focused window, with somebody there.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn sessions_in_front_of_user(cx: &gpui::App) -> BTreeSet<SessionKey> {
    let Some(active_window_id) = cx.active_window().map(|window| window.window_id()) else {
        return BTreeSet::new();
    };
    let state = viewed_state()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    state
        .windows
        .get(&active_window_id)
        .filter(|_| state.user_present())
        .cloned()
        .unwrap_or_default()
}

fn current_local_report(state: &ViewedPresenceState) -> ViewedReport {
    let focused = !state.windows.is_empty();
    let local_sessions: BTreeSet<(String, String)> = state
        .windows
        .values()
        .flat_map(|sessions| sessions.iter())
        .filter(|key| key.machine.is_local())
        .map(|key| (key.project_id.clone(), key.session_id.clone()))
        .collect();
    ViewedReport {
        focused,
        user_present: focused && state.user_present(),
        local_sessions: local_sessions.into_iter().collect(),
    }
}

fn start_viewed_renewal_loop(cx: &gpui::App) {
    cx.spawn(async move |cx| {
        loop {
            let focused = !viewed_state()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .windows
                .is_empty();
            cx.background_executor()
                .timer(if focused {
                    COMPUTER_CHECK_INTERVAL
                } else {
                    VIEWED_RENEW_INTERVAL
                })
                .await;
            let computer = if focused {
                Some(computer_presence::read(cx.background_executor()).await)
            } else {
                None
            };
            let (report, open_panes) = cx.update(|cx| {
                let active_window_id = cx.active_window().map(|window| window.window_id());
                let mut state = viewed_state()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                state.computer = computer.map(|reading| (reading, Instant::now()));
                // Self-heal if the OS ever dropped a deactivation event while no Ghostex window
                // is active anymore.
                if active_window_id.is_none() && !state.windows.is_empty() {
                    state.windows.clear();
                } else if let Some(active_id) = active_window_id {
                    state.windows.retain(|id, _| *id == active_id);
                }
                (
                    state.take_report(Some(VIEWED_RENEW_INTERVAL)),
                    state.take_open_panes(),
                )
            });
            if let Some((holder_id, panes)) = open_panes {
                send_open_panes(holder_id, panes).await;
            }
            if let Some((holder_id, report)) = report {
                send_viewed_report(holder_id, report).await;
            }
        }
    })
    .detach();
}

fn spawn_viewed_report(holder_id: String, report: ViewedReport, cx: &gpui::App) {
    cx.background_executor()
        .spawn(send_viewed_report(holder_id, report))
        .detach();
}

async fn send_viewed_report(holder_id: String, report: ViewedReport) {
    let viewed: Vec<Value> = report
        .local_sessions
        .iter()
        .map(|(project_id, session_id)| json!({ "projectId": project_id, "sessionId": session_id }))
        .collect();
    if gx_rpc(
        None,
        REPORT_CLIENT_ACTIVITY_ENDPOINT,
        json!({
            "source": source_label(),
            "holderId": holder_id,
            "interaction": false,
            "windowFocused": report.focused,
            "userPresent": report.user_present,
            "viewedSessions": viewed,
        }),
    )
    .await
    .is_err()
    {
        let mut state = viewed_state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if state.last_reported.as_ref() == Some(&report) {
            state.last_reported = None;
        }
    }
}
