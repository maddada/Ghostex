//! The rows under the sidebar's top row (New session, New pane, Inbox): one drawing for all of
//! them, so their edges, icons, words and fills are the same by construction.
//!
//! CDXC:Sidebar 2026-12-26 DECISION:
//! User, of New session, New pane and Inbox in Ghostex Flow: "these buttons here at the top are abysmal please fix this. They aren't aligned with each other and don't look alike at all". In Flow every one of them is New session's button: its fill, hover and press, its text and its icon's place, with a second button at the end on one line (New session's arrow, Inbox's play). Classic, which has no New pane, keeps a bare Inbox under the filled New session.
//! SEE-ALSO: new_session_row.rs, flow/new_pane_row.rs, inbox_row.rs.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Div, ElementId, FontWeight, InteractiveElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::h_flex;

use super::appearance::SidebarAppearance;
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

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Filled,
    /// A filled row whose line shows the selection in place of the fill.
    Selected,
    /// Classic's Inbox: nothing under it until the pointer is there.
    Bare,
}

/// One of the rows, for as long as it is being drawn.
#[derive(Clone, Copy)]
pub(super) struct TopRow<'a> {
    appearance: &'a SidebarAppearance,
    look: Look,
    flow: bool,
}

impl TopRow<'_> {
    /// The width of the button at the row's end, before the zoom. In Flow it is the menu button's
    /// above (navigation.rs), so the icons at the rows' ends stand under each other.
    pub(super) fn end_width(self) -> f32 {
        match self.look {
            _ if self.flow => SIDEBAR_TOP_ROW_BUTTON_WIDTH,
            Look::Bare => SIDEBAR_TOP_ROW_BUTTON_HEIGHT,
            _ => 26.0,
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
            .when(!end || self.look == Look::Bare, |row| row.rounded_r(radius))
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
            .when(self.look == Look::Bare, |button| button.rounded_l(radius))
            .child(titlebar_svg_icon(
                icon,
                icon_size * scale,
                self.appearance.chrome_icon,
            ))
    }

    /// The line the buttons stand on.
    pub(super) fn line(self) -> Div {
        let scale = self.appearance.scale;
        let bare = self.look == Look::Bare;
        h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
            .when(!bare, |line| line.gap(px(TOP_ROW_END_GAP * scale)))
            .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .text_size(px(TOP_ROW_TEXT * scale))
            .font_weight(if bare {
                FontWeight::LIGHT
            } else {
                FontWeight::NORMAL
            })
    }

    fn fill(self, button: Stateful<Div>, open: bool) -> Stateful<Div> {
        if self.look == Look::Bare {
            let hover = self.appearance.session_hover;
            return button.hover(move |button| button.bg(hover));
        }
        // The usage section's own card fills (usage.rs), so the button is the same neutral surface
        // as those cards in light and dark, with glass on or off.
        let fills = super::usage::usage_card_fills(self.appearance.light);
        button
            .when(self.look == Look::Filled, |button| button.bg(fills.rest))
            .when(open, |button| button.bg(fills.open))
            .hover(move |button| button.bg(fills.hover))
            .active(move |button| button.bg(fills.open))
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
    /// A row with New session's fill.
    pub(super) fn top_row<'a>(&self, appearance: &'a SidebarAppearance) -> TopRow<'a> {
        #[cfg(not(ghostex_web))]
        let flow = self.islands_on();
        #[cfg(ghostex_web)]
        let flow = false;
        TopRow {
            appearance,
            look: Look::Filled,
            flow,
        }
    }

    /// The Inbox row: as its neighbours in Flow, bare in Classic.
    pub(super) fn inbox_top_row<'a>(
        &self,
        appearance: &'a SidebarAppearance,
        showing: bool,
    ) -> TopRow<'a> {
        let mut row = self.top_row(appearance);
        if !row.flow {
            row.look = Look::Bare;
        } else if showing {
            row.look = Look::Selected;
        }
        row
    }
}
