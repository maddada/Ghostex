//! The look of the sidebar's tabs: the Spaces, and the computers and the workspace tile that share
//! their row (selectors.rs, machines.rs, workspace_tile.rs).
//!
//! CDXC:Spaces 2026-12-28 DECISION:
//! User, on the pages "The top of the sidebar: pick a look" and "spacing and details": "let's remove the bg behind the new session button, and i think new session button has to be on a line by itself", then picked "Spaces as tabs", "More air" (4pt above New session, 6 above the Inbox, 14 above the tabs, 14 above the list, tabs 36pt high), "Lined up" (the first icon under New session's plus, the last one under its arrow, a short line under the chosen icon, a thin line across the sidebar) and "Only the chosen one is full" (the other icons step back, the dots keep their full colour). This supersedes the filled tiles of 2026-12-09, the tiles sharing the row's width of 2026-11-11, and the 12pt above the row of 2026-11-21.
//!
//! CDXC:Spaces 2026-12-28 WHY:
//! The computers and the workspace tile were not in the pictures the user picked from. They take the same look because a filled tile next to bare tabs reads as chosen.

use gpui::{
    Div, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div, px,
};
use gpui_component::h_flex;

use super::appearance::SidebarAppearance;
use super::top_rows::{TOP_ROW_ICON, TOP_ROW_PADDING};
use crate::app::helpers::titlebar_active_text_color;

/// The row's height, a tab's width and the gap two tabs keep at least, before the zoom.
pub(super) const TAB_HEIGHT: f32 = 36.0;
pub(super) const TAB_WIDTH: f32 = 28.0;
pub(super) const TAB_GAP: f32 = 4.0;
/// How strong the icon of a tab the user is not in is.
pub(super) const QUIET_TAB: f32 = 0.6;
/// How far the row starts inside the sidebar's inset, so the first icon stands under New session's
/// plus.
pub(super) const TABS_START: f32 = TOP_ROW_PADDING + TOP_ROW_ICON / 2.0 - TAB_WIDTH / 2.0;

/// How far the row ends inside the sidebar's inset, so the last icon stands under the middle of an
/// arrow `arrow_width` wide.
pub(super) fn tabs_end(arrow_width: f32) -> f32 {
    ((arrow_width - TAB_WIDTH) / 2.0).max(0.0)
}

/// A tab's face: its icon with what sits in its corners. The tab is higher than wide, so the
/// corners are the face's, not the tab's.
pub(super) fn tab_face(icon: impl IntoElement, scale: f32) -> Div {
    h_flex()
        .relative()
        .w_full()
        .h(px(TAB_WIDTH * scale))
        .justify_center()
        .child(icon)
}

/// The fill behind a tab's icon, shown at rest or while the pointer is over the tab (`group` is the
/// tab's own GPUI group). The tab must be `relative()` and centre its children, and draw this first.
///
/// CDXC:Spaces 2027-01-01 DECISION:
/// User, on a picture of a Space under the pointer: "please fix this should be square around these / not rectangle". The tab stays higher than wide for its line and for clicks; only its fill is square, also when a full row narrows the tab. A tab with its name fills its width.
pub(super) fn tab_fill(
    group: impl Into<SharedString>,
    hover: Hsla,
    named: bool,
    scale: f32,
) -> Div {
    let fill = div()
        .absolute()
        .left_0()
        .right_0()
        .rounded(px(super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
        .group_hover(group, move |fill| fill.bg(hover));
    if named {
        fill.h(px(TAB_WIDTH * scale))
    } else {
        fill.aspect_square()
    }
}

/// The short line under the chosen tab.
pub(super) fn chosen_line(ink: Hsla, scale: f32) -> Div {
    div()
        .absolute()
        .bottom_0()
        .left(px(4.0 * scale))
        .right(px(4.0 * scale))
        .h(px(2.0 * scale))
        .rounded(px(scale))
        .bg(ink)
}

/// The chosen tab's line in the app's own ink, for a tab without a colour.
pub(super) fn plain_line_ink() -> Hsla {
    titlebar_active_text_color()
}

/// The thin line under the whole row, between the sidebar's insets. The row must be `relative()`.
pub(super) fn row_line(left: f32, right: f32, appearance: &SidebarAppearance) -> Div {
    div()
        .absolute()
        .bottom_0()
        .left(px(left))
        .right(px(right))
        .h(px(1.0))
        .bg(appearance.foreground.opacity(0.14))
}

/// Where the tabs stand in a room, before the zoom: a tab's width, and from one tab's start to the
/// next one's. The first and the last tab stand at the room's ends.
pub(super) fn tab_places(tabs: usize, room: f32) -> (f32, f32) {
    let width = ((room + TAB_GAP) / tabs.max(1) as f32 - TAB_GAP).clamp(0.0, TAB_WIDTH);
    if tabs < 2 {
        return (width, width + TAB_GAP);
    }
    (width, (room - width) / (tabs - 1) as f32)
}
