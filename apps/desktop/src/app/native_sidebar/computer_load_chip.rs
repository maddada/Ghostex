//! The slow computer warning chip in the sidebar's top row (`app/computer_load_warning.rs` keeps
//! what it says): the alert icon and a few words on the row's hover wash, the reason in its
//! tooltip, and a click that opens Resources from the sidebar's menu button, where the menu's own
//! Resources row opens it.

use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;

use super::appearance::SidebarAppearance;
use crate::app::computer_load_warning::ComputerLoadWarning;
use crate::app::helpers::*;
use crate::app::native_sidebar::navigation::{
    SIDEBAR_TOP_ROW_BUTTON_HEIGHT, SIDEBAR_TOP_ROW_BUTTON_RADIUS,
};
use crate::*;

impl GhostexGpuiApp {
    pub(crate) fn render_computer_load_chip(
        &self,
        warning: ComputerLoadWarning,
        appearance: &SidebarAppearance,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let tooltip_delay = appearance.tooltip_delay;
        let detail = warning.detail.clone();
        div()
            .id("native-sidebar-computer-load")
            .role(gpui::Role::Button)
            .aria_label(format!("{}. {}", warning.label, warning.detail))
            .when(cfg!(target_os = "windows"), |chip| chip.occlude())
            .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
            .px(px(8.0 * scale))
            .flex()
            .items_center()
            .gap(px(5.0 * scale))
            .min_w_0()
            .flex_shrink(1.0)
            .overflow_hidden()
            .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .bg(appearance.hover)
            .cursor_default()
            .text_size(px(12.0 * scale))
            .text_color(appearance.chrome_icon)
            .child(titlebar_svg_icon(
                "titlebar/alert-triangle.svg",
                13.0 * scale,
                appearance.chrome_icon,
            ))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(warning.label),
            )
            .on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                app.open_sidebar_menu_panel(ghostex_gx_core::MENU_PANEL_RESOURCES, window, cx);
            }))
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::Right,
                tooltip_delay,
                move |window, cx| {
                    super::tooltips::sidebar_style_tooltip(detail.clone(), window, cx)
                },
            )
            .into_any_element()
    }
}
