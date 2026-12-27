use std::{
    process::Child,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use ghostex_gx_protocol::remote_screen::{
    RemoteScreenScope, RemoteScreenStopReason, RemoteScreenViewerLease,
};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

use super::{launch::random_hex, lock_live_session, now_ms, record_stop};
use crate::paths::GxserverPaths;

/// Live policy signal pushed over a watch channel to every proxied WebSocket of a lease. A viewer
/// whose lease is `active` may use the mouse and keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LeaseSignal {
    pub(crate) active: bool,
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
    pub(crate) started_at_ms: u64,
    pub(crate) scope: Option<RemoteScreenScope>,
    pub(crate) window_id: Option<u32>,
    pub(crate) window_scope_locked: bool,
    pub(crate) viewer_device_id: Option<String>,
    pub(crate) viewer_name: Option<String>,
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

/// What `/api/remoteScreenStart` returns to the joining viewer.
#[derive(Clone, Debug)]
pub(crate) struct ViewerSessionJoin {
    pub(crate) lease_id: String,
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
    /// A person watched the session this ended.
    pub(crate) had_viewer: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct HeartbeatOutcome {
    pub(crate) lease_id: String,
    pub(crate) expires_at_ms: u64,
    pub(crate) viewer_count: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReapOutcome {
    pub(crate) expired_leases: usize,
    /// True when the last human viewer lease just expired (even if a background agent still keeps
    /// the helper warm).
    pub(crate) viewers_ended: bool,
    pub(crate) stopped_session: bool,
}

pub(super) struct Capture {
    /// `None` only once [`Capture::end`] took it.
    pub(super) child: Option<Child>,
    pub(super) target: HelperTarget,
}

/// How long a helper may take to let go of held keys and buttons before it is killed.
const HELPER_END_WAIT: Duration = Duration::from_millis(800);

impl Capture {
    pub(super) fn new(child: Child, target: HelperTarget) -> Self {
        Self {
            child: Some(child),
            target,
        }
    }

    pub(super) fn is_alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }

    /// Ends the helper and waits for it (blocking, up to [`HELPER_END_WAIT`]).
    pub(super) fn end(mut self) {
        if let Some(child) = self.child.take() {
            end_helper(child);
        }
    }
}

/// CDXC:RemoteScreen 2026-12-23 WHY: the helper is asked to end by closing its stdin, not killed at once: only it knows which keys and buttons its viewers hold, and a kill left a locked ⌘ or a held drag down on the computer after Stop sharing.
/// SEE-ALSO: apps/screen-helper/src/main.rs (the end of its stdin loop).
fn end_helper(mut child: Child) {
    drop(child.stdin.take());
    let deadline = Instant::now() + HELPER_END_WAIT;
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Capture {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        // Off this thread: captures are dropped under the session lock and on async threads.
        drop(child.stdin.take());
        let _ = std::thread::Builder::new()
            .name("gx-screen-helper-end".to_string())
            .spawn(move || end_helper(child));
    }
}

/// See [`ViewerLease::idle_after`].
const OLDER_VIEWER_IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

pub(super) struct ViewerLease {
    pub(super) lease_id: String,
    pub(super) ticket: String,
    pub(super) device_id: Option<String>,
    pub(super) device_name: String,
    pub(super) is_device_principal: bool,
    /// The phone's app knows this computer's phone clipboard switch.
    pub(super) knows_clipboard_switch: bool,
    /// It renews itself with `/api/remoteScreenHeartbeat` ([`ViewerLease::idle_after`]).
    pub(super) heartbeats: bool,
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

    /// How long this viewer may be silent before its lease ends.
    ///
    /// CDXC:RemoteScreen 2026-12-23 WHY: phones up to 14.1.0 and desktops of that time send no heartbeat, and before leases existed their page picked the picture up again whenever the phone came back from the background. With the 90 s limit they lost the screen for good, and "Allow once" asked again, so they keep a longer one.
    pub(super) fn idle_after(&self, idle_timeout: Duration) -> Duration {
        if self.heartbeats {
            idle_timeout
        } else {
            idle_timeout.max(OLDER_VIEWER_IDLE_TIMEOUT)
        }
    }

    pub(super) fn expires_at_ms(&self, idle_timeout: Duration) -> u64 {
        self.last_activity_ms
            .saturating_add(self.idle_after(idle_timeout).as_millis() as u64)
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
        self.signal_tx
            .send_if_modified(|current| std::mem::replace(&mut current.active, false));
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
    /// A person has watched this session, so Lock when sharing ends applies once they are gone
    /// (an agent's own use never locks).
    pub(super) had_viewer: bool,
    /// Last time an agent screenshot/wait/input or display-list call used the helper without a
    /// human viewer lease (never appears in `viewers`, never triggers lock).
    pub(super) agent_last_used: Option<Instant>,
    /// Set right before dropping on `RestartForSoleViewer` so session-scoped state (host mic mute,
    /// Linux PipeWire FIFO) survives a sole-viewer resize/display/window reconnect.
    pub(super) preserve_session_state: bool,
    pub(super) clipboard_setting: Option<bool>,
    pub(super) shares_clipboard: bool,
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

    pub(super) fn signal_for(&self, lease: &ViewerLease) -> LeaseSignal {
        // CDXC:RemoteScreen 2026-12-23 WHY: phones have a switch of their own, and computers Share the clipboard (on unless turned off). While nobody has set it, a phone whose app is older than the switch keeps the clipboard it had (it could not say why a paste did nothing), and a newer one starts with it off.
        let clipboard_allowed = if lease.is_device_principal {
            self.clipboard_setting
                .unwrap_or(!lease.knows_clipboard_switch)
        } else {
            self.shares_clipboard
        };
        LeaseSignal {
            active: true,
            clipboard_enabled: clipboard_allowed,
            file_transfer_enabled: self.file_transfers_enabled,
            sound_enabled: self.sound_enabled && !self.window_scope_locked,
            mic_enabled: self.mic_enabled && !crate::remote_screen::mic::session_muted(),
            window_scope_locked: self.window_scope_locked,
        }
    }

    pub(super) fn broadcast_signals(&self) {
        for lease in &self.leases {
            lease.set_signal(self.signal_for(lease));
        }
    }

    pub(super) fn snapshot(&self) -> ScreenSessionInfo {
        let first = self.leases.first();
        let viewers = self
            .leases
            .iter()
            .map(|lease| RemoteScreenViewerLease {
                lease_id: lease.lease_id.clone(),
                device_id: lease.device_id.clone(),
                device_name: lease.device_name.clone(),
                started_at_ms: lease.started_at_ms,
                expires_at_ms: lease.expires_at_ms(self.idle_timeout),
            })
            .collect();
        ScreenSessionInfo {
            session_id: self.session_id,
            started_at_ms: self.started_at_ms,
            scope: self.scope.clone(),
            window_id: self.window_id,
            window_scope_locked: self.window_scope_locked,
            viewer_device_id: first.and_then(|l| l.device_id.clone()),
            viewer_name: first.map(|l| l.device_name.clone()),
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
        Some(ViewerSessionJoin {
            lease_id: lease.lease_id.clone(),
            ticket: lease.ticket.clone(),
            started_at_ms: self.started_at_ms,
            expires_at_ms: lease.expires_at_ms(self.idle_timeout),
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

    /// Replaces the caller's own prior lease if any, appends a fresh lease, applies live policies,
    /// folds any pending idle lock, and broadcasts `signal_for`.
    pub(super) fn attach_viewer_lease(&mut self, options: &StartOptions) -> ViewerSessionJoin {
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
        self.shares_clipboard = options.shares_clipboard;
        self.file_transfers_enabled = options.file_transfers;
        self.sound_enabled = options.sound;
        self.mic_enabled = options.mic;
        self.idle_timeout = options.idle_timeout;
        let lease = new_lease(options);
        let lease_id = lease.lease_id.clone();
        self.leases.push(lease);
        super::idle_lock::PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
        self.had_viewer = true;
        self.broadcast_signals();
        self.join_info(&lease_id).expect("lease inserted")
    }

    pub(super) fn remove_lease_at(&mut self, index: usize) -> ViewerLease {
        let removed = self.leases.remove(index);
        removed.deactivate();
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
            if idle >= self.leases[idx].idle_after(idle_timeout) {
                let ended = self.remove_lease_at(idx);
                super::idle_lock::note_viewer_gone(ended.last_activity_ms);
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
    /// Stop sharing, or this device removed, while it was starting.
    Revoked,
    Failed(String),
    /// The helper stopped, and its log says why.
    Diagnosed(Vec<crate::remote_screen::diagnose::Problem>),
}

pub(crate) struct StartOptions {
    pub(crate) is_device_principal: bool,
    pub(crate) file_transfers: bool,
    /// Viewers may hear this computer; changed while the helper runs with [`sync_sound`].
    pub(crate) sound: bool,
    /// Raw `remoteScreenClipboard` setting, the phone clipboard switch (`None` = never set).
    pub(crate) clipboard_setting: Option<bool>,
    /// `remoteScreenShareClipboard`, the same for computers.
    pub(crate) shares_clipboard: bool,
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
    /// The start said `clipboardSwitch: true` (phone apps that know the switch).
    pub(crate) knows_clipboard_switch: bool,
    /// [`super::revoke_count`] when this start was allowed; one raised since ends it.
    pub(crate) revoke_count: u64,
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
                super::idle_lock::end_session(&mut guard);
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

/// Whether `device_id` holds the live lease `lease_id`, so a phone admitted with "Allow once"
/// restarts its own session (Save data, another window or display) without asking again.
pub(crate) fn device_owns_lease(device_id: &str, lease_id: &str) -> bool {
    lock_live_session().as_ref().is_some_and(|session| {
        session.leases.iter().any(|l| {
            l.is_device_principal
                && l.lease_id == lease_id
                && l.device_id.as_deref() == Some(device_id)
        })
    })
}

/// Whether `device_id` is watching this computer's screen now.
pub(crate) fn device_has_lease(device_id: &str) -> bool {
    lock_live_session().as_ref().is_some_and(|session| {
        session
            .leases
            .iter()
            .any(|l| l.is_device_principal && l.device_id.as_deref() == Some(device_id))
    })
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
        is_device_principal: options.is_device_principal,
        knows_clipboard_switch: options.knows_clipboard_switch,
        heartbeats: false,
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
