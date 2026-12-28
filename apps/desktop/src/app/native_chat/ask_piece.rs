//! The flat piece under the answer the reader picked on a question's card (ask_card.rs), and its
//! slide to the next one. The look is on `KIT_STYLE` in server/src/visual_pages/kit.rs.
//!
//! Lists are watched rather than hooked, like the disclosures (disclosure_motion.rs): the card
//! reports the answer it draws as picked, and another one than the last time starts a slide, so a
//! pick made on the phone slides too. A resting pick is its row's own fill; only a moving one is
//! painted over the rows, once this frame has laid them out, so it lands exactly on its row.

use super::appearance::ChatAppearance;
use gpui::{
    AnyElement, Bounds, Hsla, IntoElement as _, Pixels, Styled as _, canvas, point, px, rgb, size,
};
use std::{cell::Cell, collections::HashMap, rc::Rc, time::Duration};
use web_time::Instant;

const SLIDE: Duration = Duration::from_millis(300);
/// An answer's corners.
pub(super) const ANSWER_RADIUS: f32 = 10.0;

/// Where an answer's row was last laid out, in its window.
pub(super) type RowBounds = Rc<Cell<Bounds<Pixels>>>;

/// The fill and the line of a picked answer. `hue`: the approvals' red on a card that asks for
/// permission.
pub(super) fn piece_colors(hue: Option<Hsla>, p: &ChatAppearance) -> (Hsla, Hsla) {
    match hue {
        Some(hue) => (hue.opacity(0.08), hue.opacity(0.5)),
        None if p.light => {
            let ink = Hsla::from(rgb(0x181818));
            (ink.opacity(0.075), ink.opacity(0.5))
        }
        None => (gpui::white().opacity(0.09), gpui::white().opacity(0.5)),
    }
}

#[derive(Default)]
struct AnswerList {
    picked: Option<usize>,
    rows: HashMap<usize, RowBounds>,
    slide: Option<Slide>,
}

/// A slide to the picked row, from edges that far below that row's own.
struct Slide {
    started: Instant,
    top: Pixels,
    bottom: Pixels,
}

impl Slide {
    fn edges(&self) -> Option<(Pixels, Pixels)> {
        let share = self.started.elapsed().as_secs_f32() / SLIDE.as_secs_f32();
        (share < 1.0).then(|| {
            let left = (1.0 - share).powi(4);
            (self.top * left, self.bottom * left)
        })
    }
}

/// The questions' answer lists the chat drew, by the question's key.
#[derive(Default)]
pub(crate) struct AnswerPieces(HashMap<String, AnswerList>);

impl AnswerPieces {
    /// The answer of `list` about to be drawn as picked.
    pub(super) fn observe(&mut self, list: &str, picked: Option<usize>, still: bool) {
        let Some(known) = self.0.get_mut(list) else {
            self.0.insert(
                list.to_string(),
                AnswerList {
                    picked,
                    ..Default::default()
                },
            );
            return;
        };
        if known.picked == picked {
            return;
        }
        let row = |at: Option<usize>| {
            at.and_then(|at| known.rows.get(&at))
                .map(|row| row.get())
                .filter(|row| row.size.height > px(0.0))
        };
        let slide = match (row(known.picked), row(picked)) {
            (Some(from), Some(to)) if !still => {
                let (top, bottom) = known
                    .slide
                    .as_ref()
                    .and_then(Slide::edges)
                    .unwrap_or_default();
                Some(Slide {
                    started: Instant::now(),
                    top: from.top() + top - to.top(),
                    bottom: from.bottom() + bottom - to.bottom(),
                })
            }
            _ => None,
        };
        known.slide = slide;
        known.picked = picked;
    }

    pub(super) fn row(&mut self, list: &str, answer: usize) -> RowBounds {
        self.0
            .entry(list.to_string())
            .or_default()
            .rows
            .entry(answer)
            .or_default()
            .clone()
    }

    /// Whether the piece of `list` is on its way, so its row leaves its own out.
    pub(super) fn sliding(&self, list: &str) -> bool {
        self.0
            .get(list)
            .and_then(|list| list.slide.as_ref())
            .is_some_and(|slide| slide.edges().is_some())
    }

    /// The moving piece of `list`: the last child of the element its rows are in.
    pub(super) fn moving(&self, list: &str, p: &ChatAppearance) -> Option<AnyElement> {
        let known = self.0.get(list)?;
        let (top, bottom) = known.slide.as_ref()?.edges()?;
        let row = known.rows.get(&known.picked?)?.clone();
        let (fill, line) = piece_colors(None, p);
        let radius = px(ANSWER_RADIUS * p.scale);
        Some(
            canvas(
                |_, window, _| window.request_animation_frame(),
                move |_, _, window, _| {
                    let row = row.get();
                    let bounds = Bounds::new(
                        point(row.left(), row.top() + top),
                        size(row.size.width, row.size.height + bottom - top),
                    );
                    window.paint_quad(gpui::quad(
                        bounds,
                        radius,
                        fill,
                        px(1.0),
                        line,
                        gpui::BorderStyle::Solid,
                    ));
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }
}

/// Remembers where a row is laid out; a child of the row.
pub(super) fn measure_row(row: RowBounds) -> AnyElement {
    canvas(move |bounds, _, _| row.set(bounds), |_, _, _, _| {})
        .absolute()
        // Over the row's own 1px line too.
        .inset(px(-1.0))
        .into_any_element()
}
