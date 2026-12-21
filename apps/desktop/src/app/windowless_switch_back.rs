//! The cards that take web pages back to windowed drawing when Windowless web views has trouble:
//! "Web pages switched back" after an automatic switch-back, and "Use the older page drawing?"
//! from the Browser's ⋯ menu (CDXC:CefRuntime 2026-12-17 DECISION in cef/windowless_pages.rs,
//! which holds the user's picks on the "Windowless web views on by default?" page). They wait in
//! the notice modal (CDXC:AppModal 2026-11-08 in window/notice_modal.rs), so they cannot be missed.

use crate::app::window::toast::{GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel};
use crate::*;

const SWITCHED_BACK_TITLE: &str = "Web pages switched back";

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
        // When the save fails, Restart Now says so instead of restarting.
        let _ = app.save_windowless(false, cx);
        app.app_notice_push(
            notice(
                "windowless-web-views-blank",
                GpuiAppToastLevel::Warning,
                SWITCHED_BACK_TITLE,
                "Ghostex had trouble drawing web pages, so it uses the older way after a restart.",
                "Restart Now",
                "Later",
                None,
            ),
            cx,
        );
    });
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
                SWITCHED_BACK_TITLE,
                "Ghostex had trouble drawing web pages, so it uses the older way now.",
                "Try Again",
                "OK",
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
