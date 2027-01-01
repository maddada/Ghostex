//! The icon buttons above a menu's rows (`tools` on its first row: `{label, icon, disabled,
//! command}` each) and a row's Only (`only`), as the Inbox's Projects menu has them
//! (native_inbox/projects_menu.rs). Their clicks go through `activate_native_sidebar_menu_quick`.

use super::*;
use crate::app::native_sidebar::menu_state::{
    ONLY_PADDING, SIDEBAR_MENU_TOOL, SIDEBAR_MENU_TOOLS_HEIGHT,
};
use gpui::prelude::FluentBuilder;
use gpui_component::{Placement, h_flex};

impl GhostexGpuiApp {
    pub(super) fn native_sidebar_menu_tools(
        &self,
        panel_index: usize,
        panel: &SidebarMenuPanel,
        foreground: gpui::Hsla,
        hover: gpui::Hsla,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        let tools = panel.tools()?;
        let on = (panel.selected == Some(0)).then_some(panel.tool);
        let buttons = tools.iter().enumerate().map(|(index, tool)| {
            let label = menu_text(tool["label"].as_str().unwrap_or_default());
            let disabled = tool["disabled"] == true;
            let button = h_flex()
                .id(format!("native-menu-tool-{panel_index}-{index}"))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .flex_none()
                .size(px(SIDEBAR_MENU_TOOL * scale))
                .justify_center()
                .rounded(px(6.0 * scale))
                .when(on == Some(index), |button| button.bg(hover))
                .when(!disabled, |button| button.hover(|button| button.bg(hover)))
                .child(
                    gpui::svg()
                        .path(gpui_sidebar_command_icon_asset_path(tool["icon"].as_str()))
                        .size(px(16.0 * scale))
                        .text_color(foreground.opacity(if disabled { 0.3 } else { 0.8 })),
                )
                .on_click(cx.listener(move |app, _, window, cx| {
                    cx.stop_propagation();
                    app.activate_native_sidebar_menu_quick(panel_index, 0, index, window, cx);
                }));
            // No row has this number: its hint is its own.
            let at = (panel_index, usize::MAX - index);
            self.native_sidebar_menu_hint_on(button, at, label, px(0.0), Placement::Top, cx)
        });
        Some(
            h_flex()
                .flex_none()
                .h(px(SIDEBAR_MENU_TOOLS_HEIGHT * scale))
                // Their icons start where the rows' words do.
                .px(px(10.0 * scale))
                .pt(px(6.0 * scale))
                .gap(px(4.0 * scale))
                .children(buttons),
        )
    }

    /// The arrow before a page's filter field, back to the menu the page stands in.
    pub(super) fn native_sidebar_menu_page_back(
        &self,
        panel_index: usize,
        foreground: gpui::Hsla,
        hover: gpui::Hsla,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        let label = menu_text("Back");
        let button = h_flex()
            .id(format!("native-menu-page-back-{panel_index}"))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .size(px(SIDEBAR_MENU_TOOL * scale))
            .justify_center()
            .rounded(px(6.0 * scale))
            .hover(|button| button.bg(hover))
            .child(
                gpui::svg()
                    .path(gpui_sidebar_command_icon_asset_path(Some("chevron-left")))
                    .size(px(16.0 * scale))
                    .text_color(foreground.opacity(0.8)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                if let Some(menu) = app.native_sidebar.menu.as_mut()
                    && let Some(panel) = menu.panels.get_mut(panel_index)
                {
                    panel.close_page();
                }
                cx.notify();
            }));
        button.into_any_element()
    }

    /// Leaves only its row ticked. It shows on the row under the pointer or the keyboard, in room
    /// the row always keeps for it. `None` on a touch screen, where a press would find it unseen.
    pub(super) fn native_sidebar_menu_only_button(
        &self,
        (panel_index, item_index): (usize, usize),
        only: &Value,
        lit: bool,
        group: &'static str,
        hover: gpui::Hsla,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        if !crate::app::native_chat::pointer_can_hover() {
            return None;
        }
        let name = only["ariaLabel"].as_str().unwrap_or_default().to_owned();
        Some(
            h_flex()
                .id(format!("native-menu-only-{panel_index}-{item_index}"))
                .role(gpui::Role::Button)
                .aria_label(name)
                .flex_none()
                .h(px(22.0 * scale))
                .px(px(ONLY_PADDING * scale))
                .rounded(px(4.0 * scale))
                .text_size(px(11.0 * scale))
                .hover(move |button| button.bg(hover))
                .when(!lit, |button| {
                    button
                        .opacity(0.0)
                        .group_hover(group, |button| button.opacity(1.0))
                })
                .child(menu_text(only["label"].as_str().unwrap_or_default()))
                .on_click(cx.listener(move |app, _, window, cx| {
                    cx.stop_propagation();
                    app.activate_native_sidebar_menu_quick(panel_index, item_index, 0, window, cx);
                })),
        )
    }
}
