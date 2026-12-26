//! The x of a menu row that carries a `turnOff` (the rail's ⋯ rows, app/sidebar_rail/off.rs, with
//! the user's decision in gx-core `sidebar_rail_off`): `{ hint, command }`. It shows left of the
//! row's pin, on the row under the pointer or the keyboard. The first click turns it red, the
//! second, at least 200 ms later, runs the command, and the menu stays where it is.

use super::*;
use crate::app::native_sidebar::menu_state::{MenuHold, turn_off_id};
use gpui::prelude::FluentBuilder;

impl GhostexGpuiApp {
    pub(super) fn native_sidebar_menu_turn_off_button(
        &self,
        at: (usize, usize),
        item: &Value,
        lit: bool,
        armed: bool,
        group: &'static str,
        foreground: gpui::Hsla,
        hover: gpui::Hsla,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (panel_index, item_index) = at;
        let hint = menu_text(item["turnOff"]["hint"].as_str().unwrap_or_default());
        let label = menu_text(item["label"].as_str().unwrap_or_default());
        let name = if armed {
            ghostex_i18n::tr_args("Click again to turn off {name}", &[("name", &label)])
        } else {
            ghostex_i18n::tr_args("Turn off {name}", &[("name", &label)])
        };
        let red = gpui::rgb(0xdc2626);
        let button = div()
            .id(format!("native-menu-turn-off-{panel_index}-{item_index}"))
            .role(gpui::Role::Button)
            .aria_label(name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(22.0 * scale))
            .h(px(22.0 * scale))
            .mr(px(-4.0 * scale))
            .rounded(px(4.0 * scale))
            .hover(|button| button.bg(hover))
            .when(armed, |button| {
                button.bg(red).hover(move |button| button.bg(red))
            })
            .when(!lit && !armed, |button| {
                button
                    .opacity(0.0)
                    .group_hover(group, |button| button.opacity(1.0))
            })
            .child(titlebar_svg_icon(
                "titlebar/x.svg",
                14.0 * scale,
                if armed { gpui::white() } else { foreground },
            ))
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                app.press_native_sidebar_menu_turn_off(panel_index, item_index, false, window, cx);
            }));
        // Past the pin and the row's and panel's padding, so the hint covers neither.
        self.native_sidebar_menu_row_hint(button, at, hint, px(38.0 * scale), cx)
    }

    /// A press on the row's x. `keyboard`: Delete, which only ever turns it red; Enter answers.
    pub(super) fn press_native_sidebar_menu_turn_off(
        &mut self,
        panel_index: usize,
        item_index: usize,
        keyboard: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let arming = self.native_sidebar.next_menu_request + 1;
        let panel = self.native_sidebar.menu.as_mut();
        let Some(panel) = panel.and_then(|menu| menu.panels.get_mut(panel_index)) else {
            return;
        };
        let Some(item) = panel.items.get(item_index).cloned() else {
            return;
        };
        let Some(id) = turn_off_id(&item) else {
            return;
        };
        if keyboard && panel.turn_off_is_armed(&item) {
            return;
        }
        match panel.press_confirm(id, arming) {
            ConfirmPress::Arm => {
                self.native_sidebar.next_menu_request = arming;
                self.disarm_native_sidebar_menu_row_later(panel_index, arming, cx);
            }
            ConfirmPress::Ignore => {}
            ConfirmPress::Run => {
                // Its hint is about a row that is going.
                self.leave_native_sidebar_menu_row_hint((panel_index, item_index), window, cx);
                self.dispatch_native_sidebar_ui(item["turnOff"]["command"].clone(), cx);
            }
        }
        cx.notify();
    }

    /// Puts `rows` in the open menu's first panel without moving it: its top, width and scroll
    /// stay, so the next row's x comes to stand under the pointer, and the keyboard keeps its
    /// place. The submenu of the row marked `submenu` keeps up with that row's children, and
    /// closes when the row is gone.
    pub(crate) fn replace_native_sidebar_menu_rows(
        &mut self,
        rows: Vec<Value>,
        submenu: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let sidebar = self.native_sidebar.bounds;
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return;
        };
        let (area, scale) = (menu.region.unwrap_or(sidebar), menu.scale);
        let submenu_open = menu.panels.len() > 1;
        let Some(panel) = menu.panels.first_mut() else {
            return;
        };
        let bounds = panel.bounds(area, scale, false);
        let selected = panel.selected;
        panel.hold = Some(MenuHold {
            top: bounds.top(),
            width: (bounds.size.width / scale).into(),
        });
        panel.armed = None;
        panel.replace_items(rows);
        panel.selected = selected.and_then(|selected| panel.selectable_near(selected));
        let owner = panel.items.iter().position(|row| row[submenu] == true);
        let mut children = None;
        if submenu_open && let Some(owner) = owner {
            panel.child_item = Some(owner);
            children = panel.items[owner]["children"].as_array().cloned();
        }
        if !submenu_open {
            cx.notify();
            return;
        }
        let Some(children) = children else {
            truncate_panels(menu, 1);
            cx.notify();
            return;
        };
        let panel = &menu.panels[0];
        let above: f32 = panel.items[..owner.unwrap_or_default()]
            .iter()
            .map(|item| panel.item_height(item))
            .sum();
        let place = panel.bounds(area, scale, false);
        let row_top = place.top() + px((6.0 + above) * scale) + panel.scroll.offset().y;
        let child = &mut menu.panels[1];
        let selected = child.selected;
        child.replace_items(children);
        child.selected = selected.and_then(|selected| child.selectable_near(selected));
        if let SidebarMenuPlacement::Beside { parent, row, .. } = &mut child.placement {
            *parent = place;
            row.origin.y = row_top;
        }
        cx.notify();
    }
}
