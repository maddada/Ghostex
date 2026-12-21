//! Broadcast mode turning itself on while Ghostex shares this computer's screen (Remote screen),
//! and off again when that sharing stops, if nobody touched the switch in between.
//!
//! OrcDev's "Auto-on" decision is recorded once, in app/screenshot_mode.rs (CDXC:ScreenshotMode
//! 2026-12-16); this is the computer's half of it, and the phone writes `phoneCapture:<phoneId>`
//! the same way. Neither does while Turn on Broadcast mode automatically is off.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY: the marker names this computer by its gxserver's id, which
//! is read off the UI thread. A start and a stop close together could finish their reads in either
//! order, so only the newest change acts, and the id is kept once read. When the id can't be read,
//! sharing still turns Broadcast mode on, as if by hand (no marker), so it stays on until the user
//! turns it off: when in doubt, the screen stays masked.

use std::cell::Cell;
use std::sync::OnceLock;

use crate::GhostexGpuiApp;

/// This computer's gxserver id, once read.
static SERVER_ID: OnceLock<String> = OnceLock::new();

thread_local! {
    /// Bumped by every start or stop of the sharing; a read that finishes after a newer one
    /// started does nothing.
    static LATEST: Cell<u64> = const { Cell::new(0) };
}

impl GhostexGpuiApp {
    /// This computer's screen started (`sharing`) or stopped being shared.
    pub(crate) fn broadcast_follow_remote_screen(
        &mut self,
        sharing: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let ticket = LATEST.with(|latest| {
            latest.set(latest.get() + 1);
            latest.get()
        });
        if let Some(server_id) = SERVER_ID.get() {
            self.apply_remote_screen_broadcast(sharing, Some(server_id.clone()), cx);
            return;
        }
        let server_id = cx
            .background_executor()
            .spawn(async { crate::app::helpers::gpui_local_gxserver_server_id() });
        cx.spawn(async move |this, cx| {
            let server_id = server_id.await.filter(|id| !id.is_empty());
            if let Some(id) = &server_id {
                let _ = SERVER_ID.set(id.clone());
            }
            if LATEST.with(Cell::get) != ticket {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                app.apply_remote_screen_broadcast(sharing, server_id, cx)
            });
        })
        .detach();
    }

    fn apply_remote_screen_broadcast(
        &mut self,
        sharing: bool,
        server_id: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(server_id) = server_id else {
            // No id to own the marker: on as if by hand, and never off by itself.
            if sharing && crate::app::screenshot_mode::auto_on_wanted() {
                self.set_screenshot_mode(true, "remoteScreen:noServerId", cx);
            }
            return;
        };
        let source = format!("remoteScreen:{server_id}");
        if sharing {
            if let Some(patch) = crate::app::screenshot_mode::auto_on_patch(&source) {
                self.handle_gpui_app_modal_update_settings_patch_message(&patch, cx);
            }
        } else if let Some(patch) = crate::app::screenshot_mode::auto_off_patch(&source) {
            self.handle_gpui_app_modal_update_settings_patch_message(&patch, cx);
            self.dispatch_gpui_workspace_action_toast(
                "info",
                "Broadcast mode is off",
                "It turned on while your screen was shared, so it turned off when sharing stopped.",
                cx,
            );
        }
    }
}
