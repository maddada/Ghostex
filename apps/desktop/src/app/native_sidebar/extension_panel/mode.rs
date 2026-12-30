//! A sidebar extension's own mode: its button in the sidebar's top row, drawn like the Bots
//! toggle (bots.rs), the three dots for the ones the row has no button for, and the panel that
//! takes the list's place while a mode is on.

use ghostex_gx_core::SidebarMode;
use ghostex_gx_core::extension_panel::{
    ExtensionModeBadge, ExtensionModeButton, ExtensionModeRow, ExtensionSurfaceView,
};
use ghostex_gx_protocol::extension_panel::PanelBadgeMark;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Div, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::ElementExt as _;
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use serde_json::{Value, json};

use super::icons::{panel_icon, panel_svg};
use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar_svg_icon;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::chief_row_view::FLOWER_ICON;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::images::svg_data_url;
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::native_sidebar::navigation::{
    SIDEBAR_TOP_ROW_BUTTON_HEIGHT, SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH, SIDEBAR_TOP_ROW_BUTTON_RADIUS,
    SIDEBAR_TOP_ROW_BUTTON_WIDTH,
};
use crate::app::native_sidebar::status::{DotBackdrop, corner_dot};
use crate::app::window::native_modal_kit::UI_TEXT_MIN;
use crate::notification_feed::{
    notification_attention_color, notification_urgent_color, top_row_count_bubble,
};

/// The three dots' button, as the trigger of the menu it opens.
const DOTS_TRIGGER: &str = "sidebar-extension-modes";
/// The icons' size before zoom.
const ICON_SIZE: f32 = 15.0;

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

/// The menu behind the three dots: a row for each sidebar there, with its icon and its count.
fn dots_menu(modes: &[ExtensionModeButton], icon_color: Hsla) -> Value {
    let rows = modes.iter().map(|mode| {
        let command = SidebarMode::Extension(mode.extension_id.clone()).as_wire();
        let mut row = json!({
            "label": mode.title,
            "command": {"type": "setSidebarMode", "mode": command},
        });
        let icon = mode.icon.as_deref().unwrap_or("puzzle");
        match panel_svg(&mode.extension_id, icon, icon_color) {
            Some(image) => row["imageDataUrl"] = json!(svg_data_url(&image)),
            None if icon.to_ascii_lowercase().ends_with(".svg") => row["icon"] = json!("puzzle"),
            None => row["icon"] = json!(icon),
        }
        match mode.badge.as_ref().map(|badge| &badge.mark) {
            Some(PanelBadgeMark::Count(count)) => row["suffix"] = json!(count),
            Some(PanelBadgeMark::Dot) => row["suffix"] = json!("●"),
            None => {}
        }
        row
    });
    Value::Array(rows.collect())
}

/// What a button of the row says about its badge to a screen reader.
fn spoken_label(tooltip: &str, badge: Option<&ExtensionModeBadge>) -> String {
    match badge.map(|badge| &badge.mark) {
        Some(PanelBadgeMark::Count(count)) => format!("{tooltip}, {count}"),
        Some(PanelBadgeMark::Dot) => {
            format!("{tooltip}, {}", ghostex_i18n::tr("Needs attention"))
        }
        None => tooltip.to_string(),
    }
}

impl GhostexGpuiApp {
    /// The extensions' buttons in the top row: each sidebar's own, and the three dots for the
    /// rest. The one that is on shows the Ghostex icon, and a press on it brings Ghostex's own
    /// list back (`ExtensionModeRow`, CDXC:Extensions 2026-12-30 in gx-core).
    pub(crate) fn render_native_sidebar_extension_mode_row(
        &self,
        row: &ExtensionModeRow,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let mut buttons: Vec<AnyElement> = row
            .own
            .iter()
            .map(|mode| self.render_extension_mode_button(mode, appearance, cx))
            .collect();
        if !row.behind_dots.is_empty() {
            buttons.push(self.render_extension_dots_button(row, appearance, cx));
        }
        buttons
    }

    /// One extension's button.
    fn render_extension_mode_button(
        &self,
        mode: &ExtensionModeButton,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let key = format!("extension-mode-{}", mode.extension_id);
        let button = if mode.selected {
            self.extension_way_back_button(key, appearance, cx)
        } else {
            let icon = panel_icon(
                Some(mode.icon.as_deref().unwrap_or("puzzle")),
                &mode.extension_id,
                ICON_SIZE * appearance.scale,
                appearance.chrome_icon,
            );
            let tooltip = ghostex_i18n::tr_args("Show {name}", &[("name", &mode.title)]);
            let extension_id = mode.extension_id.clone();
            self.extension_row_button(key, tooltip, mode.badge.as_ref(), icon, appearance, cx)
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.toggle_native_sidebar_extension_mode(&extension_id, cx);
                }))
        };
        with_mode_menu(button, mode, appearance.scale, cx).into_any_element()
    }

    /// The three dots, or the way back while a sidebar behind them is on.
    fn render_extension_dots_button(
        &self,
        row: &ExtensionModeRow,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let key = "extension-mode-dots".to_string();
        if let Some(mode) = row.on_behind_dots() {
            let button = self.extension_way_back_button(key, appearance, cx);
            return with_mode_menu(button, mode, scale, cx).into_any_element();
        }
        let icon = titlebar_svg_icon(
            crate::app::consts::TITLEBAR_ICON_DOTS,
            ICON_SIZE * scale,
            appearance.chrome_icon,
        );
        let open = self
            .native_sidebar
            .menu
            .as_ref()
            .is_some_and(|menu| menu.opened_by(DOTS_TRIGGER));
        let modes = row.behind_dots.clone();
        let icon_color = appearance.chrome_icon;
        let owner = self.native_sidebar.extension_dots_bounds.clone();
        self.extension_row_button(
            key,
            ghostex_i18n::tr("Show more sidebars").to_string(),
            row.dots_badge().as_ref(),
            Some(icon.into_any_element()),
            appearance,
            cx,
        )
        .aria_expanded(open)
        .when(open, |button| button.bg(appearance.hover))
        .on_prepaint(record_menu_owner(&owner))
        .on_click(
            cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                let press = press_position(event);
                if app.native_sidebar_menu_toggled_shut(DOTS_TRIGGER, press, window, cx) {
                    return;
                }
                let menu = dots_menu(&modes, icon_color);
                let bounds = owner.get();
                // After this update: opening a menu updates the app itself.
                cx.defer_in(window, move |_, window, cx| {
                    Self::show_native_sidebar_menu_hung(
                        &menu,
                        bounds,
                        bounds,
                        Some((DOTS_TRIGGER.to_string(), press)),
                        press.unwrap_or_default(),
                        scale,
                        window,
                        cx,
                    );
                });
            }),
        )
        .into_any_element()
    }

    /// The button of the sidebar that is on: the Ghostex icon, filled like the Bots toggle.
    fn extension_way_back_button(
        &self,
        key: String,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let icon = titlebar_svg_icon(
            FLOWER_ICON,
            ICON_SIZE * appearance.scale,
            appearance.foreground,
        );
        self.extension_row_button(
            key,
            ghostex_i18n::tr("Back to Ghostex's sidebar").to_string(),
            None,
            Some(icon.into_any_element()),
            appearance,
            cx,
        )
        .aria_selected(true)
        .bg(appearance.selected)
        .on_click(cx.listener(|app, _, _, cx| {
            cx.stop_propagation();
            app.dispatch_native_sidebar_ui(
                json!({"type": "setSidebarMode", "mode": SidebarMode::Projects.as_wire()}),
                cx,
            );
        }))
    }

    /// What every button of the row shares: the top row's size, its icon, badge and tooltip.
    fn extension_row_button(
        &self,
        key: String,
        tooltip: String,
        badge: Option<&ExtensionModeBadge>,
        icon: Option<AnyElement>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let scale = appearance.scale;
        let group = SharedString::from(key.clone());
        let button = div()
            .id(SharedString::from(format!("native-sidebar-{key}")))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(spoken_label(&tooltip, badge)))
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
            .children(icon)
            .children(badge.map(|badge| mode_badge(badge, &group, appearance)));
        self.sidebar_focus_stop(
            button,
            format!("navigation:{key}"),
            SidebarStopPlace::Fixed,
            appearance,
            cx,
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

/// A button's right-click menu, which moves its sidebar below the Projects list (dock.rs); none for
/// a page that fills the sidebar.
fn with_mode_menu(
    button: Stateful<Div>,
    mode: &ExtensionModeButton,
    scale: f32,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) -> Stateful<Div> {
    if mode.fills_sidebar {
        return button;
    }
    let menu = super::dock::mode_button_menu(&mode.extension_id);
    button.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |_, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            GhostexGpuiApp::show_native_sidebar_context_menu(
                &menu,
                None,
                event.position,
                scale,
                window,
                cx,
            );
        }),
    )
}
