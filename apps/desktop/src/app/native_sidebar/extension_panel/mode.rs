//! A sidebar extension's own mode: its button in the sidebar's top row, drawn like the Bots
//! toggle (bots.rs), and the panel that takes the list's place while it is on.

use ghostex_gx_core::extension_panel::{
    ExtensionModeBadge, ExtensionModeButton, ExtensionSurfaceView,
};
use ghostex_gx_protocol::extension_panel::PanelBadgeMark;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};

use super::icons::panel_icon;
use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar_svg_icon;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::navigation::{
    SIDEBAR_TOP_ROW_BUTTON_HEIGHT, SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH, SIDEBAR_TOP_ROW_BUTTON_RADIUS,
    SIDEBAR_TOP_ROW_BUTTON_WIDTH,
};
use crate::app::native_sidebar::status::{DotBackdrop, corner_dot};
use crate::app::window::native_modal_kit::UI_TEXT_MIN;
use crate::notification_feed::{
    notification_attention_color, notification_urgent_color, top_row_count_bubble,
};

/// A mode button's badge: a count in the Inbox bell's bubble, or the Space tiles' corner dot.
pub(super) fn mode_badge(
    badge: &ExtensionModeBadge,
    group: &SharedString,
    appearance: &SidebarAppearance,
) -> gpui::Div {
    let color = if badge.urgent {
        notification_urgent_color(appearance.light)
    } else {
        notification_attention_color(appearance.light)
    };
    match &badge.mark {
        PanelBadgeMark::Count(label) => top_row_count_bubble(
            label.clone(),
            color,
            UI_TEXT_MIN,
            appearance.light,
            appearance.scale,
        ),
        PanelBadgeMark::Dot => {
            let backdrop = DotBackdrop::new(appearance, None, group.clone());
            corner_dot(
                rgb(color).into(),
                appearance.scale,
                backdrop.rest,
                Some((backdrop.hover, backdrop.group)),
            )
        }
    }
}

impl GhostexGpuiApp {
    /// One top-row button per extension mode: the extension's icon, a back arrow while its
    /// mode is showing, filled then like the Bots toggle.
    pub(crate) fn render_native_sidebar_extension_mode_button(
        &self,
        button: &ExtensionModeButton,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let selected = button.selected;
        let tooltip = if selected {
            "Show projects".to_string()
        } else {
            format!("Show {}", button.title)
        };
        let spoken = match button.badge.as_ref().map(|badge| &badge.mark) {
            Some(PanelBadgeMark::Count(count)) => format!("{tooltip}, {count}"),
            Some(PanelBadgeMark::Dot) => format!("{tooltip}, needs attention"),
            None => tooltip.clone(),
        };
        let group = SharedString::from(format!("extension-mode-{}", button.extension_id));
        let extension_id = button.extension_id.clone();
        let menu = super::dock::mode_button_menu(&button.extension_id);
        let icon = if selected {
            titlebar_svg_icon(
                "titlebar/arrow-left.svg",
                15.0 * scale,
                appearance.foreground,
            )
            .into_any_element()
        } else {
            panel_icon(
                Some(button.icon.as_deref().unwrap_or("puzzle")),
                &button.extension_id,
                15.0 * scale,
                appearance.chrome_icon,
            )
            .unwrap_or_else(|| div().into_any_element())
        };
        div()
            .id(SharedString::from(format!(
                "native-sidebar-extension-mode-{}",
                button.extension_id
            )))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(spoken))
            .aria_selected(selected)
            .group(group.clone())
            .relative()
            .flex()
            .flex_shrink(1.0)
            .items_center()
            .justify_center()
            .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
            .w(px(SIDEBAR_TOP_ROW_BUTTON_WIDTH * scale))
            .min_w(px(SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH * scale))
            .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .cursor_default()
            .when(cfg!(target_os = "windows"), |button| button.occlude())
            .hover(|button| button.bg(appearance.hover))
            .when(selected, |button| button.bg(appearance.selected))
            .child(icon)
            .children(
                button
                    .badge
                    .as_ref()
                    .map(|badge| mode_badge(badge, &group, appearance)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.toggle_native_sidebar_extension_mode(&extension_id, cx);
            }))
            // Moves it below the Projects list (dock.rs).
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |_, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &menu,
                        None,
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            )
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::Right,
                appearance.tooltip_delay,
                move |window, cx| {
                    crate::app::native_sidebar::tooltips::sidebar_style_tooltip(
                        tooltip.clone(),
                        window,
                        cx,
                    )
                },
            )
            .into_any_element()
    }

    /// The extension's panel in the list's place.
    pub(crate) fn render_native_sidebar_extension_mode(
        &self,
        view: &ExtensionSurfaceView,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        div()
            .w_full()
            .min_w_0()
            .pr(px(4.0 * appearance.scale))
            .child(self.render_native_extension_surface(view, "sidebar", true, appearance, cx))
            .into_any_element()
    }
}
