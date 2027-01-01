//! What follows onboarding once it closes: the "How Ghostex works" window
//! (window/ghostex_way_modal/), from a draw with Ghostex in front and nothing else open
//! (render/root.rs, and `release_popups_held_for_return` when the user comes back). It also opens
//! from the sidebar menu's Ghostex rows and Quick Access. Also remembers that onboarding was hidden
//! while Settings is open.
//!
//! CDXC:Onboarding 2026-12-27 DECISION:
//! User, after a day's build without it: "i want a simpler page that explains coordinators like the one we had before. i dont know why u removed it ... please bring back maybe simplify a tiny bit focus on 1 flow". So it opens after setup again (first asked for in the onboarding v2 brief, 2026-12-09), and keeps its menu row. It is a GPUI window, not a Live page (CDXC:Onboarding 2026-12-12 in window/ghostex_way_modal/window.rs).
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AppContext as _, Context};

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    GHOSTEX_WAY_MODAL_HEIGHT, GHOSTEX_WAY_MODAL_WIDTH, GhostexWayCommand, GhostexWayHost,
    GpuiGhostexWayModalWindow,
};

static WAY_PAGE_PENDING: AtomicBool = AtomicBool::new(false);
/// Onboarding's window is hidden, not closed, while Settings is open from it
/// (native_app_modal_lifecycle.rs); Settings closing shows it again.
static ONBOARDING_HIDDEN_FOR_SETTINGS: AtomicBool = AtomicBool::new(false);

/// Onboarding finished: open the page.
pub(crate) fn queue_onboarding_wrap_up() {
    WAY_PAGE_PENDING.store(true, Ordering::Relaxed);
}

/// The page is still to open: something holds it back, or Ghostex isn't in front.
pub(crate) fn onboarding_wrap_up_pending() -> bool {
    WAY_PAGE_PENDING.load(Ordering::Relaxed)
}

pub(crate) fn note_onboarding_hidden_for_settings() {
    ONBOARDING_HIDDEN_FOR_SETTINGS.store(true, Ordering::Relaxed);
}

/// True once: the hidden onboarding window is due back.
pub(crate) fn take_onboarding_hidden_for_settings() -> bool {
    ONBOARDING_HIDDEN_FOR_SETTINGS.swap(false, Ordering::Relaxed)
}

/// Onboarding closed for good (finished, skipped or its window gone).
pub(crate) fn forget_onboarding_hidden_for_settings() {
    ONBOARDING_HIDDEN_FOR_SETTINGS.store(false, Ordering::Relaxed);
}

/// The window's native view, for `ghostex_capture::platform`'s hide and show.
fn native_view(
    window: gpui::WindowHandle<gpui_component::Root>,
    cx: &mut gpui::App,
) -> Option<usize> {
    window
        .update(cx, |_, window, _| {
            crate::app::helpers::cef_parent_native_view(window)
                .ok()
                .map(|native| native as usize)
        })
        .ok()
        .flatten()
}

impl GhostexGpuiApp {
    /// CDXC:Onboarding 2026-12-09 DECISION:
    /// User (onboarding v2 brief): "Going to Settings must not close onboarding. Onboarding stays open, or resumes where you were." Settings opening over onboarding (any way it opens) hides onboarding's window, still running on the screen it was on, and Settings closing shows it again, as a hidden Live page comes back (app/visual_page_hidden.rs). Supersedes 2026-11-11's Add Project queued after Settings, which assumed setup ended there.
    pub(crate) fn hide_onboarding_for_settings(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self
            .native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == crate::app::model::GpuiAppModalKind::Onboarding)
            .map(|modal| modal.window)
        else {
            return;
        };
        if let Some(native) = native_view(window, cx) {
            crate::app::ghostex_capture::platform::detach_from_parent(native);
            crate::app::ghostex_capture::platform::hide_window(native);
            note_onboarding_hidden_for_settings();
        }
    }

    /// Settings closed: onboarding, hidden for it, comes back. False when there is none.
    pub(crate) fn show_onboarding_hidden_for_settings(&mut self, cx: &mut Context<Self>) -> bool {
        if !take_onboarding_hidden_for_settings() {
            return false;
        }
        let Some(window) = self
            .native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == crate::app::model::GpuiAppModalKind::Onboarding)
            .map(|modal| modal.window)
        else {
            return false;
        };
        let Some(native) = native_view(window, cx) else {
            return false;
        };
        let take_focus = crate::app::window_activation::may_take_keyboard(cx);
        // On macOS `show_window(native, false)` would order it over another app; attaching it
        // below orders it with the main window instead.
        if take_focus || !cfg!(target_os = "macos") {
            crate::app::ghostex_capture::platform::show_window(native, take_focus);
        }
        let main_window_native_view = self.parent_ns_view;
        let _ = window.update(cx, |_, window, _| {
            crate::app::window::attach_gpui_app_modal_window_to_main_window(
                window,
                main_window_native_view,
            );
        });
        true
    }

    /// Opens the page onboarding left to show.
    pub(crate) fn maybe_run_onboarding_wrap_up(&mut self, cx: &mut Context<Self>) {
        if !WAY_PAGE_PENDING.load(Ordering::Relaxed) {
            return;
        }
        if self.has_open_app_modal()
            || !self.app_notices.queue.is_empty()
            || !crate::app::window_activation::may_take_keyboard(cx)
        {
            return;
        }
        WAY_PAGE_PENDING.store(false, Ordering::Relaxed);
        self.open_ghostex_way_modal(cx);
    }

    /// Opens "How Ghostex works" (window/ghostex_way_modal/), also `ghostex debug show-modal
    /// ghostex-way`. A window of the app's own, sized to fit the screen; it writes nothing.
    pub(crate) fn open_ghostex_way_modal(&mut self, cx: &mut Context<Self>) {
        let palette = self.gpui_native_dialog_palette();
        let host: GhostexWayHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                GhostexWayCommand::Close => {
                    app.release_native_app_modal_window(GpuiAppModalKind::GhostexWay, cx);
                    cx.notify();
                }
            });
        let (width, height) = self.gpui_native_modal_size_on_screen(
            gpui::size(
                gpui::px(GHOSTEX_WAY_MODAL_WIDTH),
                gpui::px(GHOSTEX_WAY_MODAL_HEIGHT),
            ),
            cx,
        );
        // Its entrance and typing follow Reduce Motion and Panel animations, as popups do.
        let motion =
            !cx.reduce_motion() && !crate::app::panel_motion::panel_motion_duration().is_zero();
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.open_native_app_modal(
                    GpuiAppModalKind::GhostexWay,
                    width,
                    height,
                    move |window, cx| {
                        cx.new(|cx| {
                            let background = cx.background_executor().clone();
                            GpuiGhostexWayModalWindow::new(
                                palette,
                                host,
                                motion,
                                move |id| async move {
                                    crate::app::helpers::window_art::fetch_artwork_with(
                                        id,
                                        palette.light,
                                        Some(&background),
                                    )
                                    .await
                                },
                                |name| async move {
                                    let answer = crate::app::gx_store::gx_rpc(
                                        None,
                                        "/api/ghostexWayAsset",
                                        serde_json::json!({ "name": name }),
                                    )
                                    .await
                                    .ok()?;
                                    let encoded = answer.get("bytesBase64")?.as_str()?;
                                    base64::Engine::decode(
                                        &base64::engine::general_purpose::STANDARD,
                                        encoded,
                                    )
                                    .ok()
                                },
                                window,
                                cx,
                            )
                        })
                    },
                    cx,
                );
            });
        });
    }
}
