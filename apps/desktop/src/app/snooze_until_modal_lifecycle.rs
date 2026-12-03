//! Open and answer the Snooze until window, the Snooze submenu's Pick a time… row.
//! SEE-ALSO: apps/desktop/src/app/window/snooze_until_modal.rs (the window and its decision record),
//! packages/gx-core/src/sidebar_menu/session.rs (`SNOOZE_PICK_TIME_ACTION`).
use crate::app::window::*;
use crate::*;

impl GhostexGpuiApp {
    /// The row's command: `{ type: "sessionAction", action: "snoozePickTime", sessionId }`. True
    /// when it was that command, whether or not the window could open.
    pub(crate) fn gx_store_run_snooze_pick_time(
        &mut self,
        command: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command["type"] != "sessionAction"
            || command["action"] != ghostex_gx_core::SNOOZE_PICK_TIME_ACTION
        {
            return false;
        }
        if let Some(session_id) = command["sessionId"].as_str() {
            let message = serde_json::json!({ "sessionId": session_id });
            self.open_gpui_snooze_until_modal(&message, cx);
        }
        true
    }

    /// Opens the window for `sessionId`.
    pub(crate) fn open_gpui_snooze_until_modal(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session_id) = message
            .get("sessionId")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .map(str::to_string)
        else {
            return;
        };
        let session_title = self
            .native_sidebar_session_row(&session_id)
            .map(|row| row.title().to_string());
        let config = SnoozeUntilModalConfig {
            session_title,
            palette: self.gpui_native_dialog_palette(),
        };
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_gpui_snooze_until_modal_command(&session_id, command, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::SnoozeUntil,
            SNOOZE_UNTIL_MODAL_WIDTH,
            SNOOZE_UNTIL_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiSnoozeUntilModalWindow::new(config, host, window, cx))
            },
            cx,
        );
    }

    /// Snooze posts the same `snoozeSession` call a preset ends in (gx_store/sidebar_snooze.rs),
    /// through the sidebar's dispatcher, so it sleeps the chat and offers Undo like a preset.
    fn handle_gpui_snooze_until_modal_command(
        &mut self,
        session_id: &str,
        command: SnoozeUntilModalCommand,
        cx: &mut gpui::Context<Self>,
    ) {
        if let SnoozeUntilModalCommand::Snooze { wake_ms } = command {
            self.dispatch_native_sidebar_command(
                serde_json::json!({
                    "type": "snoozeSession",
                    "sessionId": session_id,
                    "snoozedUntil": ghostex_gx_core::iso_string_from_ms(wake_ms),
                }),
                cx,
            );
        }
        self.release_native_app_modal_window(GpuiAppModalKind::SnoozeUntil, cx);
    }
}
