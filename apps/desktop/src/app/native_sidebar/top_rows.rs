//! The rows under the sidebar's top row (New session, New pane, Inbox): one drawing for all of
//! them, so their edges, icons and words are the same by construction.
//!
//! CDXC:Sidebar 2026-12-26 DECISION:
//! User, of New session, New pane and Inbox in Ghostex Flow: "these buttons here at the top are abysmal please fix this. They aren't aligned with each other and don't look alike at all", and of the three filled alike: "but please only new session has the bg". So in Flow they share New session's text, icon place, hover and press, with the second buttons at their ends on one line (New session's arrow, Inbox's play), and New pane and Inbox have no fill until the pointer is there. Classic, which has no New pane, keeps its Inbox as it was.
//! SEE-ALSO: new_session_row.rs, flow/new_pane_row.rs, inbox_row.rs.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::ElementExt as _;
use gpui_component::h_flex;
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};

use super::appearance::SidebarAppearance;
use super::focus_order::SidebarStopPlace;
use super::menus::{
    MenuOwner, SidebarMenuOpener, label_menu_hotkeys, press_position, record_menu_owner,
};
use super::navigation::{
    SIDEBAR_TOP_ROW_BUTTON_HEIGHT, SIDEBAR_TOP_ROW_BUTTON_RADIUS, SIDEBAR_TOP_ROW_BUTTON_WIDTH,
    SidebarSideInsets,
};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// The sizes of a row before the zoom.
pub(super) const TOP_ROW_PADDING: f32 = 10.0;
pub(super) const TOP_ROW_ICON: f32 = 15.0;
pub(super) const TOP_ROW_ICON_GAP: f32 = 8.0;
pub(super) const TOP_ROW_TEXT: f32 = 13.0;
/// The line between a row's own button and the one at its end.
pub(super) const TOP_ROW_END_GAP: f32 = 1.0;

/// One of the rows, for as long as it is being drawn.
#[derive(Clone, Copy)]
pub(super) struct TopRow<'a> {
    appearance: &'a SidebarAppearance,
    /// New session's fill, also without the pointer.
    filled: bool,
    flow: bool,
}

impl TopRow<'_> {
    /// The width of the button at the row's end, before the zoom. In Flow it is the menu button's
    /// above (navigation.rs), so the icons at the rows' ends stand under each other.
    pub(super) fn end_width(self) -> f32 {
        match self.filled {
            _ if self.flow => SIDEBAR_TOP_ROW_BUTTON_WIDTH,
            true => 26.0,
            false => SIDEBAR_TOP_ROW_BUTTON_HEIGHT,
        }
    }

    /// The row's own button, with its icon. `end` when an `end_button` follows it.
    pub(super) fn button(
        self,
        id: impl Into<ElementId>,
        icon: &'static str,
        end: bool,
    ) -> Stateful<Div> {
        let scale = self.appearance.scale;
        let radius = px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale);
        self.fill(h_flex().id(id), false)
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(TOP_ROW_PADDING * scale))
            .gap(px(TOP_ROW_ICON_GAP * scale))
            .rounded_l(radius)
            .when(!end || !self.filled, |row| row.rounded_r(radius))
            .child(titlebar_svg_icon(
                icon,
                TOP_ROW_ICON * scale,
                self.appearance.chrome_icon,
            ))
    }

    /// The words of the row's own button.
    pub(super) fn label(self, label: &'static str) -> Div {
        div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .when(self.flow, |label| label.text_ellipsis())
            .text_color(titlebar_project_text_color())
            .child(label)
    }

    /// The second button at the row's end. `open` while what it opened shows.
    pub(super) fn end_button(
        self,
        id: impl Into<ElementId>,
        icon: &'static str,
        icon_size: f32,
        open: bool,
    ) -> Stateful<Div> {
        let scale = self.appearance.scale;
        let radius = px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale);
        self.fill(h_flex().id(id), open)
            .flex_shrink_0()
            .justify_center()
            .w(px(self.end_width() * scale))
            .h_full()
            .rounded_r(radius)
            .when(!self.filled, |button| button.rounded_l(radius))
            .child(titlebar_svg_icon(
                icon,
                icon_size * scale,
                self.appearance.chrome_icon,
            ))
    }

    /// The line the buttons stand on.
    pub(super) fn line(self) -> Div {
        let scale = self.appearance.scale;
        h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
            .when(self.filled, |line| line.gap(px(TOP_ROW_END_GAP * scale)))
            .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .text_size(px(TOP_ROW_TEXT * scale))
            .font_weight(if self.filled || self.flow {
                FontWeight::NORMAL
            } else {
                FontWeight::LIGHT
            })
    }

    fn fill(self, button: Stateful<Div>, open: bool) -> Stateful<Div> {
        if !self.filled && !self.flow {
            let hover = self.appearance.session_hover;
            return button.hover(move |button| button.bg(hover));
        }
        // The usage section's own card fills (usage.rs), so the button is the same neutral surface
        // as those cards in light and dark, with glass on or off.
        let fills = super::usage::usage_card_fills(self.appearance.light);
        button
            .when(self.filled, |button| button.bg(fills.rest))
            .when(open, |button| button.bg(fills.open))
            .hover(move |button| button.bg(fills.hover))
            .active(move |button| button.bg(fills.open))
    }
}

/// The arrow at a row's end. Its menu hangs under the whole row, which it learns from the line.
pub(super) struct MenuArrow {
    button: AnyElement,
    row: MenuOwner,
}

impl MenuArrow {
    pub(super) fn on_line(self, line: Div) -> Div {
        line.on_prepaint(record_menu_owner(&self.row))
            .child(self.button)
    }
}

/// A row's line between the sidebar's side insets.
pub(super) fn top_row_in_sidebar(insets: SidebarSideInsets, line: Div) -> Div {
    h_flex()
        .w_full()
        .flex_shrink_0()
        .pl(px(insets.left))
        .pr(px(insets.right))
        .child(line)
}

impl GhostexGpuiApp {
    /// A row of the sidebar. `filled` is New session's.
    pub(super) fn top_row<'a>(
        &self,
        appearance: &'a SidebarAppearance,
        filled: bool,
    ) -> TopRow<'a> {
        #[cfg(not(ghostex_web))]
        let flow = self.islands_on();
        #[cfg(ghostex_web)]
        let flow = false;
        TopRow {
            appearance,
            filled,
            flow,
        }
    }

    /// The arrow at the row's end, with a menu of `rows` as wide as the row. `stop` is its focus
    /// stop and what its menu is told apart by.
    pub(super) fn top_row_menu_arrow(
        &self,
        row: TopRow,
        stop: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        rows: impl Fn(&mut Self, &mut Context<Self>) -> serde_json::Value + 'static,
    ) -> MenuArrow {
        let appearance = row.appearance;
        let scale = appearance.scale;
        let menu = self.native_sidebar.menu.as_ref();
        let open = menu.is_some_and(|menu| menu.opened_by(stop));
        let label = ghostex_i18n::tr(label);
        let bounds = MenuOwner::default();
        let owner = bounds.clone();
        let arrow = row
            .end_button(stop, "titlebar/chevron-down.svg", 14.0, open)
            .role(gpui::Role::Button)
            .aria_label(label)
            .when(self.native_sidebar.pointer_inside && !open, |button| {
                button.managed_discrete_tooltip_with_placement(
                    ManagedTooltipPlacement::BelowLeft,
                    appearance.tooltip_delay,
                    move |window, cx| {
                        super::tooltips::sidebar_style_tooltip(label.to_string(), window, cx)
                    },
                )
            })
            .on_click(
                cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let Some(row) = owner.get() else {
                        return;
                    };
                    let mut items = rows(app, cx);
                    let Some(first) = items.get_mut(0) else {
                        return;
                    };
                    first["menuButtonWidth"] = (f32::from(row.size.width) / scale).into();
                    label_menu_hotkeys(&mut items);
                    let opener =
                        SidebarMenuOpener::below(row).toggled_by(stop, press_position(event));
                    Self::show_native_sidebar_menu_from(&items, opener, scale, window, cx);
                }),
            );
        let place = SidebarStopPlace::Fixed;
        let arrow = self.sidebar_focus_stop(arrow, stop, place, appearance, cx);
        MenuArrow {
            button: arrow.into_any_element(),
            row: bounds,
        }
    }
}
