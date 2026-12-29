//! The list the bottom line's Mode button opens beside the card. Its rows come from
//! `native_chat/mode_section.rs`; the button is drawn in bottom_line.rs.

use super::super::super::mode_section;
use super::super::window::ChatOptionMenuPanel;
use super::style::TRAIT_ROW_HEIGHT;
use gpui::{Context, Window, px};
use serde_json::Value;

/// `state.flyout` while the mode list is the open side list.
pub(super) const MODE_FLYOUT: usize = usize::MAX;

impl ChatOptionMenuPanel {
    /// Opens the mode list beside the card, or shuts it when it is open.
    pub(super) fn open_model_mode_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let depth = self.depth;
        if self.model_flyout_is_open(MODE_FLYOUT, cx) {
            if let Some(state) = self.model_menu.as_mut() {
                state.flyout = None;
            }
            self.menu
                .update(cx, |menu, cx| menu.truncate(depth + 1, true, cx));
            cx.notify();
            return;
        }
        let scale = self.menu.read(cx).appearance.scale;
        let Some(state) = self.model_menu.as_mut() else {
            return;
        };
        let (Some(stop), Some(rows)) = (
            state.mode_stop(),
            state.view["mode"]["rows"].as_array().cloned(),
        ) else {
            return;
        };
        state.flyout = Some(MODE_FLYOUT);
        state.cursor.active = stop;
        let mut anchor = window.bounds();
        anchor.origin.y += state.mode_top.get();
        anchor.size.height = px(TRAIT_ROW_HEIGHT * scale);
        let width = mode_section::mode_list_width(&rows);
        self.menu.update(cx, |menu, cx| {
            menu.open_side_list(rows, anchor, width, depth + 1, cx)
        });
        cx.notify();
    }
}
