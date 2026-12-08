//! When "Ghostex in one minute" opens on the desktop and what its buttons do. The window itself is
//! `app/window/ghostex_tour_modal.rs`.
//!
//! It opens once when setup finishes (`queue_ghostex_tour_after_setup`, from onboarding's Finish),
//! as soon as what setup opened next (Add Project, Settings, the theme editor) has closed and
//! Ghostex is in front, and any time from Help's "Ghostex in one minute" row. Setup runs once, so
//! the queue needs no saved flag; quitting before it shows skips it, and Help still has it.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AppContext as _, Context};

use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_open_external_http_url;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    GHOSTEX_TOUR_MODAL_INITIAL_HEIGHT, GHOSTEX_TOUR_MODAL_WIDTH, GHOSTEX_TOUR_VIDEO_URL,
    GhostexTourCommand, GhostexTourHost, GhostexTourModalConfig, GpuiGhostexTourModalWindow,
};

/// Setup just finished and the tour has not opened yet.
static GHOSTEX_TOUR_AFTER_SETUP: AtomicBool = AtomicBool::new(false);

impl GhostexGpuiApp {
    /// Onboarding's Finish: show the tour once whatever setup opens next is done.
    pub(crate) fn queue_ghostex_tour_after_setup(&mut self) {
        GHOSTEX_TOUR_AFTER_SETUP.store(true, Ordering::Relaxed);
    }

    /// Opens the tour queued by setup once no other dialog is open and Ghostex is in front.
    pub(crate) fn maybe_open_ghostex_tour_after_setup(&mut self, cx: &mut Context<Self>) {
        if !GHOSTEX_TOUR_AFTER_SETUP.load(Ordering::Relaxed)
            || self.native_sidebar.snapshot.is_none()
            || self.has_open_app_modal()
            || !crate::app::window_activation::may_take_keyboard(cx)
        {
            return;
        }
        GHOSTEX_TOUR_AFTER_SETUP.store(false, Ordering::Relaxed);
        self.open_ghostex_tour(cx);
    }

    /// Help's "Ghostex in one minute" row, and setup's one showing.
    pub(crate) fn open_ghostex_tour(&mut self, cx: &mut Context<Self>) {
        let config = GhostexTourModalConfig {
            palette: self.gpui_native_dialog_palette(),
        };
        let host: GhostexTourHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                GhostexTourCommand::WatchVideo => {
                    if let Err(error) = gpui_open_external_http_url(GHOSTEX_TOUR_VIDEO_URL) {
                        app.dispatch_gpui_app_modal_toast(
                            "error",
                            "Couldn't open your web browser",
                            &error,
                            cx,
                        );
                    }
                }
                GhostexTourCommand::Dismiss => {
                    app.release_native_app_modal_window(GpuiAppModalKind::GhostexTour, cx);
                    cx.notify();
                }
            });
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.open_native_app_modal(
                    GpuiAppModalKind::GhostexTour,
                    GHOSTEX_TOUR_MODAL_WIDTH,
                    GHOSTEX_TOUR_MODAL_INITIAL_HEIGHT,
                    move |window, cx| {
                        cx.new(|cx| GpuiGhostexTourModalWindow::new(config, host, window, cx))
                    },
                    cx,
                );
            });
        });
    }
}
