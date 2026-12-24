//! The two buttons at the rail's top while Islands is on in Settings: the window with its work
//! area, and the strip of islands in its place (app/islands/). One of the two always shows as on.
//! They have a fixed place: no pin, no ⋯ menu, no dragging.

use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};

use super::RailButtonFace;
use super::model::{RAIL_BUTTON, RAIL_BUTTON_RADIUS, RAIL_GAP, RAIL_ICON};
use super::render::{RAIL_SLOT, rail_button_artwork, rail_drop_slot};
use super::tooltip::RailTooltipExt as _;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::link_chips::sidebar_style_tooltip;

/// The line between these two and the rail's own icons, with the gap under it.
const LINE_HEIGHT: f32 = 1.5;
const LINE_SLOT: f32 = LINE_HEIGHT + RAIL_GAP;

impl GhostexGpuiApp {
    /// The buttons, and how much of the rail's height they take.
    pub(super) fn render_window_mode_buttons(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, f32) {
        if !self.islands_offered() {
            return (Vec::new(), 0.0);
        }
        let on = self.islands_on();
        let line: Hsla = appearance.muted.opacity(0.42);
        let buttons = vec![
            self.render_window_mode_button(
                false,
                "Classic",
                "titlebar/app-window.svg",
                !on,
                appearance,
                cx,
            ),
            self.render_window_mode_button(
                true,
                "Flow (beta)",
                "titlebar/islands.svg",
                on,
                appearance,
                cx,
            ),
            div()
                .flex_shrink_0()
                .h(px(LINE_SLOT))
                .pt(px(RAIL_GAP / 2.0))
                .child(div().w(px(22.0)).h(px(LINE_HEIGHT)).rounded_full().bg(line))
                .into_any_element(),
        ];
        (buttons, 2.0 * RAIL_SLOT + LINE_SLOT)
    }

    fn render_window_mode_button(
        &self,
        islands: bool,
        label: &'static str,
        icon: &'static str,
        on: bool,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (hover, selected) = (appearance.hover, appearance.selected);
        let color = if on {
            appearance.foreground
        } else {
            appearance.chrome_icon
        };
        let label = SharedString::from(ghostex_i18n::tr(label).to_string());
        let face = RailButtonFace {
            label: label.to_string(),
            icon: SharedString::new_static(icon),
            icon_size: RAIL_ICON,
            image: None,
        };
        let button = div()
            .id(if islands {
                "ghostex-gpui-sidebar-rail-islands"
            } else {
                "ghostex-gpui-sidebar-rail-standard-window"
            })
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .aria_selected(on)
            .flex_shrink_0()
            .size(px(RAIL_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RAIL_BUTTON_RADIUS))
            .cursor_default()
            .when(on, |button| button.bg(selected))
            .hover(move |button| button.bg(if on { selected } else { hover }))
            .child(rail_button_artwork(&face, color))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                match islands && app.islands_on() {
                    // The lanes come back when another of the rail's lists has their place.
                    true => app.gx_store_list_flow_lanes(cx),
                    false => app.set_islands_on(islands, cx),
                }
                app.sidebar_rail_picked(cx);
            }))
            .rail_tooltip(
                move |window, cx| sidebar_style_tooltip(label.to_string(), window, cx),
                cx,
            );
        rail_drop_slot(button.into_any_element(), None, cx)
    }
}
