// Launch-time CEF install and start: a missing runtime is downloaded right after launch, an
// installed one is warmed up a few seconds after launch, and a web view about to be shown starts
// it sooner (app/helpers/web_runtime.rs).

use futures::StreamExt as _;

use crate::app::core::*;
use crate::app::helpers::source_server::*;
use crate::app::helpers::web_runtime::*;
use crate::app::helpers::web_runtime::*;
use crate::app::helpers::web_runtime_removed::*;
use crate::app::model::app_modal_kind::*;
use crate::cef;
use crate::prelude::*;
use crate::support_logs;
use crate::support_logs::*;

/// How long after the first window's first frame an installed web runtime is started, so its
/// start (which holds the app while Chromium initializes) lands after launch has settled.
const WEB_RUNTIME_WARM_UP_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
/// Pause since the last user keystroke or click before background CEF warm-up takes the UI thread,
/// so warm-up does not freeze typing right after launch.
const WEB_RUNTIME_WARM_UP_IDLE_GAP: std::time::Duration = std::time::Duration::from_millis(1_500);
/// Upper bound on deferring background CEF warm-up while the user keeps interacting continuously.
const WEB_RUNTIME_WARM_UP_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(12);
const WEB_RUNTIME_WARM_UP_IDLE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// An app-modal open that arrived before CEF was ready.
pub(crate) struct GpuiAppModalOpenDeferredForCef {
    modal: GpuiAppModalKind,
    open_message: serde_json::Value,
}

impl GhostexGpuiApp {
    /// CEF starts on the first browser-creation signal, which a web view about to be shown sends
    /// (a Browser tab, a web workarea view, an extension popup or modal, Files' browser area, the
    /// chat's page window), including one restored at launch; when it is installed, a few seconds
    /// after launch (`warm_up_web_runtime_after_launch`); and when it was missing, once its
    /// download is in (`install_web_runtime_after_launch`).
    pub(crate) fn begin_deferred_cef_startup(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store_load_remote_recent_projects(cx);
        if let Some(mut demand) = cef::take_runtime_demand_receiver() {
            // Every open window answers the signal, and the listener outlives the window that
            // took it (app/workspace_windows/).
            let app: &gpui::App = cx;
            app.spawn(async move |cx| {
                while demand.next().await.is_some() {
                    cx.update(crate::app::workspace_windows::request_cef_runtime_in_every_window);
                }
            })
            .detach();
            // The demand receiver is taken once per process, so this runs for the first window.
            // A Windows Reinstall asked for while the runtime ran removed it at launch
            // (app/helpers/web_runtime_pending.rs); it is downloaded again now.
            if crate::app::helpers::web_runtime_pending::take_reinstall_after_launch() {
                self.install_web_runtime(false, cx);
            } else {
                self.install_web_runtime_after_launch(cx);
            }
            Self::warm_up_web_runtime_after_launch(cx);
        }
    }

    /// CDXC:CefRuntime 2026-12-03 DECISION:
    /// User (Q5978, "Yes, all platforms"): Chromium is required, so when it is missing (first launch, or a release that needs a new CEF version) it downloads by itself in the background right after the first window's first frame, while first-run onboarding is on screen, on macOS, Windows and Linux alike (no platform gate: Linux's launcher used to install it before the app started). Nothing asks or shows a size; web views say the browser component is loading until it is in, and a failed download is retried on a backoff while the web views say it failed, with a Try again link (CDXC:CefRuntime 2026-12-03 on `retry_web_runtime_download_later` in app/web_runtime_install.rs). Once per launch, from the first window. A build without a sealed component manifest (a development build without a bundled runtime) has nothing to download and is left alone. Supersedes the 2026-11-10 rule that only a computer that had installed an older runtime downloads the new one at launch. A runtime the user uninstalled in Settings > Browser is not downloaded (CDXC:CefRuntime 2026-12-08 in app/helpers/web_runtime_removed.rs).
    fn install_web_runtime_after_launch(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            if web_runtime_state() != WebRuntimeState::NotInstalled
                || crate::app::helpers::web_runtime_removed::web_runtime_removed()
            {
                return;
            }
            let downloadable = cx.background_executor().spawn(async {
                crate::on_demand_component_store()
                    .ok()
                    .flatten()
                    .is_some_and(|store| store.component("cef").is_some())
            });
            cx.spawn(async move |this, cx| {
                if !downloadable.await {
                    return;
                }
                let _ = this.update(cx, |this, cx| {
                    if web_runtime_state() == WebRuntimeState::NotInstalled {
                        support_logs::append_always(
                            support_logs::GpuiSupportLog::HostLifecycle,
                            "gpui.cefRuntime.installAtLaunch",
                            serde_json::json!({ "sinceLaunchMs": support_logs::ms_since_launch() }),
                        );
                        this.install_web_runtime(false, cx);
                    }
                });
            })
            .detach();
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        let _ = cx;
    }

    /// CDXC:CefRuntime 2026-10-23 DECISION:
    /// User: asked whether to start the web runtime in the background at launch so the first chat page opens fast (the first page waited about 1.5 s for the runtime), "Yes, warm it up at launch". An installed runtime is started `WEB_RUNTIME_WARM_UP_AFTER` the first window's first frame, so it costs launch nothing; a missing runtime is downloaded first and started once it is in (CDXC:CefRuntime 2026-12-03 above, which replaced "left alone" here), and web views still start it on demand when they come first. This supersedes the 2026-09-28 rule that only a web view about to be shown starts it (app/helpers/web_runtime.rs).
    fn warm_up_web_runtime_after_launch(cx: &mut gpui::Context<Self>) {
        if web_runtime_state() != WebRuntimeState::Installed
            || crate::app::helpers::web_runtime_removed::web_runtime_removed()
        {
            return;
        }
        let app: &gpui::App = cx;
        app.spawn(async move |cx| {
            let started = std::time::Instant::now();
            cx.background_executor()
                .timer(WEB_RUNTIME_WARM_UP_AFTER)
                .await;
            while started.elapsed() < WEB_RUNTIME_WARM_UP_MAX_WAIT {
                if web_runtime_state() != WebRuntimeState::Installed {
                    return;
                }
                let active_recently =
                    crate::app::gx_store::client_presence::last_user_interaction_elapsed()
                        .is_some_and(|age| age < WEB_RUNTIME_WARM_UP_IDLE_GAP);
                if !active_recently {
                    break;
                }
                cx.background_executor()
                    .timer(WEB_RUNTIME_WARM_UP_IDLE_POLL)
                    .await;
            }
            if web_runtime_state() != WebRuntimeState::Installed {
                return;
            }
            crate::crash_report::note_cef_trigger("warmUp");
            support_logs::append(
                support_logs::GpuiSupportLog::HostLifecycle,
                "gpui.host.webRuntimeWarmUp",
                serde_json::json!({
                    "pid": std::process::id(),
                    "sinceLaunchMs": support_logs::ms_since_launch(),
                }),
            );
            cx.update(crate::app::workspace_windows::request_cef_runtime_in_every_window);
        })
        .detach();
    }

    /// A web view wants CEF. Starts it when it is installed and not started yet; while it is still
    /// loading or failed, the web views show their card instead (the download runs on its own,
    /// `install_web_runtime_after_launch`).
    pub(crate) fn request_cef_runtime(&mut self, cx: &mut gpui::Context<Self>) {
        if self.cef_runtime_requested || web_runtime_state() != WebRuntimeState::Installed {
            return;
        }
        self.cef_runtime_requested = true;
        crate::crash_report::note_cef_trigger("onDemand");
        self.start_web_runtime(cx);
    }

    /// The modal host creates its page once and does not retry, so an open that lands before CEF is ready is held and replayed instead of showing an empty window. The newest request wins, matching the one-app-modal rule.
    /// While the runtime is still loading the open is held behind a short loading dialog (`open_web_runtime_modal_prompt`), and the modal opens once the runtime is up.
    pub(crate) fn defer_gpui_app_modal_open_for_cef(
        &mut self,
        modal: GpuiAppModalKind,
        open_message: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.app_modal_open_deferred_for_cef = Some(GpuiAppModalOpenDeferredForCef {
            modal,
            open_message,
        });
        if web_runtime_available() {
            self.request_cef_runtime(cx);
        } else {
            self.open_web_runtime_modal_prompt(modal, cx);
        }
    }

    /// The modal waiting for the web runtime, if any.
    pub(crate) fn gpui_app_modal_deferred_for_cef_kind(&self) -> Option<GpuiAppModalKind> {
        self.app_modal_open_deferred_for_cef
            .as_ref()
            .map(|deferred| deferred.modal)
    }

    pub(crate) fn forget_gpui_app_modal_deferred_for_cef(&mut self) {
        self.app_modal_open_deferred_for_cef = None;
    }

    pub(crate) fn open_gpui_app_modal_deferred_for_cef(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(deferred) = self.app_modal_open_deferred_for_cef.as_ref() else {
            return;
        };
        // CDXC:FocusRouting 2026-12-01 (issue #792, PR #937): CEF startup or web runtime
        // download can finish after the user switched to another app. Keep the deferred modal
        // until they return to Ghostex (`open_cef_deferred_modal_held_for_return`).
        if !crate::app::window_activation::may_take_keyboard(cx) {
            crate::app::window_activation::log_held(deferred.modal.modal_id());
            return;
        }
        let Some(deferred) = self.app_modal_open_deferred_for_cef.take() else {
            return;
        };
        // A floating chat page is a native window with its own CEF page, not the extension host.
        if deferred.modal == GpuiAppModalKind::VisualPage {
            self.open_gpui_visual_page_modal(&deferred.open_message, cx);
            return;
        }
        self.open_gpui_app_modal_window_inner(deferred.modal, deferred.open_message, None, cx);
    }

    pub(crate) fn open_cef_deferred_modal_held_for_return(&mut self, cx: &mut gpui::Context<Self>) {
        if cef::context_initialized() && self.app_modal_open_deferred_for_cef.is_some() {
            self.open_gpui_app_modal_deferred_for_cef(cx);
        }
    }
}
