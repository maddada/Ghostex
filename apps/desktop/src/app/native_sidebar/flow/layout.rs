//! Where each row of the list sits. A fold in motion shows only the top part of its rows, so
//! everything under it moves with it.

use std::rc::Rc;

use ghostex_gx_core::flow_lanes::{FlowFold, FlowRow};

use super::state::FlowView;
use crate::app::native_sidebar::sections::{
    SECTION_GAP_ABOVE, SECTION_HEADING_GAP_BELOW, SECTION_HEADING_HEIGHT,
};
use crate::app::native_sidebar::session_list::{
    EXTRA_LINE_HEIGHT, SESSION_HEIGHT, SESSION_SPACING,
};
use crate::app::native_sidebar::threads::OLDER_THREADS_ROW_HEIGHT;

/// Above Ungrouped, which starts another part of the list.
const UNGROUPED_GAP_ABOVE: f32 = 10.0;

/// The rows' places, unscaled.
pub(super) struct FlowLayout {
    /// Each row's top, without the gap above it, and the height of the row itself.
    pub(super) tops: Rc<[f32]>,
    pub(super) heights: Rc<[f32]>,
    /// The whole list.
    pub(super) height: f32,
    /// What a fold in motion shows of the rows in it; empty while everything rests.
    veils: Vec<Veil>,
}

struct Veil {
    rows: std::ops::Range<usize>,
    bottom: f32,
    opacity: f32,
}

/// How a row inside a fold in motion is drawn.
#[derive(Clone, Copy)]
pub(super) struct Clip {
    pub(super) bottom: f32,
    pub(super) opacity: f32,
}

impl FlowLayout {
    /// `moving` is how open a fold in motion is, `None` for one at rest.
    pub(super) fn new(view: &FlowView, moving: impl Fn(&FlowFold) -> Option<f32>) -> Self {
        let mut tops = Vec::with_capacity(view.rows.len());
        let mut heights = Vec::with_capacity(view.rows.len());
        // Where each row starts, its gap above included, and the end of the last one.
        let mut starts = Vec::with_capacity(view.rows.len() + 1);
        let mut y = 0.0;
        for (index, row) in view.rows.iter().enumerate() {
            let (mut above, height, below) = measure(row, view.extra_lines(index));
            // The first heading of a lane stands right under the lane's own row.
            let on_top = index.checked_sub(1).map(|above| &view.rows[above]);
            if matches!((on_top, row), (Some(FlowRow::Lane(_)), FlowRow::Heading(heading)) if heading.fold != FlowFold::Ungrouped)
            {
                above = 0.0;
            }
            starts.push(y);
            tops.push(y + above);
            heights.push(height);
            y += above + height + below;
        }
        starts.push(y);
        let folding: Vec<_> = view
            .blocks
            .iter()
            .filter_map(|block| Some((block.rows.clone(), moving(&block.fold)?)))
            .collect();
        // How much of each block its fold hides; the ones inside a block come after it.
        let mut hidden = vec![0.0; folding.len()];
        for at in (0..folding.len()).rev() {
            let (rows, open) = &folding[at];
            let inside: f32 = (at + 1..folding.len())
                .filter(|other| folding[*other].0.start < rows.end)
                .map(|other| hidden[other])
                .sum();
            hidden[at] = (starts[rows.end] - starts[rows.start] - inside) * (1.0 - open);
        }
        let mut veils: Vec<Veil> = Vec::with_capacity(folding.len());
        for (at, (rows, open)) in folding.iter().enumerate() {
            let risen: f32 = (0..at)
                .filter(|other| folding[*other].0.end <= rows.start)
                .map(|other| hidden[other])
                .sum();
            let shown: f32 = {
                let inside: f32 = (at + 1..folding.len())
                    .filter(|other| folding[*other].0.start < rows.end)
                    .map(|other| hidden[other])
                    .sum();
                starts[rows.end] - starts[rows.start] - inside - hidden[at]
            };
            let top = starts[rows.start] - risen;
            let outer = veils
                .iter()
                .rev()
                .find(|veil| veil.rows.start <= rows.start && rows.end <= veil.rows.end);
            let (bottom, opacity) = outer.map_or((f32::MAX, 1.0), |v| (v.bottom, v.opacity));
            veils.push(Veil {
                rows: rows.clone(),
                bottom: bottom.min(top + shown),
                opacity: opacity * open,
            });
        }
        if !folding.is_empty() {
            for (index, top) in tops.iter_mut().enumerate() {
                *top -= folding
                    .iter()
                    .zip(&hidden)
                    .filter(|((rows, _), _)| rows.end <= index)
                    .map(|(_, hidden)| hidden)
                    .sum::<f32>();
            }
        }
        Self {
            tops: tops.into(),
            heights: heights.into(),
            height: y - hidden.iter().sum::<f32>(),
            veils,
        }
    }

    pub(super) fn is_moving(&self) -> bool {
        !self.veils.is_empty()
    }

    /// What shows of a row inside a fold in motion.
    pub(super) fn clip(&self, index: usize) -> Option<Clip> {
        let veil = self
            .veils
            .iter()
            .rev()
            .find(|veil| veil.rows.contains(&index))?;
        Some(Clip {
            bottom: veil.bottom,
            opacity: veil.opacity,
        })
    }

    /// The rows that show between `top` and `bottom` of the list.
    pub(super) fn between(&self, top: f32, bottom: f32) -> Vec<usize> {
        if self.is_moving() {
            // The rows a closing fold hides sit behind the ones under it, so their tops are out
            // of order.
            return (0..self.tops.len())
                .filter(|index| {
                    let end = self.tops[*index] + self.heights[*index];
                    let end = self.clip(*index).map_or(end, |clip| end.min(clip.bottom));
                    self.tops[*index] < bottom && end > top && end > self.tops[*index]
                })
                .collect();
        }
        let first = self
            .tops
            .partition_point(|row| *row <= top)
            .saturating_sub(1);
        let end = self.tops.partition_point(|row| *row < bottom);
        (first..end).collect()
    }
}

/// The gap above a row, the row, and the gap under it.
fn measure(row: &FlowRow, extra_lines: u8) -> (f32, f32, f32) {
    match row {
        FlowRow::Lane(_) | FlowRow::Page(_) | FlowRow::Nothing => {
            (0.0, SESSION_HEIGHT, SESSION_SPACING)
        }
        FlowRow::Chat(_) => (
            0.0,
            SESSION_HEIGHT + EXTRA_LINE_HEIGHT * f32::from(extra_lines),
            SESSION_SPACING,
        ),
        FlowRow::Older(_) => (0.0, OLDER_THREADS_ROW_HEIGHT, SESSION_SPACING),
        FlowRow::Heading(heading) => match heading.fold {
            FlowFold::Ungrouped => (UNGROUPED_GAP_ABOVE, SESSION_HEIGHT, 0.0),
            _ => (
                SECTION_GAP_ABOVE,
                SECTION_HEADING_HEIGHT,
                SECTION_HEADING_GAP_BELOW,
            ),
        },
    }
}
