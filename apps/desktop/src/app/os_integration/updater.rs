// C1 wave-4 deferred split: apps/desktop/src/app/os_integration.rs (~3.6k
// lines) further divided into responsibility-scoped submodules, pure move
// (the only edit from the original app/os_integration.rs body is wrapping
// each group of `impl GhostexGpuiApp` methods in its own impl block;
// multiple impl blocks for the same type across files is the established
// pattern used by every sibling file in apps/desktop/src/app/). This file holds the support-log maintenance startup task and the Sparkle/Windows/no-op updater check + download + progress + apply methods.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: updater, first-run onboarding, gxserver bootstrap, OS shells, keep-awake

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::Window;

use crate::app::consts::*;
use crate::app::core::*;
#[cfg(target_os = "macos")]
use crate::app::helpers::os_cli::native_event_queue::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::toast::*;
#[cfg(target_os = "windows")]
use crate::cef_component_window;
#[cfg(any(target_os = "linux", test))]
use crate::linux_updater;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::prelude::*;
use crate::shared_settings;
use crate::support_logs;
#[cfg(target_os = "windows")]
use crate::windows_updater;

#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::sync::atomic::Ordering;

/// The user asked while a check ran that shows nothing, such as the one at the start: the tray's
/// Update opens Ghostex and asks right then. That check then answers them.
#[cfg(target_os = "windows")]
static ASKED_DURING_CHECK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Settings > Updates > Checking for updates > Ghostex: `None` for Only on Check now.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn ghostex_update_check_interval() -> Option<std::time::Duration> {
    shared_settings::shared_sidebar_settings_snapshot().ghostex_update_check_interval()
}

/// Sparkle's own scheduled checks stay off whatever the Ghostex setting says: the app's quiet
/// probe below follows the setting instead (GpuiSparkleUpdater.m).
///
/// CDXC:Updates 2026-11-19 FIX: review of adce25cd5. WHY: with Sparkle's schedule on at the
/// setting's interval, its own check raced the app's probe (Sparkle's timer counts sleep), and when
/// it found the update first it held a hidden update session, so Keep this machine up to date and a
/// phone's or another computer's Update failed with "An update window is open on this computer"
/// with no window.
#[cfg(target_os = "macos")]
fn turn_off_sparkle_schedule() {
    unsafe { GhostexGpuiSparkleSetAutomaticChecks(0, 0.0) };
}

impl GhostexGpuiApp {
    /// Startup lifecycle breadcrumb plus the one-minute-delayed support-log
    /// retention pass (macOS `scheduleSupportLogLineRetentionAfterStartup`
    /// parity, scoped to GPUI's own `gpui-*` files).
    pub(crate) fn start_gpui_support_log_maintenance(&mut self, cx: &mut gpui::Context<Self>) {
        support_logs::append(
            support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.host.didFinishLaunching",
            serde_json::json!({ "pid": std::process::id() }),
        );
        let executor = cx.background_executor().clone();
        let timer_executor = executor.clone();
        executor
            .spawn(async move {
                let mut wait = support_logs::RETENTION_STARTUP_DELAY;
                loop {
                    timer_executor.timer(wait).await;
                    wait = support_logs::RETENTION_INTERVAL;
                    support_logs::prune_gpui_support_logs();
                    support_logs::bound_open_ended_diagnostic_areas();
                    crate::app::session_chat::sounds::remove_old_sound_copies();
                }
            })
            .detach();
    }

    /// Starts the packaged platform updater. Unpackaged builds simply run
    /// without an updater; packaged macOS keeps Sparkle, packaged Windows
    /// uses the Velopack manifest staged beside the executable, and packaged
    /// Linux only announces the release (`linux_updater`).
    #[cfg(target_os = "macos")]
    pub(crate) fn start_gpui_updater(&mut self, cx: &mut gpui::Context<Self>) {
        let start_result = unsafe { GhostexGpuiSparkleUpdaterStart() };
        if start_result == 0 {
            return;
        }
        if start_result != 1 {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.upsert_gpui_app_toast(
                        GpuiAppToast {
                            copy_text: None,
                            id: "gpui-sparkle-updater-start-failed".to_string(),
                            level: GpuiAppToastLevel::from_raw(Some("warning")),
                            title: "Updates unavailable".to_string(),
                            description: Some(
                                "Sparkle could not start the updater for this build.".to_string(),
                            ),
                            loading: false,
                            persistent: false,
                            duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                            action: None,
                            epoch: 0,
                        },
                        cx,
                    );
                });
            })
            .detach();
            return;
        }
        self.updater_started = true;
        let interval = ghostex_update_check_interval();
        turn_off_sparkle_schedule();
        // Sparkle intentionally defers its automatic scheduler by one main-loop
        // cycle so clients can initiate their own check immediately after
        // start. Match the legacy AppKit host by using that window for the
        // quiet availability probe; deferring this call lets Sparkle's
        // scheduler win and leaves both manual and titlebar checks blocked by
        // its in-progress session.
        if interval.is_some() {
            unsafe { GhostexGpuiSparkleProbeForUpdateInformation() };
        }
        self.start_gpui_update_check_loop(cx);
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn start_gpui_updater(&mut self, cx: &mut gpui::Context<Self>) {
        let Ok(updater) = windows_updater::WindowsUpdater::new() else {
            // Cargo/dev builds intentionally have no Velopack manifest.
            return;
        };
        self.windows_updater = Some(updater);
        self.updater_started = true;
        let interval = ghostex_update_check_interval();
        if interval.is_some() {
            self.begin_windows_update_check(false, cx);
        }
        self.start_gpui_update_check_loop(cx);
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn start_gpui_updater(&mut self, cx: &mut gpui::Context<Self>) {
        if !linux_updater::is_packaged_install() {
            return;
        }
        self.linux_appimage_install = linux_updater::appimage_install();
        if let Some(install) = &self.linux_appimage_install {
            linux_updater::record_appimage_source(install);
        }
        self.updater_started = true;
        let interval = ghostex_update_check_interval();
        if interval.is_some() {
            self.begin_linux_update_check(false, cx);
        }
        self.start_gpui_update_check_loop(cx);
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    pub(crate) fn start_gpui_updater(&mut self, _cx: &mut gpui::Context<Self>) {}

    /// The Ghostex release check after launch: every minute it reads Settings > Updates > Checking
    /// for updates > Ghostex and checks quietly once that much time has passed since the last check
    /// (never while it says Only on Check now).
    ///
    /// CDXC:Updates 2026-11-19 SEE-ALSO: the user's decision (every hour by default, replacing the
    /// 15-minute probe) is on packages/settings-catalog/src/update_checks.rs.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    fn start_gpui_update_check_loop(&mut self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut last_check = std::time::Instant::now();
            loop {
                cx.background_executor()
                    .timer(GPUI_UPDATE_CHECK_SETTING_TICK)
                    .await;
                let interval = ghostex_update_check_interval();
                let due = interval.is_some_and(|interval| last_check.elapsed() >= interval);
                let keep_running = this
                    .update(cx, |this, cx| {
                        if !this.updater_started {
                            return false;
                        }
                        if due {
                            this.probe_gpui_app_update(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_running {
                    return;
                }
                if due {
                    last_check = std::time::Instant::now();
                }
            }
        })
        .detach();
    }

    /// One quiet check for a new Ghostex (no window; the titlebar shows what it finds): the
    /// scheduled one, and Settings > Updates' Check now, which checks everything.
    pub(crate) fn probe_gpui_app_update(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.updater_started {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            unsafe { GhostexGpuiSparkleProbeForUpdateInformation() };
        }
        #[cfg(target_os = "windows")]
        self.begin_windows_update_check(false, cx);
        #[cfg(target_os = "linux")]
        self.begin_linux_update_check(false, cx);
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        let _ = cx;
    }

    /// Titlebar update-button click and app-menu Check for Updates. An update that is known opens
    /// Ghostex's own window; otherwise Sparkle checks, and what it finds opens that window too
    /// (`GhostexGpuiSparkleShowUpdateWindow`). Signature validation, download and install stay
    /// Sparkle's. Ignored while a download runs.
    #[cfg(target_os = "macos")]
    pub(crate) fn check_for_gpui_updates(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.update_downloading {
            return;
        }
        if !self.updater_started {
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    copy_text: None,
                    id: "gpui-sparkle-updater-unavailable".to_string(),
                    level: GpuiAppToastLevel::from_raw(Some("warning")),
                    title: "Updates unavailable".to_string(),
                    description: Some(
                        "This build was packaged without the Sparkle updater.".to_string(),
                    ),
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    action: None,
                    epoch: 0,
                },
                cx,
            );
            return;
        }
        if unsafe { GhostexGpuiSparkleOwnWindowPossible() } == 1
            && self.open_mac_update_modal(Some(window), cx)
        {
            return;
        }
        unsafe { GhostexGpuiSparkleCheckForUpdates() };
    }

    /// The update window for the version Sparkle found; false when none is known.
    #[cfg(target_os = "macos")]
    pub(crate) fn open_mac_update_modal(
        &mut self,
        source_window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(version) = self.app_update_available_version() else {
            return false;
        };
        let open_message = serde_json::json!({
            "modal": GpuiAppModalKind::UpdateAvailable.modal_id(),
            "portable": false,
            "state": "available",
            "type": "open",
            "version": version,
        });
        self.open_gpui_app_modal_window(
            GpuiAppModalKind::UpdateAvailable,
            open_message,
            serde_json::Value::Null,
            source_window,
            cx,
        );
        true
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn check_for_gpui_updates(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.update_downloading {
            return;
        }
        if self.windows_update.is_some() || self.windows_ready_update.is_some() {
            self.open_windows_update_modal(Some(window), cx);
            return;
        }
        if !self.updater_started {
            super::app_update_remote_control::note_update_check_finished();
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    copy_text: None,
                    id: "gpui-windows-updater-unavailable".to_string(),
                    level: GpuiAppToastLevel::from_raw(Some("warning")),
                    title: "Updates unavailable".to_string(),
                    description: Some(
                        "This build was not installed or packaged with Velopack.".to_string(),
                    ),
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    action: None,
                    epoch: 0,
                },
                cx,
            );
            return;
        }
        self.begin_windows_update_check(true, cx);
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn check_for_gpui_updates(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.linux_update.is_some() {
            self.open_linux_update_modal(Some(window), cx);
            return;
        }
        if !self.updater_started {
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    copy_text: None,
                    id: "gpui-linux-updater-unavailable".to_string(),
                    level: GpuiAppToastLevel::from_raw(Some("warning")),
                    title: "Updates unavailable".to_string(),
                    description: Some(
                        "This build was not installed from a Ghostex package.".to_string(),
                    ),
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    action: None,
                    epoch: 0,
                },
                cx,
            );
            return;
        }
        self.begin_linux_update_check(true, cx);
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    pub(crate) fn check_for_gpui_updates(
        &mut self,
        _window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) {
    }

    /// The update state lives in the lead window, which runs the updater; every other window's
    /// update button and download ring mirror it (app/workspace_windows/).
    pub(crate) fn set_gpui_update_available(
        &mut self,
        available: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        super::app_update_remote_control::note_update_check_finished();
        if self.update_available == available {
            return;
        }
        self.update_available = available;
        if self.is_lead_window() {
            self.update_other_workspace_windows(cx, move |app, cx| {
                app.set_gpui_update_available(available, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn set_gpui_update_downloading(
        &mut self,
        downloading: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        super::app_update_remote_control::note_update_downloading(downloading);
        let progress_cleared = !downloading && self.update_download_progress.is_some();
        if progress_cleared {
            self.update_download_progress = None;
        }
        if self.update_downloading == downloading && !progress_cleared {
            return;
        }
        self.update_downloading = downloading;
        if self.is_lead_window() {
            self.update_other_workspace_windows(cx, move |app, cx| {
                app.set_gpui_update_downloading(downloading, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn set_gpui_update_download_progress(
        &mut self,
        progress: Option<f64>,
        cx: &mut gpui::Context<Self>,
    ) {
        let normalized =
            progress.and_then(|value| value.is_finite().then(|| value.clamp(0.0, 1.0)));
        if self.update_download_progress == normalized {
            return;
        }
        self.update_download_progress = normalized;
        if self.is_lead_window() {
            self.update_other_workspace_windows(cx, move |app, cx| {
                app.set_gpui_update_download_progress(normalized, cx);
            });
        }
        if self.update_downloading {
            cx.notify();
        }
    }

    /// The update button in any window: the lead window runs the updater, so a click in another
    /// window is performed there (app/workspace_windows/).
    pub(crate) fn check_for_gpui_updates_from_any_window(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.forward_to_lead_window(cx, |app, window, cx| app.check_for_gpui_updates(window, cx))
        {
            return;
        }
        self.check_for_gpui_updates(window, cx);
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn begin_windows_update_check(
        &mut self,
        interactive: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if interactive && self.update_checking {
            ASKED_DURING_CHECK.store(true, Ordering::Release);
        }
        if self.update_checking || self.update_downloading {
            return;
        }
        let Some(updater) = self.windows_updater.clone() else {
            return;
        };
        self.update_checking = true;
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    updater
                        .check_for_updates()
                        .map_err(|error| error.to_string())
                        .map(|check| {
                            // A version this computer went back from waits for a newer one,
                            // unless the user asks (go_back/mod.rs).
                            let skipped = matches!(&check, windows_updater::WindowsUpdateCheck::UpdateAvailable(update)
                                if crate::go_back::skipped(update.version()));
                            (check, skipped)
                        })
                })
                .await;
            // Before the answer is looked at, so a check that failed has ended too.
            super::app_update_remote_control::note_update_check_finished();
            let _ = this.update_in(cx, |this, window, cx| {
                this.update_checking = false;
                let interactive = ASKED_DURING_CHECK.swap(false, Ordering::AcqRel) || interactive;
                let result = result.map(|(check, skipped)| match skipped && !interactive {
                    true => windows_updater::WindowsUpdateCheck::NoUpdateAvailable,
                    false => check,
                });
                match result {
                    Ok(windows_updater::WindowsUpdateCheck::UpdateAvailable(update)) => {
                        let ready_update = this
                            .windows_updater
                            .as_ref()
                            .and_then(windows_updater::WindowsUpdater::pending_restart)
                            .filter(|asset| asset.Version == update.version());
                        this.windows_update = Some(update);
                        this.windows_ready_update = ready_update;
                        super::app_update_remote_control::sync_windows_ready_update(
                            this.windows_ready_update.is_some(),
                        );
                        this.set_gpui_update_available(true, cx);
                        if super::app_update_remote_control::REMOTE_INSTALL_REQUESTED
                            .load(Ordering::Acquire)
                        {
                            // Another device or Auto-update asked for the install (app_update_remote_control.rs).
                            if this.windows_ready_update.is_some() {
                                if super::app_update_remote_control::AUTO_INSTALL_HOLD
                                    .load(Ordering::Acquire)
                                {
                                    super::app_update_remote_control::note_auto_install_ready();
                                } else {
                                    this.restart_for_remote_windows_update(cx);
                                }
                            } else {
                                this.download_windows_update(cx);
                            }
                        } else if interactive {
                            this.open_windows_update_modal(Some(window), cx);
                        }
                    }
                    Ok(windows_updater::WindowsUpdateCheck::NoUpdateAvailable) => {
                        this.windows_update = None;
                        this.windows_ready_update = None;
                        super::app_update_remote_control::sync_windows_ready_update(false);
                        this.set_gpui_update_available(false, cx);
                        super::app_update_remote_control::note_remote_install_failed(
                            "Ghostex is already up to date.",
                        );
                        if interactive {
                            this.upsert_gpui_app_toast(
                                GpuiAppToast {
                                    copy_text: None,
                                    id: "gpui-windows-updater-current".to_string(),
                                    level: GpuiAppToastLevel::from_raw(Some("success")),
                                    title: "Ghostex is up to date".to_string(),
                                    description: None,
                                    loading: false,
                                    persistent: false,
                                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                                    action: None,
                                    epoch: 0,
                                },
                                cx,
                            );
                        }
                    }
                    Err(_) => {
                        // Whoever started the check, a phone or Auto-update too, hears that it ended.
                        super::app_update_remote_control::note_update_check_finished();
                        super::app_update_remote_control::note_remote_install_failed(
                            "Could not check for updates on this computer.",
                        );
                        if !interactive {
                            return;
                        }
                        this.upsert_gpui_app_toast(
                            GpuiAppToast {
                                copy_text: None,
                                id: "gpui-windows-updater-check-failed".to_string(),
                                level: GpuiAppToastLevel::from_raw(Some("warning")),
                                title: "Could not check for updates".to_string(),
                                description: Some(
                                    "Check your connection and try again.".to_string(),
                                ),
                                loading: false,
                                persistent: false,
                                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                                action: None,
                                epoch: 0,
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn open_windows_update_modal(
        &mut self,
        source_window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(update) = self.windows_update.as_ref() else {
            return;
        };
        let ready = self.windows_ready_update.is_some();
        let portable = self
            .windows_updater
            .as_ref()
            .is_some_and(windows_updater::WindowsUpdater::is_portable);
        let open_message = serde_json::json!({
            "modal": GpuiAppModalKind::UpdateAvailable.modal_id(),
            "notesMarkdown": update.notes_markdown(),
            "portable": portable,
            "state": if ready { "ready" } else { "available" },
            "type": "open",
            "version": update.version(),
        });
        self.open_gpui_app_modal_window(
            GpuiAppModalKind::UpdateAvailable,
            open_message,
            serde_json::Value::Null,
            source_window,
            cx,
        );
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn download_windows_update(&mut self, cx: &mut gpui::Context<Self>) {
        if self.update_downloading || self.windows_ready_update.is_some() {
            return;
        }
        let (Some(updater), Some(update)) =
            (self.windows_updater.clone(), self.windows_update.clone())
        else {
            return;
        };
        self.set_gpui_update_downloading(true, cx);
        self.set_gpui_update_download_progress(Some(0.0), cx);

        let (progress_sender, progress_receiver) = std::sync::mpsc::channel::<i16>();
        let (result_sender, result_receiver) = std::sync::mpsc::channel();
        cx.background_executor()
            .spawn(async move {
                let result = updater
                    .download(&update, progress_sender)
                    .map_err(|error| error.to_string());
                // The version running now is kept before Restart and update can replace it, so
                // going back works (go_back/keep.rs).
                if result.is_ok()
                    && let Err(reason) = crate::go_back::keep::keep_running_app()
                {
                    support_logs::append(
                        support_logs::GpuiSupportLog::HostLifecycle,
                        "goBack.keepFailed",
                        serde_json::json!({ "reason": reason }),
                    );
                }
                let _ = result_sender.send(result);
            })
            .detach();

        cx.spawn(async move |this, cx| {
            loop {
                let mut latest_progress = None;
                for progress in progress_receiver.try_iter() {
                    latest_progress = Some(f64::from(progress) / 100.0);
                }
                if let Some(progress) = latest_progress {
                    let _ = this.update(cx, |this, cx| {
                        this.set_gpui_update_download_progress(Some(progress), cx);
                    });
                }
                match result_receiver.try_recv() {
                    Ok(result) => {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.set_gpui_update_downloading(false, cx);
                            match result {
                                Ok(asset) => {
                                    this.windows_ready_update = Some(asset);
                                    super::app_update_remote_control::sync_windows_ready_update(
                                        true,
                                    );
                                    this.set_gpui_update_available(true, cx);
                                    if super::app_update_remote_control::REMOTE_INSTALL_REQUESTED
                                        .load(Ordering::Acquire)
                                    {
                                        if super::app_update_remote_control::AUTO_INSTALL_HOLD
                                            .load(Ordering::Acquire)
                                        {
                                            super::app_update_remote_control::note_auto_install_ready();
                                        } else {
                                            this.restart_for_remote_windows_update(cx);
                                        }
                                    } else {
                                        this.open_windows_update_modal(Some(window), cx);
                                    }
                                }
                                Err(_) => {
                                    super::app_update_remote_control::note_remote_install_failed(
                                        "The update download failed on this computer.",
                                    );
                                    this.upsert_gpui_app_toast(
                                        GpuiAppToast {
                                            copy_text: None,
                                            id: "gpui-windows-updater-download-failed".to_string(),
                                            level: GpuiAppToastLevel::from_raw(Some("warning")),
                                            title: "Update download failed".to_string(),
                                            description: Some(
                                                "The update was not installed. Try again from the titlebar."
                                                    .to_string(),
                                            ),
                                            loading: false,
                                            persistent: false,
                                            duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                                            action: None,
                                            epoch: 0,
                                        },
                                        cx,
                                    );
                                }
                            }
                        });
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
        })
        .detach();
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn restart_and_apply_windows_update(&mut self, cx: &mut gpui::Context<Self>) {
        super::app_update_remote_control::clear_auto_install_ready();
        static CHECKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if self.windows_ready_update.is_none() || CHECKING.swap(true, Ordering::AcqRel) {
            return;
        }
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let guard = background.spawn(async {
                let exe = std::env::current_exe()?;
                let app = exe.parent().ok_or_else(|| std::io::Error::other("Missing app folder"))?;
                ghostex_paths::windows_running_programs::prepare_update(app)
            }).await;
            let _ = this.update(cx, |this, cx| {
                match guard {
                    Ok(_session_guard) => this.apply_checked_windows_update(cx),
                    Err(error) => {
                        eprintln!("Update paused: {error}");
                        const REASON: &str = "Ghostex couldn’t verify that your terminals and agents would stay open. Try again later.";
                        super::app_update_remote_control::note_remote_install_failed(format!("Update paused. {REASON}"));
                        this.upsert_gpui_app_toast(
                            GpuiAppToast {
                                copy_text: None,
                                id: "gpui-windows-update-paused".to_string(),
                                level: GpuiAppToastLevel::from_raw(Some("warning")),
                                title: "Update paused".to_string(),
                                description: Some(REASON.to_string()),
                                loading: false,
                                persistent: false,
                                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                                action: None,
                                epoch: 0,
                            },
                            cx,
                        );
                    }
                }
            });
            CHECKING.store(false, Ordering::Release);
        }).detach();
    }

    #[cfg(target_os = "windows")]
    fn apply_checked_windows_update(&mut self, cx: &mut gpui::Context<Self>) {
        let (Some(updater), Some(asset)) = (
            self.windows_updater.as_ref(),
            self.windows_ready_update.as_ref(),
        ) else {
            return;
        };
        // The updater, and the Ghostex it starts, inherit this process's environment: without
        // this version's runtime folder (CDXC:CefRuntime 2026-11-30 in cef_component_window.rs).
        let runtime_folder = cef_component_window::clear_cef_runtime_folder_for_next_launch(None);
        if updater.apply_after_exit(asset).is_err() {
            cef_component_window::restore_cef_runtime_folder(runtime_folder);
            super::app_update_remote_control::note_remote_install_failed(
                "Windows could not start the Ghostex updater.",
            );
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    copy_text: None,
                    id: "gpui-windows-updater-apply-failed".to_string(),
                    level: GpuiAppToastLevel::from_raw(Some("warning")),
                    title: "Could not start the updater".to_string(),
                    description: Some("Ghostex was not changed. Try again.".to_string()),
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    action: None,
                    epoch: 0,
                },
                cx,
            );
            return;
        }
        GPUI_APP_QUIT_IN_PROGRESS.store(true, Ordering::Release);
        cx.quit();
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn begin_linux_update_check(
        &mut self,
        interactive: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    // A version this computer went back from waits for a newer one, unless the
                    // user asks (go_back/mod.rs).
                    linux_updater::check_for_updates().map(|update| {
                        update.filter(|update| {
                            interactive || !crate::go_back::skipped(update.version())
                        })
                    })
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.update_checking = false;
                super::app_update_remote_control::note_update_check_finished();
                match result {
                    Ok(Some(update)) => {
                        // A newer release than the one downloaded replaces it.
                        if this
                            .linux_ready_appimage
                            .as_ref()
                            .is_some_and(|(version, _)| version != update.version())
                        {
                            this.linux_ready_appimage = None;
                        }
                        this.linux_update = Some(update);
                        this.set_gpui_update_available(true, cx);
                        if interactive {
                            this.open_linux_update_modal(Some(window), cx);
                        }
                    }
                    Ok(None) => {
                        this.linux_update = None;
                        this.set_gpui_update_available(false, cx);
                        if interactive {
                            this.upsert_gpui_app_toast(
                                GpuiAppToast {
                                    copy_text: None,
                                    id: "gpui-linux-updater-current".to_string(),
                                    level: GpuiAppToastLevel::from_raw(Some("success")),
                                    title: "Ghostex is up to date".to_string(),
                                    description: None,
                                    loading: false,
                                    persistent: false,
                                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                                    action: None,
                                    epoch: 0,
                                },
                                cx,
                            );
                        }
                    }
                    Err(_) if !interactive => {}
                    Err(_) => {
                        this.upsert_gpui_app_toast(
                            GpuiAppToast {
                                copy_text: None,
                                id: "gpui-linux-updater-check-failed".to_string(),
                                level: GpuiAppToastLevel::from_raw(Some("warning")),
                                title: "Could not check for updates".to_string(),
                                description: Some(
                                    "Check your connection and try again.".to_string(),
                                ),
                                loading: false,
                                persistent: false,
                                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                                action: None,
                                epoch: 0,
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn open_linux_update_modal(
        &mut self,
        source_window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(update) = self.linux_update.as_ref() else {
            return;
        };
        // The AppImage downloads and installs like Windows; packages show the command that updates
        // them (linux_update_command.rs).
        if self.linux_appimage_install.is_none() {
            self.open_linux_package_update_modal(cx);
            return;
        }
        let state = if self.linux_ready_appimage.is_some() {
            "ready"
        } else {
            "available"
        };
        let open_message = serde_json::json!({
            "modal": GpuiAppModalKind::UpdateAvailable.modal_id(),
            "notesMarkdown": update.notes_markdown(),
            "portable": false,
            "state": state,
            "type": "open",
            "version": update.version(),
        });
        self.open_gpui_app_modal_window(
            GpuiAppModalKind::UpdateAvailable,
            open_message,
            serde_json::Value::Null,
            source_window,
            cx,
        );
    }

    /// Download update from the AppImage's dialog: progress shows on the titlebar's update button as
    /// on Windows, then the dialog comes back as Restart and update. A failure says why and offers
    /// the release page.
    #[cfg(target_os = "linux")]
    pub(crate) fn download_linux_appimage_update(&mut self, cx: &mut gpui::Context<Self>) {
        if self.update_downloading || self.linux_ready_appimage.is_some() {
            return;
        }
        let Some(update) = self.linux_update.clone() else {
            return;
        };
        self.set_gpui_update_downloading(true, cx);
        self.set_gpui_update_download_progress(Some(0.0), cx);
        let (progress_sender, progress_receiver) = std::sync::mpsc::channel::<i16>();
        let (result_sender, result_receiver) = std::sync::mpsc::channel();
        cx.background_executor()
            .spawn({
                let update = update.clone();
                async move {
                    let _ = result_sender.send(linux_updater::download_appimage_update(
                        &update,
                        progress_sender,
                    ));
                }
            })
            .detach();
        cx.spawn(async move |this, cx| {
            loop {
                let latest = progress_receiver.try_iter().last();
                if let Some(percent) = latest {
                    let _ = this.update(cx, |this, cx| {
                        this.set_gpui_update_download_progress(
                            Some(f64::from(percent) / 100.0),
                            cx,
                        );
                    });
                }
                match result_receiver.try_recv() {
                    Ok(result) => {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.set_gpui_update_downloading(false, cx);
                            match result {
                                Ok(path) => {
                                    this.linux_ready_appimage =
                                        Some((update.version().to_string(), path));
                                    this.open_linux_update_modal(Some(window), cx);
                                }
                                Err(reason) => this.show_linux_appimage_update_failed(reason, cx),
                            }
                        });
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
        })
        .detach();
    }

    /// Restart and update: the swap runs once Ghostex has quit (linux_updater.rs `SWAP_SCRIPT`).
    #[cfg(target_os = "linux")]
    pub(crate) fn restart_and_apply_linux_appimage_update(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((_, path)) = self.linux_ready_appimage.clone() else {
            return;
        };
        if !path.is_file() {
            self.linux_ready_appimage = None;
            self.show_linux_appimage_update_failed(
                "The downloaded update is gone. Download it again.".to_string(),
                cx,
            );
            return;
        }
        if let Err(reason) = linux_updater::apply_appimage_update_after_exit(&path) {
            self.show_linux_appimage_update_failed(reason, cx);
            return;
        }
        GPUI_APP_QUIT_IN_PROGRESS.store(true, Ordering::Release);
        cx.quit();
    }

    #[cfg(target_os = "linux")]
    fn show_linux_appimage_update_failed(&mut self, reason: String, cx: &mut gpui::Context<Self>) {
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                copy_text: Some(reason.clone()),
                id: "gpui-linux-appimage-update-failed".to_string(),
                level: GpuiAppToastLevel::from_raw(Some("warning")),
                title: "Ghostex was not updated".to_string(),
                description: Some(reason),
                loading: false,
                persistent: true,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: Some(GpuiAppToastAction::OpenUpdateDownloadPage),
                epoch: 0,
            },
            cx,
        );
    }

    /// The Linux dialog's Release page (or, with no update command, its only button): the release page lists the deb, rpm, tarball, AppImage and AUR downloads.
    #[cfg(target_os = "linux")]
    pub(crate) fn open_linux_update_download_page(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(update) = self.linux_update.as_ref() {
            crate::app::helpers::gpui_open_external_url(&update.release_page_url(), cx);
        }
    }
}
