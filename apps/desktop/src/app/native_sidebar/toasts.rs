//! Sidebar toasts floating above the bottom items of the sidebar (`render_native_sidebar_bottom`),
//! stacked cleanly above any pending-action pills so neither overlaps the other and the scrollable
//! list never jumps when a toast appears or leaves.
//!
//! CDXC:AppModal 2026-12-30 DECISION:
//! User picked "A. Floating inset card" (Q3861) and refined on review (Q3951: "they have bit too
//! much hegiht", hide description until clicked to expand, Undo as an icon button below the green
//! dot): sidebar toasts float 8px above the bottom items, inset by the sidebar's 10px side margins
//! (so cards align with the account usage strip and bottom notice cards while the × close button
//! hangs over its corner inside the margin), using compact vertical padding, click-to-expand
//! descriptions (a small arrow after the text shows it, `sidebar_toast_row` in window/toast/card.rs),
//! and an Undo icon button beneath the status dot so titles keep full sidebar width.

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div, px,
};
use gpui_component::v_flex;

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;
use crate::app::window::round_close_button::close_buttons_on_left;
use crate::app::window::toast::GPUI_APP_TOAST_CLOSE_OUTSET;

impl GhostexGpuiApp {
    /// Floating bottom-of-list overlays in the sidebar: sidebar toasts above any pending-action
    /// rows, both anchored 8px above `render_native_sidebar_bottom`.
    pub(crate) fn render_native_sidebar_bottom_overlays(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let toasts = self.native_sidebar_toast_view().map(|view| {
            view.read(cx).set_compact_sidebar(true);
            // The × overhangs the card's corner by `GPUI_APP_TOAST_CLOSE_OUTSET` on one side; pull
            // that side's outer padding back by the outset so the card itself stays flush with the
            // sidebar's 10px side insets on both edges.
            let close_left = close_buttons_on_left();
            let left = if close_left {
                (insets.left - GPUI_APP_TOAST_CLOSE_OUTSET).max(0.0)
            } else {
                insets.left
            };
            let right = if close_left {
                insets.right
            } else {
                (insets.right - GPUI_APP_TOAST_CLOSE_OUTSET).max(0.0)
            };
            div()
                .id("native-sidebar-toasts")
                .w_full()
                .pl(px(left))
                .pr(px(right))
                .child(view)
                .into_any_element()
        });
        let pending = self.render_native_sidebar_pending_actions_stack(appearance, cx);
        if toasts.is_none() && pending.is_none() {
            return None;
        }
        let stack = v_flex()
            .w_full()
            .pb(px(8.0 * scale))
            .gap(px(5.0 * scale))
            .children(toasts)
            .children(pending);
        Some(
            gpui::deferred(div().absolute().bottom_0().left_0().right_0().child(stack))
                .with_priority(7)
                .into_any_element(),
        )
    }
}
