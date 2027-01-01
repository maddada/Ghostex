//! The buttons, notices and detail rows Remote draws.
use super::*;

/// How a Remote button reads: the one main action of a view, an ordinary
/// action, a low-key toggle, or a removal.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    Primary,
    Secondary,
    Quiet,
    Danger,
}

pub(super) fn button(
    label: &'static str,
    index: usize,
    look: Look,
    icon: Option<&'static str>,
) -> gpui::Stateful<gpui::Div> {
    let words = ghostex_i18n::tr(label);
    let ink = titlebar_active_text_color();
    let line = titlebar_popup_menu_border_color();
    let clear = gpui::transparent_black();
    let danger = channel_color(false);
    let (fill, text, edge) = match look {
        // CDXC:RemoteMachines 2026-12-15 DECISION: the user disliked a white filled button next to outlined ones ("looks like the full white one is bigger in height") and picked Soft tint (Q1639): the main action keeps the same outline shape with a faint wash and a slightly brighter border.
        Look::Primary => (ink.opacity(0.10), ink, ink.opacity(0.30)),
        Look::Secondary => (card_fill(), ink, line),
        Look::Quiet => (clear, ink.opacity(0.82), clear),
        Look::Danger => (card_fill(), danger, line),
    };
    let hover = titlebar_popup_menu_hover_color();
    h_flex()
        .id((label, index))
        .role(gpui::Role::Button)
        .aria_label(words)
        .focusable()
        .tab_stop(true)
        .flex_none()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .rounded(px(7.))
        .border_1()
        .border_color(edge)
        .bg(fill)
        .text_color(text)
        .px(px(12.))
        .py(px(6.))
        .map(|b| match look {
            Look::Primary => b
                .font_weight(FontWeight::SEMIBOLD)
                .hover(move |s| s.bg(ink.opacity(0.16)).border_color(ink.opacity(0.45)))
                .focus_visible(move |s| {
                    // Inside the edge: the fill is see-through, and an outer ring showed as a solid block.
                    s.shadow(super::super::focus_order::sidebar_focus_ring(ink, 1., true))
                }),
            Look::Secondary => b
                .hover(move |s| s.border_color(ink))
                .focus_visible(move |s| s.border_color(ink)),
            Look::Quiet => b
                .hover(move |s| s.bg(hover).text_color(ink))
                .focus_visible(move |s| s.border_color(ink)),
            Look::Danger => b
                .hover(move |s| s.border_color(danger))
                .focus_visible(move |s| s.border_color(danger)),
        })
        .when_some(icon, |b, icon| b.child(titlebar_svg_icon(icon, 15., text)))
        .when(!words.is_empty(), |b| b.child(words))
}

/// A secondary button: most Remote actions.
pub(super) fn action(label: &'static str, index: usize) -> gpui::Stateful<gpui::Div> {
    button(label, index, Look::Secondary, None)
}

/// A short notice in the chat box fill.
pub(super) fn note(s: impl Into<gpui::SharedString>) -> gpui::Div {
    muted(s)
        .bg(card_fill())
        .rounded(px(12.))
        .px(px(21.))
        .py(px(10.))
}

/// Scrolls the page down to what a click just added at its end.
///
/// CDXC:RemoteMachines 2026-12-22 WHY: GPUI drops a scroll to the bottom asked of a page that is
/// at its bottom already when any window finishes a frame, and the main window can draw before
/// Settings has laid the new part out. A pixel away from the bottom, the request is kept.
pub(super) fn scroll_down(scroll: &gpui::ScrollHandle) {
    let at = scroll.offset();
    scroll.set_offset(gpui::point(at.x, at.y + px(1.)));
    scroll.scroll_to_bottom();
}

pub(super) fn detail_card() -> gpui::Div {
    v_flex()
        .w_full()
        .flex_none()
        .bg(card_fill())
        .rounded(px(12.))
        .border_1()
        .border_color(titlebar_popup_menu_border_color())
        .px(px(20.))
        .py(px(14.))
        .gap(px(8.))
}

/// One labelled value in Connection details.
pub(super) fn fact(label: &'static str, value: impl Into<gpui::SharedString>) -> gpui::Div {
    h_flex()
        .flex_wrap()
        .gap(px(12.))
        .child(muted(label).w(px(150.)).flex_none())
        .child(div().child(crate::app::screenshot_mode::masked_string(value.into())))
}

/// The line above every row of the list.
pub(super) fn row_frame() -> gpui::Div {
    div()
        .py(px(4.))
        .border_t_1()
        .border_color(titlebar_popup_menu_border_color())
}

/// The part of a row the pointer lights up. It reaches past the text, which stays on the edge.
pub(super) fn row_body(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .mx(px(-8.))
        .px(px(8.))
        .min_h(px(52.))
        .gap(px(12.))
        .items_center()
        .rounded(px(8.))
}

/// The dot before a computer's line: green while it is connected, red while it can't be reached.
pub(super) fn dot(color: gpui::Hsla) -> gpui::Div {
    div().flex_none().size(px(7.)).rounded_full().bg(color)
}

/// The tile a computer's icon sits in.
pub(super) fn icon_tile(icon: AnyElement) -> gpui::Div {
    let ink = titlebar_active_text_color();
    h_flex()
        .flex_none()
        .size(px(32.))
        .justify_center()
        .items_center()
        .rounded(px(7.))
        .border_1()
        .border_color(titlebar_popup_menu_border_color())
        .bg(ink.opacity(0.04))
        .child(icon)
}

/// A computer's name with its status under it, the name `quiet` when it is no longer in use.
pub(super) fn name_and_status(
    name: &str,
    line: impl Into<gpui::SharedString>,
    color: gpui::Hsla,
    quiet: bool,
) -> gpui::Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(1.))
        .child(
            div()
                .truncate()
                .when(!quiet, |name| name.font_weight(FontWeight::SEMIBOLD))
                .when(quiet, |name| {
                    name.text_color(titlebar_active_text_color().opacity(0.72))
                })
                .child(crate::app::screenshot_mode::masked_string(name.to_owned())),
        )
        .child(muted(line).text_color(color).truncate())
}

pub(super) fn quiet_ink() -> gpui::Hsla {
    titlebar_active_text_color().opacity(0.72)
}
