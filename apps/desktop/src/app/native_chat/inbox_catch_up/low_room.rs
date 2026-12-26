//! A card in a low window: its text scrolls under a fade that says there is more.

use super::*;
use crate::app::helpers::{LivePageGlass, layer_over};
use gpui::{Corners, Hsla, Pixels, ScrollHandle};
use std::cell::Cell;
use std::rc::Rc;

/// A window lower than this has no room to spare around a card.
pub(crate) const LOW: f32 = 600.0;
pub(super) const LOW_MARGIN: f32 = 12.0;
const FADE: f32 = 44.0;
const FADE_STEPS: usize = 22;

/// Which of the tried looks a test build draws.
pub(crate) fn trial() -> u8 {
    static TRIAL: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *TRIAL.get_or_init(|| {
        std::env::var("GHOSTEX_LOW_TRIAL")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    })
}

/// Where a card's text is scrolled to, and whether it goes on below.
#[derive(Clone, Default)]
pub(crate) struct CardScroll {
    pub(crate) handle: ScrollHandle,
    pub(crate) more: Rc<Cell<bool>>,
}

impl CardScroll {
    /// Looks after each layout whether there is more below; `redraw` when that changed.
    /// `edge` is the card's empty edge under its last line.
    pub(crate) fn watch(
        &self,
        edge: Pixels,
        redraw: impl Fn(&mut gpui::App) + 'static,
    ) -> AnyElement {
        let (handle, more) = (self.handle.clone(), self.more.clone());
        let redraw = Rc::new(redraw);
        gpui::canvas(
            move |_, _, cx| {
                let below = handle.max_offset().y + handle.offset().y > edge;
                if more.replace(below) != below {
                    let redraw = redraw.clone();
                    cx.defer(move |cx| redraw(cx));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// The text's fade into what is behind it, and the button that scrolls on. `side` keeps it off
    /// the card's round corners.
    pub(crate) fn fade(
        &self,
        glass: Option<&LivePageGlass>,
        wash: Hsla,
        side: Pixels,
        p: &ChatAppearance,
    ) -> Option<AnyElement> {
        if !self.more.get() {
            return None;
        }
        let s = p.scale;
        let step = (FADE * s / FADE_STEPS as f32).ceil();
        let steps = (0..FADE_STEPS).map(|at| {
            let shown = ((at + 1) as f32 / (FADE_STEPS as f32 * 0.8)).min(1.0);
            let slice = div().relative().w_full().h(px(step)).flex_shrink_0();
            match glass {
                Some(glass) => slice.child(glass.under(Corners::default(), wash, shown)),
                None => slice.bg(Hsla::from(layer_over(
                    wash,
                    gpui::Rgba::from(page_background(p.light)),
                ))
                .opacity(shown)),
            }
        });
        let handle = self.handle.clone();
        let fills = p.neutral_button_fills();
        Some(
            div()
                .absolute()
                .left(side)
                .right(side)
                .bottom_0()
                .flex()
                .flex_col()
                .children(steps)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_end()
                        .justify_center()
                        .pb(px(6.0 * s))
                        .child(
                            div()
                                .id("inbox-catch-up-more")
                                .role(gpui::Role::Button)
                                .aria_label("More below")
                                .h(px(24.0 * s))
                                .pl(px(10.0 * s))
                                .pr(px(8.0 * s))
                                .flex()
                                .items_center()
                                .gap(px(4.0 * s))
                                .rounded_full()
                                .text_size(px(12.0 * s))
                                .line_height(px(16.0 * s))
                                .text_color(p.foreground)
                                .chat_filled(fills, true)
                                .chat_cursor_pointer()
                                .child("More")
                                .child(
                                    gpui::svg()
                                        .path("titlebar/chevron-down.svg")
                                        .size(px(12.0 * s))
                                        .text_color(p.card_muted),
                                )
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    let page = handle.bounds().size.height - px(FADE);
                                    let mut to = handle.offset();
                                    to.y = (to.y - page.max(px(40.0))).max(-handle.max_offset().y);
                                    handle.set_offset(to);
                                    window.refresh();
                                }),
                        ),
                )
                .into_any_element(),
        )
    }
}
