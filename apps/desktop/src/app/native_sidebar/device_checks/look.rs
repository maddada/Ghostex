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
        .aria_label(label)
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
                    s.shadow(super::super::focus_order::sidebar_focus_ring(
                        ink, 1., false,
                    ))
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
        .when(!label.is_empty(), |b| b.child(label))
}

/// A secondary button: most Remote actions.
pub(super) fn action(label: &'static str, index: usize) -> gpui::Stateful<gpui::Div> {
    button(label, index, Look::Secondary, None)
}

/// A short notice in the chat box fill.
pub(super) fn note(s: impl Into<gpui::SharedString>) -> gpui::Div {
    muted(s)
        .bg(card_fill())
        .rounded(px(10.))
        .px(px(12.))
        .py(px(9.))
}

pub(super) fn detail_card() -> gpui::Div {
    v_flex()
        .w_full()
        .flex_none()
        .bg(card_fill())
        .rounded(px(11.))
        .p(px(15.))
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
