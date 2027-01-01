//! The line of colours over the map: what each colour on screen means, and nothing else.
//!
//! CDXC:Storage 2026-12-27 DECISION:
//! User took the suggestion "The color legend is long, gets cut off in narrow windows, and misses a color": the row names only the kinds that are on screen, the red of .git folders included, and wraps in a narrow window instead of losing its end.
//! WHY: the kinds are read from a layout as high as the map and this row together, not from the map's own tiles. A row that wraps makes the map lower, which can drop a tiny box and its kind, which would unwrap the row and bring the box back, for ever.

use std::rc::Rc;

use gpui::{
    AnyElement, Hsla, IntoElement as _, ParentElement as _, Styled as _, canvas, div,
    pattern_slash, px,
};
use gpui_component::h_flex;

use super::colors::{AGES, LEGEND, MapColors, age_bucket};
use super::format;
use super::model::{ComputerData, MapMetric, ScanPhase, StoragePage};
use super::render::progress_text;
use super::treemap::Tile;
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

/// What the boxes on screen are drawn with.
struct Shown {
    reclaim: bool,
    kinds: Vec<(&'static str, &'static str)>,
    ages: Vec<usize>,
}

impl Shown {
    fn of(tiles: &[Tile], now: i64) -> Self {
        let mut ages = [false; AGES.len()];
        for tile in tiles {
            ages[age_bucket(tile.modified_ms, now)] = true;
        }
        Self {
            reclaim: tiles.iter().any(|tile| tile.reclaim),
            kinds: LEGEND
                .into_iter()
                .filter(|(kind, _)| {
                    (tiles.iter()).any(|tile| tile.category.as_deref() == Some(*kind))
                })
                .collect(),
            ages: (0..AGES.len()).filter(|bucket| ages[*bucket]).collect(),
        }
    }
}

impl StoragePage {
    /// The boxes the legend speaks for (the module's comment says why these are not the map's own).
    pub(super) fn legend_tiles(&mut self) -> Rc<Vec<Tile>> {
        let map = self.map_bounds.get().size;
        let height = f32::from(map.height) + f32::from(self.legend_height.get());
        let Some(key) = self.layout_key_for(f32::from(map.width), height) else {
            return Rc::default();
        };
        if let Some((_, tiles)) = self.legend.as_ref().filter(|(made, _)| *made == key) {
            return tiles.clone();
        }
        let tiles = Rc::new(self.lay_out(&key));
        self.legend = Some((key, tiles.clone()));
        tiles
    }

    /// Totals and legend, or how far a scan got.
    pub(super) fn render_sub(
        &self,
        p: &ModalPalette,
        colors: MapColors,
        data: &ComputerData,
        tiles: &[Tile],
    ) -> AnyElement {
        let measured = self.legend_height.clone();
        let mut line = h_flex()
            .relative()
            .flex_shrink_0()
            .flex_wrap()
            .gap_x(px(14.0))
            .gap_y(px(3.0))
            .px(px(12.0))
            .py(px(6.0))
            .items_center()
            .whitespace_nowrap()
            .text_size(px(12.0))
            .text_color(hsla(p.muted))
            .child(
                canvas(
                    move |bounds, window, _| {
                        if measured.replace(bounds.size.height) != bounds.size.height {
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        if let ScanPhase::Scanning(progress) = &data.phase {
            return line
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(progress_text(progress.as_ref())),
                )
                .into_any_element();
        }
        if let Some((node, _)) = data.view_node() {
            line = line.child(div().flex_shrink_0().child(format!(
                "{} \u{b7} {}",
                format::bytes(node.bytes),
                format::files(node.files)
            )));
        }
        let now = format::now_ms();
        let shown = Shown::of(tiles, now);
        if shown.reclaim {
            let stripes = swatch(hsla(p.raised)).child(div().size_full().bg(pattern_slash(
                colors.hatch,
                1.0,
                3.0,
            )));
            line = line.child(entry(stripes, "Can be won back"));
        }
        if self.metric == MapMetric::Age {
            for bucket in shown.ages {
                let fill = colors.age_bucket_fill(bucket, 0);
                line = line.child(entry(swatch(fill), AGES[bucket]));
            }
        } else {
            for (kind, label) in shown.kinds {
                let fill = colors.category_accent(Some(kind));
                line = line.child(entry(swatch(fill), label));
            }
        }
        line.into_any_element()
    }
}

fn swatch(fill: Hsla) -> gpui::Div {
    div()
        .flex_shrink_0()
        .size(px(9.0))
        .rounded(px(2.0))
        .bg(fill)
}

fn entry(swatch: gpui::Div, label: &'static str) -> gpui::Div {
    h_flex()
        .flex_shrink_0()
        .gap(px(5.0))
        .items_center()
        .child(swatch)
        .child(label)
}
