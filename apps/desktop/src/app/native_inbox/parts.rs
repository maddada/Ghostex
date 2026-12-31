//! The page's small shared pieces: its buttons, icon buttons, a project's letter tile and ages.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rgba,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Svg, div, px,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{Placement, h_flex};

use crate::app::gx_store::InboxSweep;
use crate::app::native_chat::chat_text_look::PROSE_SIZE;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::native_sidebar::tooltips::compact_card_tooltip;
use crate::app::window::native_modal_kit::{
    MODAL_RADIUS_CONTROL, ModalPalette, hsla, modal_icon, neutral_button_fills,
    ui_focus_ring_inset, ui_hover_wash,
};

/// A row's title, its time and the notes beside them: the size of the rows above the chat box.
///
/// CDXC:Inbox 2026-12-24 DECISION:
/// User: "the font here in the full screen inbox is smaller than the font in the actual inbox above the chat box pls fix". Titles, times and buttons take the chat's own sizes, and the whole page follows the chat's text size (`at`), so the two stay equal at any size.
/// SEE-ALSO: native_chat/work_cards/ and native_chat/inbox_statuses.rs (the rows above the chat box).
pub(super) const ROW_TEXT: f32 = PROSE_SIZE;
/// What an approval would allow, as the chat draws a command.
pub(super) const COMMAND_TEXT: f32 = PROSE_SIZE * 0.9;

/// A length of the page at the chat's text size.
pub(super) fn at(length: f32) -> Pixels {
    px(length * chat_scale())
}

/// `modal_icon` at the chat's text size, never squeezed by a long title beside it.
pub(super) fn icon_at(path: &'static str, size: f32, color: Rgba) -> Svg {
    modal_icon(path, size * chat_scale(), color).flex_shrink_0()
}

/// Clear all, for what is finished: two check marks, with its name and what it does on hover. The
/// caller adds its click, which is behind an Undo.
///
/// CDXC:Inbox 2026-12-26 DECISION:
/// User, of the "Clear all" button on a Finished line: "dismiss all/clear all has to be under 3 dots not shown directly even in inbox / or in some cases it can be just 2 checkmarks button icon but have to have undo if i click it by mistake". No heading has a button in words that takes all of its rows: Finished, where clearing is the usual thing to do, has this icon, and Suggestions and Review have theirs in the ⋯, in the full Inbox, the chat's and on the phone. Supersedes the same day's buttons in words.
/// SEE-ALSO: `dock_header_clear_button` in native_chat/inbox_pings.rs.
pub(super) fn clear_button(id: impl Into<ElementId>, p: &ModalPalette) -> Stateful<Div> {
    icon_box(id, "titlebar/checks.svg", "Clear all", p).tooltip(|window, cx| {
        let hint = InboxSweep::ClearFinished.hint(0);
        compact_card_tooltip(format!("Clear all\n{hint}"), 280.0, window, cx)
    })
}

/// A small filled button; the caller adds its click.
pub(super) fn small_button(
    id: impl Into<ElementId>,
    icon: Option<&'static str>,
    label: impl Into<SharedString>,
    more: bool,
    p: &ModalPalette,
) -> Stateful<Div> {
    let label = label.into();
    let fills = neutral_button_fills(p.light);
    let ring = p.focus_border;
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .focus_visible(move |button| button.shadow(ui_focus_ring_inset(ring)))
        .flex_shrink_0()
        .h(at(28.0))
        .px(at(10.0))
        .gap(at(6.0))
        .rounded(at(MODAL_RADIUS_CONTROL))
        .when(cfg!(target_os = "windows"), |button| button.occlude())
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .bg(hsla(fills.rest))
        .hover(move |button| button.bg(hsla(fills.hover)))
        .active(move |button| button.bg(hsla(fills.pressed)))
        .cursor_pointer()
        .text_size(at(ROW_TEXT))
        .whitespace_nowrap()
        .text_color(hsla(p.foreground))
        .when_some(icon, |button, icon| {
            button.child(icon_at(icon, 14.0, p.muted))
        })
        .child(label)
        .when(more, |button| {
            button.child(icon_at("titlebar/chevron-down.svg", 13.0, p.muted))
        })
}

/// A quiet icon button; the caller adds its click.
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    p: &ModalPalette,
) -> Stateful<Div> {
    icon_button_with_tip(id, icon, label, Placement::Bottom, p)
}

/// `icon_button` with its tip on a chosen side, for one with other buttons above and under it.
pub(super) fn icon_button_with_tip(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    tip_side: Placement,
    p: &ModalPalette,
) -> Stateful<Div> {
    icon_button_saying(id, icon, label, (label, String::new()), tip_side, p)
}

/// `icon_button` whose tip says more than its name, with the key that does the same.
pub(super) fn icon_button_saying(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    (tip, keys): (&'static str, String),
    tip_side: Placement,
    p: &ModalPalette,
) -> Stateful<Div> {
    icon_box(id, icon, label, p).managed_tooltip_at(tip_side, move |window, cx| {
        crate::app::screenshot_mode::tooltip(tip)
            .keys(keys.clone())
            .build(window, cx)
    })
}

/// An icon button without its tip.
fn icon_box(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    p: &ModalPalette,
) -> Stateful<Div> {
    let wash = ui_hover_wash(p.foreground);
    let ring = p.focus_border;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .tab_index(0)
        .focus_visible(move |button| button.shadow(ui_focus_ring_inset(ring)))
        .flex_shrink_0()
        .size(at(26.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(at(6.0))
        .when(cfg!(target_os = "windows"), |button| button.occlude())
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .cursor_pointer()
        .hover(move |button| button.bg(hsla(wash)))
        .child(icon_at(icon, 15.0, p.muted))
}

/// The chevron before a section of Catch up's lists: the one of the sidebar's projects
/// (native_sidebar/project_header.rs), its size and its turn.
pub(in crate::app) fn section_chevron(folded: bool, scale: f32, color: gpui::Hsla) -> gpui::Svg {
    let turn = if folded { 0.0 } else { 0.25 };
    gpui::svg()
        .path("titlebar/chevron-right.svg")
        .flex_shrink_0()
        .size(px(16.0 * scale))
        .text_color(color)
        .with_transformation(gpui::Transformation::rotate(gpui::percentage(turn)))
}

/// Urgent's mark, in a tile like a project's own so its head stands on the same line as theirs.
///
/// CDXC:Inbox 2026-12-24 DECISION:
/// User, of Urgent on top of the list: "this area doesn't look good because doesn't match the rest of the page in terms of alignment and the icon of urgent isn't the best honestly". Its head and rows take a project's own columns (chevron, tile, name; rows under the name), it folds like one, and a flame in a tile replaces the clock, which also means snoozed here.
pub(super) fn urgent_tile() -> impl IntoElement {
    let pink = gpui::rgb(QUESTION_COLOR);
    div()
        .flex_shrink_0()
        .size(at(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(at(3.0))
        .bg(hsla(pink).opacity(0.16))
        .child(icon_at("titlebar/flame-filled.svg", 12.0, pink))
}

/// The suggestions' mark, in the same tile.
pub(super) fn suggestions_tile(p: &ModalPalette) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .size(at(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(at(3.0))
        .bg(hsla(p.raised))
        .child(icon_at("titlebar/bulb.svg", 12.0, p.muted))
}

/// How long ago `at` was, in the chat's own words.
pub(super) fn age(at: Option<i64>) -> String {
    let Some(at) = at else {
        return String::new();
    };
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64);
    ghostex_gx_chat_core::transcript::message_time::age_label(now, at)
}

/// What finished waits for a Catch up of its own; these offer it.
pub(super) const LOOK_AT_FINISHED: &str = "Look at them";

pub(super) fn finished_to_see(count: usize) -> String {
    format!("{count} finished to look at")
}
