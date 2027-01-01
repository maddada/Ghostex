//! What a capture does when macOS has not given Ghostex the screen yet: the small notice whose
//! Allow opens the right list (app/mac_permissions/notice.rs), or whose Restart is all it still
//! takes.
//!
//! CDXC:GhostexCapture 2026-10-16 WHY:
//! A Discord user reported every Capture button crashing Ghostex on their Mac. macOS's own request
//! (`CGRequestScreenCaptureAccess`) ran inside the click's app update, so anything macOS delivered
//! while it showed its prompt reached GPUI with the app already borrowed. Nothing here asks macOS
//! any more (its prompt shows only the first time, and it sends the user to System Settings
//! anyway); whatever calls it again must do so from a task of its own, after the click's update.

use ghostex_gx_protocol::mac_permissions::MacPermissionId;
use gpui::Context;

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(super) fn ask_ghostex_capture_screen_access(&mut self, cx: &mut Context<Self>) {
        self.offer_mac_permission(MacPermissionId::Screenshots, cx);
    }
}
