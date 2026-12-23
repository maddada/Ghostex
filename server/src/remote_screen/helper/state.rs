use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
use std::time::{Duration, Instant};

#[cfg(test)]
use ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel;
use ghostex_gx_protocol::remote_screen::RemoteScreenStopReason;
#[cfg(test)]
use tokio::sync::watch;

#[cfg(test)]
use super::session::{LeaseSignal, ViewerLease};
use super::{
    idle_lock,
    launch::trail,
    session::{HelperTarget, RunningHelper, ScreenSessionInfo},
};

pub(super) static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
static RUNNING: Mutex<Option<RunningHelper>> = Mutex::new(None);
static LAST_STOP: Mutex<Option<(RemoteScreenStopReason, u64)>> = Mutex::new(None);
/// One start or capture-upgrade at a time, so two viewers asking together share one helper.
pub(super) static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn record_stop(reason: RemoteScreenStopReason) {
    *LAST_STOP.lock().unwrap_or_else(|e| e.into_inner()) = Some((reason, now_ms()));
}

pub(crate) fn last_stop() -> Option<(RemoteScreenStopReason, u64)> {
    *LAST_STOP.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn running() -> std::sync::MutexGuard<'static, Option<RunningHelper>> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Drops any running helper whose `sharing_epoch` no longer matches the host's current
/// `switch_offs` generation (or whose `remoteScreenEnabled` switch is off, or whose settings
/// stayed unreadable past the shared grace limit), immediately deactivating every lease, proxy
/// ticket, and "Allow once" grant.
pub(super) fn prune_stale_epoch_locked(guard: &mut Option<RunningHelper>) -> bool {
    let stale = guard.as_ref().is_some_and(|session| {
        !matches!(
            crate::remote_screen::approvals::evaluate_live_sharing(
                &session.paths,
                Some(session.sharing_epoch)
            ),
            crate::remote_screen::approvals::LiveSharingVerdict::Allowed(_)
        )
    });
    if stale {
        let removed = guard.take();
        drop(removed);
        record_stop(RemoteScreenStopReason::SharingDisabled);
        trail("stopped screen helper because sharing stopped or epoch changed");
        return true;
    }
    false
}

/// Returns the `sharing_epoch` of the currently open session (if any) without mutating or
/// probing settings files. Used so heartbeat and proxy checks only apply unreadable grace to an
/// already-open session.
pub(crate) fn open_session_epoch() -> Option<u64> {
    running().as_ref().map(|session| session.sharing_epoch)
}

/// Acquires `RUNNING` and prunes any session whose sharing epoch is no longer valid.
pub(super) fn lock_live_session() -> std::sync::MutexGuard<'static, Option<RunningHelper>> {
    let mut guard = running();
    let _ = prune_stale_epoch_locked(&mut guard);
    guard
}

/// Immediately cuts any running helper whose `sharing_epoch` is stale (e.g. after a quick off/on
/// cycle), deactivating all open viewer leases and WebSockets at once.
pub(crate) fn prune_stale_epoch() -> bool {
    let mut guard = running();
    let pruned = prune_stale_epoch_locked(&mut guard);
    if pruned {
        idle_lock::PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
    }
    pruned
}

pub(crate) fn current() -> Option<ScreenSessionInfo> {
    let mut exited = false;
    let info = {
        let mut guard = lock_live_session();
        let session = guard.as_mut()?;
        if session.capture_exited() && !cfg!(target_os = "macos") {
            // macOS can terminate the process as the grant changes. Keep the session until
            // the next fresh check can distinguish a revocation from a crash.
            *guard = None;
            exited = true;
            None
        } else {
            Some(session.snapshot())
        }
    };
    if exited {
        record_stop(RemoteScreenStopReason::HelperExited);
    }
    info
}

#[cfg(test)]
pub(crate) struct TestRunningLeaseGuard {
    _private: (),
}

#[cfg(test)]
impl Drop for TestRunningLeaseGuard {
    fn drop(&mut self) {
        *running() = None;
    }
}

/// Installs an isolated in-memory running session with one paired-device lease for unit tests
/// (cleared automatically when the returned guard drops).
#[cfg(test)]
pub(crate) fn install_test_device_lease(
    paths: &crate::paths::GxserverPaths,
    device_id: &str,
    access: RemoteScreenAccessLevel,
) -> TestRunningLeaseGuard {
    let (signal_tx, _) = watch::channel(LeaseSignal::default());
    let lease = ViewerLease {
        lease_id: "test-lease-1".into(),
        ticket: "test-ticket-1".into(),
        device_id: Some(device_id.into()),
        device_name: "Test Phone".into(),
        granted_access_level: access,
        is_device_principal: true,
        started_at_ms: 1000,
        last_activity: Instant::now(),
        last_activity_ms: 1000,
        signal_tx,
    };
    let holder = access.allows_control().then(|| lease.lease_id.clone());
    let session = RunningHelper {
        session_id: 99,
        sharing_epoch: crate::remote_screen::approvals::generation(paths),
        paths: paths.clone(),
        capture: None,
        capture_read_only: !access.allows_control(),
        last_viewer: Instant::now(),
        viewer_waiting: false,
        started_at_ms: 1000,
        display: None,
        max_pixels: None,
        scope: None,
        window_id: None,
        window_scope_locked: false,
        problems: Vec::new(),
        leases: vec![lease],
        control_holder_lease_id: holder,
        had_control_viewer: access.allows_control(),
        agent_last_used: None,
        preserve_session_state: true,
        clipboard_setting: None,
        file_transfers_enabled: true,
        sound_enabled: true,
        mic_enabled: false,
        idle_timeout: Duration::from_secs(90),
    };
    session.broadcast_signals();
    *running() = Some(session);
    TestRunningLeaseGuard { _private: () }
}

pub(crate) fn active_target() -> Option<HelperTarget> {
    let mut exited = false;
    let target = {
        let mut guard = lock_live_session();
        let session = guard.as_mut()?;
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
            session.capture.as_ref().map(|c| c.target.clone())
        }
    };
    if exited {
        record_stop(RemoteScreenStopReason::HelperExited);
    }
    target
}

/// Force-stops the running helper and terminates every active viewer lease.
pub(crate) fn stop_all(reason: RemoteScreenStopReason) -> (bool, bool) {
    let removed = {
        let mut guard = running();
        if !matches!(reason, RemoteScreenStopReason::IdleTimeout) {
            idle_lock::PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
        }
        guard.take()
    };
    match removed {
        Some(session) => {
            let had_control = session.had_control_viewer;
            drop(session);
            record_stop(reason);
            trail(&format!("stopped screen sharing ({reason:?})"));
            (true, had_control)
        }
        None => (false, false),
    }
}

#[cfg(test)]
pub(crate) fn stop() -> bool {
    stop_all(RemoteScreenStopReason::HostStopped).0
}
