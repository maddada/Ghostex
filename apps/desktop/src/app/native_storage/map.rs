//! The map: one box per folder, sized by what it takes (or holds, on Files), coloured by its kind
//! (or by its age, on Age), hatched when its space can be won back, outlined and lighter when selected.
//! A click goes into the folder under the pointer; Cmd or Ctrl click selects it; right click has the rest.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, canvas, div, pattern_slash, px,
};
use gpui_component::h_flex;

use super::colors::MapColors;
use super::format;
use super::model::{MapMetric, StoragePage};
use super::treemap::{self, Tile};

impl StoragePage {
    /// The map of the folder on screen, filling the space it is given.
    pub(super) fn render_map(&mut self, colors: MapColors, cx: &mut Context<Self>) -> AnyElement {
        let bounds = self.map_bounds.get();
        let tiles = self.tiles_for(f32::from(bounds.size.width), f32::from(bounds.size.height));
        let now = format::now_ms();
        let metric = self.metric;
        let hovered = self.hovered;
        let mut fills: Vec<AnyElement> = Vec::with_capacity(tiles.len());
        let mut outlines: Vec<(u8, AnyElement)> = Vec::new();
        if let Some(data) = self.current() {
            for (index, tile) in tiles.iter().enumerate() {
                let path = data.path_of(&tile.crumbs).unwrap_or_default();
                let picked = tile.others.is_none() && data.picks.contains_key(&path);
                let in_menu = tile.others.is_none()
                    && (self.menu.as_ref()).is_some_and(|menu| menu.paths.contains(&path));
                let covered = tile.others.is_none() && data.covered(&path);
                let fill = if metric == MapMetric::Age {
                    colors.age_fill(tile.modified_ms, now, tile.depth)
                } else {
                    colors.category_fill(tile.category.as_deref(), tile.depth)
                };
                let fill = if covered {
                    colors.picked_fill(fill)
                } else {
                    fill
                };
                fills.push(render_tile(tile, fill, covered, colors, metric));
                let ring = if picked || in_menu {
                    Some((1, 2.0, colors.picked))
                } else if hovered == Some(index) {
                    Some((2, 1.0, colors.hover))
                } else {
                    None
                };
                if let Some((rank, width, color)) = ring {
                    outlines.push((
                        rank,
                        div()
                            .absolute()
                            .left(px(tile.rect.x))
                            .top(px(tile.rect.y))
                            .w(px(tile.rect.w))
                            .h(px(tile.rect.h))
                            .rounded(px(3.0))
                            .border(px(width))
                            .border_color(color)
                            .into_any_element(),
                    ));
                }
            }
        }
        // The most important ring is drawn last, on top.
        outlines.sort_by_key(|(rank, _)| *rank);
        let measured = self.map_bounds.clone();
        div()
            .id("storage-map")
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .cursor_pointer()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let origin = this.map_bounds.get().origin;
                let x = f32::from(event.position.x - origin.x);
                let y = f32::from(event.position.y - origin.y);
                let hit = treemap::hit(&this.tiles, x, y);
                if hit != this.hovered {
                    this.hovered = hit;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.hovered.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    // The press that closes the menu does only that.
                    if this.menu.take().is_some() {
                        cx.notify();
                        return;
                    }
                    let origin = this.map_bounds.get().origin;
                    let x = f32::from(event.position.x - origin.x);
                    let y = f32::from(event.position.y - origin.y);
                    let Some(index) = treemap::hit(&this.tiles, x, y) else {
                        return;
                    };
                    let modifiers = event.modifiers;
                    // The map has no order, so Shift adds one folder like Cmd and Ctrl do.
                    if modifiers.platform || modifiers.control || modifiers.shift {
                        this.toggle_tile(index, cx);
                    } else {
                        this.open_tile(index, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    let origin = this.map_bounds.get().origin;
                    let x = f32::from(event.position.x - origin.x);
                    let y = f32::from(event.position.y - origin.y);
                    let index = treemap::hit(&this.tiles, x, y);
                    this.tile_menu(index, event.position, window, cx);
                }),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        // The layout was made for the size painted last; a new size lays it out
                        // again on the next frame.
                        if measured.get() != bounds {
                            measured.set(bounds);
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(fills)
            .children(outlines.into_iter().map(|(_, ring)| ring))
            .into_any_element()
    }

    /// The folder a click on `tile` goes into: itself, or the folder a file or the folded tail
    /// sits in. None when that is the folder on screen.
    pub(super) fn folder_to_open(&self, tile: &Tile) -> Option<Vec<usize>> {
        let mut crumbs = tile.crumbs.clone();
        if tile.others.is_none() && !tile.is_dir {
            crumbs.pop();
        }
        (crumbs.len() > self.current()?.crumbs.len()).then_some(crumbs)
    }

    /// A click on tile `index`: goes into its folder; a file of the folder on screen, which has
    /// none to go into, is selected.
    pub(super) fn open_tile(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(tile) = self.tiles.get(index).cloned() else {
            return;
        };
        match self.folder_to_open(&tile) {
            Some(crumbs) => self.open(crumbs, cx),
            None => self.toggle_tile(index, cx),
        }
    }
}

fn render_tile(
    tile: &Tile,
    fill: gpui::Hsla,
    covered: bool,
    colors: MapColors,
    metric: MapMetric,
) -> AnyElement {
    let rect = tile.rect;
    let label_band = tile.header.map(|header| header.h);
    let amount = match metric {
        MapMetric::Files if tile.others.is_none() => format::files(tile.files),
        _ => format::bytes(tile.bytes),
    };
    let label = (rect.w >= 36.0 && rect.h >= 16.0).then(|| {
        let name_color = if tile.others.is_some() {
            colors.label_dim
        } else {
            colors.label
        };
        h_flex()
            .absolute()
            .left_0()
            .top_0()
            .w_full()
            .h(px(label_band.unwrap_or(18.0)))
            .px(px(5.0))
            .gap(px(5.0))
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(
                div()
                    .min_w_0()
                    .flex_shrink_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(12.0))
                    .line_height(px(15.0))
                    .when(tile.depth == 0 && tile.header.is_some(), |this| {
                        this.font_weight(FontWeight::MEDIUM)
                    })
                    .text_color(name_color)
                    .child(tile.name.clone()),
            )
            .when(rect.w >= 90.0, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(colors.label_dim)
                        .child(amount),
                )
            })
    });
    div()
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .rounded(px(3.0))
        .overflow_hidden()
        .bg(fill)
        // Space that can be won back is hatched over any hue; only the outermost such folder
        // needs it, its children paint their own.
        .when(tile.reclaim && !covered, |this| {
            this.child(
                div()
                    .absolute()
                    .size_full()
                    .bg(pattern_slash(colors.hatch, 1.0, 6.0)),
            )
        })
        // A top-level folder carries a thin strip of its colour, so the first level reads first.
        .when(
            tile.depth == 0 && metric != MapMetric::Age && !covered,
            |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w_full()
                        .h(px(2.0f32.min(rect.h)))
                        .bg(colors
                            .category_accent(tile.category.as_deref())
                            .opacity(0.7)),
                )
            },
        )
        .children(label)
        .into_any_element()
}
