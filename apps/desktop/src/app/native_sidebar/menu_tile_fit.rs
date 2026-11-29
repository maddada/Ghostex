//! The sidebar menus' quick rows on a menu too narrow for all their tiles.
//!
//! CDXC:ContextMenus 2026-11-29 SEE-ALSO: the rule is gx-core's (sidebar_menu/quick_fit.rs); a
//! panel is as wide as its tiles need but never wider than the sidebar, so only here, where the
//! sidebar's frame is known, can the number that fit be counted. The chat box ⋯ counts its own
//! (native_chat/option_menu/window.rs).

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Fits every open panel's quick row to the panel's width in the sidebar's frame as it is now.
    /// Run when a menu opens and whenever the sidebar's frame is measured, so a menu that opened
    /// narrow gets its tiles back when the sidebar widens. Returns whether a panel changed.
    pub(crate) fn fit_native_sidebar_menu_tiles(&mut self) -> bool {
        let sidebar_bounds = self.native_sidebar.bounds;
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return false;
        };
        let sidebar = menu.region.unwrap_or(sidebar_bounds);
        if sidebar.size.width <= gpui::px(0.0) {
            return false;
        }
        let scale = menu.scale;
        let mut changed = false;
        let mut cut_after = None;
        for (index, panel) in menu.panels.iter_mut().enumerate() {
            let child = panel.child_item;
            if panel.fit_quick_tiles(sidebar, scale, index > 0) {
                changed = true;
                // The rows moved under an open submenu: its row is not where it was.
                if child.is_some() && panel.child_item.is_none() && cut_after.is_none() {
                    cut_after = Some(index + 1);
                }
            }
        }
        if let Some(len) = cut_after {
            super::menus::truncate_panels(menu, len);
        }
        changed
    }
}
