//! Whether the user has recently interacted with Ghostex on this computer or a connected one,
//! so phone push notifications stay quiet while they are already at a computer.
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
//! SEE-ALSO: server/src/push/runtime.rs (the push gate), server/src/settings_sync/ (peer presence
//! sharing over `/api/settingsSyncExchange`), apps/desktop/src/app/gx_store/client_presence.rs
//! (throttled desktop and GPUI web pings).

use std::{
    collections::HashMap,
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
/// Test-only override for the active window in milliseconds (`cargo xtask test-server` checks).
const TEST_ACTIVE_WINDOW_ENV: &str = "GHOSTEX_PUSH_TEST_ACTIVE_WINDOW_MS";
const MIN_TEST_ACTIVE_WINDOW_MS: u64 = 100;
const MAX_TEST_ACTIVE_WINDOW_MS: u64 = 3_600_000;
/// Minimum interval between immediate peer sync nudges while the user stays active here.
const PEER_NUDGE_INTERVAL: Duration = Duration::from_secs(20);

/// Which computer's recent Ghostex interaction is currently holding phone pushes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActivePresence {
    Local { age_ms: u64 },
    Peer { server_id: String, age_ms: u64 },
}

#[derive(Default)]
struct PresenceState {
    local_active_at: Option<Instant>,
    last_peer_nudge_at: Option<Instant>,
    peers: HashMap<String, Instant>,
}

/// Tracks the last Ghostex interaction on this computer and on each connected computer.
#[derive(Default)]
pub(crate) struct ClientPresence {
    state: Mutex<PresenceState>,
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
/// remote devices cannot silence the owner's phone pushes.
pub(crate) fn handle_report_client_activity_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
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
    let nudge = state.client_presence.record_local_activity();
    if nudge {
        crate::settings_sync::nudge_presence_sync();
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "recorded": true,
                "activeWindowMs": active_window().as_millis() as u64,
            }),
        ),
    )
}
