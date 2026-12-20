//! Tells clients when this computer's Remote screen state moves without a screen call doing it:
//! a setting changed (Settings, `ghostex settings`, sync), the helper ended on its own, or the
//! screen locked or unlocked while it is shared.
//!
//! CDXC:RemoteScreen 2026-12-06 WHY: the desktop draws its shared-screen bar, the ask-once prompt
//! and every Open screen entry from `remoteScreenStateChanged` (the user's picks Q664 to Q667), so
//! the frame must follow the switch and the helper, not only the start and stop calls. Turning
//! Remote screen off while the screen is shared stops sharing at once.

use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

use crate::server::AppState;

/// How often a shared screen's helper and lock state are checked; nothing runs while not shared.
const SHARED_CHECK: Duration = Duration::from_secs(3);

/// What the clients were last told, so a frame goes out only when something they draw moved.
pub(super) static LAST_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static LAST_LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The ticket of the session whose viewer had its sound on at the last check.
static LAST_LISTENING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// The five switches and the quality at the last settings read (`None` before the first one).
static LAST_SWITCHES: std::sync::Mutex<Option<([bool; 5], super::gate::Quality)>> =
    std::sync::Mutex::new(None);
/// The server, for the permission check that runs off the async threads when the switch turns on.
static STATE: std::sync::OnceLock<Arc<AppState>> = std::sync::OnceLock::new();

/// Whether a viewer of the session with this ticket has its sound on, as of the last check.
pub(super) fn listening(ticket: &str) -> bool {
    LAST_LISTENING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_deref()
        == Some(ticket)
}

/// The settings file changed (shared_settings_watch.rs): stop sharing when the switch went off,
/// and tell the clients either way (the frame carries the switches they draw).
pub(crate) fn note_settings_changed(state: &AppState) {
    let paths = &state.paths;
    let (enabled, moved, turned_on) = {
        // Read under the lock, so a slower caller cannot put older switches back.
        let mut last = LAST_SWITCHES.lock().unwrap_or_else(|e| e.into_inner());
        let enabled = super::gate::remote_screen_enabled(paths);
        let switches = [
            enabled,
            super::gate::remote_screen_ask_once(paths),
            super::gate::remote_screen_file_transfer_enabled(paths),
            super::gate::remote_screen_agent_access_enabled(paths),
            super::gate::remote_screen_sound_enabled(paths),
        ];
        let read = (switches, super::gate::remote_screen_quality(paths));
        let moved = last.is_some_and(|last| last != read);
        let turned_on = enabled && last.is_some_and(|(last, _)| !last[0]);
        *last = Some(read);
        (enabled, moved, turned_on)
    };
    if turned_on {
        // A Mac that has not allowed GhostexScreen yet asks now, not when a viewer connects
        // (CDXC:RemoteScreen 2026-12-17 in permissions.rs).
        if let Some(state) = STATE.get().cloned() {
            tokio::task::spawn_blocking(move || super::permissions::note_turned_on(&state));
        }
    }
    if moved {
        super::helper::sync_sound(paths);
        super::helper::sync_quality(paths);
    }
    let cancelled = !enabled && super::approvals::cancel_pending();
    if !enabled && super::helper::stop() {
        LAST_RUNNING.store(false, Ordering::Relaxed);
    }
    if moved || cancelled {
        super::endpoint::broadcast_state_changed(state);
    }
}

pub(crate) fn start_remote_screen_watch(state: Arc<AppState>) {
    let _ = STATE.set(state.clone());
    super::helper::use_logs_dir(&state.paths);
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        // The switches as gxserver starts, so the first settings change compares against them.
        note_settings_changed(&state);
        let mut check = crate::ticks::steady_interval(SHARED_CHECK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = check.tick() => {}
            }
            let session = super::helper::current();
            let running = session.is_some();
            let was_running = LAST_RUNNING.swap(running, Ordering::Relaxed);
            let locked = if running {
                tokio::task::spawn_blocking(super::lock::is_screen_locked)
                    .await
                    .unwrap_or(false)
            } else {
                false
            };
            let was_locked = LAST_LOCKED.swap(locked, Ordering::Relaxed);
            let mut changed = false;
            let mut guide = false;
            if cfg!(target_os = "macos") {
                if let Some(session) = &session {
                    if let Ok(Some(now)) =
                        tokio::task::spawn_blocking(super::permissions::check_now).await
                    {
                        (changed, guide) =
                            super::helper::refresh(&state.paths, &session.ticket, now).await;
                    }
                }
            }
            let listening = match session {
                // No answer: what this session last said still stands.
                Some(session) => super::helper::viewer_listening()
                    .await
                    .unwrap_or_else(|| listening(&session.ticket))
                    .then_some(session.ticket),
                None => None,
            };
            let was_listening = std::mem::replace(
                &mut *LAST_LISTENING.lock().unwrap_or_else(|e| e.into_inner()),
                listening.clone(),
            );
            if running != was_running
                || locked != was_locked
                || listening != was_listening
                || changed
            {
                super::endpoint::broadcast_screen(&state, guide);
            }
        }
    });
}
