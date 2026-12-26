//! What an island of the overview says while there is nothing to see of its chat or terminal yet.
//! A page that has not run since the start is not run for the overview: its card says which it is.

use gpui::{App, Div, ParentElement as _, SharedString, Styled as _, Window, div, px};

use super::bar::{face_icon, text_width};
use super::body::Body;
use super::stage::Face;
use super::tabs::readable;
use crate::app::helpers::titlebar::chrome_colors::*;

const TEXT: f32 = 12.0;
const ICON: f32 = 22.0;
const PAD: f32 = 8.0;

pub(super) struct StandIn {
    pub(super) card: Div,
    /// It is drawn in the place of the picture and not over it.
    pub(super) instead: bool,
}

/// `drawn` is whether there is a picture of what it shows, `width` the card's.
pub(super) fn stand_in(
    face: &Face,
    drawn: bool,
    width: f32,
    window: &Window,
    cx: &App,
) -> Option<StandIn> {
    let card = || {
        div()
            .absolute()
            .inset_0()
            .px(px(PAD))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
    };
    let says = |text: SharedString| {
        let whole = text_width(&text, TEXT, window);
        readable(whole, width - 2.0 * PAD).then(|| {
            div()
                .max_w_full()
                .truncate()
                .text_size(px(TEXT))
                .text_color(titlebar_text_color().opacity(0.6))
                .child(text)
        })
    };
    let over = |card| {
        Some(StandIn {
            card,
            instead: false,
        })
    };
    let word = |word| says(ghostex_i18n::tr(word).to_string().into());
    match &face.body {
        Some(Body::Page(pane)) => {
            if !pane.read(cx).waits() {
                return None;
            }
            let site = face.page.as_ref().map(|page| page.site.clone());
            let icon = face_icon(face, ICON);
            over(card().children(icon).children(site.and_then(says)))
        }
        // The card it has at its full size is too small to read here.
        Some(Body::Terminal(pane)) if pane.read(cx).sleeps() => Some(StandIn {
            card: card().children(word("Sleeping")),
            instead: true,
        }),
        Some(body) if drawn && !body.waits(cx) => None,
        _ => over(card().children(word("Loading…"))),
    }
}
