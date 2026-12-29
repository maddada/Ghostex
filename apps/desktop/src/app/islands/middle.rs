//! The middle line of a pane's bar: the one the window's own buttons beside it (caption.rs) have,
//! to the pixel of the screen.
//!
//! CDXC:Islands 2026-12-29 DECISION:
//! User: "we need to shift the icons vertically here on top right so they match with close/maximise/minimize". The window's buttons stay, and what a bar has goes to their line, in every pane of the window's top row, the title and its icon too. A bar's height and what can be pressed stay as they are.
//!
//! CDXC:Islands 2026-12-29 WHY:
//! Lengths become whole pixels of the screen one by one. The window's buttons have the strip's margin and the bar's height as one length and a bar has them as two, so at a scale like 125% theirs is a pixel higher and its middle half a pixel lower, which put every icon a whole pixel off. And a line of text stands in its box by its font's ascent and descent, which is not where its capitals and digits have their middle.

use ghostex_islands_core::metrics::HEADER_H;
use gpui::{Div, Pixels, Styled as _, Window, px};

use super::caption::ICON;
use crate::app::helpers::{WORK_AREA_FRAME_MARGIN, app_draws_window_caption};

/// In pixels of the screen, where nothing else is said.
#[derive(Clone, Copy)]
pub(super) struct Middle {
    /// Of these per point.
    factor: f32,
    /// How much higher than a bar what the window's buttons have their middle in is.
    more: f32,
    /// That height.
    band: f32,
    /// A window's button's icon.
    icon: f32,
}

/// How a line of text is drawn so that its capitals and digits are on the middle line.
#[derive(Clone, Copy)]
pub(crate) struct LineOnMiddle {
    height: Pixels,
    down: Pixels,
}

/// As GPUI rounds a length.
fn whole(length: f32) -> f32 {
    (length.abs() - 0.5).ceil().copysign(length)
}

/// The nearest whole length to `length` that is as even or odd as `like`, so that both have the
/// same middle.
fn whole_like(length: f32, like: f32) -> f32 {
    let near = whole(length);
    match (near - like).rem_euclid(2.0) == 0.0 {
        true => near,
        false if length > near => near + 1.0,
        false => near - 1.0,
    }
}

impl Middle {
    /// `scale` is the zoom the bars are drawn at.
    pub(super) fn new(scale: f32, window: &Window) -> Self {
        let factor = window.scale_factor();
        let height = HEADER_H * scale;
        let bar = whole(height * factor);
        let band = match app_draws_window_caption(window) {
            true => {
                whole((WORK_AREA_FRAME_MARGIN + height) * factor)
                    - whole(WORK_AREA_FRAME_MARGIN * factor)
            }
            false => bar,
        };
        Self {
            factor,
            more: band - bar,
            band,
            icon: whole(ICON * scale * factor),
        }
    }

    /// Moves what `bar` centres onto the line.
    pub(super) fn of(&self, bar: Div) -> Div {
        let room = px(self.more.abs() / self.factor);
        match self.more > 0.0 {
            true => bar.pt(room),
            false => bar.pb(room),
        }
    }

    /// `size` (points), or a pixel off it, for an icon whose middle is then the line.
    pub(super) fn icon(&self, size: f32) -> f32 {
        whole_like(size * self.factor, self.icon) / self.factor
    }

    /// For text of `size` (points) in the font that is set now.
    pub(super) fn line(&self, size: f32, window: &Window) -> LineOnMiddle {
        let fonts = window.text_system();
        let font = fonts.resolve_font(&window.text_style().font());
        let of = |length: Pixels| length.as_f32() * self.factor;
        let size = px(size);
        let (height, down) = self.line_of(
            of(size),
            of(fonts.ascent(font, size)),
            of(fonts.descent(font, size)).abs(),
            of(fonts.cap_height(font, size)),
        );
        LineOnMiddle {
            height: px(height / self.factor),
            down: px(down / self.factor),
        }
    }

    /// Of a line with these measures: its height, whole pixels above and below the line's own
    /// middle, and how far down it goes to have its capitals there.
    fn line_of(&self, size: f32, ascent: f32, descent: f32, capitals: f32) -> (f32, f32) {
        let height = whole_like(size * 1.5, self.band);
        let base = whole((height + ascent - descent) * 0.5);
        // The window's icons have the line's middle, or half a pixel above it.
        let middle = (height - (self.band - self.icon).rem_euclid(2.0)) * 0.5;
        (height, whole(middle + capitals * 0.5) - base)
    }
}

impl LineOnMiddle {
    pub(crate) fn of(self, text: Div) -> Div {
        text.relative().line_height(self.height).top(self.down)
    }
}
