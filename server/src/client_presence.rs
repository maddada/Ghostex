//! Whether the user has recently interacted with Ghostex on this computer or a connected one,
//! so phone push notifications stay quiet while they are already at a computer, and which
//! sessions are currently visible in a focused Ghostex window here so finished replies in that
//! open chat stay quiet.
//!
//! CDXC:Notifications 2026-12-06 DECISION:
//! User (W281, phone-quiet-at-pc): "If I interact with the Ghostex app on any PC, then we don't
//! send notifications for the phone app."
//! - Q713 ("Interacted with Ghostex recently"): active means typing, clicking or focusing Ghostex
//!   (desktop app or the GPUI web build) on any connected computer, not system-wide idle and not
//!   window focus alone.
//! - Q714 ("2 minutes"): phone pushes resume after 2 minutes with no Ghostex activity.
//! - Q715 ("No pushes, no backfill"): while active, the phone gets no alert pushes at all; when
//!   you leave, nothing is sent for what happened meanwhile. Security alerts and the Lock Screen
//!   Live Activity still go through, and the phone's Inbox and the computer's own desktop
//!   notifications are unchanged.
//! - Q716 ("On by default with a toggle"): on for everyone, with a switch in Settings >
//!   Notifications (`quietPhoneWhileActive`) to turn it off.
//!
//! CDXC:Notifications 2026-12-07 DECISION:
//! GitHub #1312: while a Ghostex window on this computer is focused and showing a chat, a finished
//! reply in that chat must not buzz or show a system notification (or light the unread bell badge),
//! while unfocused windows, other chats, and waits that need the user (approvals, questions, red
//! dots) still alert. Focus/visible-session updates pass `interaction: false` so blurring or
//! renewing a focused window never extends the 2-minute `quietPhoneWhileActive` interaction window.
//!
//! CDXC:Notifications 2026-12-17 DECISION:
//! User, on GitHub #1816: "please fix". Narrows #1312: a chat that is on screen while nobody is at
//! the computer is not seen, so its finished reply stays unread and alerts. The app decides who is
//! there (gx-core `user_presence`) and says so as `userPresent`; an app that does not send it
//! counts as before. Being on screen alone still keeps a session from being parked
//! (`is_session_in_use`).
//!
//! CDXC:Mobile 2027-01-02 DECISION:
//! User: "in the desktop we now have a very tiny dot to the left of the agent icon that appears when
//! that session is open basically. So we need the same thing on the Phone app". The desktop says
//! which chats have a pane in Ghostex Flow (`openPanes`, chats of other computers too, each as
//! `flow_chat_ref` names it) and the phone's summary passes it on. The phone draws the dot.
//!
//! SEE-ALSO: server/src/push/runtime.rs (the push gate), server/src/settings_sync/ (peer presence
//! sharing over `/api/settingsSyncExchange`), server/src/agents/activity.rs and
//! server/src/presentation/session_attributes.rs (`quietWhileViewing`),
//! apps/desktop/src/app/gx_store/client_presence.rs (desktop and GPUI web presence reports).

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::{
    paths::GxserverPaths,
    protocol::{rpc_error, rpc_success},
    security::Principal,
    server::{routed_json, AppState, RoutedResponse},
};

pub(crate) const REPORT_CLIENT_ACTIVITY_ENDPOINT: &str = "/api/reportClientActivity";
/// Settings > Notifications switch that quiets phone push notifications while active at a computer.
pub(crate) const QUIET_PHONE_WHILE_ACTIVE_SETTING: &str = "quietPhoneWhileActive";
/// Phone pushes resume after 2 minutes with no Ghostex interaction (Q714).
pub(crate) const DEFAULT_ACTIVE_WINDOW_MS: u64 = 120_000;
/// Safety lease for a focused window's viewed sessions if the client crashes or closes without
/// sending a blur report (clients renew every 30 s while focused and clear immediately on blur).
pub(crate) const DEFAULT_VIEWED_WINDOW_MS: u64 = 90_000;
/// Test-only override for the active window in milliseconds (`cargo xtask test-server` checks).
const TEST_ACTIVE_WINDOW_ENV: &str = "GHOSTEX_PUSH_TEST_ACTIVE_WINDOW_MS";
/// Test-only override for the viewed-session lease window in milliseconds.
const TEST_VIEWED_WINDOW_ENV: &str = "GHOSTEX_CLIENT_VIEWED_WINDOW_MS";
const MIN_TEST_ACTIVE_WINDOW_MS: u64 = 100;
const MAX_TEST_ACTIVE_WINDOW_MS: u64 = 3_600_000;
/// Minimum interval between immediate peer sync nudges while the user stays active here.
const PEER_NUDGE_INTERVAL: Duration = Duration::from_secs(20);
/// Cap on viewed sessions accepted per holder in one report.
const MAX_VIEWED_SESSIONS_PER_HOLDER: usize = 32;
/// Cap on distinct holders tracked simultaneously.
const MAX_VIEWED_HOLDERS: usize = 32;
/// Cap on the open panes accepted from one app.
const MAX_OPEN_PANES_PER_HOLDER: usize = 512;
/// Cap on sessions whose last use is remembered for the tidy pass (the oldest is forgotten first).
const MAX_USED_SESSIONS: usize = 1_024;

/// Which computer's recent Ghostex interaction is currently holding phone pushes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActivePresence {
    Local { age_ms: u64 },
    Peer { server_id: String, age_ms: u64 },
}

struct ViewedEntry {
    sessions: Vec<(String, String)>,
    /// Somebody is at the computer to see them.
    user_present: bool,
    updated_at: Instant,
}

#[derive(Default)]
struct PresenceState {
    local_active_at: Option<Instant>,
    last_peer_nudge_at: Option<Instant>,
    peers: HashMap<String, Instant>,
    viewed_by_holder: HashMap<String, ViewedEntry>,
    /// The chats each app has a pane for, on any computer, and when it last said so.
    open_panes_by_holder: HashMap<String, (BTreeSet<String>, Instant)>,
}

/// Tracks the last Ghostex interaction on this computer and on each connected computer, plus the
/// sessions currently visible in any focused local Ghostex window.
#[derive(Default)]
pub(crate) struct ClientPresence {
    state: Mutex<PresenceState>,
    /// When each session was last on screen in a focused Ghostex window or typed into through a
    /// gxserver terminal (wall-clock ms), for the tidy pass's idle clock (`session_used_at_ms`).
    session_used: Mutex<HashMap<(String, String), i64>>,
}

impl ClientPresence {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Records a local interaction ping from Ghostex (desktop or GPUI web). Returns `true` when
    /// connected computers should be nudged right away (transition from away to active, or the
    /// nudge cooldown passed).
    pub(crate) fn record_local_activity(&self) -> bool {
        let now = Instant::now();
        let window = active_window();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let was_idle = state
            .local_active_at
            .is_none_or(|at| now.saturating_duration_since(at) >= window);
        state.local_active_at = Some(now);
        let nudge_due = was_idle
            || state
                .last_peer_nudge_at
                .is_none_or(|at| now.saturating_duration_since(at) >= PEER_NUDGE_INTERVAL);
        if nudge_due {
            state.last_peer_nudge_at = Some(now);
        }
        nudge_due
    }

    /// Records that connected computer `peer_server_id` (or a computer connected to it) had
    /// Ghostex activity `active_age_ms` ago. Ages beyond the active window are ignored.
    pub(crate) fn record_peer_activity(&self, peer_server_id: &str, active_age_ms: u64) {
        let window = active_window();
        let window_ms = window.as_millis() as u64;
        if peer_server_id.trim().is_empty() || active_age_ms >= window_ms {
            return;
        }
        let now = Instant::now();
        let Some(active_at) = now.checked_sub(Duration::from_millis(active_age_ms)) else {
            return;
        };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .peers
            .retain(|_, seen| now.saturating_duration_since(*seen) < window);
        state
            .peers
            .entry(peer_server_id.to_string())
            .and_modify(|existing| {
                if active_at > *existing {
                    *existing = active_at;
                }
            })
            .or_insert(active_at);
    }

    /// How long ago the freshest active computer interacted with Ghostex, excluding `exclude_peer`
    /// so we never echo a peer's own presence back to it. Returns `None` when nobody is active
    /// within the window.
    pub(crate) fn active_age_ms_excluding(&self, exclude_peer: Option<&str>) -> Option<u64> {
        let now = Instant::now();
        let window = active_window();
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let local = state
            .local_active_at
            .map(|at| now.saturating_duration_since(at))
            .filter(|age| *age < window)
            .map(|age| age.as_millis() as u64);
        let peer = state
            .peers
            .iter()
            .filter(|(server_id, _)| exclude_peer != Some(server_id.as_str()))
            .map(|(_, at)| now.saturating_duration_since(*at))
            .filter(|age| *age < window)
            .map(|age| age.as_millis() as u64)
            .min();
        match (local, peer) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Returns the freshest active presence (local first, then connected peers) within the window.
    pub(crate) fn active_source(&self) -> Option<ActivePresence> {
        let now = Instant::now();
        let window = active_window();
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = state.local_active_at {
            let age = now.saturating_duration_since(at);
            if age < window {
                return Some(ActivePresence::Local {
                    age_ms: age.as_millis() as u64,
                });
            }
        }
        state
            .peers
            .iter()
            .filter_map(|(server_id, at)| {
                let age = now.saturating_duration_since(*at);
                (age < window).then(|| ActivePresence::Peer {
                    server_id: server_id.clone(),
                    age_ms: age.as_millis() as u64,
                })
            })
            .min_by_key(|entry| match entry {
                ActivePresence::Local { age_ms } | ActivePresence::Peer { age_ms, .. } => *age_ms,
            })
    }

    /// Records which chats `holder_id` has open as panes; an empty list forgets it.
    pub(crate) fn update_open_panes(&self, holder_id: &str, panes: BTreeSet<String>) {
        let now = Instant::now();
        let window = viewed_window();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let by_holder = &mut state.open_panes_by_holder;
        by_holder.retain(|_, (_, at)| now.saturating_duration_since(*at) < window);
        if panes.is_empty() {
            by_holder.remove(holder_id);
        } else if by_holder.contains_key(holder_id) || by_holder.len() < MAX_VIEWED_HOLDERS {
            by_holder.insert(holder_id.to_string(), (panes, now));
        }
    }

    /// The chats open as panes in this computer's apps, in a steady order.
    pub(crate) fn open_panes(&self) -> Vec<String> {
        let now = Instant::now();
        let window = viewed_window();
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = state.open_panes_by_holder.values();
        let fresh = fresh.filter(|(_, at)| now.saturating_duration_since(*at) < window);
        let panes: BTreeSet<&String> = fresh.flat_map(|(panes, _)| panes).collect();
        panes.into_iter().cloned().collect()
    }

    /// Updates the sessions currently visible in a focused window for `holder_id`.
    /// Passing `focused = false` (or an empty list) clears `holder_id` immediately.
    pub(crate) fn update_viewed_sessions(
        &self,
        holder_id: &str,
        focused: bool,
        user_present: bool,
        sessions: Vec<(String, String)>,
    ) -> usize {
        let holder_id = holder_id.trim();
        if holder_id.is_empty() {
            return 0;
        }
        let now = Instant::now();
        let window = viewed_window();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .viewed_by_holder
            .retain(|_, entry| now.saturating_duration_since(entry.updated_at) < window);
        if !focused || sessions.is_empty() {
            state.viewed_by_holder.remove(holder_id);
            return 0;
        }
        let mut deduped = Vec::new();
        for (project_id, session_id) in sessions {
            let project_id = project_id.trim();
            let session_id = session_id.trim();
            if project_id.is_empty() || session_id.is_empty() {
                continue;
            }
            let pair = (project_id.to_string(), session_id.to_string());
            if !deduped.contains(&pair) {
                deduped.push(pair);
                if deduped.len() >= MAX_VIEWED_SESSIONS_PER_HOLDER {
                    break;
                }
            }
        }
        if deduped.is_empty() {
            state.viewed_by_holder.remove(holder_id);
            return 0;
        }
        let count = deduped.len();
        for (project_id, session_id) in &deduped {
            self.note_session_used(project_id, session_id);
        }
        if !state.viewed_by_holder.contains_key(holder_id)
            && state.viewed_by_holder.len() >= MAX_VIEWED_HOLDERS
        {
            if let Some(oldest) = state
                .viewed_by_holder
                .iter()
                .min_by_key(|(_, entry)| entry.updated_at)
                .map(|(key, _)| key.clone())
            {
                state.viewed_by_holder.remove(&oldest);
            }
        }
        state.viewed_by_holder.insert(
            holder_id.to_string(),
            ViewedEntry {
                sessions: deduped,
                user_present,
                updated_at: now,
            },
        );
        count
    }

    /// Whether somebody is seeing `(project_id, session_id)` right now: it is visible in a focused
    /// local Ghostex window, and the user is at the computer.
    pub(crate) fn is_session_viewed(&self, project_id: &str, session_id: &str) -> bool {
        self.is_session_on_screen(project_id, session_id, |entry| entry.user_present)
    }

    /// Whether `(project_id, session_id)` is currently visible in a focused local Ghostex window
    /// whose lease has not expired and which `counts`.
    fn is_session_on_screen(
        &self,
        project_id: &str,
        session_id: &str,
        counts: impl Fn(&ViewedEntry) -> bool,
    ) -> bool {
        let project_id = project_id.trim();
        let session_id = session_id.trim();
        if project_id.is_empty() || session_id.is_empty() {
            return false;
        }
        let now = Instant::now();
        let window = viewed_window();
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.viewed_by_holder.values().any(|entry| {
            now.saturating_duration_since(entry.updated_at) < window
                && counts(entry)
                && entry
                    .sessions
                    .iter()
                    .any(|(pid, sid)| pid == project_id && sid == session_id)
        })
    }
}

impl ClientPresence {
    /// Records that the user is using a session right now: it is on screen in a focused Ghostex
    /// window (every viewed-session report) or they typed into its terminal through gxserver (the
    /// phone's and the web build's terminals, terminal_ws.rs).
    ///
    /// CDXC:Sessions 2026-12-15 WHY:
    /// GitHub #1634: a chat open on screen with its terminal in use was parked by "Park idle
    /// sessions after", because none of the tidy pass's clocks (the agent's turns, `lastActiveAt`)
    /// moves while the user works in a terminal. Being on screen in a focused window or typed into
    /// is use, so the pass reads this clock too (server/src/server/session_auto_park.rs).
    pub(crate) fn note_session_used(&self, project_id: &str, session_id: &str) {
        let (project_id, session_id) = (project_id.trim(), session_id.trim());
        if project_id.is_empty() || session_id.is_empty() {
            return;
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut used = self
            .session_used
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let key = (project_id.to_string(), session_id.to_string());
        if !used.contains_key(&key) && used.len() >= MAX_USED_SESSIONS {
            if let Some(oldest) = used
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(key, _)| key.clone())
            {
                used.remove(&oldest);
            }
        }
        used.insert(key, now_ms);
    }

    /// When the session was last used here since gxserver started (`note_session_used`).
    pub(crate) fn session_used_at_ms(&self, project_id: &str, session_id: &str) -> Option<i64> {
        self.session_used
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(project_id.trim().to_string(), session_id.trim().to_string()))
            .copied()
    }

    /// Whether the user is using the session right now: on screen in a focused Ghostex window, or
    /// typed into within the viewed-session lease.
    pub(crate) fn is_session_in_use(&self, project_id: &str, session_id: &str) -> bool {
        if self.is_session_on_screen(project_id, session_id, |_| true) {
            return true;
        }
        let lease_ms = viewed_window().as_millis() as i64;
        self.session_used_at_ms(project_id, session_id)
            .is_some_and(|at| chrono::Utc::now().timestamp_millis().saturating_sub(at) < lease_ms)
    }
}

/// The active window after which phone pushes resume (2 minutes, or the test-only env override).
pub(crate) fn active_window() -> Duration {
    if let Ok(raw) = std::env::var(TEST_ACTIVE_WINDOW_ENV) {
        if let Ok(ms) = raw.trim().parse::<u64>() {
            return Duration::from_millis(
                ms.clamp(MIN_TEST_ACTIVE_WINDOW_MS, MAX_TEST_ACTIVE_WINDOW_MS),
            );
        }
    }
    Duration::from_millis(DEFAULT_ACTIVE_WINDOW_MS)
}

/// The lease window for a focused window's viewed sessions (90 seconds, or the test-only override).
pub(crate) fn viewed_window() -> Duration {
    if let Ok(raw) = std::env::var(TEST_VIEWED_WINDOW_ENV) {
        if let Ok(ms) = raw.trim().parse::<u64>() {
            return Duration::from_millis(
                ms.clamp(MIN_TEST_ACTIVE_WINDOW_MS, MAX_TEST_ACTIVE_WINDOW_MS),
            );
        }
    }
    Duration::from_millis(DEFAULT_VIEWED_WINDOW_MS)
}

/// Whether Settings > Notifications > Quiet the phone while I'm at a computer is on (`true` by
/// default, Q716).
pub(crate) fn quiet_phone_while_active_enabled(paths: &GxserverPaths) -> bool {
    crate::shared_settings_file::read_shared_settings(paths)
        .and_then(|settings| {
            settings
                .get(QUIET_PHONE_WHILE_ACTIVE_SETTING)
                .and_then(Value::as_bool)
        })
        .unwrap_or(true)
}

/// Answers `POST /api/reportClientActivity` from this computer's Ghostex desktop app or GPUI web
/// build. Session tokens, paired phones, peers, guests and extensions are refused so agents and
/// remote devices cannot silence the owner's notifications.
pub(crate) fn handle_report_client_activity_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body_json: &Value,
) -> RoutedResponse {
    if !matches!(caller, Principal::Owner { .. } | Principal::LocalAgent) {
        return routed_json(
            Some(endpoint_path),
            StatusCode::FORBIDDEN,
            rpc_error(
                "forbidden",
                "Only this computer's Ghostex app can report computer activity.",
                Some(request_id),
            ),
        );
    }
    let params = body_json.get("params").and_then(Value::as_object);
    let interaction = params
        .and_then(|p| p.get("interaction"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if interaction {
        let nudge = state.client_presence.record_local_activity();
        if nudge {
            crate::settings_sync::nudge_presence_sync();
        }
    }
    let mut payload = json!({
        "recorded": interaction,
        "activeWindowMs": active_window().as_millis() as u64,
    });
    let text = |key: &str| {
        params
            .and_then(|p| p.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let holder_id = text("holderId")
        .or_else(|| text("source"))
        .unwrap_or("default");
    if let Some(panes) = params
        .and_then(|p| p.get("openPanes"))
        .and_then(Value::as_array)
    {
        let panes = panes.iter().filter_map(Value::as_str).map(str::trim);
        let panes = panes.filter(|pane| !pane.is_empty() && pane.len() <= 256);
        let panes = panes.take(MAX_OPEN_PANES_PER_HOLDER);
        state
            .client_presence
            .update_open_panes(holder_id, panes.map(str::to_string).collect());
    }
    if let Some(window_focused) = params
        .and_then(|p| p.get("windowFocused"))
        .and_then(Value::as_bool)
    {
        let sessions = if window_focused {
            params
                .and_then(|p| p.get("viewedSessions"))
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let obj = item.as_object()?;
                            let project_id = obj.get("projectId")?.as_str()?.trim();
                            let session_id = obj.get("sessionId")?.as_str()?.trim();
                            (!project_id.is_empty() && !session_id.is_empty())
                                .then(|| (project_id.to_string(), session_id.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let user_present = params
            .and_then(|p| p.get("userPresent"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if user_present && !sessions.is_empty() {
            crate::server::news_was_seen(state, &sessions);
        }
        let viewed_count = state.client_presence.update_viewed_sessions(
            holder_id,
            window_focused,
            user_present,
            sessions,
        );
        payload["windowFocused"] = json!(window_focused);
        payload["viewedCount"] = json!(viewed_count);
        payload["viewedWindowMs"] = json!(viewed_window().as_millis() as u64);
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, payload),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat() -> Vec<(String, String)> {
        vec![("P1".to_string(), "chat".to_string())]
    }

    #[test]
    fn what_is_open_is_every_apps_panes_once_until_it_closes_them() {
        let presence = ClientPresence::new();
        let panes = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
        presence.update_open_panes("desktop", panes(&["S1:P1:b", "S2:P1:a"]));
        presence.update_open_panes("web", panes(&["S1:P1:b"]));
        assert_eq!(presence.open_panes(), ["S1:P1:b", "S2:P1:a"]);
        presence.update_open_panes("desktop", panes(&[]));
        assert_eq!(presence.open_panes(), ["S1:P1:b"]);
    }

    /// GitHub #1816: the chat stays on screen, but it is seen only while somebody is there.
    #[test]
    fn a_chat_on_an_unattended_screen_is_in_use_but_not_seen() {
        let presence = ClientPresence::new();
        presence.update_viewed_sessions("desktop", true, true, chat());
        assert!(presence.is_session_viewed("P1", "chat"));

        presence.update_viewed_sessions("desktop", true, false, chat());
        assert!(!presence.is_session_viewed("P1", "chat"));
        assert!(presence.is_session_in_use("P1", "chat"));

        // Somebody looking at it in another window here still sees it.
        presence.update_viewed_sessions("web", true, true, chat());
        assert!(presence.is_session_viewed("P1", "chat"));
        presence.update_viewed_sessions("web", false, true, chat());
        assert!(!presence.is_session_viewed("P1", "chat"));
    }
}
