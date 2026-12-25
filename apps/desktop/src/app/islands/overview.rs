//! What is on the ground around the islands in the overview: each strip's name over it.

use ghostex_islands_core::{Frame, Rect, RowFrame};
use gpui::{
    AnyElement, Corners, Div, Hsla, IntoElement as _, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::element::at;
use super::lanes::lane_name;
use super::stage::IslandsStage;
use crate::app::helpers::*;

const TEXT: f32 = 13.0;
/// The room a strip's name gets, however narrow the islands under it are.
const NAME: f32 = 280.0;

/// `card` as a piece that floats over the strip: over the theme's blurred artwork when it has one.
pub(super) fn floating(card: Div, radius: f32, window: &Window) -> Div {
    let fill = titlebar_popup_menu_background();
    let backdrop = floating_glass_active(window)
        .then(|| {
            let radii = Corners::all(px(radius));
            floating_glass_backdrop(radii, fill, chrome_uses_light_appearance())
        })
        .flatten();
    card.rounded(px(radius))
        .shadow_lg()
        .border_1()
        .when(backdrop.is_none(), |card| card.bg(fill.opacity(1.0)))
        .children(backdrop)
}

fn text(words: impl Into<String>, size: f32, color: Hsla) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(size))
        .text_color(color)
        .child(words.into())
}

impl IslandsStage {
    /// The overview's names, over the islands.
    pub(super) fn lane_names(&self, frame: &Frame) -> Vec<AnyElement> {
        // They come with the last half of the way out, when there is room for them.
        let shown = ((frame.overview - 0.4) / 0.6).clamp(0.0, 1.0);
        let named = frame.rows.iter().filter(|_| shown > 0.0);
        named
            .filter_map(|row| self.lane_label(row, shown))
            .collect()
    }

    fn lane_label(&self, row: &RowFrame, shown: f32) -> Option<AnyElement> {
        let place = row.label?;
        // Nothing is beside it.
        let room = self.scene.view().right() - place.x;
        let place = Rect {
            w: place.w.max(NAME.min(room)),
            ..place
        };
        let color = if row.active {
            titlebar_active_text_color()
        } else {
            titlebar_text_color()
        };
        let name = lane_name(self.scene.lanes.get(row.lane)?);
        let label = at(place).flex().items_center().opacity(shown);
        Some(
            label
                .child(text(name.to_string(), TEXT, color))
                .into_any_element(),
        )
    }
}
