//! When the one-time "Meet Coordinators v2" startup popup opens on desktop and what its buttons do.
//!
//! Checked once per app run via `/api/readCoordinatorsV2Notice`: only shown when this computer
//! already has at least one open coordinator and has not shown the popup before. Marks itself seen
//! immediately when opened via `/api/dismissCoordinatorsV2Notice`. "Look at the numbers" calls
//! `/api/openCoordinatorsV2NumbersPage` and opens the shipped plain-language report Live page.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{AppContext as _, Context};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT, COORDINATORS_V2_INTRO_MODAL_WIDTH,
    CoordinatorsV2IntroCommand, CoordinatorsV2IntroHost, CoordinatorsV2IntroModalConfig,
    GpuiCoordinatorsV2IntroModalWindow,
};

static COORDINATORS_V2_INTRO_CHECKED: AtomicBool = AtomicBool::new(false);

impl GhostexGpuiApp {
    /// Checks once after the sidebar connects whether to show the one-time "Meet Coordinators v2"
    /// startup notice (only for people who already have a coordinator).
    pub(crate) fn maybe_open_coordinators_v2_intro(&mut self, cx: &mut Context<Self>) {
        if COORDINATORS_V2_INTRO_CHECKED.load(Ordering::Relaxed)
            || self.native_sidebar.snapshot.is_none()
            || self.has_open_app_modal()
        {
            return;
        }
        if !crate::app::window_activation::may_take_keyboard(cx) {
            return;
        }
        COORDINATORS_V2_INTRO_CHECKED.store(true, Ordering::Relaxed);
        let request = cx.background_executor().spawn(async move {
            crate::app::helpers::gpui_gxserver_rpc_result(
                "/api/readCoordinatorsV2Notice",
                &json!({}),
                Duration::from_secs(6),
            )
        });
        cx.spawn(async move |this, cx| {
            let Ok(value) = request.await else {
                // Transient startup failure before daemon answers; do not retry every frame.
                return;
            };
            if value.get("show").and_then(Value::as_bool) != Some(true) {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                if app.has_open_app_modal() {
                    COORDINATORS_V2_INTRO_CHECKED.store(false, Ordering::Relaxed);
                    return;
                }
                // Shown is answered: mark seen immediately so it never opens again.
                cx.background_executor()
                    .spawn(async move {
                        let _ = crate::app::helpers::gpui_gxserver_rpc_result(
                            "/api/dismissCoordinatorsV2Notice",
                            &json!({}),
                            Duration::from_secs(6),
                        );
                    })
                    .detach();
                app.open_coordinators_v2_intro_live(cx);
            });
        })
        .detach();
    }

    fn open_coordinators_v2_intro_live(&mut self, cx: &mut Context<Self>) {
        let config = CoordinatorsV2IntroModalConfig {
            palette: self.gpui_native_dialog_palette(),
        };
        let host: CoordinatorsV2IntroHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                CoordinatorsV2IntroCommand::LookAtNumbers => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    app.open_coordinators_v2_numbers_page(cx);
                }
                CoordinatorsV2IntroCommand::Dismiss => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    cx.notify();
                }
            });
        self.open_coordinators_v2_intro_window(config, host, cx);
    }

    /// `ghostex debug show-modal coordinators-v2-intro`: opens a safe preview without marking the
    /// one-time notice seen.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn open_coordinators_v2_intro_preview(&mut self, cx: &mut Context<Self>) {
        let config = CoordinatorsV2IntroModalConfig {
            palette: self.gpui_native_dialog_palette(),
        };
        let host: CoordinatorsV2IntroHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                CoordinatorsV2IntroCommand::LookAtNumbers => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    app.open_coordinators_v2_numbers_page(cx);
                }
                CoordinatorsV2IntroCommand::Dismiss => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    cx.notify();
                }
            });
        self.open_coordinators_v2_intro_window(config, host, cx);
    }

    pub(crate) fn open_coordinators_v2_numbers_page(&mut self, cx: &mut Context<Self>) {
        let request = cx.background_executor().spawn(async move {
            crate::app::helpers::gpui_gxserver_rpc_result(
                "/api/openCoordinatorsV2NumbersPage",
                &json!({}),
                Duration::from_secs(10),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |app, cx| match result {
                Ok(value) => {
                    let url = value
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let title = value
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Coordinators v2: look at the numbers")
                        .to_string();
                    if !url.is_empty() {
                        app.open_gpui_visual_page_modal(
                            &json!({
                                "type": "open",
                                "modal": "visualPage",
                                "url": url,
                                "title": title,
                            }),
                            cx,
                        );
                    }
                }
                Err(error) => {
                    app.dispatch_gpui_app_modal_toast(
                        "error",
                        "Could not open numbers page",
                        &error,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn open_coordinators_v2_intro_window(
        &mut self,
        config: CoordinatorsV2IntroModalConfig,
        host: CoordinatorsV2IntroHost,
        cx: &mut Context<Self>,
    ) {
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.open_native_app_modal(
                    GpuiAppModalKind::CoordinatorsV2Intro,
                    COORDINATORS_V2_INTRO_MODAL_WIDTH,
                    COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT,
                    move |window, cx| {
                        cx.new(|cx| {
                            GpuiCoordinatorsV2IntroModalWindow::new(config, host, window, cx)
                        })
                    },
                    cx,
                );
            });
        });
    }
}
