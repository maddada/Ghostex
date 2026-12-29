//! Where the islands of one lane rest. Pure: the same lane and view always give the same answer,
//! and `scene` animates between answers.
//!
//! Two rules:
//! 1. While every column fits, the columns share the view and nothing scrolls.
//! 2. Once they do not fit, a column's width no longer depends on what has the focus. Moving
//!    between islands is then a pure slide: no page reflows, no text wraps again. Widths are
//!    chosen so that whole islands plus a thin slice of each neighbour fill the view exactly, until
//!    the user drags a gap: that moves the gap and leaves the rest of the lane as it is.

use crate::geom::{Rect, Size};
use crate::metrics::{GAP, OVERVIEW_GAP, PEEK, SLOT};
use crate::model::*;

/// Where a dragged thing would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
    /// A column of its own, before column `index`.
    Column { index: usize },
    /// In a column, before tile `index`.
    Stack { col: usize, index: usize },
    /// As a tab of that island: before tab `index` of those it has now, or last when the pointer is
    /// not on its tabs.
    Tabs { tile: TileId, index: Option<usize> },
}

#[derive(Clone, Debug, Default)]
pub struct LaneLayout {
    /// Strip coordinates: x from the strip's start, y from the view's top.
    pub tiles: Vec<(TileId, Rect)>,
    /// Each column's x and width, in order (columns whose only tile is being dragged are skipped).
    pub columns: Vec<(usize, f32, f32)>,
    pub total: f32,
    pub max_cam: f32,
    /// Everything fits, nothing scrolls.
    pub fits: bool,
    /// The opening for the dragged thing.
    pub slot: Option<Rect>,
    /// Camera positions that rest well, ascending.
    stops: Vec<f32>,
    ranges: Vec<(usize, f32, f32)>,
    view: f32,
}

/// How many one unit columns the view holds side by side.
pub fn units(view: f32) -> usize {
    if view < 980.0 {
        1
    } else {
        ((view / 640.0) as usize).max(2)
    }
}

/// What a lane that scrolls has between its two slices.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Room {
    /// The widest a dragged column gets.
    pub(crate) most: f32,
    /// The narrowest: never as little as a slice.
    pub(crate) least: f32,
    /// Half a unit. A whole number of them fits.
    step: f32,
}

impl Room {
    pub(crate) fn of(view: f32) -> Self {
        let most = view - 2.0 * (PEEK + GAP);
        Self {
            most,
            least: most.min(300.0),
            step: (most + GAP) / (2 * units(view)) as f32,
        }
    }

    fn wide(self, steps: f32) -> f32 {
        steps * self.step - GAP
    }

    /// Shares of columns that fill the room, each with a gap, add up to 1.
    pub(crate) fn share(self, width: f32) -> f32 {
        (width + GAP) / (self.most + GAP)
    }

    fn width(self, share: f32) -> f32 {
        (share * (self.most + GAP) - GAP).max(self.least)
    }

    /// How far it is from this width to the nearest whole step.
    pub(crate) fn to_step(self, width: f32) -> f32 {
        self.wide(((width + GAP) / self.step).round()) - width
    }
}

pub(crate) fn weight(kind: ContentKind) -> f32 {
    match kind {
        ContentKind::Page => 1.35,
        ContentKind::View => 1.2,
        ContentKind::Chat | ContentKind::Terminal => 1.0,
    }
}

/// `skip` is an island being dragged: the others close ranks as if it were gone.
pub fn lane_layout(
    lane: &Lane,
    view: Size,
    drop: Option<Drop>,
    skip: Option<TileId>,
) -> LaneLayout {
    struct Col<'a> {
        index: usize,
        tiles: Vec<&'a Tile>,
        width: Width,
        weight: f32,
    }
    let cols: Vec<Col> = lane
        .columns
        .iter()
        .enumerate()
        .filter_map(|(index, c)| {
            let tiles: Vec<&Tile> = c.tiles.iter().filter(|t| Some(t.id) != skip).collect();
            let weights = tiles.iter().map(|t| weight(t.content().kind));
            let weight = match c.held {
                Some((held, _)) => held,
                None => weights.fold(1.0, f32::max),
            };
            (!tiles.is_empty()).then_some(Col {
                index,
                tiles,
                width: c.width,
                weight,
            })
        })
        .collect();
    let n = cols.len();
    let slot_at = match drop {
        Some(Drop::Column { index }) => Some(cols.iter().filter(|c| c.index < index).count()),
        _ => None,
    };
    let mut out = LaneLayout {
        view: view.w,
        ..LaneLayout::default()
    };
    if n == 0 {
        out.fits = true;
        out.stops = vec![0.0];
        // An empty lane is as wide as the view.
        out.total = view.w;
        out.slot = slot_at.map(|_| Rect::new(0.0, 0.0, view.w, view.h));
        return out;
    }
    let v = view.w;
    let k = units(v);
    let slot_room = if slot_at.is_some() { SLOT + GAP } else { 0.0 };
    let fills = cols.iter().any(|c| c.width == Width::Fill) && n > 1;
    let gaps = GAP * (n as f32 - 1.0);
    let customs: f32 = cols
        .iter()
        .map(|c| c.width.share().map_or(0.0, |f| f * (v - gaps)))
        .sum();
    let autos = cols.iter().filter(|c| c.width == Width::Auto).count();
    let auto_min = if v < 980.0 { v } else { 400.0 };
    out.fits =
        n == 1 || (!fills && n <= k.max(1) && customs + autos as f32 * auto_min + gaps <= v + 0.5);

    let widths: Vec<f32> = if out.fits {
        let room = v - gaps - slot_room;
        // Custom widths are honoured as weights too, so the row always fills the view exactly.
        let auto_total: f32 = cols
            .iter()
            .filter(|c| c.width == Width::Auto)
            .map(|c| c.weight)
            .sum::<f32>();
        let custom_total: f32 = cols.iter().filter_map(|c| c.width.share()).sum();
        let auto_share = (1.0 - custom_total).max(0.2);
        let share = |c: &Col| {
            c.width
                .share()
                .unwrap_or(auto_share * c.weight / auto_total.max(0.001))
        };
        let sum: f32 = cols.iter().map(share).sum();
        cols.iter().map(|c| room * share(c) / sum).collect()
    } else {
        let edge = PEEK + GAP;
        // Widths are whole steps of half a unit. Between the two slices there is then always
        // room for a whole number of steps, and no column can rest as a sliver. Where dragged ones
        // could, `cam_for` rests the strip a little further on.
        let room = Room::of(v);
        let least = if room.wide(1.0) < 300.0 { 2.0 } else { 1.0 };
        let fill =
            |i: usize| v - if i > 0 { edge } else { 0.0 } - if i + 1 < n { edge } else { 0.0 };
        cols.iter()
            .enumerate()
            .map(|(i, c)| match c.width {
                Width::Auto => room.wide(2.0),
                Width::Custom(f) => room.wide(
                    ((f * v + GAP) / room.step)
                        .round()
                        .max(least)
                        .min(2.0 * k as f32),
                ),
                Width::Dragged(f) => room.width(f).min(fill(i)),
                Width::Fill => fill(i),
            })
            .collect()
    };

    // Narrow columns can leave room: they share it, so the strip never ends inside the view.
    let short = (v - gaps - slot_room) / widths.iter().sum::<f32>();
    let widths: Vec<f32> = widths.iter().map(|w| w * short.max(1.0)).collect();

    let mut x = 0.0;
    for (i, c) in cols.iter().enumerate() {
        if slot_at == Some(i) {
            out.slot = Some(Rect::new(x, 0.0, SLOT, view.h));
            x += SLOT + GAP;
        }
        let w = widths[i];
        let stack_at = match drop {
            Some(Drop::Stack { col, index }) if col == c.index => Some(index),
            _ => None,
        };
        let count = c.tiles.len() as f32 + if stack_at.is_some() { 0.6 } else { 0.0 };
        let shares: f32 =
            c.tiles.iter().map(|t| t.share).sum::<f32>() * count / c.tiles.len() as f32;
        let holes = c.tiles.len() + stack_at.is_some() as usize;
        let room = view.h - GAP * (holes as f32 - 1.0);
        let slot_h = room * (0.6 * shares / count) / shares;
        let mut y = 0.0;
        let original = &lane.columns[c.index].tiles;
        for t in &c.tiles {
            let at = original.iter().position(|o| o.id == t.id).unwrap_or(0);
            if stack_at == Some(at) {
                out.slot = Some(Rect::new(x, y, w, slot_h));
                y += slot_h + GAP;
            }
            let h = room * t.share / shares;
            out.tiles.push((t.id, Rect::new(x, y, w, h)));
            y += h + GAP;
        }
        if stack_at.is_some_and(|at| at >= original.len()) {
            out.slot = Some(Rect::new(x, y, w, slot_h));
        }
        out.columns.push((c.index, x, w));
        x += w + GAP;
    }
    if slot_at == Some(n) {
        out.slot = Some(Rect::new(x, 0.0, SLOT, view.h));
        x += SLOT + GAP;
    }
    out.total = x - GAP;
    out.max_cam = if out.fits {
        0.0
    } else {
        (out.total - v).max(0.0)
    };

    let edge = PEEK + GAP;
    for (i, &(index, cx, cw)) in out.columns.iter().enumerate() {
        let lo = cx + cw + if i + 1 < n { edge } else { 0.0 } - v;
        let hi = cx - if i > 0 { edge } else { 0.0 };
        let (lo, hi) = (lo.clamp(0.0, out.max_cam), hi.clamp(0.0, out.max_cam));
        // Wider than the view: its left edge wins.
        let lo = lo.min(hi);
        out.ranges.push((index, lo, hi));
        out.stops.extend([lo, hi]);
    }
    out.stops.sort_by(f32::total_cmp);
    out.stops.dedup_by(|a, b| (*a - *b).abs() < 10.0);
    out
}

impl LaneLayout {
    /// Where column `index` starts in the strip.
    pub(crate) fn column_x(&self, index: usize) -> Option<f32> {
        let column = self.columns.iter().find(|c| c.0 == index);
        column.map(|c| c.1)
    }

    /// The smallest camera move that shows column `index` whole, with a slice of its neighbours, and
    /// leaves no other one cut to less than a slice.
    pub fn cam_for(&self, index: usize, cam: f32) -> f32 {
        let Some(&(_, lo, hi)) = self.ranges.iter().find(|r| r.0 == index) else {
            return cam.clamp(0.0, self.max_cam);
        };
        self.rest_within(lo, hi, cam)
    }

    /// `cam_for` for two columns at once. `None` when the view has no room for both.
    pub(crate) fn cam_for_both(&self, a: usize, b: usize, cam: f32) -> Option<f32> {
        let range = |index| self.ranges.iter().find(|r| r.0 == index);
        let (&(_, a_lo, a_hi), &(_, b_lo, b_hi)) = (range(a)?, range(b)?);
        let (lo, hi) = (a_lo.max(b_lo), a_hi.min(b_hi));
        // Two that fill the room have one place only, up to what rounding makes of it.
        (lo <= hi + 1.0).then(|| self.rest_within(lo.min(hi), hi, cam))
    }

    /// The place from `lo` to `hi` nearest to `cam` that leaves no column cut to less than a slice.
    fn rest_within(&self, lo: f32, hi: f32, cam: f32) -> f32 {
        let at = cam.clamp(lo, hi);
        if self.clean(at, false) {
            return at;
        }
        // A stop, or, when none is near, where the sliver is just out of view.
        let stops = self.stops.iter().filter(|s| self.clean(**s, false));
        let edges = self.columns.iter();
        let edges = edges.flat_map(|&(_, x, w)| [x, x + w - self.view]);
        stops
            .map(|s| (*s, 0.0))
            .chain(
                edges
                    .filter(|c| self.clean(*c, true))
                    .map(|c| (c, 2.0 * PEEK)),
            )
            .filter(|(c, _)| (lo..=hi).contains(c))
            .map(|(c, extra)| (c, (c - at).abs() + extra))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(at, |(c, _)| c)
    }

    /// Whether the column cut by each edge of the view shows at least as much as a slice. With
    /// `flush` the next one may also be just out of view.
    fn clean(&self, cam: f32, flush: bool) -> bool {
        let end = cam + self.view;
        let shows = |cut: bool, by: f32, last: bool, apart: f32| {
            if cut {
                by > PEEK - 1.0
            } else {
                last || (flush && apart < 1.0)
            }
        };
        let first = self.columns.iter().position(|c| c.1 + c.2 > cam + 1.0);
        let last = self.columns.iter().rposition(|c| c.1 < end - 1.0);
        let (Some(first), Some(last)) = (first, last) else {
            return false;
        };
        let (_, x, w) = self.columns[first];
        let left = shows(x < cam - 1.0, x + w - cam, first == 0, x - cam);
        let (_, x, w) = self.columns[last];
        let at_end = last + 1 == self.columns.len();
        left && shows(x + w > end + 1.0, end - x, at_end, end - x - w)
    }

    /// Where the camera goes in a view of another size: from a stop to a stop, and from where a
    /// dragged gap left it to the same place.
    pub(crate) fn cam_from(&self, old: &LaneLayout, cam: f32) -> f32 {
        let edge = PEEK + GAP;
        let grown = (Room::of(self.view).most + GAP) / (Room::of(old.view).most + GAP);
        let to = (cam + edge) * grown - edge;
        if old.stops.iter().any(|s| (s - cam).abs() < 1.0) {
            let near = |a: &&f32, b: &&f32| (**a - to).abs().total_cmp(&(**b - to).abs());
            return self.stops.iter().min_by(near).copied().unwrap_or(to);
        }
        to
    }

    /// Whether a column shows whole with the camera at `cam`.
    pub fn whole(&self, index: usize, cam: f32, view: f32) -> bool {
        self.columns
            .iter()
            .find(|c| c.0 == index)
            .is_some_and(|&(_, x, w)| x - cam > -1.5 && x + w - cam < view + 1.5)
    }

    /// How many columns, or the opening for one, come before `x`.
    pub(crate) fn nth(&self, x: f32) -> usize {
        let opening = self
            .slot
            .filter(|s| !self.columns.iter().any(|c| c.1 == s.x));
        self.columns.iter().filter(|c| c.1 < x - 0.5).count()
            + opening.is_some_and(|s| s.x < x - 0.5) as usize
    }

    /// The strip's length with the extra room it gets when zoomed out.
    pub(crate) fn spread_total(&self) -> f32 {
        self.total + OVERVIEW_GAP * self.columns.len().saturating_sub(1) as f32
    }

    /// Columns before this island, islands above it in its stack, and the size of that stack.
    pub(crate) fn place(&self, id: TileId) -> Option<(usize, usize, usize)> {
        let rect = self.rect(id)?;
        let stack = || {
            let same = |t: &&(TileId, Rect)| (t.1.x - rect.x).abs() < 0.5;
            self.tiles.iter().filter(same)
        };
        let above = stack().filter(|t| t.1.y < rect.y - 0.5).count();
        Some((self.nth(rect.x), above, stack().count()))
    }

    /// Whether an island's width differs by clearly more than the view's did.
    pub(crate) fn reflows(&self, next: &LaneLayout, by: f32) -> bool {
        let mut both = self.columns.iter().zip(&next.columns);
        both.any(|(a, b)| (a.2 - b.2).abs() > by + 24.0)
    }

    pub fn rect(&self, id: TileId) -> Option<Rect> {
        self.tiles.iter().find(|t| t.0 == id).map(|t| t.1)
    }
}
