//! The cards that take web pages back to windowed drawing when Windowless web views has trouble:
//! "Web pages switched back" after an automatic switch-back, and "Use the older page drawing?"
//! from the Browser's ⋯ menu (CDXC:CefRuntime 2026-12-17 DECISION in cef/windowless_pages.rs,
//! which holds the user's picks on the "Windowless web views on by default?" page). They wait in
//! the notice modal (CDXC:AppModal 2026-11-08 in window/notice_modal.rs), so they cannot be missed.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    InteractiveElement as _, IntoElement as _, MouseButton, MouseDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::app::helpers::{chrome_ink, glass_clear, workspace_background_color};
use crate::app::window::toast::{GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel};
use crate::*;

/// Ensures the "Web pages switched back" notice modal is shown at most once per run.
static SWITCHED_BACK_CARD_SHOWN: AtomicBool = AtomicBool::new(false);

fn notice(
    id: &str,
    level: GpuiAppToastLevel,
    title: &str,
    message: &str,
    label: &'static str,
    close_label: &'static str,
    turn_on: Option<bool>,
) -> GpuiAppToast {
    GpuiAppToast {
        id: id.to_string(),
        level,
        title: title.to_string(),
        description: Some(message.to_string()),
        copy_text: None,
        action: Some(GpuiAppToastAction::WindowlessRestart {
            label,
            close_label,
            turn_on,
        }),
        loading: false,
        persistent: true,
        duration_ms: 0,
        epoch: 0,
    }
}

/// No Windowless page drew a frame in time: saves the setting off and offers the restart that
/// applies it.
pub(crate) fn web_pages_stayed_blank(cx: &mut gpui::App) {
    let Some((_, app)) = crate::app::workspace_windows::active_workspace_window(cx) else {
        return;
    };
    let _ = app.update(cx, |app, cx| {
        // Save before the once-per-run card guard: the user may have turned the switch back on
        // after an earlier card in this run. When the save fails, Restart Now says so instead of
        // restarting.
        let _ = app.save_windowless(false, cx);
        if SWITCHED_BACK_CARD_SHOWN.swap(true, Ordering::AcqRel) {
            return;
        }
        app.app_notice_push(
            notice(
                "windowless-web-views-blank",
                GpuiAppToastLevel::Warning,
                ghostex_i18n::tr("Web pages switched back"),
                ghostex_i18n::tr(
                    "Ghostex had trouble drawing web pages, so it uses the older way after a restart.",
                ),
                ghostex_i18n::tr("Restart Now"),
                ghostex_i18n::tr("Later"),
                None,
            ),
            cx,
        );
    });
}

/// Arms the process-wide watcher for repeated Chromium GPU helper crashes (idempotent).
pub(crate) fn watch_gpu_losses(cx: &mut gpui::App) {
    cef::watch_for_repeated_losses(
        cx,
        web_pages_paused_after_gpu_loss,
        pause_kept_pages_after_later_gpu_loss,
    );
}

/// Chromium's GPU process kept crashing with Windowless web views on: pauses windowless web pages
/// for the rest of this run (keeping any page with unsaved typed text open while it still draws,
/// stopping reloads, and closing other live browsers so Chromium stops respawning the crashing
/// helper even after Later), saves the setting off, and shows the existing "Web pages switched
/// back" notice card.
pub(crate) fn web_pages_paused_after_gpu_loss(cx: &mut gpui::App) {
    cef::pause_gpu_pages();
    crate::app::element::cef_surface::pause_all_windowless_surfaces(cx);
    crate::app::element::sign_in_window::pause_all_sign_in_windows(cx);
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    crate::app::element::offscreen_page::pause_all_offscreen_pages(cx);
    web_pages_stayed_blank(cx);
    cx.refresh_windows();
}

/// Another GPU helper crash happened after windowless pages were already paused: closes any page
/// that was kept open because it held unsaved typed text so no crash loop continues.
pub(crate) fn pause_kept_pages_after_later_gpu_loss(cx: &mut gpui::App) {
    crate::app::element::cef_surface::pause_all_windowless_surfaces(cx);
    cx.refresh_windows();
}

/// Restarts Ghostex from a paused web page's Restart button; saves `windowlessWebViews = false`
/// first if the earlier switch-back save did not land.
pub(crate) fn restart_after_gpu_pause(cx: &mut gpui::App) {
    if !cef::windowless_setting_saved_as(false)
        && let Some((_, app)) = crate::app::workspace_windows::active_workspace_window(cx)
    {
        let _ = app.update(cx, |app, cx| {
            app.windowless_save_and_restart(Some(false), cx);
        });
        return;
    }
    cx.defer(|cx| cx.dispatch_action(&RestartGhostexGpui));
}

/// Quiet one-line replacement shown where a paused web page stood after repeated GPU helper
/// crashes, with a Restart button and no second modal card.
pub(crate) fn render_paused_web_page(
    id: impl Into<gpui::ElementId>,
    button_id: impl Into<gpui::ElementId>,
) -> gpui::AnyElement {
    let ink = chrome_ink();
    div()
        .id(id)
        .flex()
        .flex_row()
        .flex_wrap()
        .flex_1()
        .size_full()
        .min_w_0()
        .min_h_0()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .p(px(16.0))
        .bg(glass_clear(workspace_background_color()))
        .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(
            div()
                .text_size(px(13.0))
                .text_color(ink.opacity(0.65))
                .child(ghostex_i18n::tr("Web pages come back after a restart")),
        )
        .child(
            div()
                .id(button_id)
                .flex_shrink_0()
                .child(
                    crate::app::render::sleeping_card::view_card_button(ghostex_i18n::tr(
                        "Restart",
                    ))
                    .h(px(28.0))
                    .px(px(12.0)),
                )
                .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                    restart_after_gpu_pause(cx);
                }),
        )
        .into_any_element()
}

impl GhostexGpuiApp {
    /// A card's button: saves the switch as `turn_on` says, then restarts Ghostex. The save writes
    /// the settings file before it returns, so the restarted app reads it.
    pub(crate) fn windowless_save_and_restart(
        &mut self,
        turn_on: Option<bool>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(enabled) = turn_on
            && !self.save_windowless(enabled, cx)
        {
            // A restart now would come back drawing pages the same way.
            self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    id: format!("gpui-app-toast-{}", self.app_toast_id_counter),
                    level: GpuiAppToastLevel::Error,
                    title: "Settings not saved".to_string(),
                    description: Some(
                        "Ghostex could not save the change, so it did not restart. Try again from Settings > Browser > Pages.".to_string(),
                    ),
                    copy_text: None,
                    action: None,
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    epoch: 0,
                },
                cx,
            );
            return;
        }
        // Deferred: dispatched while a window is mid-update, the restart is dropped.
        cx.defer(|cx| cx.dispatch_action(&RestartGhostexGpui));
    }

    /// Saves the switch; false when the settings file does not hold the new value afterwards (the
    /// save writes the file before it returns, and logs a failure instead of returning it).
    fn save_windowless(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) -> bool {
        self.handle_gpui_app_modal_update_settings_patch_message(
            &serde_json::json!({
                "patch": cef::windowless_patch(enabled),
                "source": "windowless-switch-back",
                "type": "updateSettingsPatch",
            }),
            cx,
        );
        cef::windowless_setting_saved_as(enabled)
    }

    /// After a start that switched Windowless back (its last starts did not finish), once.
    pub(crate) fn show_windowless_switched_back_card(&mut self, cx: &mut gpui::Context<Self>) {
        if !cef::take_switched_back() {
            return;
        }
        self.app_notice_push(
            notice(
                "windowless-web-views-switched-back",
                GpuiAppToastLevel::Warning,
                ghostex_i18n::tr("Web pages switched back"),
                ghostex_i18n::tr(
                    "Ghostex had trouble drawing web pages, so it uses the older way now.",
                ),
                ghostex_i18n::tr("Try Again"),
                ghostex_i18n::tr("OK"),
                Some(true),
            ),
            cx,
        );
    }

    /// The Browser's ⋯ menu "Page looks wrong?" row: asks, then turns Windowless web views off and
    /// restarts. Open tabs come back after the restart.
    pub(crate) fn confirm_older_page_drawing(&mut self, cx: &mut gpui::Context<Self>) {
        self.app_notice_push(
            notice(
                "windowless-web-views-turn-off",
                GpuiAppToastLevel::Info,
                "Use the older page drawing?",
                "Web pages go back to how Ghostex drew them before. Ghostex restarts to switch.",
                "Switch and Restart",
                "Cancel",
                Some(false),
            ),
            cx,
        );
    }
}
