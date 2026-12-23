use std::{
    process::Child,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use ghostex_gx_protocol::remote_screen::{
    RemoteScreenAccessLevel, RemoteScreenScope, RemoteScreenStopReason, RemoteScreenViewerLease,
};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

use super::{launch::random_hex, lock_live_session, now_ms, record_stop};
use crate::paths::GxserverPaths;

/// Live control/policy signal pushed over a watch channel to every proxied WebSocket of a lease.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LeaseSignal {
    pub(crate) active: bool,
    pub(crate) granted_control: bool,
    pub(crate) has_control: bool,
    pub(crate) clipboard_enabled: bool,
    pub(crate) file_transfer_enabled: bool,
    pub(crate) sound_enabled: bool,
    pub(crate) mic_enabled: bool,
    pub(crate) window_scope_locked: bool,
}

/// Snapshot of the running stream returned by [`current`] (for status reads and `watch.rs`).
#[derive(Clone, Debug)]
pub(crate) struct ScreenSessionInfo {
    pub(crate) session_id: u64,
    pub(crate) view_only: bool,
    pub(crate) access_level: RemoteScreenAccessLevel,
    pub(crate) started_at_ms: u64,
    pub(crate) scope: Option<RemoteScreenScope>,
    pub(crate) window_id: Option<u32>,
    pub(crate) window_scope_locked: bool,
    pub(crate) viewer_device_id: Option<String>,
    pub(crate) viewer_name: Option<String>,
    pub(crate) control_holder_lease_id: Option<String>,
    pub(crate) control_holder_name: Option<String>,
    pub(crate) viewers: Vec<RemoteScreenViewerLease>,
    /// True while a background agent call has an active capture helper running.
    pub(crate) agent_active: bool,
    /// True while that background agent capture helper is writable (input or display switch).
    pub(crate) agent_controlling: bool,
    /// What works only in part on this stream (watch without control), for every viewer joining it.
    pub(crate) problems: Vec<crate::remote_screen::diagnose::Problem>,
}

/// Active capture geometry and single-window scope preserved across every in-place helper upgrade
/// or permission-recovery restart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CaptureScope {
    pub(super) display: Option<String>,
    pub(super) window_id: Option<u32>,
    pub(super) lock_window_scope: bool,
    pub(super) max_pixels: Option<u64>,
}

/// Minimal parameters needed to launch the `ghostex-screen` capture child.
pub(super) struct LaunchSpec {
    pub(super) viewer_name: Option<String>,
    pub(super) file_transfers: bool,
    pub(super) sound: bool,
    pub(super) scope: CaptureScope,
    /// Started for a person (a viewer lease), not for an agent: a sleeping display is turned on.
    pub(super) for_person: bool,
}

impl LaunchSpec {
    pub(super) fn from_scope(
        paths: &GxserverPaths,
        scope: CaptureScope,
        viewer_name: Option<String>,
        for_person: bool,
    ) -> Self {
        Self {
            viewer_name,
            file_transfers: crate::remote_screen::gate::remote_screen_file_transfer_enabled(paths),
            sound: crate::remote_screen::gate::remote_screen_sound_enabled(paths),
            scope,
            for_person,
        }
    }

    pub(super) fn from_start_options(options: &StartOptions) -> Self {
        Self {
            viewer_name: options.viewer_name.clone(),
            file_transfers: options.file_transfers,
            sound: options.sound,
            for_person: true,
            scope: CaptureScope {
                display: options.display.clone(),
                window_id: options.window_id,
                lock_window_scope: options.lock_window_scope,
                max_pixels: options.max_pixels,
            },
        }
    }
}

/// Lease identity and exclusive-control state shared across start, heartbeat, and control answers.
#[derive(Clone, Debug)]
pub(crate) struct LeaseControlState {
    pub(crate) lease_id: String,
    pub(crate) access_level: RemoteScreenAccessLevel,
    pub(crate) granted_access_level: RemoteScreenAccessLevel,
    pub(crate) has_control: bool,
    pub(crate) control_holder_lease_id: Option<String>,
    pub(crate) control_holder_name: Option<String>,
}

/// What `/api/remoteScreenStart` returns to the joining viewer.
#[derive(Clone, Debug)]
pub(crate) struct ViewerSessionJoin {
    pub(crate) control: LeaseControlState,
    pub(crate) ticket: String,
    pub(crate) started_at_ms: u64,
    pub(crate) expires_at_ms: u64,
    pub(crate) idle_timeout_secs: u64,
    pub(crate) display: Option<String>,
    pub(crate) max_pixels: Option<u64>,
    pub(crate) scope: Option<RemoteScreenScope>,
    pub(crate) window_id: Option<u32>,
    pub(crate) window_scope_locked: bool,
    pub(crate) viewer_device_id: Option<String>,
    pub(crate) viewer_name: Option<String>,
    pub(crate) viewer_count: usize,
    pub(crate) problems: Vec<crate::remote_screen::diagnose::Problem>,
}

/// Where the proxy sends a request that carried a valid viewer ticket.
#[derive(Clone, Debug)]
pub(crate) struct HelperTarget {
    pub(crate) port: u16,
    pub(crate) password: String,
}

/// Ticket resolution result for `proxy.rs`.
pub(crate) struct TicketTarget {
    pub(crate) target: HelperTarget,
    pub(crate) lease_id: String,
    pub(crate) signal: LeaseSignal,
    pub(crate) signal_rx: watch::Receiver<LeaseSignal>,
}

/// Live stats polled once per watch tick from `voxl`'s `GET /stats`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HelperLiveStats {
    pub(crate) listening: bool,
    pub(crate) mic_active: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct LeaveOutcome {
    pub(crate) left: bool,
    pub(crate) stopped: bool,
    pub(crate) remaining_viewers: usize,
    pub(crate) removed_had_control_grant: bool,
    pub(crate) session_had_control_viewer: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct HeartbeatOutcome {
    pub(crate) control: LeaseControlState,
    pub(crate) expires_at_ms: u64,
    pub(crate) viewer_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ControlAction {
    Acquire { take_control: bool },
    Release,
    Status,
}

#[derive(Clone, Debug)]
pub(crate) struct ControlOutcome {
    pub(crate) control: LeaseControlState,
    pub(crate) changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ControlError {
    NotFound,
    Forbidden,
    ViewOnly,
    HeldByOther { holder_name: String },
    UpgradeFailed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReapOutcome {
    pub(crate) expired_leases: usize,
    /// True when the last human viewer lease just expired (even if a background agent still keeps
    /// the helper warm).
    pub(crate) viewers_ended: bool,
    pub(crate) stopped_session: bool,
    pub(crate) had_control_viewer: bool,
}

pub(super) struct Capture {
    pub(super) child: Child,
    pub(super) target: HelperTarget,
}

impl Capture {
    pub(super) fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) struct ViewerLease {
    pub(super) lease_id: String,
    pub(super) ticket: String,
    pub(super) device_id: Option<String>,
    pub(super) device_name: String,
    pub(super) granted_access_level: RemoteScreenAccessLevel,
    pub(super) is_device_principal: bool,
    pub(super) started_at_ms: u64,
    pub(super) last_activity: Instant,
    pub(super) last_activity_ms: u64,
    pub(super) signal_tx: watch::Sender<LeaseSignal>,
}

impl ViewerLease {
    pub(super) fn is_replaceable_by(
        &self,
        is_device_principal: bool,
        viewer_device_id: Option<&str>,
        replace_lease_id: Option<&str>,
    ) -> bool {
        if is_device_principal {
            return self.is_device_principal
                && viewer_device_id.is_some()
                && self.device_id.as_deref() == viewer_device_id;
        }
        replace_lease_id.is_some_and(|id| self.lease_id == id)
    }

    pub(super) fn matches_ticket(&self, ticket: &str) -> bool {
        let expected = self.ticket.as_bytes();
        ticket.len() == expected.len() && bool::from(ticket.as_bytes().ct_eq(expected))
    }

    pub(super) fn set_signal(&self, next: LeaseSignal) {
        self.signal_tx.send_if_modified(|current| {
            if *current == next {
                false
            } else {
                *current = next;
                true
            }
        });
    }

    pub(super) fn deactivate(&self) {
        self.signal_tx.send_if_modified(|current| {
            if !current.active && !current.has_control {
                false
            } else {
                current.active = false;
                current.has_control = false;
                true
            }
        });
    }
}

pub(super) struct RunningHelper {
    pub(super) session_id: u64,
    /// Host `switch_offs` epoch (`sharingEpoch`) when this session was admitted. Any off/on cycle
    /// advancing `approvals::generation(&self.paths)` invalidates the helper, its tickets, and its
    /// "Allow once" leases even between watcher ticks.
    pub(super) sharing_epoch: u64,
    pub(super) paths: GxserverPaths,
    pub(super) capture: Option<Capture>,
    pub(super) capture_read_only: bool,
    pub(super) last_viewer: Instant,
    pub(super) viewer_waiting: bool,
    pub(super) started_at_ms: u64,
    pub(super) display: Option<String>,
    pub(super) max_pixels: Option<u64>,
    pub(super) scope: Option<RemoteScreenScope>,
    pub(super) window_id: Option<u32>,
    pub(super) window_scope_locked: bool,
    pub(super) problems: Vec<crate::remote_screen::diagnose::Problem>,
    pub(super) leases: Vec<ViewerLease>,
    pub(super) control_holder_lease_id: Option<String>,
    pub(super) had_control_viewer: bool,
    /// Last time an agent screenshot/wait/input or display-list call used the helper without a
    /// human viewer lease (never holds control, never appears in `viewers`, never triggers lock).
    pub(super) agent_last_used: Option<Instant>,
    /// Set right before dropping on `RestartForSoleViewer` so session-scoped state (host mic mute,
    /// Linux PipeWire FIFO) survives a sole-viewer resize/display/window reconnect.
    pub(super) preserve_session_state: bool,
    pub(super) clipboard_setting: Option<bool>,
    pub(super) file_transfers_enabled: bool,
    pub(super) sound_enabled: bool,
    pub(super) mic_enabled: bool,
    pub(super) idle_timeout: Duration,
}

impl Drop for RunningHelper {
    fn drop(&mut self) {
        for lease in &self.leases {
            lease.deactivate();
        }
        // Release capture before tearing down the Linux PipeWire FIFO sink.
        self.capture.take();
        if !self.preserve_session_state {
            crate::remote_screen::mic::on_helper_stopped(&self.paths);
        }
    }
}

impl RunningHelper {
    pub(super) fn lease_mut(&mut self, lease_id: &str) -> Option<&mut ViewerLease> {
        self.leases.iter_mut().find(|l| l.lease_id == lease_id)
    }

    pub(super) fn lease(&self, lease_id: &str) -> Option<&ViewerLease> {
        self.leases.iter().find(|l| l.lease_id == lease_id)
    }

    pub(super) fn has_ticket(&self, ticket: &str) -> bool {
        self.leases.iter().any(|l| l.matches_ticket(ticket))
    }

    pub(super) fn control_holder(&self) -> Option<&ViewerLease> {
        let id = self.control_holder_lease_id.as_deref()?;
        self.lease(id)
    }

    pub(super) fn primary_viewer(&self) -> Option<&ViewerLease> {
        self.control_holder().or_else(|| self.leases.first())
    }

    pub(super) fn signal_for(&self, lease: &ViewerLease) -> LeaseSignal {
        let granted_control = lease.granted_access_level.allows_control();
        let has_control = granted_control
            && self.control_holder_lease_id.as_deref() == Some(lease.lease_id.as_str());
        let clipboard_allowed = self.clipboard_setting.unwrap_or(!lease.is_device_principal);
        LeaseSignal {
            active: true,
            granted_control,
            has_control,
            clipboard_enabled: has_control && clipboard_allowed,
            file_transfer_enabled: granted_control && self.file_transfers_enabled,
            sound_enabled: granted_control && self.sound_enabled && !self.window_scope_locked,
            mic_enabled: has_control
                && self.mic_enabled
                && !crate::remote_screen::mic::session_muted(),
            window_scope_locked: self.window_scope_locked,
        }
    }

    pub(super) fn broadcast_signals(&self) {
        for lease in &self.leases {
            lease.set_signal(self.signal_for(lease));
        }
    }

    pub(super) fn snapshot(&self) -> ScreenSessionInfo {
        let idle_ms = self.idle_timeout.as_millis() as u64;
        let holder = self.control_holder();
        let primary = self.primary_viewer();
        let viewers = self
            .leases
            .iter()
            .map(|lease| {
                let has_control =
                    self.control_holder_lease_id.as_deref() == Some(lease.lease_id.as_str());
                let access_level = if has_control {
                    RemoteScreenAccessLevel::Control
                } else {
                    RemoteScreenAccessLevel::View
                };
                RemoteScreenViewerLease {
                    lease_id: lease.lease_id.clone(),
                    device_id: lease.device_id.clone(),
                    device_name: lease.device_name.clone(),
                    access_level,
                    granted_access_level: lease.granted_access_level,
                    has_control,
                    started_at_ms: lease.started_at_ms,
                    expires_at_ms: lease.last_activity_ms.saturating_add(idle_ms),
                }
            })
            .collect();
        let access_level = if holder.is_some() {
            RemoteScreenAccessLevel::Control
        } else {
            RemoteScreenAccessLevel::View
        };
        ScreenSessionInfo {
            session_id: self.session_id,
            view_only: holder.is_none(),
            access_level,
            started_at_ms: self.started_at_ms,
            scope: self.scope.clone(),
            window_id: self.window_id,
            window_scope_locked: self.window_scope_locked,
            viewer_device_id: primary.and_then(|l| l.device_id.clone()),
            viewer_name: primary.map(|l| l.device_name.clone()),
            control_holder_lease_id: holder.map(|l| l.lease_id.clone()),
            control_holder_name: holder.map(|l| l.device_name.clone()),
            viewers,
            agent_active: self.agent_last_used.is_some() && self.capture.is_some(),
            agent_controlling: self.agent_last_used.is_some()
                && self.capture.is_some()
                && !self.capture_read_only,
            problems: self.problems.clone(),
        }
    }

    pub(super) fn capture_exited(&mut self) -> bool {
        self.capture.as_mut().is_some_and(|c| !c.is_alive())
    }

    pub(super) fn capture_scope(&self) -> CaptureScope {
        CaptureScope {
            display: self.display.clone(),
            window_id: self.window_id,
            lock_window_scope: self.window_scope_locked,
            max_pixels: self.max_pixels,
        }
    }

    pub(super) fn lease_control_state(&self, idx: usize) -> LeaseControlState {
        let lease = &self.leases[idx];
        let has_control = self.control_holder_lease_id.as_deref() == Some(lease.lease_id.as_str());
        let holder = self.control_holder();
        LeaseControlState {
            lease_id: lease.lease_id.clone(),
            access_level: if has_control {
                RemoteScreenAccessLevel::Control
            } else {
                RemoteScreenAccessLevel::View
            },
            granted_access_level: lease.granted_access_level,
            has_control,
            control_holder_lease_id: holder.map(|l| l.lease_id.clone()),
            control_holder_name: holder.map(|l| l.device_name.clone()),
        }
    }

    pub(super) fn find_owned_lease_idx(
        &self,
        lease_id: Option<&str>,
        ticket: Option<&str>,
        caller_device_id: Option<&str>,
        enforce_owner: bool,
    ) -> Result<Option<usize>, ()> {
        let idx = if let Some(id) = lease_id {
            self.leases.iter().position(|l| l.lease_id == id)
        } else if let Some(t) = ticket {
            self.leases.iter().position(|l| l.matches_ticket(t))
        } else if let Some(dev_id) = caller_device_id {
            self.leases
                .iter()
                .position(|l| l.is_device_principal && l.device_id.as_deref() == Some(dev_id))
        } else {
            None
        };
        if let Some(i) = idx {
            if enforce_owner
                && (!self.leases[i].is_device_principal
                    || self.leases[i].device_id.as_deref() != caller_device_id)
            {
                return Err(());
            }
        }
        Ok(idx)
    }

    pub(super) fn join_info(&self, lease_id: &str) -> Option<ViewerSessionJoin> {
        let idx = self.leases.iter().position(|l| l.lease_id == lease_id)?;
        let lease = &self.leases[idx];
        let idle_ms = self.idle_timeout.as_millis() as u64;
        Some(ViewerSessionJoin {
            control: self.lease_control_state(idx),
            ticket: lease.ticket.clone(),
            started_at_ms: self.started_at_ms,
            expires_at_ms: lease.last_activity_ms.saturating_add(idle_ms),
            idle_timeout_secs: self.idle_timeout.as_secs(),
            display: self.display.clone(),
            max_pixels: self.max_pixels,
            scope: self.scope.clone(),
            window_id: self.window_id,
            window_scope_locked: self.window_scope_locked,
            viewer_device_id: lease.device_id.clone(),
            viewer_name: Some(lease.device_name.clone()),
            viewer_count: self.leases.len(),
            problems: self.problems.clone(),
        })
    }

    /// Replaces the caller's own prior lease if any, appends a fresh lease, applies live policies
    /// and exclusive-control handoff, folds any pending idle lock, and broadcasts `signal_for`.
    pub(super) fn attach_viewer_lease(
        &mut self,
        options: &StartOptions,
        want_control: bool,
    ) -> ViewerSessionJoin {
        let mut idx = 0;
        while idx < self.leases.len() {
            if self.leases[idx].is_replaceable_by(
                options.is_device_principal,
                options.viewer_device_id.as_deref(),
                options.replace_lease_id.as_deref(),
            ) {
                self.remove_lease_at(idx);
            } else {
                idx += 1;
            }
        }
        self.clipboard_setting = options.clipboard_setting;
        self.file_transfers_enabled = options.file_transfers;
        self.sound_enabled = options.sound;
        self.mic_enabled = options.mic;
        self.idle_timeout = options.idle_timeout;
        let lease = new_lease(options);
        let lease_id = lease.lease_id.clone();
        self.leases.push(lease);
        if super::idle_lock::PENDING_IDLE_LOCK.swap(false, Ordering::SeqCst) {
            self.had_control_viewer = true;
        }
        if want_control && (self.control_holder_lease_id.is_none() || options.take_control) {
            self.control_holder_lease_id = Some(lease_id.clone());
            self.had_control_viewer = true;
        }
        self.broadcast_signals();
        self.join_info(&lease_id).expect("lease inserted")
    }

    pub(super) fn remove_lease_at(&mut self, index: usize) -> ViewerLease {
        let removed = self.leases.remove(index);
        removed.deactivate();
        if self.control_holder_lease_id.as_deref() == Some(removed.lease_id.as_str()) {
            self.control_holder_lease_id = None;
        }
        removed
    }

    /// Expires leases whose `last_activity` exceeded `idle_timeout`. Returns `(expired_count,
    /// viewers_ended, now_empty)`.
    pub(super) fn reap_expired_at(
        &mut self,
        now: Instant,
        idle_timeout: Duration,
    ) -> (usize, bool, bool) {
        self.idle_timeout = idle_timeout;
        // While macOS Screen Recording recovery is waiting for the user to grant permission,
        // recovery.rs owns VIEWER_TIMEOUT; do not reap on idle_timeout here.
        if self.capture.is_none() {
            return (0, false, false);
        }
        let had_viewers = !self.leases.is_empty();
        let mut expired = 0usize;
        let mut idx = 0usize;
        while idx < self.leases.len() {
            let idle = now.saturating_duration_since(self.leases[idx].last_activity);
            if idle >= idle_timeout {
                self.remove_lease_at(idx);
                expired += 1;
            } else {
                idx += 1;
            }
        }
        let viewers_ended = had_viewers && self.leases.is_empty();
        if let Some(at) = self.agent_last_used {
            if now.saturating_duration_since(at) >= idle_timeout {
                self.agent_last_used = None;
            }
        }
        let now_empty = self.leases.is_empty() && self.agent_last_used.is_none();
        if !now_empty && expired > 0 {
            self.broadcast_signals();
        }
        (expired, viewers_ended, now_empty)
    }
}

#[derive(Debug)]
pub(crate) enum StartError {
    HelperMissing,
    SharingOff,
    Failed(String),
    /// The helper stopped, and its log says why.
    Diagnosed(Vec<crate::remote_screen::diagnose::Problem>),
}

pub(crate) struct StartOptions {
    pub(crate) granted_access_level: RemoteScreenAccessLevel,
    pub(crate) want_control: bool,
    pub(crate) take_control: bool,
    pub(crate) is_device_principal: bool,
    pub(crate) file_transfers: bool,
    /// Viewers may hear this computer; changed while the helper runs with [`sync_sound`].
    pub(crate) sound: bool,
    /// Raw `remoteScreenClipboard` setting (`None` = unset -> on for computers, off for phones).
    pub(crate) clipboard_setting: Option<bool>,
    pub(crate) mic: bool,
    pub(crate) idle_timeout: Duration,
    pub(crate) display: Option<String>,
    /// Single-window capture target ID (`--window=<id>`).
    pub(crate) window_id: Option<u32>,
    /// Lock capture to the selected window (refuses display switch & disables system audio).
    pub(crate) lock_window_scope: bool,
    /// Stream a smaller copy of a display with more pixels than this (a phone asks for about
    /// 1080p); `None` streams the display's own size.
    pub(crate) max_pixels: Option<u64>,
    pub(crate) viewer_device_id: Option<String>,
    pub(crate) viewer_name: Option<String>,
    pub(crate) replace_lease_id: Option<String>,
}

pub(crate) fn resolve_ticket(ticket: &str) -> Option<TicketTarget> {
    let mut exited = false;
    let resolved = {
        let mut guard = lock_live_session();
        let session = guard.as_mut()?;
        let lease_idx = session
            .leases
            .iter()
            .position(|l| l.matches_ticket(ticket))?;
        if session.capture.is_none() {
            return None;
        }
        if session.capture_exited() {
            if !cfg!(target_os = "macos") {
                *guard = None;
                exited = true;
            }
            None
        } else {
            let target = session.capture.as_ref()?.target.clone();
            let now = Instant::now();
            session.leases[lease_idx].last_activity = now;
            session.leases[lease_idx].last_activity_ms = now_ms();
            let lease = &session.leases[lease_idx];
            Some(TicketTarget {
                target,
                lease_id: lease.lease_id.clone(),
                signal: session.signal_for(lease),
                signal_rx: lease.signal_tx.subscribe(),
            })
        }
    };
    if exited {
        record_stop(RemoteScreenStopReason::HelperExited);
    }
    resolved
}

/// Notes activity on a lease; false when that lease is gone.
pub(crate) fn touch_lease(lease_id: &str) -> bool {
    let mut guard = lock_live_session();
    let Some(lease) = guard.as_mut().and_then(|s| s.lease_mut(lease_id)) else {
        return false;
    };
    lease.last_activity = Instant::now();
    lease.last_activity_ms = now_ms();
    true
}

/// Updates the running session's active display/scope after `/api/remoteScreenDisplays` switches
/// displays.
pub(crate) fn set_active_display(display_id: u64) {
    let mut guard = lock_live_session();
    if let Some(session) = guard.as_mut() {
        let label = display_id.to_string();
        session.display = Some(label.clone());
        session.window_id = None;
        session.window_scope_locked = false;
        session.scope = Some(RemoteScreenScope::Display {
            display_id: Some(display_id),
            name: Some(label),
        });
        session.broadcast_signals();
    }
}

/// Updates the running session's active window/scope after `/api/remoteScreenWindows` switches
/// windows.
pub(crate) fn set_active_window(window_id: u32) {
    let mut guard = lock_live_session();
    if let Some(session) = guard.as_mut() {
        session.window_id = Some(window_id);
        session.scope = Some(RemoteScreenScope::Window {
            window_id: u64::from(window_id),
            title: None,
            app_name: None,
        });
        session.broadcast_signals();
    }
}

/// Whether the running session is locked to a single window (refuses display switches).
pub(crate) fn is_window_scope_locked() -> bool {
    lock_live_session()
        .as_ref()
        .is_some_and(|session| session.window_scope_locked)
}

/// Returns the granted access level of a live paired-device lease matching both `device_id` and
/// `lease_id`, so a phone admitted with "Allow once" keeps its permission across in-session
/// restarts (Save data / window switch / display switch) without widening what was allowed.
pub(crate) fn live_lease_granted_access(
    device_id: &str,
    lease_id: &str,
) -> Option<RemoteScreenAccessLevel> {
    let guard = lock_live_session();
    let session = guard.as_ref()?;
    session
        .leases
        .iter()
        .find(|l| {
            l.is_device_principal
                && l.lease_id == lease_id
                && l.device_id.as_deref() == Some(device_id)
        })
        .map(|l| l.granted_access_level)
}

/// Whether `device_id` currently holds the exclusive control lease on a running session.
pub(crate) fn device_has_control_lease(device_id: &str) -> Option<bool> {
    let guard = lock_live_session();
    let session = guard.as_ref()?;
    let lease = session
        .leases
        .iter()
        .find(|l| l.is_device_principal && l.device_id.as_deref() == Some(device_id))?;
    Some(session.control_holder_lease_id.as_deref() == Some(lease.lease_id.as_str()))
}

pub(super) fn new_lease(options: &StartOptions) -> ViewerLease {
    let now = Instant::now();
    let ts = now_ms();
    let (signal_tx, _) = watch::channel(LeaseSignal::default());
    ViewerLease {
        lease_id: random_hex(16),
        ticket: random_hex(32),
        device_id: options.viewer_device_id.clone(),
        device_name: options
            .viewer_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Viewer".to_string()),
        granted_access_level: options.granted_access_level,
        is_device_principal: options.is_device_principal,
        started_at_ms: ts,
        last_activity: now,
        last_activity_ms: ts,
        signal_tx,
    }
}

pub(super) fn initial_scope(
    display: Option<&str>,
    window_id: Option<u32>,
) -> Option<RemoteScreenScope> {
    if let Some(wid) = window_id {
        return Some(RemoteScreenScope::Window {
            window_id: u64::from(wid),
            title: None,
            app_name: None,
        });
    }
    let display_id = display.and_then(|d| d.parse::<u64>().ok());
    Some(RemoteScreenScope::Display {
        display_id,
        name: display.map(str::to_string),
    })
}
