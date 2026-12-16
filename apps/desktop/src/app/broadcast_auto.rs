//! Broadcast mode turning itself on while Ghostex shares this computer's screen (Remote screen),
//! and off again when that sharing stops, if nobody touched the switch in between.
//!
//! CDXC:ScreenshotMode 2026-12-16 DECISION:
//! OrcDev ("Auto-on"): "When Ghostex shares this computer's screen, and when the phone records or mirrors its screen. Not on OBS guesses." This is the computer's half; the phone writes `phoneCapture:<phoneId>` the same way (the phone's src/settingsSync/). It never turns off a switch the user turned on: the marker `screenshotModeAuto` says who turned it on, and a change by hand clears it (`screenshot_mode::settle_auto_marker`).
//! SEE-ALSO: apps/desktop/src/app/screenshot_mode.rs (`auto_on_patch`, `auto_off_patch`), apps/desktop/src/app/remote_screen_state.rs (where sharing starts and stops).

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// This computer's screen started (`sharing`) or stopped being shared.
    pub(crate) fn broadcast_follow_remote_screen(
        &mut self,
        sharing: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // The marker names this computer by its gxserver's id, read off the UI thread.
        let server_id = cx
            .background_executor()
            .spawn(async { crate::app::helpers::gpui_local_gxserver_server_id() });
        cx.spawn(async move |this, cx| {
            let source = format!("remoteScreen:{}", server_id.await.unwrap_or_default());
            let _ = this.update(cx, |app, cx| {
                if sharing {
                    if let Some(patch) = crate::app::screenshot_mode::auto_on_patch(&source) {
                        app.handle_gpui_app_modal_update_settings_patch_message(&patch, cx);
                    }
                } else if let Some(patch) = crate::app::screenshot_mode::auto_off_patch(&source) {
                    app.handle_gpui_app_modal_update_settings_patch_message(&patch, cx);
                    app.dispatch_gpui_workspace_action_toast(
                        "info",
                        "Broadcast mode is off",
                        "It turned on while your screen was shared, so it turned off when sharing stopped.",
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}
