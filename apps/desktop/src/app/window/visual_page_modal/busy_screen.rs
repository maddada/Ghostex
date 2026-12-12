//! The page window's busy screen: a spinner and what it waits for once a page has not arrived after
//! a few seconds, while the window asks for the page again on its own (`RETRY_AFTER` in
//! visual_page_modal.rs). It depends on nothing of the window, so the native modal preview draws
//! this same card (`bin/native_modal_demo/page_window_busy.rs`).
//!
//! CDXC:SessionChat 2026-12-08 DECISION:
//! User, of the busy screen with Open in browser and Try again: "opening in browser might not work. it'll just show not found. please remove. also no need for try again just try every x seconds and show a spinner". After `SLOW_OPEN_AFTER` without the page's HTML the window shows a spinner and who has not sent the page, and asks for it again by itself until it arrives; no buttons. Supersedes the same day's Q913 `busy-screen-actions` card with Open in browser and Try again, and the 2026-12-07 single line "Ghostex is busy, so this page is taking longer than usual."

use gpui::{AnyElement, FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _, div, px};

/// The card's colours, from the window's palette.
#[derive(Clone, Copy)]
pub(crate) struct BusyInk {
    pub(crate) title: Hsla,
    pub(crate) text: Hsla,
}

/// The card's title and line: who has not sent the page yet.
pub(crate) fn busy_wording(remote: bool) -> (&'static str, &'static str) {
    if remote {
        (
            "Waiting for the other computer",
            "That computer has not sent this page yet. Ghostex keeps trying.",
        )
    } else {
        (
            "Waiting for Ghostex",
            "Ghostex is busy and has not sent this page yet. It keeps trying.",
        )
    }
}

/// The busy card under `spinner`.
pub(crate) fn busy_card(ink: BusyInk, remote: bool, spinner: AnyElement) -> AnyElement {
    let (title, line) = busy_wording(remote);
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .px(px(28.0))
        .text_center()
        .text_size(px(13.0))
        .text_color(ink.text)
        .child(div().mb(px(6.0)).child(spinner))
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
        .into_any_element()
}
