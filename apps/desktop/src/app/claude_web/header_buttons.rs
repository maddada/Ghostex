//! What a session click does while Claude or Grok Bot is on. Their buttons are the rail's
//! (app/sidebar_rail/), and the work area header has none (CDXC:Sidebar 2026-12-07 in gx-core
//! sidebar_rail.rs).
//!
//! CDXC:Extensions 2026-10-25 DECISION:
//! User (2026-10-25): clicking a session in the sidebar while Claude is on turns Claude off and shows the session. Grok Bot works the same way (claude_web/place.rs).

use crate::app::core::*;
use crate::prelude::*;

impl GhostexGpuiApp {
    /// A session click: turns Claude or Grok Bot off so the session shows. Returns whether one was on.
    pub(crate) fn close_sidebar_extension_view(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.turn_claude_off(cx) {
            return false;
        }
        self.sync_browser_address_input_if_shown(window, cx);
        true
    }
}
