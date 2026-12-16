//! The squarified treemap the Storage page draws, laid out over the scanner's `ScanNode` tree.
//!
//! Ported from disktree's layout (`crates/disktree-core/src/treemap.rs`,
//! https://github.com/tobi/disktree, MIT License, Copyright (c) 2026 Tobi Lütke): Bruls, Huizing
//! and van Wijk's squarified algorithm, the band a subdivided folder keeps for its name, the wider
//! gap between top-level folders, and the tail of a long child list folded into one tile. What
//! changed: it walks the wire tree the scanner sends (children already cut to the largest few, the
//! rest in `more_bytes`/`more_count`) instead of disktree's arena tree, and drops its filter.

use ghostex_gx_protocol::storage_component::ScanNode;

/// An axis-aligned rectangle in the map's own pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

impl Rect {
    pub(crate) const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub(crate) fn right(&self) -> f32 {
        self.x + self.w
    }

    pub(crate) fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub(crate) fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Shrink on every side, never past empty.
    fn inset(&self, padding: f32) -> Self {
        let w = padding.mul_add(-2.0, self.w).max(0.0);
        let h = padding.mul_add(-2.0, self.h).max(0.0);
        Self::new(self.x + padding, self.y + padding, w, h)
    }
}

/// What the tiles are sized by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Measure {
    Bytes,
    Files,
}

impl Measure {
    fn of(self, node: &ScanNode) -> u64 {
        match self {
            Measure::Bytes => node.bytes,
            Measure::Files => node.files,
        }
    }
}

/// One rectangle of the mosaic.
#[derive(Clone, Debug)]
pub(crate) struct Tile {
    /// Child indices from the scanned tree's root to this node. For the folded tail
    /// (`others`), the crumbs of the folder it belongs to.
    pub(crate) crumbs: Vec<usize>,
    pub(crate) rect: Rect,
    /// 0 for the children of the folder on screen.
    pub(crate) depth: u32,
    /// The band a subdivided folder keeps for its name; its children sit below it.
    pub(crate) header: Option<Rect>,
    /// The folded tail: how many entries it stands for.
    pub(crate) others: Option<u32>,
    pub(crate) name: String,
    pub(crate) bytes: u64,
    pub(crate) files: u64,
    pub(crate) is_dir: bool,
    pub(crate) category: Option<String>,
    pub(crate) reclaim: bool,
    pub(crate) modified_ms: i64,
}

/// How much of the tree to draw, and how finely.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayoutOptions {
    pub(crate) max_depth: u32,
    pub(crate) padding: f32,
    pub(crate) padding_outer: f32,
    pub(crate) min_tile: f32,
    pub(crate) header: f32,
    pub(crate) header_inner: f32,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            max_depth: 3,
            padding: 1.5,
            padding_outer: 3.0,
            min_tile: 6.0,
            header: 20.0,
            header_inner: 17.0,
        }
    }
}

/// Lays out everything beneath `root` (which sits at `root_crumbs` in the scanned tree) in `area`.
pub(crate) fn layout(
    root: &ScanNode,
    root_crumbs: &[usize],
    area: Rect,
    measure: Measure,
    options: &LayoutOptions,
) -> Vec<Tile> {
    let mut tiles = Vec::new();
    let mut crumbs = root_crumbs.to_vec();
    place_children(root, area, measure, options, 0, &mut crumbs, &mut tiles);
    tiles
}

fn place_children(
    node: &ScanNode,
    area: Rect,
    measure: Measure,
    options: &LayoutOptions,
    depth: u32,
    crumbs: &mut Vec<usize>,
    out: &mut Vec<Tile>,
) {
    if area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    let mut ranked: Vec<(usize, f64)> = node
        .children
        .iter()
        .enumerate()
        .map(|(index, child)| (index, measure.of(child) as f64))
        .filter(|(_, value)| *value > 0.0)
        .collect();
    ranked.sort_by(|left, right| right.1.total_cmp(&left.1).then(left.0.cmp(&right.0)));
    let mut values: Vec<f64> = ranked.iter().map(|(_, value)| *value).collect();
    let mut sources: Vec<Option<usize>> = ranked.iter().map(|(index, _)| Some(*index)).collect();
    // The scanner folded what it left out (past its per-folder limit) into `more_*`; it keeps its
    // area as one tile. Only bytes are known for it, so it shows only when sizing by bytes.
    if measure == Measure::Bytes && node.more_bytes > 0 {
        values.push(node.more_bytes as f64);
        sources.push(None);
    }
    if values.is_empty() {
        return;
    }
    for (slot, raw) in squarify(&values, area).iter().enumerate() {
        let rect = raw.inset(if depth == 0 {
            options.padding_outer
        } else {
            options.padding
        });
        if rect.w < options.min_tile || rect.h < options.min_tile {
            continue;
        }
        let Some(index) = sources[slot] else {
            out.push(Tile {
                crumbs: crumbs.clone(),
                rect,
                depth,
                header: None,
                others: Some(node.more_count),
                name: format!("{} more", node.more_count),
                bytes: node.more_bytes,
                files: 0,
                is_dir: false,
                category: node.category.clone(),
                reclaim: node.reclaim.is_some(),
                modified_ms: node.modified_ms,
            });
            continue;
        };
        let child = &node.children[index];
        let subdividable =
            child.is_dir && !child.children.is_empty() && depth + 1 < options.max_depth;
        let header = subdividable
            .then(|| header_band(rect, options, depth))
            .flatten();
        crumbs.push(index);
        out.push(Tile {
            crumbs: crumbs.clone(),
            rect,
            depth,
            header,
            others: None,
            name: child.name.clone(),
            bytes: child.bytes,
            files: child.files,
            is_dir: child.is_dir,
            category: child.category.clone(),
            reclaim: child.reclaim.is_some(),
            modified_ms: child.modified_ms,
        });
        if let Some(header) = header {
            let body = Rect::new(
                rect.x,
                header.bottom(),
                rect.w,
                rect.bottom() - header.bottom(),
            );
            place_children(child, body, measure, options, depth + 1, crumbs, out);
        }
        crumbs.pop();
    }
}

/// The band a folder keeps for its name, or `None` when that would leave its children no room.
fn header_band(rect: Rect, options: &LayoutOptions, depth: u32) -> Option<Rect> {
    let height = if depth == 0 {
        options.header
    } else {
        options.header_inner
    };
    let body = rect.h - height;
    if rect.w < 44.0 || body < options.min_tile * 3.0 {
        return None;
    }
    Some(Rect::new(rect.x, rect.y, rect.w, height))
}

/// Splits `area` into one rectangle per value, proportional to it, in the order of `values`.
fn squarify(values: &[f64], area: Rect) -> Vec<Rect> {
    let mut rects = vec![Rect::default(); values.len()];
    let total: f64 = values.iter().filter(|value| **value > 0.0).sum();
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return rects;
    }
    let mut order: Vec<usize> = (0..values.len()).filter(|i| values[*i] > 0.0).collect();
    order.sort_by(|left, right| values[*right].total_cmp(&values[*left]));
    let scale = f64::from(area.w) * f64::from(area.h) / total;
    let areas: Vec<f64> = order.iter().map(|index| values[*index] * scale).collect();

    let mut free = area;
    let mut start = 0;
    while start < areas.len() {
        let side = f64::from(free.w.min(free.h));
        let mut end = start + 1;
        let mut row_sum = areas[start];
        let mut row_worst = worst_ratio(&areas[start..end], row_sum, side);
        while end < areas.len() {
            let candidate_sum = row_sum + areas[end];
            let candidate_worst = worst_ratio(&areas[start..=end], candidate_sum, side);
            if candidate_worst > row_worst {
                break;
            }
            row_sum = candidate_sum;
            row_worst = candidate_worst;
            end += 1;
        }
        if free.w >= free.h {
            // A vertical strip on the left; tiles stack top to bottom.
            let strip_w = ((row_sum / f64::from(free.h)) as f32).min(free.w);
            let mut y = free.y;
            for index in start..end {
                let height = if strip_w > 0.0 {
                    (areas[index] / f64::from(strip_w)) as f32
                } else {
                    0.0
                };
                let height = height.min(free.bottom() - y).max(0.0);
                rects[order[index]] = Rect::new(free.x, y, strip_w, height);
                y += height;
            }
            free.x += strip_w;
            free.w -= strip_w;
        } else {
            // A horizontal strip along the top; tiles run left to right.
            let strip_h = ((row_sum / f64::from(free.w)) as f32).min(free.h);
            let mut x = free.x;
            for index in start..end {
                let width = if strip_h > 0.0 {
                    (areas[index] / f64::from(strip_h)) as f32
                } else {
                    0.0
                };
                let width = width.min(free.right() - x).max(0.0);
                rects[order[index]] = Rect::new(x, free.y, width, strip_h);
                x += width;
            }
            free.y += strip_h;
            free.h -= strip_h;
        }
        start = end;
    }
    rects
}

/// Worst (largest) aspect ratio in a row of `areas` laid along `side`.
fn worst_ratio(areas: &[f64], row_sum: f64, side: f64) -> f64 {
    if row_sum <= 0.0 || side <= 0.0 {
        return f64::INFINITY;
    }
    let thickness = row_sum / side;
    areas.iter().fold(0.0_f64, |worst, area| {
        if *area <= 0.0 || thickness <= 0.0 {
            return worst;
        }
        let other = area / thickness;
        worst.max((thickness / other).max(other / thickness))
    })
}

/// The deepest tile under a point: children come after their parent and sit inside it.
pub(crate) fn hit(tiles: &[Tile], x: f32, y: f32) -> Option<usize> {
    tiles.iter().rposition(|tile| tile.rect.contains(x, y))
}

/// The node at `crumbs` under `root`.
pub(crate) fn node_at<'a>(root: &'a ScanNode, crumbs: &[usize]) -> Option<&'a ScanNode> {
    crumbs
        .iter()
        .try_fold(root, |node, index| node.children.get(*index))
}
