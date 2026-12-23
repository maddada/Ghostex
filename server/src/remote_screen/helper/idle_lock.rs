use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use ghostex_gx_protocol::remote_screen::RemoteScreenStopReason;
use tokio::sync::watch;

use super::{
    launch::trail,
    prune_stale_epoch_locked, record_stop, running,
    session::{ReapOutcome, RunningHelper},
};

/// Own state recording that the last human viewer timed out on idle and a
/// lock-on-end is pending. Set by whichever caller reaps the expired lease (`ensure_for_agent`,
/// `start_viewer`, or `watch.rs`) and consumed only by `watch.rs` via [`take_pending_idle_lock`],
/// so non-watcher callers throwing away `ReapOutcome` can never drop a pending lock.
pub(super) static PENDING_IDLE_LOCK: AtomicBool = AtomicBool::new(false);

/// When the viewer whose silence ended the session was last heard from (epoch milliseconds).
static VIEWER_LAST_SEEN_MS: AtomicU64 = AtomicU64::new(0);

pub(super) fn note_viewer_gone(last_seen_ms: u64) {
    VIEWER_LAST_SEEN_MS.store(last_seen_ms, Ordering::SeqCst);
}

/// When the last viewer who went silent was heard from, so the lock spares a person who began to
/// use the computer since (`watch.rs`).
pub(crate) fn viewer_last_seen_ms() -> u64 {
    VIEWER_LAST_SEEN_MS.load(Ordering::SeqCst)
}

/// Ends a session that nobody stopped (its helper crashed, or a restart failed). With a person's
/// viewer on it, Lock when sharing ends is due as after the idle timeout; a viewer that comes back
/// first cancels it.
pub(super) fn end_session(guard: &mut Option<RunningHelper>) {
    if let Some(session) = guard.take() {
        if session.had_viewer {
            if let Some(seen) = session.leases.iter().map(|l| l.last_activity_ms).max() {
                note_viewer_gone(seen);
            }
            PENDING_IDLE_LOCK.store(true, Ordering::SeqCst);
        }
    }
}

/// Serializes viewer-start entry/exit against `watch.rs` consuming `PENDING_IDLE_LOCK` so a
/// returning viewer opening in the 3 s window after idle timeout never gets locked out mid-launch.
/// Lock order: `VIEWER_START_GATE -> RUNNING`.
static VIEWER_START_GATE: Mutex<()> = Mutex::new(());
static VIEWER_STARTS_IN_FLIGHT: OnceLock<watch::Sender<usize>> = OnceLock::new();

fn viewer_starts_tx() -> &'static watch::Sender<usize> {
    VIEWER_STARTS_IN_FLIGHT.get_or_init(|| watch::channel(0).0)
}

pub(super) struct ViewerStartGuard;

impl ViewerStartGuard {
    pub(super) fn enter() -> Self {
        let _gate = VIEWER_START_GATE.lock().unwrap_or_else(|e| e.into_inner());
        viewer_starts_tx().send_modify(|count| *count = count.saturating_add(1));
        Self
    }
}

impl Drop for ViewerStartGuard {
    fn drop(&mut self) {
        let _gate = VIEWER_START_GATE.lock().unwrap_or_else(|e| e.into_inner());
        viewer_starts_tx().send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// Expires leases that have had no WebSocket activity or heartbeat for `idle_timeout`, and stops
/// the helper automatically when zero active leases remain. When the last human viewer
/// expires, records [`PENDING_IDLE_LOCK`] so only `watch.rs` consumes it via
/// [`take_pending_idle_lock`] and non-watcher callers (`ensure_for_agent`, `start_viewer`) can
/// never lose a pending lock.
pub(crate) fn reap_idle_leases(idle_timeout: Duration) -> ReapOutcome {
    reap_idle_leases_at(Instant::now(), idle_timeout)
}

pub(super) fn reap_idle_leases_at(now: Instant, idle_timeout: Duration) -> ReapOutcome {
    let mut stop_reason = None;
    let outcome = {
        let mut guard = running();
        if prune_stale_epoch_locked(&mut guard) {
            PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
            return ReapOutcome::default();
        }
        let Some(session) = guard.as_mut() else {
            return ReapOutcome::default();
        };
        let (expired_leases, viewers_ended, now_empty) = session.reap_expired_at(now, idle_timeout);
        if now_empty {
            if session.had_viewer {
                PENDING_IDLE_LOCK.store(true, Ordering::SeqCst);
            }
            *guard = None;
            stop_reason = Some(RemoteScreenStopReason::IdleTimeout);
            ReapOutcome {
                expired_leases,
                viewers_ended,
                stopped_session: true,
            }
        } else if viewers_ended {
            // The last human viewer ended while a background agent is still using the screen:
            // latch `PENDING_IDLE_LOCK` and consume `had_viewer` so `watch.rs` locks
            // immediately on its next tick even if an agent call ran this reap first.
            if std::mem::replace(&mut session.had_viewer, false) {
                PENDING_IDLE_LOCK.store(true, Ordering::SeqCst);
            }
            stop_reason = Some(RemoteScreenStopReason::IdleTimeout);
            ReapOutcome {
                expired_leases,
                viewers_ended: true,
                stopped_session: false,
            }
        } else {
            ReapOutcome {
                expired_leases,
                viewers_ended: false,
                stopped_session: false,
            }
        }
    };
    if let Some(reason) = stop_reason {
        record_stop(reason);
        if outcome.stopped_session {
            trail(&format!(
                "idle timeout ({}s): stopped the screen helper after {} expired lease(s)",
                idle_timeout.as_secs(),
                outcome.expired_leases
            ));
        } else {
            trail(&format!(
                "idle timeout ({}s): last viewer lease ended while agent remains active",
                idle_timeout.as_secs()
            ));
        }
    } else if outcome.expired_leases > 0 {
        trail(&format!(
            "expired {} idle viewer lease(s); remaining viewers continue",
            outcome.expired_leases
        ));
    }
    outcome
}

/// Consumes any latched idle lock-on-end due from [`reap_idle_leases`]. Called only by `watch.rs`.
/// If a human viewer reconnected before the watcher ran, cancels the immediate lock; the screen
/// still locks once that session ends.
pub(crate) fn take_pending_idle_lock() -> bool {
    let mut guard = running();
    if !PENDING_IDLE_LOCK.load(Ordering::SeqCst) {
        return false;
    }
    if let Some(session) = guard.as_mut() {
        if !session.leases.is_empty() {
            PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
            session.had_viewer = true;
            return false;
        }
    }
    PENDING_IDLE_LOCK.swap(false, Ordering::SeqCst)
}

fn try_take_pending_idle_lock_when_no_viewer_starting() -> Option<bool> {
    let _gate = VIEWER_START_GATE.lock().unwrap_or_else(|e| e.into_inner());
    if *viewer_starts_tx().borrow() > 0 {
        return None;
    }
    Some(take_pending_idle_lock())
}

/// Upper bound on how long the watcher waits for in-flight viewer starts before enforcing a
/// pending idle lock, so overlapping retries cannot hold the lock off indefinitely.
pub(crate) const PENDING_IDLE_LOCK_WAIT_CAP: Duration = Duration::from_secs(20);

/// Waits for any in-flight [`start_viewer`] call to finish (either admitting the
/// returning viewer and cancelling `PENDING_IDLE_LOCK`, or failing) before
/// consuming `PENDING_IDLE_LOCK`, waiting at most ~20 s so overlapping retries cannot stall the
/// lock indefinitely. Called only by `watch.rs`.
pub(crate) async fn wait_for_viewer_starts_and_take_pending_idle_lock() -> bool {
    const MAX_WAIT: Duration = Duration::from_secs(20);
    let wait_started = Instant::now();
    loop {
        if !PENDING_IDLE_LOCK.load(Ordering::SeqCst) {
            return false;
        }
        let mut rx = viewer_starts_tx().subscribe();
        if let Some(due) = try_take_pending_idle_lock_when_no_viewer_starting() {
            return due;
        }
        if Instant::now().saturating_duration_since(wait_started) >= MAX_WAIT {
            return take_pending_idle_lock();
        }
        if rx
            .wait_for(|&count| {
                count == 0 || Instant::now().saturating_duration_since(wait_started) >= MAX_WAIT
            })
            .await
            .is_err()
        {
            return false;
        }
    }
}

/// Real-timer bounded wrapper around [`wait_for_viewer_starts_and_take_pending_idle_lock`] so
/// `watch.rs` enforces the lock after `max_wait` (20 s in production) even if no start finishes
/// or transitions while overlapping retries keep `VIEWER_STARTS_IN_FLIGHT > 0`.
pub(crate) async fn wait_capped_for_viewer_starts_and_take_pending_idle_lock(
    max_wait: Duration,
) -> bool {
    match tokio::time::timeout(
        max_wait,
        wait_for_viewer_starts_and_take_pending_idle_lock(),
    )
    .await
    {
        Ok(due) => due,
        Err(_) => take_pending_idle_lock(),
    }
}
