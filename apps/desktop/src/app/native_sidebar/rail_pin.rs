//! The sidebar's own two buttons for the icon rail, in its top row: the rail's pin, and Toggle
//! sidebar while the rail is hidden (the decision is on sidebar_rail/pinned_open.rs).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};

use super::appearance::SidebarAppearance;
use super::focus_order::SidebarStopPlace;
use super::navigation::{
    SIDEBAR_TOP_ROW_BUTTON_HEIGHT, SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH, SIDEBAR_TOP_ROW_BUTTON_RADIUS,
    SIDEBAR_TOP_ROW_BUTTON_WIDTH, TOP_ROW_GROUP,
};
use crate::GhostexGpuiApp;
use crate::app::helpers::{titlebar_svg_icon, titlebar_tooltip_label};

impl GhostexGpuiApp {
    /// A button of the top row (fold_all.rs has the same shape).
    fn rail_row_button(
        &self,
        id: &'static str,
        label: String,
        icon: &'static str,
        appearance: &SidebarAppearance,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = appearance.scale;
        let hover = appearance.hover;
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .when(cfg!(target_os = "windows"), |button| button.occlude())
            .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
            .w(px(SIDEBAR_TOP_ROW_BUTTON_WIDTH * scale))
            .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .flex()
            .flex_shrink(1.0)
            .min_w(px(SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH * scale))
            .items_center()
            .justify_center()
            .cursor_default()
            .hover(move |button| button.bg(hover))
            .child(titlebar_svg_icon(
                icon,
                15.0 * scale,
                appearance.chrome_icon,
            ))
    }

    /// The rail's pin: filled while the rail is kept open, and then visible on row hover
    /// or when the pin itself has focus.
    pub(super) fn render_native_sidebar_rail_pin(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let kept = crate::app::sidebar_rail::sidebar_rail_kept_open();
        let (label, icon) = match kept {
            true => ("Hide the icon rail", "titlebar/pin-filled.svg"),
            false => ("Keep the icon rail open", "titlebar/pin-outline.svg"),
        };
        let label = ghostex_i18n::tr(label).to_string();
        let button = self
            .rail_row_button("native-sidebar-rail-pin", label.clone(), icon, appearance)
            .when(kept, |button| {
                button
                    .opacity(0.0)
                    .focus(|button| button.opacity(1.0))
                    .group_hover(TOP_ROW_GROUP, |button| button.opacity(1.0))
            })
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                #[cfg(not(ghostex_web))]
                app.toggle_sidebar_rail_kept_open(cx);
                #[cfg(ghostex_web)]
                let _ = app;
            }));
        self.sidebar_focus_stop(
            button,
            "navigation:rail-pin",
            SidebarStopPlace::Fixed,
            appearance,
            cx,
        )
        .managed_discrete_tooltip_with_placement(
            ManagedTooltipPlacement::Right,
            appearance.tooltip_delay,
            move |window, cx| super::tooltips::sidebar_style_tooltip(label.clone(), window, cx),
        )
        .into_any_element()
    }

    /// Toggle sidebar, at the row's start.
    pub(super) fn render_native_sidebar_toggle(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let tooltip =
            titlebar_tooltip_label("Toggle sidebar", "toggleSidebarCollapsed").to_string();
        let button = self
            .rail_row_button(
                "native-sidebar-toggle",
                ghostex_i18n::tr("Toggle sidebar").to_string(),
                crate::app::consts::TITLEBAR_ICON_LAYOUT_SIDEBAR,
                appearance,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.toggle_sidebar_from_user(cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    #[cfg(not(ghostex_web))]
                    Self::show_native_sidebar_menu(
                        &app.sidebar_toggle_menu(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                    #[cfg(ghostex_web)]
                    let _ = (app, event, window, scale);
                }),
            );
        self.sidebar_focus_stop(
            button,
            "navigation:toggle",
            SidebarStopPlace::Fixed,
            appearance,
            cx,
        )
        .managed_discrete_tooltip_with_placement(
            ManagedTooltipPlacement::Right,
            appearance.tooltip_delay,
            move |window, cx| super::tooltips::sidebar_style_tooltip(tooltip.clone(), window, cx),
        )
        .into_any_element()
    }
}
