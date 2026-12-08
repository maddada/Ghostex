//! The page window's busy screen: what it waits for once a page has not arrived after a few
//! seconds, with Open in browser and Try again. It depends on nothing of the window, so the native
//! modal preview draws this same card (`bin/native_modal_demo/page_window_busy.rs`).
//!
//! CDXC:SessionChat 2026-12-08 DECISION:
//! User approved the speed plan's busy-screen actions (Q913 `busy-screen-actions`): after `SLOW_OPEN_AFTER` the window says what it is waiting for and offers Open in browser and Try again. It shows only while the page's HTML has not arrived (gxserver, or the computer a remote page lives on, has not answered); once the HTML is in, the page shows while its pictures load (`html_ready` in visual_page_modal.rs). Supersedes the 2026-12-07 single line "Ghostex is busy, so this page is taking longer than usual." with no way out.

use gpui::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

/// The card's colours, from the window's palette.
#[derive(Clone, Copy)]
pub(crate) struct BusyInk {
    pub(crate) title: Hsla,
    pub(crate) text: Hsla,
    pub(crate) button: Hsla,
    pub(crate) button_hover: Hsla,
    pub(crate) border: Hsla,
}

/// The card's title and line: who has not sent the page yet.
pub(crate) fn busy_wording(remote: bool) -> (&'static str, &'static str) {
    if remote {
        (
            "Waiting for the other computer",
            "That computer has not sent this page yet. Open it in your browser or try again.",
        )
    } else {
        (
            "Waiting for Ghostex",
            "Ghostex is busy and has not sent this page yet. Open it in your browser or try again.",
        )
    }
}

/// The busy card, with its two buttons.
pub(crate) fn busy_card(
    ink: BusyInk,
    remote: bool,
    on_open_in_browser: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_try_again: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (title, line) = busy_wording(remote);
    let action = |id: &'static str, label: &'static str| {
        div()
            .id(id)
            .cursor_pointer()
            .px(px(12.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(ink.border)
            .bg(ink.button)
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink.title)
            .hover(move |this| this.bg(ink.button_hover))
            .child(ghostex_i18n::tr(label))
    };
    div()
        .id("visual-page-busy")
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .px(px(28.0))
        .text_center()
        .text_size(px(13.0))
        .text_color(ink.text)
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink.title)
                .child(ghostex_i18n::tr(title)),
        )
        .child(
            div()
                .text_size(px(12.5))
                .max_w(px(280.0))
                .child(ghostex_i18n::tr(line)),
        )
        .child(
            div()
                .flex()
                .mt(px(8.0))
                .gap(px(8.0))
                .child(
                    action("visual-page-busy-open-in-browser", "Open in browser")
                        .on_click(on_open_in_browser),
                )
                .child(action("visual-page-busy-try-again", "Try again").on_click(on_try_again)),
        )
        .into_any_element()
}
