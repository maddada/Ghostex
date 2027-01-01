//! This computer's answer when another device asks to update its Ghostex (`/api/appUpdate*` in gxserver, the `appUpdate` renderer command).
//!
//! The answer always goes through the updater this app already runs (Sparkle on macOS, Velopack on Windows; Linux only announces), so a remote install is the same download, signature check and restart as clicking Update and Restart here, minus the dialogs nobody is in front of. That restart quits the app, never gxserver or the zmx sessions (`flush_gpui_quit_persistence`), though in native Windows the updater itself ends them (updates/ends_sessions.rs); the relaunched app replaces gxserver with its own build through `/api/control/stop`, which leaves the sessions and their agents running.
//! SEE-ALSO: server/src/app_update/, apps/desktop/native/macos/GpuiSparkleUpdater.m (`GhostexGpuiSparkleInstallUnattended`), apps/desktop/src/app/os_integration/updater.rs.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ghostex_gx_core::AppUpdateOp;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;

static APP_STARTED_AT: OnceLock<Instant> = OnceLock::new();

/// Records when the app first opened a workspace window, so automatic updates on computers whose
/// OS input cannot be read know how long Ghostex has sat untouched.
pub(crate) fn note_app_started() {
    let _ = APP_STARTED_AT.get_or_init(Instant::now);
}

/// Another device asked for an install: the updater installs and restarts without its dialogs.
pub(crate) static REMOTE_INSTALL_REQUESTED: AtomicBool = AtomicBool::new(false);
/// An automatic install is downloading first and must hold before restarting so gxserver can
/// re-check that nobody came back during the download. Cleared if manual Update now is pressed.
pub(crate) static AUTO_INSTALL_HOLD: AtomicBool = AtomicBool::new(false);
/// Mirrors whether the lead window currently holds a downloaded Windows update matching the latest
/// version (`windows_ready_update.is_some()`), so `phase: "ready"` and `autoHold` stay accurate
/// even when a newer version replaces a held one or a non-lead window answers `appUpdate`.
#[cfg(target_os = "windows")]
static WINDOWS_READY_PRESENT: AtomicBool = AtomicBool::new(false);

/// How long a requested check reads as `checking` unless its answer arrives sooner.
const CHECK_PHASE_LIMIT: Duration = Duration::from_secs(20);
/// How long a remote install's failure is reported before the row goes back to the updater's own state.
const ERROR_SHOWN_FOR: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
struct RemoteControlTrack {
    checking_since: Option<Instant>,
    /// The last remote install's failure and when it happened.
    error: Option<(String, Instant)>,
    /// The remote install's download finished (extracting and installing come next).
    downloaded: bool,
    /// The updater passed the download and is installing.
    installing: bool,
    /// An automatic update finished downloading and is held ready for gxserver's fresh away check
    /// (or an immediate manual Update now).
    ready_waiting: bool,
}

static TRACK: Mutex<RemoteControlTrack> = Mutex::new(RemoteControlTrack {
    checking_since: None,
    error: None,
    downloaded: false,
    installing: false,
    ready_waiting: false,
});

/// The version Sparkle's last probe found, kept beside the app's `update_available` flag.
#[cfg(target_os = "macos")]
pub(crate) static SPARKLE_AVAILABLE_VERSION: Mutex<Option<String>> = Mutex::new(None);

fn with_track<T>(f: impl FnOnce(&mut RemoteControlTrack) -> T) -> T {
    let mut track = TRACK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut track)
}

/// The updater answered a check (an update or none), so a requested check is over.
pub(crate) fn note_update_check_finished() {
    with_track(|track| track.checking_since = None);
    crate::app::updates::note_own_update_step_ended();
}

/// A remote install ended without restarting: say why to whoever asks next.
/// Ignores background check errors while an automatic update is held at ready (`ready_waiting`).
pub(crate) fn note_remote_install_failed(message: impl Into<String>) {
    if !REMOTE_INSTALL_REQUESTED.swap(false, Ordering::AcqRel) {
        return;
    }
    AUTO_INSTALL_HOLD.store(false, Ordering::Release);
    let message = message.into();
    with_track(|track| {
        track.error = Some((message, Instant::now()));
        track.installing = false;
        track.downloaded = false;
        track.ready_waiting = false;
        track.checking_since = None;
    });
}

/// Sparkle's own unattended session failed (including while an automatic update was held ready).
#[cfg(target_os = "macos")]
pub(crate) fn note_sparkle_unattended_failed(message: impl Into<String>) {
    AUTO_INSTALL_HOLD.store(false, Ordering::Release);
    let was_requested = REMOTE_INSTALL_REQUESTED.swap(false, Ordering::AcqRel);
    let was_ready = with_track(|track| track.ready_waiting);
    if !was_requested && !was_ready {
        return;
    }
    let message = message.into();
    with_track(|track| {
        track.error = Some((message, Instant::now()));
        track.installing = false;
        track.downloaded = false;
        track.ready_waiting = false;
        track.checking_since = None;
    });
}

/// The updater's download started or stopped; a remote install that saw it end is installing
/// unless it is holding at ready for an automatic update's fresh away check.
pub(crate) fn note_update_downloading(downloading: bool) {
    if !downloading {
        crate::app::updates::note_own_update_step_ended();
    }
    if !downloading
        && REMOTE_INSTALL_REQUESTED.load(Ordering::Acquire)
        && !AUTO_INSTALL_HOLD.load(Ordering::Acquire)
    {
        with_track(|track| track.downloaded = true);
    }
}

/// An automatic update finished downloading and is ready to install; hold the restart and wake
/// gxserver so it re-checks whether nobody is using this computer right now.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn note_auto_install_ready() {
    AUTO_INSTALL_HOLD.store(false, Ordering::Release);
    REMOTE_INSTALL_REQUESTED.store(false, Ordering::Release);
    with_track(|track| {
        track.error = None;
        track.installing = false;
        track.downloaded = false;
        track.ready_waiting = true;
        track.checking_since = None;
    });
    let _ = std::thread::Builder::new()
        .name("gx-app-update-ready".to_string())
        .spawn(|| {
            let _ = crate::app::helpers::gxserver_post_typed_operation(
                "/api/appUpdateReady",
                &json!({}),
                Duration::from_secs(5),
            );
        });
}

/// Records whether the lead window currently has a matching downloaded Windows update ready.
/// Clears any held-ready state whenever the ready update disappears (e.g. a newer release came out).
#[cfg(target_os = "windows")]
pub(crate) fn sync_windows_ready_update(present: bool) {
    WINDOWS_READY_PRESENT.store(present, Ordering::Release);
    if !present {
        with_track(|track| track.ready_waiting = false);
    }
}

/// Clears any held automatic update state when a manual restart or interactive Sparkle dialog
/// takes over directly in the app. Leaves `REMOTE_INSTALL_REQUESTED` intact so a Windows
/// `apply_after_exit` failure after `clear_auto_install_ready()` is still reported by
/// `note_remote_install_failed`.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn clear_auto_install_ready() {
    AUTO_INSTALL_HOLD.store(false, Ordering::Release);
    with_track(|track| track.ready_waiting = false);
}

/// Sparkle closed its session: an install that never reached Install and Relaunch stopped.
#[cfg(target_os = "macos")]
pub(crate) fn note_remote_install_ended() {
    let (installing, ready_waiting) = with_track(|track| (track.installing, track.ready_waiting));
    if installing {
        return;
    }
    if ready_waiting {
        with_track(|track| track.ready_waiting = false);
        return;
    }
    note_remote_install_failed("The update stopped before it installed.");
}

/// The remote install passed its download and is about to restart Ghostex.
pub(crate) fn note_remote_install_installing() {
    AUTO_INSTALL_HOLD.store(false, Ordering::Release);
    with_track(|track| {
        track.installing = true;
        track.ready_waiting = false;
    });
}

fn begin_request(checking: bool) {
    with_track(|track| {
        track.error = None;
        track.installing = false;
        track.downloaded = false;
        track.checking_since = checking.then(Instant::now);
    });
}

impl GhostexGpuiApp {
    pub(crate) fn answer_app_update_renderer_command(
        &mut self,
        op: AppUpdateOp,
        cx: &mut gpui::Context<Self>,
    ) -> Value {
        let (accepted, auto_hold) = match op {
            AppUpdateOp::Status => (None, false),
            AppUpdateOp::Check => (Some(self.start_remote_update_check(cx)), false),
            AppUpdateOp::Install { auto } => match self.start_remote_update_install(auto, cx) {
                Ok(hold) => (Some(Ok(())), hold),
                Err(message) => (Some(Err(message)), false),
            },
            AppUpdateOp::Show => {
                self.open_app_update_window(cx);
                (None, false)
            }
        };
        let mut report = self.app_update_report(cx);
        if let (Some(result), Some(object)) = (accepted, report.as_object_mut()) {
            object.insert("accepted".to_string(), json!(result.is_ok()));
            if auto_hold {
                object.insert("autoHold".to_string(), json!(true));
            }
            if let Err(message) = result {
                object.insert("message".to_string(), json!(message));
            }
        }
        json!({ "ok": true, "appUpdate": report })
    }

    /// Whether this workspace window has an open card, Live page, question, or modal in front
    /// that an automatic update should not close while the screen is awake.
    fn has_open_surface_for_auto_update(&self, cx: &gpui::App) -> bool {
        let checks = &self.native_sidebar.checks;
        let presentation = self.gx_store.core.presentation();
        let visible_question_or_approval =
            self.gx_store
                .core
                .focus()
                .visible_sessions
                .iter()
                .any(|chat| {
                    presentation
                        .session(chat)
                        .is_some_and(|chat| chat.awaiting_approval || chat.has_question())
                });
        let chat_has_open_card = self
            .native_chat_views
            .values()
            .chain(self.island_chat_views())
            .any(|chat| chat.read(cx).has_open_card_or_question());
        self.has_open_app_modal()
            || self.settings_window.is_some()
            || self.app_notices.window.is_some()
            || (self.inbox_showing() && self.inbox_run().is_some())
            || self.gx_air_page_shown(cx).is_some()
            || self.outside_ask.is_some()
            || self.link_outside_ask.is_some()
            || self.terminal_paste_confirmation_dialog_open
            || checks.has_open_removal()
            || visible_question_or_approval
            || chat_has_open_card
    }

    /// `{ platform, appVersion, supported, unsupportedReason, phase, updateAvailable, availableVersion, progress, message, typing, inCall, freefallActive, dictating, remoteControlOpen, openSurface, windowFocused, appIdleMs, appUptimeMs }`.
    fn app_update_report(&self, cx: &gpui::Context<Self>) -> Value {
        let (checking, error, installing, ready_waiting) = with_track(|track| {
            if track
                .checking_since
                .is_some_and(|since| since.elapsed() > CHECK_PHASE_LIMIT)
            {
                track.checking_since = None;
            }
            if track
                .error
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() > ERROR_SHOWN_FOR)
            {
                track.error = None;
            }
            (
                track.checking_since.is_some(),
                track.error.as_ref().map(|(message, _)| message.clone()),
                track.installing || track.downloaded,
                track.ready_waiting,
            )
        });
        let (supported, unsupported_reason) = self.app_update_support();
        let available_version = self.app_update_available_version();
        let available = self.update_available || available_version.is_some();
        #[cfg(target_os = "windows")]
        let ready_waiting = ready_waiting && WINDOWS_READY_PRESENT.load(Ordering::Acquire);
        let phase = if installing {
            "installing"
        } else if self.update_downloading {
            "downloading"
        } else if ready_waiting {
            "ready"
        } else if REMOTE_INSTALL_REQUESTED.load(Ordering::Acquire) || checking {
            "checking"
        } else if error.is_some() {
            "failed"
        } else if available {
            "available"
        } else if supported {
            "upToDate"
        } else {
            "idle"
        };
        let others = crate::app::workspace_windows::other_workspace_window_apps(cx.entity_id());
        let typing = crate::app::voice_agent::typing::user_is_typing()
            || crate::app::voice_agent::typing::typing_in_page()
            || crate::app::gx_store::client_presence::typed_within(
                crate::app::voice_agent::typing::USER_TYPING_WINDOW,
            );
        let in_call = self.voice_agent.active()
            || others
                .iter()
                .any(|other| other.read(cx).voice_agent.active());
        let freefall_active =
            self.freefall.active() || others.iter().any(|other| other.read(cx).freefall.active());
        let dictating = crate::app::voice_agent::dictation::any_active();
        let remote_control_open = crate::app::remote_screen_state::this_screen_is_viewed()
            || crate::app::window::remote_screen::window::any_open(cx);
        let open_surface = self.has_open_surface_for_auto_update(cx)
            || others
                .iter()
                .any(|other| other.read(cx).has_open_surface_for_auto_update(cx));
        let window_focused = cx.active_window().is_some();
        let app_idle_ms = crate::app::gx_store::client_presence::last_user_interaction_elapsed()
            .map(|elapsed| elapsed.as_millis() as u64);
        let app_uptime_ms = APP_STARTED_AT
            .get_or_init(Instant::now)
            .elapsed()
            .as_millis() as u64;
        json!({
            "platform": std::env::consts::OS,
            "appVersion": env!("GHOSTEX_BUILD_MARKETING_VERSION"),
            "supported": supported,
            "unsupportedReason": unsupported_reason,
            "phase": phase,
            "updateAvailable": available,
            "availableVersion": available_version,
            "progress": self.update_downloading.then_some(self.update_download_progress).flatten(),
            "message": error,
            "typing": typing,
            "inCall": in_call,
            "freefallActive": freefall_active,
            "dictating": dictating,
            "remoteControlOpen": remote_control_open,
            "openSurface": open_surface,
            "windowFocused": window_focused,
            "appIdleMs": app_idle_ms,
            "appUptimeMs": app_uptime_ms,
        })
    }

    #[cfg(target_os = "macos")]
    fn app_update_support(&self) -> (bool, Option<&'static str>) {
        if self.updater_started {
            (true, None)
        } else {
            (
                false,
                Some("This Ghostex build was packaged without its updater."),
            )
        }
    }

    #[cfg(target_os = "windows")]
    fn app_update_support(&self) -> (bool, Option<&'static str>) {
        if self.updater_started {
            (true, None)
        } else {
            (
                false,
                Some(
                    "This Ghostex build was not installed with the Windows installer, so it cannot update itself.",
                ),
            )
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn app_update_support(&self) -> (bool, Option<&'static str>) {
        (
            false,
            Some(
                "Linux updates come from the package you installed Ghostex with; install the new version there.",
            ),
        )
    }

    #[cfg(target_os = "macos")]
    pub(super) fn app_update_available_version(&self) -> Option<String> {
        if !self.update_available {
            return None;
        }
        SPARKLE_AVAILABLE_VERSION
            .lock()
            .ok()
            .and_then(|version| version.clone())
    }

    #[cfg(target_os = "windows")]
    fn app_update_available_version(&self) -> Option<String> {
        self.windows_update
            .as_ref()
            .map(|update| update.version().to_string())
    }

    #[cfg(target_os = "linux")]
    fn app_update_available_version(&self) -> Option<String> {
        self.linux_update
            .as_ref()
            .map(|update| update.version().to_string())
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    fn app_update_available_version(&self) -> Option<String> {
        None
    }

    fn start_remote_update_check(&mut self, cx: &mut gpui::Context<Self>) -> Result<(), String> {
        let (supported, _) = self.app_update_support();
        if !supported && !cfg!(target_os = "linux") {
            return Err("This Ghostex build cannot check for updates.".to_string());
        }
        begin_request(true);
        if !self.forward_to_lead_window(cx, |app, _window, cx| app.run_remote_update_check(cx)) {
            self.run_remote_update_check(cx);
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn run_remote_update_check(&mut self, _cx: &mut gpui::Context<Self>) {
        if self.updater_started {
            unsafe { crate::app::helpers::GhostexGpuiSparkleProbeForUpdateInformation() };
        }
    }

    #[cfg(target_os = "windows")]
    fn run_remote_update_check(&mut self, cx: &mut gpui::Context<Self>) {
        self.begin_windows_update_check(false, cx);
    }

    #[cfg(target_os = "linux")]
    fn run_remote_update_check(&mut self, cx: &mut gpui::Context<Self>) {
        if self.updater_started {
            self.begin_linux_update_check(false, cx);
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    fn run_remote_update_check(&mut self, _cx: &mut gpui::Context<Self>) {}

    /// Starts an install (or finishes one that was held at ready). Returns `Ok(true)` when an
    /// automatic install is downloading first and will hold before restarting (`autoHold: true`),
    /// or `Ok(false)` when it is installing/restarting now.
    fn start_remote_update_install(
        &mut self,
        auto: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Result<bool, String> {
        let (supported, unsupported_reason) = self.app_update_support();
        if !supported {
            return Err(unsupported_reason
                .unwrap_or("This Ghostex build cannot update itself.")
                .to_string());
        }
        #[cfg(target_os = "windows")]
        let already_ready = WINDOWS_READY_PRESENT.load(Ordering::Acquire);
        #[cfg(not(target_os = "windows"))]
        let already_ready = with_track(|track| track.ready_waiting);
        if self.update_downloading && !REMOTE_INSTALL_REQUESTED.load(Ordering::Acquire) {
            return Err(
                "An update is already downloading on this computer; finish it there.".to_string(),
            );
        }
        // Manual Update now while an automatic download is already in flight clears the hold so it
        // installs as soon as the download completes.
        if !auto && REMOTE_INSTALL_REQUESTED.load(Ordering::Acquire) {
            AUTO_INSTALL_HOLD.store(false, Ordering::Release);
            #[cfg(target_os = "macos")]
            {
                let _ = unsafe { crate::app::helpers::GhostexGpuiSparkleInstallUnattended(0) };
            }
            return Ok(false);
        }
        let hold_at_ready = auto && !already_ready;
        AUTO_INSTALL_HOLD.store(hold_at_ready, Ordering::Release);
        if REMOTE_INSTALL_REQUESTED.swap(true, Ordering::AcqRel) {
            return Ok(hold_at_ready);
        }
        begin_request(false);
        if already_ready {
            with_track(|track| track.ready_waiting = false);
        }
        if !self.forward_to_lead_window(cx, move |app, _window, cx| {
            app.run_remote_update_install(auto, hold_at_ready, cx)
        }) {
            self.run_remote_update_install(auto, hold_at_ready, cx);
        }
        Ok(hold_at_ready)
    }

    /// Sparkle's standard flow with the update-found and ready-to-install answers given for the user (`GhostexGpuiSparkleInstallUnattended`).
    #[cfg(target_os = "macos")]
    fn run_remote_update_install(
        &mut self,
        _auto: bool,
        hold_at_ready: bool,
        _cx: &mut gpui::Context<Self>,
    ) {
        let hold = i32::from(hold_at_ready);
        match unsafe { crate::app::helpers::GhostexGpuiSparkleInstallUnattended(hold) } {
            1 => {}
            2 => note_remote_install_failed(
                "An update window is open on this computer; finish or close it there and try again.",
            ),
            _ => note_remote_install_failed("Sparkle could not start the update on this computer."),
        }
    }

    /// The Windows dialog's steps without the dialog: check if needed, download, then either hold
    /// at ready (automatic) or restart and apply (manual / after fresh away check).
    /// Always re-checks `self.windows_ready_update` on the lead window so a stale ready state that
    /// was replaced by a newer version always downloads with `AUTO_INSTALL_HOLD = auto`.
    #[cfg(target_os = "windows")]
    fn run_remote_update_install(
        &mut self,
        auto: bool,
        _hold_at_ready: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.windows_ready_update.is_some() {
            AUTO_INSTALL_HOLD.store(false, Ordering::Release);
            self.restart_for_remote_windows_update(cx);
        } else {
            AUTO_INSTALL_HOLD.store(auto, Ordering::Release);
            if self.windows_update.is_some() {
                self.download_windows_update(cx);
            } else {
                self.begin_windows_update_check(false, cx);
            }
        }
    }

    /// The restart waits a moment so the renderer command's answer reaches gxserver first.
    #[cfg(target_os = "windows")]
    pub(crate) fn restart_for_remote_windows_update(&mut self, cx: &mut gpui::Context<Self>) {
        note_remote_install_installing();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(800))
                .await;
            let _ = this.update(cx, |this, cx| this.restart_and_apply_windows_update(cx));
        })
        .detach();
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn run_remote_update_install(
        &mut self,
        _auto: bool,
        _hold_at_ready: bool,
        _cx: &mut gpui::Context<Self>,
    ) {
        note_remote_install_failed(
            "Linux updates come from the package you installed Ghostex with.",
        );
    }
}
