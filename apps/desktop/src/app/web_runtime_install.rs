//! Starting, installing, retrying and uninstalling the web runtime (CEF) for this process. The
//! state these update, and the user decisions behind it, live in app/helpers/web_runtime.rs
//! (CDXC:CefRuntime 2026-12-03) and app/helpers/web_runtime_removed.rs (CDXC:CefRuntime
//! 2026-12-08).

use futures::StreamExt as _;
use futures::channel::mpsc;

use crate::app::core::*;
use crate::app::helpers::web_runtime::*;
use crate::app::helpers::web_runtime_pending::{
    PendingWebRuntimeChange, cancel_pending_web_runtime_change, mark_pending_web_runtime_change,
};
use crate::app::helpers::web_runtime_removed::{set_web_runtime_removed, web_runtime_removed};
use crate::app::model::titlebar_mode::*;
use crate::cef;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use crate::cef_component_window;
use crate::component_store::ComponentStoreProgressPhase;
use crate::prelude::*;
use crate::support_logs;

/// How long a failed download waits before it is tried again, by how many tries in a row have
/// failed this run; the last one repeats. The next launch starts over.
const WEB_RUNTIME_RETRY_DELAYS: [std::time::Duration; 5] = [
    std::time::Duration::from_secs(30),
    std::time::Duration::from_secs(60),
    std::time::Duration::from_secs(2 * 60),
    std::time::Duration::from_secs(5 * 60),
    std::time::Duration::from_secs(15 * 60),
];

/// Failed downloads in a row this run, and whether a quiet retry is already waiting.
static WEB_RUNTIME_FAILED_DOWNLOADS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static WEB_RUNTIME_RETRY_WAITING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// How often a runtime start waiting for a panel slide checks whether it has settled: one frame.
const WEB_RUNTIME_START_SLIDE_POLL: std::time::Duration = std::time::Duration::from_millis(16);
/// The longest a runtime start waits for panels to settle, well past the slowest slide (320ms).
const WEB_RUNTIME_START_SLIDE_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(1);

impl GhostexGpuiApp {
    /// Verifies the installed runtime and starts CEF. `request_cef_runtime` calls it once per
    /// process, when the first web view is about to be shown.
    ///
    /// CDXC:CefRuntime 2026-09-30 DECISION:
    /// User: clicking a file link must "react instantly" and "keep the loading stuff to after the view is visible so the user doesn't feel like they need to click again". The first web view of a launch (an HTML file in Files, for example) starts CEF, and both halves of that start used to run on the UI thread inside the click's first frame: the `codesign` checks of the 319MB framework, then `cef::initialize`. The view panel's slide froze shut for seconds with only the toast showing. The checks now run in the background, and `cef::initialize` (which must run on the UI thread) waits for any panel slide to settle, so the view is on screen with its loading state before the start takes the thread.
    pub(crate) fn start_web_runtime(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            let readiness = cx
                .background_executor()
                .spawn(async { cef_component_window::verified_cef_runtime_readiness() });
            cx.spawn(async move |this, cx| {
                let readiness = readiness.await;
                crate::app::window::visual_page_modal::open_timing::mark("webRuntimeChecked");
                let started_waiting = std::time::Instant::now();
                loop {
                    let Ok(sliding) = this.update(cx, |this, _| this.panel_motion.animating())
                    else {
                        return;
                    };
                    if !sliding || started_waiting.elapsed() >= WEB_RUNTIME_START_SLIDE_WAIT_MAX {
                        break;
                    }
                    cx.background_executor()
                        .timer(WEB_RUNTIME_START_SLIDE_POLL)
                        .await;
                }
                // One more frame so the settled panel is painted before the start holds the thread.
                cx.background_executor()
                    .timer(WEB_RUNTIME_START_SLIDE_POLL)
                    .await;
                let _ = this.update(cx, |this, cx| match readiness {
                    Ok(cef_component_window::CefRuntimeReadiness::Ready) => this.initialize_cef(cx),
                    Ok(cef_component_window::CefRuntimeReadiness::InstallRequired { .. }) => {
                        this.cef_runtime_requested = false;
                        set_web_runtime_state(WebRuntimeState::NotInstalled);
                        this.refresh_web_runtime_views(cx);
                    }
                    Err(problem) => this.fail_web_runtime_start(problem, cx),
                });
            })
            .detach();
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        self.initialize_cef(cx);
    }

    /// Verification or `cef::initialize` failed: the web views show the failure notice (and Retry
    /// only when initialization can still be retried in this process).
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    pub(crate) fn fail_web_runtime_start(
        &mut self,
        problem: impl Into<cef_component_window::CefRuntimeProblem>,
        cx: &mut gpui::Context<Self>,
    ) {
        let problem = problem.into();
        let message = problem.detail;
        self.cef_runtime_requested = false;
        let permanent = cef::init_permanently_failed();
        // Kept in both logs, with the file this process loaded and the folder it was pointed at:
        // the host log is where `gpui.cefRuntime.ready` is, and a report built from it showed no
        // failure at all (GitHub #889).
        let loaded = cef::loaded_library_path();
        let error = cef_component_window::cef_runtime_log_text(&message);
        let details = serde_json::json!({
            "cause": cef_component_window::cef_load_refusal(&message)
                .map(cef_component_window::CefLoadRefusal::log_name),
            "restartRequired": permanent,
            "loadedLibrary": loaded
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned()),
            "loadedFrom": loaded.as_ref().map(|path| {
                if cef_component_window::path_is_in_cef_runtime_folder(path) {
                    "runtimeFolder"
                } else {
                    "elsewhere"
                }
            }),
            "runtimeFolder": cef_component_window::cef_runtime_dir()
                .map(|folder| cef_component_window::cef_runtime_folder_log_name(&folder)),
        });
        support_logs::append_always_with_error(
            support_logs::GpuiSupportLog::CrashReports,
            "gpui.cefRuntime.startFailed",
            details.clone(),
            &error,
        );
        support_logs::append_always_with_error(
            support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.cefRuntime.startFailed",
            details,
            &error,
        );
        set_web_runtime_start_failed(!permanent);
        if permanent {
            set_web_runtime_state(WebRuntimeState::Unavailable(cef_init_unavailable_notice()));
            self.refresh_web_runtime_views(cx);
            crate::app::workspace_windows::refresh_web_runtime_views_in_other_windows(
                cx.entity_id(),
                cx,
            );
        } else {
            set_web_runtime_failure(
                web_runtime_start_failure_notice(problem.kind, &message),
                message,
            );
            self.refresh_web_runtime_views(cx);
        }
    }

    /// Whether Chromium was started (or attempted initialization) in this process: it cannot be
    /// unloaded or restarted, so its files stay in use until Ghostex quits.
    pub(crate) fn web_runtime_started_in_process(&self) -> bool {
        self.cef_runtime_requested
            || matches!(
                web_runtime_state(),
                WebRuntimeState::Running | WebRuntimeState::Unavailable(_)
            )
            || cef::init_permanently_failed()
    }

    /// Install (at launch when it is missing, a quiet retry, Updates) or Reinstall (Settings,
    /// Retry after a start that found damaged files).
    pub(crate) fn install_web_runtime(&mut self, reinstall: bool, cx: &mut gpui::Context<Self>) {
        if matches!(web_runtime_state(), WebRuntimeState::Installing(_))
            || self.plugin_settings_action_progress.contains_key("cef")
        {
            return;
        }
        self.plugin_settings_action_errors.remove("cef");
        let started = self.web_runtime_started_in_process();
        if started && !reinstall {
            return;
        }
        set_web_runtime_start_failed(false);
        // Installing is the user taking the uninstall back (CDXC:CefRuntime 2026-12-08 in
        // app/helpers/web_runtime_removed.rs).
        if let Err(message) = set_web_runtime_removed(false) {
            self.plugin_settings_action_errors.insert("cef", message);
        }
        // CDXC:CefRuntime 2026-09-28 WHY: Windows keeps a loaded DLL's file locked, so replacing the component under a running Chromium fails halfway and leaves no runtime for the next start. The next launch swaps it instead (app/helpers/web_runtime_pending.rs).
        if started && cfg!(target_os = "windows") {
            if let Err(message) =
                mark_pending_web_runtime_change(PendingWebRuntimeChange::Reinstall)
            {
                self.plugin_settings_action_errors.insert("cef", message);
            }
            self.refresh_web_runtime_views(cx);
            return;
        }
        // Installing again means keeping the runtime: a removal waiting for the next launch is off.
        if let Err(message) = cancel_pending_web_runtime_change() {
            self.plugin_settings_action_errors.insert("cef", message);
        }
        self.cef_component_install_generation =
            self.cef_component_install_generation.wrapping_add(1);
        let generation = self.cef_component_install_generation;
        // A reinstall under a running Chromium (macOS) only replaces the files for the next start,
        // so the web views keep their pages and only the Plugins row shows the progress.
        if started {
            self.plugin_settings_action_progress
                .insert("cef", ComponentStoreProgressPhase::Checking);
        } else {
            // A new download: the web views go back from the failed download to the loading line.
            set_web_runtime_download_failure(None);
            set_web_runtime_download_percent(None);
            set_web_runtime_state(WebRuntimeState::Installing(
                ComponentStoreProgressPhase::Checking,
            ));
        }
        self.refresh_web_runtime_views_in_every_window(cx);

        let (progress_tx, mut progress_rx) =
            mpsc::unbounded::<crate::component_store::ComponentStoreProgress>();
        cx.spawn(async move |this, cx| {
            let mut last_phase = None;
            while let Some(progress) = progress_rx.next().await {
                let phase = progress.phase;
                let _ = this.update(cx, |this, cx| {
                    if this.cef_component_install_generation != generation {
                        return;
                    }
                    if started {
                        if last_phase != Some(phase) {
                            this.plugin_settings_action_progress.insert("cef", phase);
                            this.refresh_web_runtime_views(cx);
                        }
                        return;
                    }
                    // A report read after the result came in must not turn a failed download
                    // back into a running one.
                    if !matches!(web_runtime_state(), WebRuntimeState::Installing(_)) {
                        return;
                    }
                    // The download reports every chunk; the views redraw when the phase or the
                    // whole percentage they show changes. No "0%" while it is still connecting.
                    let percent = (phase == ComponentStoreProgressPhase::Downloading
                        && progress.size_bytes > 0
                        && progress.downloaded_bytes > 0)
                        .then(|| {
                            (progress.downloaded_bytes.saturating_mul(100) / progress.size_bytes)
                                .min(100) as u8
                        });
                    let percent_changed = set_web_runtime_download_percent(percent);
                    if last_phase != Some(phase) {
                        set_web_runtime_state(WebRuntimeState::Installing(phase));
                    } else if !percent_changed {
                        return;
                    }
                    this.refresh_web_runtime_views_in_every_window(cx);
                });
                last_phase = Some(phase);
            }
        })
        .detach();

        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            let result = background
                .spawn(async move {
                    cef_component_window::install_and_verify_cef_component_phases(
                        reinstall,
                        progress_tx,
                    )
                })
                .await;
            #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
            let result: Result<(), String> = {
                let _ = (background, progress_tx, reinstall);
                Err("The web runtime is not available on this platform.".to_string())
            };
            let installed = this.update(cx, |this, cx| {
                if this.cef_component_install_generation != generation {
                    return false;
                }
                this.plugin_settings_action_progress.remove("cef");
                if let Err(error) = &result {
                    support_logs::append_always_with_error(
                        support_logs::GpuiSupportLog::HostLifecycle,
                        "gpui.cefRuntime.installFailed",
                        serde_json::json!({
                            "noConnection": crate::component_store::is_no_connection_failure(error),
                            "reinstall": reinstall,
                        }),
                        &cef_component_window::cef_runtime_log_text(error),
                    );
                }
                let installed = !started && result.is_ok();
                match result {
                    Ok(()) if started => {}
                    Ok(()) => {
                        WEB_RUNTIME_FAILED_DOWNLOADS.store(0, std::sync::atomic::Ordering::Relaxed);
                        #[cfg(any(
                            target_os = "macos",
                            target_os = "windows",
                            target_os = "linux"
                        ))]
                        cef_component_window::configure_cef_framework_path_for_process();
                        set_web_runtime_state(WebRuntimeState::Installed);
                        this.resume_web_views_after_install(cx);
                    }
                    Err(error) if started => {
                        this.plugin_settings_action_errors
                            .insert("cef", web_runtime_install_failure_notice(&error));
                    }
                    Err(error) => {
                        set_web_runtime_download_failure(Some(
                            if crate::component_store::is_no_connection_failure(&error) {
                                WebRuntimeDownloadFailure::Offline
                            } else {
                                WebRuntimeDownloadFailure::Other
                            },
                        ));
                        set_web_runtime_state(WebRuntimeState::NotInstalled);
                        this.retry_web_runtime_download_later(cx);
                    }
                }
                this.refresh_web_runtime_views_in_every_window(cx);
                installed
            });
            // Required, so it starts as soon as it is on disk, the way an installed runtime is
            // warmed up after launch (CDXC:CefRuntime 2026-10-23 in app/cef_deferred_startup.rs),
            // which also opens whatever web view is waiting for it. Every window takes the
            // signal, so it is sent after this window's update.
            if matches!(installed, Ok(true)) {
                crate::crash_report::note_cef_trigger("installed");
                cx.update(crate::app::workspace_windows::request_cef_runtime_in_every_window);
            }
        })
        .detach();
    }

    /// CDXC:CefRuntime 2026-12-03 DECISION:
    /// User: no off switch for the background download ("no it always downloads", Q351); when it fails, say so with a Try again link ("yes but show me how", then "ok fine" on the approved page, Q352). Every web view that says the browser component is loading says instead "Couldn't download the browser component", that Ghostex tries again by itself in a few minutes (or, offline, when you're back online), and a plain Try again link that starts a download now; nothing pops up and no size is shown. The download is still tried again after `WEB_RUNTIME_RETRY_DELAYS` while Ghostex runs and at the next launch, and the reason is in the host log (`gpui.cefRuntime.installFailed`). Supersedes the earlier 2026-12-03 decision that a failed download stays quiet behind the loading line.
    fn retry_web_runtime_download_later(&mut self, cx: &mut gpui::Context<Self>) {
        use std::sync::atomic::Ordering;
        if WEB_RUNTIME_RETRY_WAITING.swap(true, Ordering::Relaxed) {
            return;
        }
        let failures = WEB_RUNTIME_FAILED_DOWNLOADS.fetch_add(1, Ordering::Relaxed);
        let delay = WEB_RUNTIME_RETRY_DELAYS[failures.min(WEB_RUNTIME_RETRY_DELAYS.len() - 1)];
        support_logs::append_always(
            support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.cefRuntime.installRetryScheduled",
            serde_json::json!({ "failures": failures + 1, "inSeconds": delay.as_secs() }),
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            WEB_RUNTIME_RETRY_WAITING.store(false, Ordering::Relaxed);
            let _ = this.update(cx, |this, cx| {
                // Not after the user uninstalled it while the retry waited.
                if web_runtime_state() == WebRuntimeState::NotInstalled && !web_runtime_removed() {
                    this.install_web_runtime(false, cx);
                }
            });
        })
        .detach();
    }

    /// The failed download's Try again link: a download starts now, and the quiet retry already
    /// waiting keeps its time (CDXC:CefRuntime 2026-12-03 above).
    pub(crate) fn try_web_runtime_download_again(&mut self, cx: &mut gpui::Context<Self>) {
        if web_runtime_download_failure().is_some() {
            self.install_web_runtime(false, cx);
        }
    }

    /// Retry on a web view: install the runtime when none is on disk, download a clean copy
    /// when the one on disk did not start, otherwise start again.
    ///
    /// CDXC:CefRuntime 2026-11-30 WHY:
    /// GitHub #889: Retry used to start whatever was on disk again, so a runtime with a missing or damaged file (an antivirus quarantine, a failed macOS signature check, whose message already says "Retry to download a clean copy") failed the same way on every press. After a failed start Retry now replaces the component Ghostex downloaded before starting it. It does not once this process has loaded the library (`cef::library_held_by_process`): Windows cannot replace those files until Ghostex quits, and a start that got that far did not fail on a missing or damaged file.
    pub(crate) fn retry_web_runtime(&mut self, cx: &mut gpui::Context<Self>) {
        if cef::init_permanently_failed()
            || matches!(web_runtime_state(), WebRuntimeState::Unavailable(_))
        {
            set_web_runtime_state(WebRuntimeState::Unavailable(cef_init_unavailable_notice()));
            self.refresh_web_runtime_views(cx);
            return;
        }
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        let found = cef_component_window::configure_cef_framework_path_for_process();
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        let found = false;
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        let replace = found
            && web_runtime_start_failed()
            && !cef::library_held_by_process()
            && cef_component_window::cef_runtime_is_downloaded_component();
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        let replace = false;
        if found && !replace {
            set_web_runtime_state(WebRuntimeState::Installed);
            self.resume_web_views_after_install(cx);
            self.refresh_web_runtime_views(cx);
        } else {
            set_web_runtime_state(WebRuntimeState::NotInstalled);
            self.install_web_runtime(replace, cx);
        }
    }

    /// Plugins' Undo for a change waiting for the next launch: the runtime stays as it is, and an
    /// uninstall waiting there is taken back (Keep installed).
    pub(crate) fn cancel_web_runtime_pending_change(&mut self, cx: &mut gpui::Context<Self>) {
        self.plugin_settings_action_errors.remove("cef");
        if let Err(message) =
            cancel_pending_web_runtime_change().and_then(|()| set_web_runtime_removed(false))
        {
            self.plugin_settings_action_errors.insert("cef", message);
        }
        self.refresh_web_runtime_views_in_every_window(cx);
    }

    /// Settings > Browser's Uninstall (CDXC:CefRuntime 2026-12-08 in
    /// app/helpers/web_runtime_removed.rs): remembers the uninstall, then removes the runtime and
    /// Chromium's cache now, or at the next launch when Chromium already runs in this process
    /// (it cannot be unloaded, and its helper processes keep loading its files).
    pub(crate) fn uninstall_web_runtime(&mut self, cx: &mut gpui::Context<Self>) {
        self.plugin_settings_action_errors.remove("cef");
        let result = self.uninstall_web_runtime_files();
        support_logs::append_always(
            support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.cefRuntime.uninstalled",
            serde_json::json!({
                "atNextLaunch": self.web_runtime_started_in_process(),
                "error": result.as_ref().err(),
            }),
        );
        if let Err(message) = result {
            self.plugin_settings_action_errors.insert("cef", message);
        }
        self.refresh_web_runtime_views_in_every_window(cx);
    }

    fn uninstall_web_runtime_files(&mut self) -> Result<(), String> {
        if matches!(web_runtime_state(), WebRuntimeState::Installing(_))
            || self.plugin_settings_action_progress.contains_key("cef")
        {
            return Err("The web runtime is being installed.".to_string());
        }
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            if cef_component_window::cef_runtime_is_bundled() {
                return Err(
                    "This build carries its own web runtime, which cannot be uninstalled."
                        .to_string(),
                );
            }
            set_web_runtime_removed(true)?;
            // A download that was already on its way finishes into nothing.
            self.cef_component_install_generation =
                self.cef_component_install_generation.wrapping_add(1);
            if self.web_runtime_started_in_process() {
                return mark_pending_web_runtime_change(PendingWebRuntimeChange::Uninstall);
            }
            cef_component_window::remove_cef_component_fully()?;
            crate::app::helpers::web_runtime_removed::remove_web_runtime_cache()?;
            set_web_runtime_download_failure(None);
            set_web_runtime_state(
                if cef_component_window::configure_cef_framework_path_for_process() {
                    WebRuntimeState::Installed
                } else {
                    WebRuntimeState::NotInstalled
                },
            );
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        Err("The web runtime is not available on this platform.".to_string())
    }

    /// The web views that waited for the runtime create their pages now, which starts CEF: the
    /// modal or extension popup that was waiting, the active web workarea view, and the Browser.
    fn resume_web_views_after_install(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gpui_app_modal_deferred_for_cef_kind().is_some() {
            self.request_cef_runtime(cx);
        }
        self.retry_titlebar_extension_popup_after_cef_ready(cx);
        self.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
        if self.active_mode == TitlebarMode::Browser
            && self
                .project_editor_shell
                .is_mode_awake(TitlebarMode::Browser)
        {
            self.ensure_active_browser_surface(cx);
        }
        self.reload_open_project_browser_tabs_on_startup(cx);
        self.update_active_mode_cef_child_visibility(cx);
    }

    /// `refresh_web_runtime_views` here and in every other open workspace window: a download runs
    /// once for the whole app, and each window shows its progress, failure and Try again.
    fn refresh_web_runtime_views_in_every_window(&mut self, cx: &mut gpui::Context<Self>) {
        self.refresh_web_runtime_views(cx);
        crate::app::workspace_windows::repaint_web_runtime_views_in_other_windows(
            cx.entity_id(),
            cx,
        );
    }

    /// Redraws everything that shows the runtime's state: the web views' cards, the Settings row
    /// and the dialog of a modal waiting for the runtime.
    pub(crate) fn refresh_web_runtime_views(&mut self, cx: &mut gpui::Context<Self>) {
        self.republish_updates_for_web_runtime(cx);
        // The Plugins status measures the installed component on disk, so it is only rebuilt
        // while something that shows it (Settings) is open.
        if self.app_modal_window.is_some()
            || self.native_app_modal.is_some()
            || self.settings_window.is_some()
        {
            self.refresh_gpui_plugins_modal(cx);
        }
        self.refresh_web_runtime_modal_prompt(cx);
        self.sync_visual_page_modal_with_web_runtime(cx);
        // The views that need the built-in browser hide or come back with an uninstall or install
        // (CDXC:CefRuntime 2026-12-08 in app/workarea/view_visibility.rs).
        self.move_off_view_hidden_just_now(cx);
        cx.notify();
    }
}
