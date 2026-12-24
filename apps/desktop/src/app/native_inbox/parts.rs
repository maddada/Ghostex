//! The page's small shared pieces: its buttons, icon buttons, a project's letter tile and ages.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Div, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::h_flex;

use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::window::native_modal_kit::{
    MODAL_RADIUS_CONTROL, ModalPalette, hsla, modal_icon, neutral_button_fills,
    ui_focus_ring_inset, ui_hover_wash,
};

pub(super) const ROW_TEXT: f32 = 14.0;
pub(super) const SMALL_TEXT: f32 = 12.0;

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
        .h(px(28.0))
        .px(px(10.0))
        .gap(px(6.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .bg(hsla(fills.rest))
        .hover(move |button| button.bg(hsla(fills.hover)))
        .active(move |button| button.bg(hsla(fills.pressed)))
        .cursor_pointer()
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .text_color(hsla(p.foreground))
        .when_some(icon, |button, icon| {
            button.child(modal_icon(icon, 14.0, p.muted))
        })
        .child(label)
        .when(more, |button| {
            button.child(modal_icon("titlebar/chevron-down.svg", 13.0, p.muted))
        })
}

/// A quiet icon button; the caller adds its click.
pub(super) fn icon_button(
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
        .size(px(26.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(move |button| button.bg(hsla(wash)))
        .tooltip(move |window, cx| crate::app::screenshot_mode::tooltip(label).build(window, cx))
        .child(modal_icon(icon, 15.0, p.muted))
}

/// Urgent's mark, in a tile like a project's own so its head stands on the same line as theirs.
///
/// CDXC:Inbox 2026-12-24 DECISION:
/// User, of Urgent on top of the list: "this area doesn't look good because doesn't match the rest of the page in terms of alignment and the icon of urgent isn't the best honestly". Its head and rows take a project's own columns (chevron, tile, name; rows under the name), it folds like one, and a flame in a tile replaces the clock, which also means snoozed here.
pub(super) fn urgent_tile() -> impl IntoElement {
    let pink = gpui::rgb(QUESTION_COLOR);
    div()
        .flex_shrink_0()
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .bg(hsla(pink).opacity(0.16))
        .child(modal_icon("titlebar/flame-filled.svg", 12.0, pink))
}

/// A project's first letter, as the sidebar tiles it.
pub(super) fn letter_tile(name: &str, p: &ModalPalette) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .bg(hsla(p.raised_hover))
        .text_color(hsla(p.muted))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            name.trim()
                .chars()
                .next()
                .map(|letter| letter.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_string()),
        )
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
