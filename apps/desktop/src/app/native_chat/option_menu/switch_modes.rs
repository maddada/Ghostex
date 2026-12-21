//! The modes card beside the chat menu: hovering the (i) of Switch to Terminal-based or Switch to
//! Native opens it as a small panel next to the menu, so it covers none of the menu's rows
//! (CDXC:AgentProviders 2026-12-09 in gx-chat-core extras/native_switch.rs). A panel rather than a
//! tooltip because a tooltip stays inside the menu's own window on Linux and the web.

use super::window::ChatOptionMenuPanel;
use crate::app::native_chat::native_switch_chip::{
    SWITCH_MODES_PANEL_WIDTH, switch_modes_body_height,
};
use gpui::{Bounds, Context, Pixels, Window, point, px, size};
use serde_json::json;

impl ChatOptionMenuPanel {
    /// The pointer went onto (or off) the (i) at `info` (in this window): the card opens beside
    /// the menu, level with the row, and goes when the pointer leaves.
    pub(super) fn hover_switch_modes(
        &mut self,
        hovered: bool,
        info: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let depth = self.depth;
        if !hovered {
            if self.switch_modes_open {
                self.switch_modes_open = false;
                self.menu
                    .update(cx, |menu, cx| menu.truncate(depth + 1, false, cx));
            }
            return;
        }
        let menu = self.menu.read(cx);
        let scale = menu.appearance.scale;
        let metrics = menu.metrics();
        let font = menu.appearance.font.clone();
        let text_room = SWITCH_MODES_PANEL_WIDTH
            - metrics.chrome()
            - super::super::native_switch_chip::SWITCH_MODES_TEXT_INSET;
        let height = switch_modes_body_height(window, font, text_room);
        let frame = window.bounds();
        // Level with the (i)'s row: the panel's own padding above the card's first line.
        let top = frame.top() + info.top() - px(metrics.padding * scale);
        let anchor = Bounds::new(
            point(frame.left(), top),
            size(frame.size.width, info.size.height),
        );
        self.switch_modes_open = true;
        self.child = None;
        self.menu.update(cx, |menu, cx| {
            menu.open_side_panel(
                vec![json!({"switchModesCard": {"height": height}})],
                anchor,
                SWITCH_MODES_PANEL_WIDTH,
                cx,
            );
        });
    }
}
