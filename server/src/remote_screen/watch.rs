//! Tells clients when this computer's Remote screen state moves without a screen call doing it:
//! a setting changed (Settings, `ghostex settings`, sync), the helper ended on its own, an idle
//! viewer lease timed out, or the screen locked or unlocked while it is shared.
//!
//! CDXC:RemoteScreen 2026-12-06 WHY: the desktop draws its shared-screen bar, the ask-once prompt
//! and every Open screen entry from `remoteScreenStateChanged` (the user's picks Q664 to Q667), so
//! the frame must follow the switch and the helper, not only the start and stop calls. Turning
//! Remote screen off while the screen is shared stops sharing at once.

use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};
use std::time::Duration;

use ghostex_gx_protocol::remote_screen::RemoteScreenStopReason;
use serde_json::Value;

use crate::server::AppState;

/// How often a shared screen's helper, idle leases and lock state are checked; while nothing is
/// shared a tick only looks at a flag and the switch.
const SHARED_CHECK: Duration = Duration::from_secs(3);

/// Idle lock-check cadence on Linux, where [`super::lock::is_screen_locked`] runs `loginctl`
/// instead of reading an in-process OS handle. Active sharing sessions still check every
/// [`SHARED_CHECK`] so viewers see lock transitions promptly.
const LINUX_IDLE_LOCK_CHECK: Duration = Duration::from_secs(30);

/// Slow cadence for background waiting-window pruning while Remote screen is on and at least one
/// client is connected (taps and snapshots verify immediately on demand).
const WAITING_WINDOW_CHECK: Duration = Duration::from_secs(30);

const fn idle_lock_probe_interval(is_linux: bool) -> Duration {
    if is_linux {
        LINUX_IDLE_LOCK_CHECK
    } else {
        SHARED_CHECK
    }
}

/// Bitmask of the activity fields published in `remoteScreenStateChanged` (`running`,
/// `agentActive`, `agentControlling`) so `watch.rs` and `broadcast_screen` agree on what clients
/// were last told and never re-broadcast every 3 s while an agent uses the screen.
const ACTIVITY_RUNNING: u8 = 1 << 0;
const ACTIVITY_AGENT_ACTIVE: u8 = 1 << 1;
const ACTIVITY_AGENT_CONTROLLING: u8 = 1 << 2;

const LOCK_STATE_UNKNOWN: u8 = 0;
const LOCK_STATE_UNLOCKED: u8 = 1;
const LOCK_STATE_LOCKED: u8 = 2;

static LAST_ACTIVITY: AtomicU8 = AtomicU8::new(0);
static LAST_LOCKED: AtomicU8 = AtomicU8::new(LOCK_STATE_UNKNOWN);
/// The session id whose viewer had its sound on at the last check.
static LAST_LISTENING: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);
/// The session id whose viewer had its microphone active at the last check.
static LAST_MIC_ACTIVE: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);
/// The eight switches, sharing epoch, quality and notification target mode.
static LAST_SWITCHES: std::sync::Mutex<
    Option<(
        [bool; 9],
        u64,
        super::gate::Quality,
        super::windows::NotificationTargetMode,
    )>,
> = std::sync::Mutex::new(None);
/// The server, for the permission check that runs off the async threads when the switch turns on.
static STATE: std::sync::OnceLock<Arc<AppState>> = std::sync::OnceLock::new();

pub(super) fn activity_bits(running: bool, agent_active: bool, agent_controlling: bool) -> u8 {
    (u8::from(running) * ACTIVITY_RUNNING)
        | (u8::from(agent_active) * ACTIVITY_AGENT_ACTIVE)
        | (u8::from(agent_controlling) * ACTIVITY_AGENT_CONTROLLING)
}

fn activity_bits_for_session(session: Option<&super::helper::ScreenSessionInfo>) -> u8 {
    let Some(info) = session else {
        return 0;
    };
    activity_bits(
        !info.viewers.is_empty(),
        info.agent_active,
        info.agent_controlling,
    )
}

pub(super) fn note_broadcast_activity(payload: &Value) {
    let running = payload.get("running").and_then(Value::as_bool) == Some(true);
    let agent_active = payload.get("agentActive").and_then(Value::as_bool) == Some(true);
    let agent_controlling = payload.get("agentControlling").and_then(Value::as_bool) == Some(true);
    LAST_ACTIVITY.store(
        activity_bits(running, agent_active, agent_controlling),
        Ordering::Relaxed,
    );
    if let Some(locked) = payload.get("locked").and_then(Value::as_bool) {
        LAST_LOCKED.store(
            if locked {
                LOCK_STATE_LOCKED
            } else {
                LOCK_STATE_UNLOCKED
            },
            Ordering::Relaxed,
        );
    }
}

/// Whether the watcher should periodically re-probe macOS Core Audio while a newly installed
/// `GhostexMicrophone.driver` is on disk but not yet loaded. Gated on `remote_screen_enabled`
/// (like the other probes) so it never spawns `codesign` while Remote screen is off.
fn should_poll_mic_driver_reload(
    remote_screen_enabled: bool,
    has_active_session: bool,
    subscriber_count: usize,
    mic_enabled: bool,
    cached_driver: Option<&super::mic::MicDriverStatus>,
) -> bool {
    remote_screen_enabled
        && (has_active_session || subscriber_count > 0)
        && mic_enabled
        && cached_driver.is_some_and(|d| d.driver_installed && !d.driver_loaded)
}

/// Action for the lock-state watcher on a [`SHARED_CHECK`] tick:
/// - `Reset`: no lock probing is needed right now (Remote screen off or no subscribers and no
///   active session), so clear the cached baseline.
/// - `Skip`: idle probing is active, but the platform's idle probe interval has not elapsed yet
///   (Linux `loginctl` throttle); preserve the cached baseline until the next due tick.
/// - `Probe`: query OS lock state now (active session/transition, unseeded baseline, or due idle
///   interval).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LockProbeAction {
    Reset,
    Skip,
    Probe,
}

fn lock_probe_action(
    has_session: bool,
    stopped_or_ended: bool,
    auto_locked: bool,
    remote_screen_enabled: bool,
    subscriber_count: usize,
    elapsed_since_last_probe: Option<Duration>,
    idle_interval: Duration,
) -> LockProbeAction {
    let active = has_session || stopped_or_ended || auto_locked;
    if !active && !(remote_screen_enabled && subscriber_count > 0) {
        return LockProbeAction::Reset;
    }
    if active || idle_interval <= SHARED_CHECK {
        return LockProbeAction::Probe;
    }
    match elapsed_since_last_probe {
        None => LockProbeAction::Probe,
        Some(elapsed) if elapsed >= idle_interval => LockProbeAction::Probe,
        Some(_) => LockProbeAction::Skip,
    }
}

/// Action for background waiting-window pruning on a [`SHARED_CHECK`] tick:
/// - `Reset`: no waiting-window to-dos, Remote screen is off, or nobody is watching/connected.
/// - `Skip`: waiting for [`WAITING_WINDOW_CHECK`] to elapse (targets were verified on add, and
///   any tap verifies immediately on demand).
/// - `Probe`: run a single slow window-list check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitingWindowProbeAction {
    Reset,
    Skip,
    Probe,
}

fn waiting_window_probe_action(
    has_waiting_windows: bool,
    remote_screen_enabled: bool,
    has_session: bool,
    subscriber_count: usize,
    elapsed_since_last_probe: Option<Duration>,
    interval: Duration,
) -> WaitingWindowProbeAction {
    if !has_waiting_windows || !remote_screen_enabled || (!has_session && subscriber_count == 0) {
        return WaitingWindowProbeAction::Reset;
    }
    match elapsed_since_last_probe {
        None => WaitingWindowProbeAction::Skip,
        Some(elapsed) if elapsed >= interval => WaitingWindowProbeAction::Probe,
        Some(_) => WaitingWindowProbeAction::Skip,
    }
}

/// True only when a previously observed lock state genuinely flipped (`unlocked <-> locked`).
/// The first observation from `LOCK_STATE_UNKNOWN` seeds the baseline without spuriously firing.
fn lock_state_transitioned(previous: u8, current_locked: bool) -> bool {
    let next = if current_locked {
        LOCK_STATE_LOCKED
    } else {
        LOCK_STATE_UNLOCKED
    };
    previous != LOCK_STATE_UNKNOWN && previous != next
}

/// Whether this computer is locked, as of the last check; asked now when nobody has checked yet
/// (Remote screen off, or no client connected).
pub(super) fn locked() -> bool {
    #[cfg(test)]
    return super::lock::is_screen_locked();
    #[cfg(not(test))]
    match LAST_LOCKED.load(Ordering::Relaxed) {
        LOCK_STATE_LOCKED => true,
        LOCK_STATE_UNLOCKED => false,
        _ => super::lock::is_screen_locked(),
    }
}

/// Ghostex has just locked this computer: what it says next must not wait for the next check.
pub(super) fn note_locked() {
    LAST_LOCKED.store(LOCK_STATE_LOCKED, Ordering::Relaxed);
}

/// Whether a viewer of `session_id` has its sound on, as of the last check.
pub(super) fn listening(session_id: u64) -> bool {
    *LAST_LISTENING.lock().unwrap_or_else(|e| e.into_inner()) == Some(session_id)
}

/// Whether a viewer of `session_id` has its microphone active, as of the last check.
pub(super) fn mic_active(session_id: u64) -> bool {
    *LAST_MIC_ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) == Some(session_id)
}

/// The settings file changed (shared_settings_watch.rs): stop sharing when the switch went off,
/// sync live helper & proxy policies, and tell the clients either way (the frame carries the
/// switches they draw).
pub(crate) fn note_settings_changed(state: &AppState) {
    let paths = &state.paths;
    // Notes the first choice for good.
    super::gate::remote_screen_never_chosen(paths);
    let (enabled, moved, turned_on, by_default, cancelled) = {
        // Read under the lock, so a slower caller cannot put older switches back.
        let mut last = LAST_SWITCHES.lock().unwrap_or_else(|e| e.into_inner());
        let Ok((enabled, sharing_epoch, cancelled)) = super::approvals::sync_sharing_checked(paths)
        else {
            drop(last);
            // Transient refused read of settings or `.offs`: preserve live sessions within the
            // shared unreadable grace, but cut immediately if the grace window has already elapsed.
            if super::helper::prune_stale_epoch() {
                LAST_ACTIVITY.store(0, Ordering::Relaxed);
                super::endpoint::broadcast_state_changed(state);
            }
            return;
        };
        let switches = [
            enabled,
            super::gate::remote_screen_ask_once(paths),
            super::gate::remote_screen_file_transfer_enabled(paths),
            super::gate::remote_screen_agent_access_enabled(paths),
            super::gate::remote_screen_sound_enabled(paths),
            super::gate::remote_screen_clipboard_enabled(paths),
            super::gate::remote_screen_shares_clipboard(paths),
            super::mic::mic_enabled(paths),
            super::gate::remote_screen_lock_on_end_enabled(paths),
        ];
        let read = (
            switches,
            sharing_epoch,
            super::gate::remote_screen_quality(paths),
            super::windows::remote_screen_notification_target(paths),
        );
        let moved = last.as_ref().is_some_and(|last| last != &read);
        let turned_on = enabled && last.as_ref().is_some_and(|(last, ..)| !last[0]);
        *last = Some(read);
        // Taken under the lock too: `switch::set` clears it once its own call here is through.
        let by_default = turned_on && super::switch::take_by_default();
        (enabled, moved, turned_on, by_default, cancelled)
    };
    if enabled {
        super::helper::want_helper();
    }
    if turned_on {
        // A Mac that has not allowed GhostexScreen yet asks now, not when a viewer connects
        // (CDXC:RemoteScreen 2026-12-17 in permissions.rs).
        if let Some(state) = STATE.get().cloned() {
            tokio::task::spawn_blocking(move || {
                super::permissions::note_turned_on(&state, !by_default)
            });
        }
    }
    // Cut any open viewer from a prior sharing epoch immediately (even after a quick off/on
    // where `enabled` is already true again), rather than waiting up to 3 s for the watch loop.
    let pruned = super::helper::prune_stale_epoch();
    let stopped =
        pruned || (!enabled && super::helper::stop_all(RemoteScreenStopReason::SharingDisabled).0);
    if moved {
        // Update proxy LeaseSignals BEFORE writing `mic on` / `sound on` to helper stdin so
        // immediate `micOffer` / `audio` frames from voxl are never dropped by stale signals
        // before stdin toggles emit frames to proxy_ws.
        super::helper::sync_policies(paths);
        super::helper::sync_sound(paths);
        super::helper::sync_quality(paths);
        super::helper::sync_mic(paths);
    }
    if stopped {
        LAST_ACTIVITY.store(0, Ordering::Relaxed);
    }
    if moved || cancelled || stopped {
        super::endpoint::broadcast_state_changed(state);
    }
}

/// The screen helper's download moved (first_use.rs): clients that show it hear about it, at most
/// twice a second while it only counts up.
pub(crate) fn helper_download_changed() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let Some(state) = STATE.get() else {
        return;
    };
    let counting = super::helper::helper_download()
        .is_some_and(|download| download.phase == "downloading" && download.percent != Some(0));
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if counting && last.is_some_and(|at| at.elapsed() < Duration::from_millis(500)) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    super::endpoint::broadcast_state_changed(state);
}

/// Whether the watcher tick should trigger "Lock this computer when sharing ends": true when a
/// pending idle lock was latched by [`helper::reap_idle_leases`] (consumed exclusively by
/// `watch.rs`) and `remoteScreenLockOnEnd` is on.
fn should_auto_lock_after_reap(lock_due: bool, lock_on_end_enabled: bool) -> bool {
    lock_on_end_enabled && lock_due
}

/// Input this soon after a viewer went silent may still be its own.
const VIEWER_INPUT_TAIL_MS: u64 = 5_000;

pub(crate) fn start_remote_screen_watch(state: Arc<AppState>) {
    let _ = STATE.set(state.clone());
    crate::session_needs_you::window::register_live_state(state.clone());
    super::helper::use_logs_dir(&state.paths);
    // Starts the default-input route's driver: no viewer holds the input yet, so its first look
    // gives back an input a crash or a hard stop left switched.
    super::mic::input_route::init(&state.paths.app_state_dir);
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        // The switches as gxserver starts, so the first settings change compares against them.
        note_settings_changed(&state);
        {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || {
                super::endpoint::refresh_mic_driver_cache(&paths);
            });
        }
        let mut check = crate::ticks::steady_interval(SHARED_CHECK);
        let idle_lock_interval = idle_lock_probe_interval(cfg!(target_os = "linux"));
        let mut last_lock_probe: Option<std::time::Instant> = None;
        let mut last_waiting_window_probe: Option<std::time::Instant> = None;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = check.tick() => {}
            }
            let idle_timeout = super::gate::remote_screen_idle_timeout(&state.paths);
            let reap = super::helper::reap_idle_leases(idle_timeout);
            let lock_due = tokio::select! {
                _ = shutdown.recv() => break,
                due = super::helper::wait_capped_for_viewer_starts_and_take_pending_idle_lock(
                    super::helper::PENDING_IDLE_LOCK_WAIT_CAP,
                ) => due,
            };
            let mut auto_locked = false;
            let lock_due = lock_due
                && should_auto_lock_after_reap(
                    lock_due,
                    super::gate::remote_screen_lock_on_end_enabled(&state.paths),
                );
            // Somebody sat down here after the viewer's link dropped: never lock them out.
            if lock_due
                && crate::free_computers::person_input_after(
                    super::helper::viewer_last_seen_ms() + VIEWER_INPUT_TAIL_MS,
                )
            {
                super::helper::trail("not locked: somebody uses this computer");
            } else if lock_due {
                // Stop any remaining background agent helper before locking so the screen locks
                // right when the phone's session ends instead of waiting on the agent.
                super::helper::stop_all(RemoteScreenStopReason::IdleTimeout);
                let lock_result = tokio::task::spawn_blocking(super::lock::lock_screen_and_verify)
                    .await
                    .unwrap_or_else(|e| super::lock::LockResult {
                        status: ghostex_gx_protocol::remote_screen::RemoteScreenLockStatus::Failed,
                        locked: false,
                        error: Some(e.to_string()),
                    });
                auto_locked = lock_result.locked;
                super::endpoint::audit_lock_outcome("idle timeout", &lock_result);
            }
            let session = super::helper::current();
            let activity = activity_bits_for_session(session.as_ref());
            let was_activity = LAST_ACTIVITY.swap(activity, Ordering::Relaxed);
            let tick_now = std::time::Instant::now();
            let elapsed_since_last_probe =
                last_lock_probe.map(|prev| tick_now.saturating_duration_since(prev));
            let screen_enabled = super::gate::remote_screen_enabled(&state.paths);
            let lock_changed = match lock_probe_action(
                session.is_some(),
                reap.stopped_session || reap.viewers_ended,
                auto_locked,
                screen_enabled,
                state.event_hub.client_socket_count(),
                elapsed_since_last_probe,
                idle_lock_interval,
            ) {
                LockProbeAction::Probe => {
                    last_lock_probe = Some(tick_now);
                    let locked = tokio::task::spawn_blocking(super::lock::is_screen_locked)
                        .await
                        .unwrap_or(false);
                    let next_state = if locked {
                        LOCK_STATE_LOCKED
                    } else {
                        LOCK_STATE_UNLOCKED
                    };
                    let prev_state = LAST_LOCKED.swap(next_state, Ordering::Relaxed);
                    lock_state_transitioned(prev_state, locked)
                }
                LockProbeAction::Skip => false,
                LockProbeAction::Reset => {
                    last_lock_probe = None;
                    LAST_LOCKED.store(LOCK_STATE_UNKNOWN, Ordering::Relaxed);
                    false
                }
            };
            let mut changed = false;
            let mut guide = false;
            if cfg!(target_os = "macos") {
                if let Some(session) = &session {
                    if let Ok(Some(now)) =
                        tokio::task::spawn_blocking(super::permissions::check_now).await
                    {
                        (changed, guide) =
                            super::helper::refresh(&state.paths, session.session_id, now).await;
                    }
                }
                // When the driver is installed on disk but Core Audio has not loaded it yet, check
                // periodically (bounded by MIC_DRIVER_CACHE_FOR = 10 s) so Settings and the phone's
                // Voice page flip to Ready by themselves once Core Audio finishes reloading.
                let cached_driver = super::endpoint::cached_mic_driver();
                if should_poll_mic_driver_reload(
                    screen_enabled,
                    session.is_some(),
                    state.event_hub.client_socket_count(),
                    super::mic::mic_enabled(&state.paths),
                    cached_driver.as_ref(),
                ) {
                    let paths = state.paths.clone();
                    if tokio::task::spawn_blocking(move || {
                        super::endpoint::refresh_mic_driver_cache(&paths).1
                    })
                    .await
                    .unwrap_or(false)
                    {
                        changed = true;
                    }
                }
            }
            let (listening, mic_active) = match &session {
                Some(session) => match super::helper::live_stats().await {
                    Some(stats) => (
                        stats.listening.then_some(session.session_id),
                        stats.mic_active.then_some(session.session_id),
                    ),
                    // No answer: what this session last said still stands.
                    None => (
                        listening(session.session_id).then_some(session.session_id),
                        mic_active(session.session_id).then_some(session.session_id),
                    ),
                },
                None => (None, None),
            };
            let was_listening = std::mem::replace(
                &mut *LAST_LISTENING.lock().unwrap_or_else(|e| e.into_inner()),
                listening,
            );
            let was_mic_active = std::mem::replace(
                &mut *LAST_MIC_ACTIVE.lock().unwrap_or_else(|e| e.into_inner()),
                mic_active,
            );
            if activity != was_activity
                || lock_changed
                || listening != was_listening
                || mic_active != was_mic_active
                || changed
                || reap.expired_leases > 0
                || reap.stopped_session
                || reap.viewers_ended
                || auto_locked
            {
                super::endpoint::broadcast_screen(&state, guide);
            }
            // Drop any waiting-window notification target whose window has closed or become
            // protected: never run while Remote screen is off or nobody is connected, and at most
            // once per `WAITING_WINDOW_CHECK` (taps always verify live immediately).
            let waiting_windows = crate::notification_feed::screen_target::active_window_targets();
            let waiting_elapsed =
                last_waiting_window_probe.map(|prev| tick_now.saturating_duration_since(prev));
            match waiting_window_probe_action(
                !waiting_windows.is_empty(),
                screen_enabled,
                session.is_some(),
                state.event_hub.client_socket_count(),
                waiting_elapsed,
                WAITING_WINDOW_CHECK,
            ) {
                WaitingWindowProbeAction::Reset => {
                    last_waiting_window_probe = None;
                }
                WaitingWindowProbeAction::Skip => {
                    if last_waiting_window_probe.is_none() {
                        last_waiting_window_probe = Some(tick_now);
                    }
                }
                WaitingWindowProbeAction::Probe => {
                    last_waiting_window_probe = Some(tick_now);
                    if let Ok(list) = super::windows::list_windows(&state.paths).await {
                        let mut dropped_any = false;
                        for (session_id, wid, pid, bundle_id) in waiting_windows {
                            let outcome = super::windows::verify_window_in_list(
                                &list.windows,
                                wid,
                                pid,
                                bundle_id.as_deref(),
                            );
                            if !matches!(outcome, super::windows::WindowVerifyOutcome::Live(_)) {
                                let affected =
                                    crate::notification_feed::screen_target::drop_window_target(
                                        wid,
                                    );
                                if !affected.is_empty() {
                                    dropped_any = true;
                                }
                                let state_clone = state.clone();
                                let sid = session_id.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    crate::session_needs_you::clear_closed_window_target(
                                        &state_clone,
                                        &sid,
                                        wid,
                                    );
                                })
                                .await;
                            }
                        }
                        if dropped_any {
                            crate::notification_feed::broadcast_notification_feed_changed(&state);
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn auto_lock_only_fires_when_lock_due_and_setting_enabled() {
        assert!(should_auto_lock_after_reap(true, true));
        assert!(!should_auto_lock_after_reap(true, false));
        assert!(!should_auto_lock_after_reap(false, true));
        assert!(!should_auto_lock_after_reap(false, false));
    }

    #[test]
    fn idle_lock_probe_runs_only_when_enabled_with_subscribers_and_detects_flips() {
        let fast = idle_lock_probe_interval(false);
        assert_eq!(
            lock_probe_action(false, false, false, false, 0, None, fast),
            LockProbeAction::Reset
        );
        assert_eq!(
            lock_probe_action(false, false, false, false, 2, None, fast),
            LockProbeAction::Reset
        );
        assert_eq!(
            lock_probe_action(false, false, false, true, 0, None, fast),
            LockProbeAction::Reset
        );
        assert_eq!(
            lock_probe_action(
                false,
                false,
                false,
                true,
                1,
                Some(Duration::from_millis(2_990)),
                fast,
            ),
            LockProbeAction::Probe
        );
        assert_eq!(
            lock_probe_action(true, false, false, false, 0, None, fast),
            LockProbeAction::Probe
        );
        assert_eq!(
            lock_probe_action(false, true, false, false, 0, None, fast),
            LockProbeAction::Probe
        );
        assert_eq!(
            lock_probe_action(false, false, true, false, 0, None, fast),
            LockProbeAction::Probe
        );

        assert!(!lock_state_transitioned(LOCK_STATE_UNKNOWN, false));
        assert!(!lock_state_transitioned(LOCK_STATE_UNKNOWN, true));
        assert!(!lock_state_transitioned(LOCK_STATE_UNLOCKED, false));
        assert!(lock_state_transitioned(LOCK_STATE_UNLOCKED, true));
        assert!(!lock_state_transitioned(LOCK_STATE_LOCKED, true));
        assert!(lock_state_transitioned(LOCK_STATE_LOCKED, false));
    }

    #[test]
    fn linux_idle_lock_check_does_not_probe_every_3_seconds() {
        let linux_idle = idle_lock_probe_interval(true);
        assert_eq!(linux_idle, Duration::from_secs(30));

        let mut last_probe_at: Option<Duration> = None;
        let mut probes_in_60s = 0usize;
        let mut skips_in_60s = 0usize;
        for tick in 0..=20u64 {
            let now = Duration::from_secs(tick * 3);
            let elapsed = last_probe_at.map(|prev| now.saturating_sub(prev));
            match lock_probe_action(false, false, false, true, 1, elapsed, linux_idle) {
                LockProbeAction::Probe => {
                    probes_in_60s += 1;
                    last_probe_at = Some(now);
                }
                LockProbeAction::Skip => skips_in_60s += 1,
                LockProbeAction::Reset => panic!("must not reset baseline during idle Linux wait"),
            }
        }
        assert_eq!(
            probes_in_60s, 3,
            "Linux idle lock check must probe at 0 s, 30 s, and 60 s instead of every 3 s"
        );
        assert_eq!(skips_in_60s, 18);

        // Active sessions on Linux still probe immediately on every 3 s tick.
        assert_eq!(
            lock_probe_action(
                true,
                false,
                false,
                true,
                1,
                Some(Duration::from_secs(3)),
                linux_idle,
            ),
            LockProbeAction::Probe
        );
        // Turning Remote screen off or losing all subscribers resets the baseline.
        assert_eq!(
            lock_probe_action(
                false,
                false,
                false,
                false,
                1,
                Some(Duration::from_secs(3)),
                linux_idle,
            ),
            LockProbeAction::Reset
        );
        assert_eq!(
            lock_probe_action(
                false,
                false,
                false,
                true,
                0,
                Some(Duration::from_secs(3)),
                linux_idle,
            ),
            LockProbeAction::Reset
        );
    }

    #[test]
    fn agent_only_session_does_not_rebroadcast_unchanged_state_every_tick() {
        let payload = json!({
            "running": false,
            "agentActive": true,
            "agentControlling": false
        });
        note_broadcast_activity(&payload);

        let agent_ro = super::super::helper::ScreenSessionInfo {
            session_id: 1,
            started_at_ms: 1000,
            scope: None,
            window_id: None,
            window_scope_locked: false,
            viewer_device_id: None,
            viewer_name: None,
            viewers: Vec::new(),
            agent_active: true,
            agent_controlling: false,
            problems: Vec::new(),
        };

        // Repeated 3 s ticks with unchanged agent-only state must match LAST_ACTIVITY (0 spam).
        for _ in 0..10 {
            let activity = activity_bits_for_session(Some(&agent_ro));
            let prev = LAST_ACTIVITY.swap(activity, Ordering::Relaxed);
            assert_eq!(
                activity, prev,
                "unchanged agent-only state must not flip LAST_ACTIVITY on every 3 s tick"
            );
        }

        // Upgrading agent to writable MUST flip LAST_ACTIVITY once, then stay quiet again.
        let mut agent_rw = agent_ro.clone();
        agent_rw.agent_controlling = true;
        let upgraded = activity_bits_for_session(Some(&agent_rw));
        let prev = LAST_ACTIVITY.swap(upgraded, Ordering::Relaxed);
        assert_ne!(upgraded, prev);
        note_broadcast_activity(&json!({
            "running": false,
            "agentActive": true,
            "agentControlling": true
        }));
        assert_eq!(
            activity_bits_for_session(Some(&agent_rw)),
            LAST_ACTIVITY.load(Ordering::Relaxed)
        );

        // Agent stops -> flips once to 0.
        let stopped = activity_bits_for_session(None);
        let prev = LAST_ACTIVITY.swap(stopped, Ordering::Relaxed);
        assert_ne!(stopped, prev);
        assert_eq!(stopped, 0);
    }

    #[cfg(unix)]
    #[test]
    fn quick_off_on_prunes_open_viewer_immediately_and_unreadable_read_preserves_session() {
        use std::os::unix::fs::PermissionsExt as _;

        // Run in an isolated child process so `RUNNING` and `LAST_SWITCHES` never race parallel tests.
        if std::env::var_os("GX_TEST_WATCH_QUICK_OFF_ON_CHILD").is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GX_TEST_WATCH_QUICK_OFF_ON_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::watch::tests::quick_off_on_prunes_open_viewer_immediately_and_unreadable_read_preserves_session")
                .arg("--nocapture")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "child test failed:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }

        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::create_dir_all(&paths.app_state_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#)
            .unwrap();
        let state = crate::server::tests::helpers::test_app_state(paths.clone());

        // Seed LAST_SWITCHES with sharing ON at epoch 0, then install a live viewer lease.
        note_settings_changed(&state);
        let _lease_guard = super::super::helper::install_test_device_lease(&paths, "phone-open");
        assert!(super::super::helper::current().is_some());

        // 1. Transient unreadable settings file -> note_settings_changed keeps live viewer intact.
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        note_settings_changed(&state);
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            super::super::helper::current().is_some(),
            "refused read must not drop live viewer session"
        );

        // 2. Quick off/on (epoch 0 -> 1, final JSON still enabled: true) -> note_settings_changed
        // cuts the open viewer IMMEDIATELY instead of waiting up to 3 s.
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
            .unwrap();
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#)
            .unwrap();
        let mut events = state.event_hub.subscribe();
        note_settings_changed(&state);
        assert!(
            super::super::helper::current().is_none(),
            "quick off/on must prune stale-epoch viewer immediately on note_settings_changed"
        );
        let frame = events
            .try_recv()
            .expect("must broadcast remoteScreenStateChanged on quick off/on");
        assert_eq!(frame["type"], "remoteScreenStateChanged");
        assert_eq!(frame["running"], false);
        assert_eq!(frame["sharingEpoch"], 1);
    }

    #[test]
    fn waiting_window_probe_stays_off_when_remote_screen_off_and_polls_slowly_when_on() {
        // Remote screen OFF -> Reset (never spawns helper, even with subscribers).
        assert_eq!(
            waiting_window_probe_action(true, false, false, 2, None, WAITING_WINDOW_CHECK),
            WaitingWindowProbeAction::Reset
        );
        // Remote screen ON, 0 subscribers and no active session -> Reset.
        assert_eq!(
            waiting_window_probe_action(true, true, false, 0, None, WAITING_WINDOW_CHECK),
            WaitingWindowProbeAction::Reset
        );
        // No waiting windows -> Reset.
        assert_eq!(
            waiting_window_probe_action(false, true, true, 1, None, WAITING_WINDOW_CHECK),
            WaitingWindowProbeAction::Reset
        );

        // Remote screen ON + subscriber + active waiting window: 0 probes at t=0, 1 probe at 30 s, 2 at 60 s (never every 3 s).
        let mut clock: Option<Duration> = None;
        let mut probes = 0usize;
        for tick in 0..=20u64 {
            let now = Duration::from_secs(tick * 3);
            let elapsed = clock.map(|prev| now.saturating_sub(prev));
            match waiting_window_probe_action(true, true, false, 1, elapsed, WAITING_WINDOW_CHECK) {
                WaitingWindowProbeAction::Probe => {
                    probes += 1;
                    clock = Some(now);
                }
                WaitingWindowProbeAction::Skip => {
                    if clock.is_none() {
                        clock = Some(now);
                    }
                }
                WaitingWindowProbeAction::Reset => panic!("must not reset while active"),
            }
        }
        assert_eq!(probes, 2, "must probe at 30 s and 60 s only, not every 3 s");
    }

    #[test]
    fn mic_driver_reload_poll_stays_off_when_remote_screen_is_disabled() {
        let installed_not_loaded = super::super::mic::MicDriverStatus {
            driver_installed: true,
            driver_loaded: false,
            ..Default::default()
        };
        assert!(
            !should_poll_mic_driver_reload(false, false, 2, true, Some(&installed_not_loaded)),
            "watcher must not poll codesign/CoreAudio while Remote screen is off"
        );
        assert!(should_poll_mic_driver_reload(
            true,
            false,
            1,
            true,
            Some(&installed_not_loaded)
        ));
        let loaded = super::super::mic::MicDriverStatus {
            driver_installed: true,
            driver_loaded: true,
            ..Default::default()
        };
        assert!(!should_poll_mic_driver_reload(
            true,
            true,
            1,
            true,
            Some(&loaded)
        ));
    }
}
