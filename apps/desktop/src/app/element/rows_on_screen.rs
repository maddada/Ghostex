//! The rows of a scrolled list, one under the other, of which only the ones on screen are built.
//! However many there are, a frame costs what is on screen (on_screen.rs, for one row at a time,
//! has a layout node and a closure for every row off it).
//!
//! The list has its whole length in the first frame, from its rows' kinds: rows of one kind are
//! equally tall, and how tall is read from one of them (`RowHeights`), never written down twice. A
//! row that may be taller than its kind is laid out with the others as it always was.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, DispatchPhase, Display, Element, ElementId,
    FlexDirection, GlobalElementId, InspectorElementId, IntoElement, LayoutId, MouseMoveEvent,
    Pixels, ScrollHandle, Style, Window, point, px, relative, size,
};

use super::on_screen::{FollowsFocus, PAST, follow_focus};

/// Rows of one kind are equally tall at every width and in every state.
pub(crate) type RowKind = u8;

/// A list's rows by kind from the top, `None` for one with a height of its own.
#[derive(Clone, Default)]
pub(crate) struct RowKinds(Rc<[(Option<RowKind>, usize)]>);

impl FromIterator<Option<RowKind>> for RowKinds {
    fn from_iter<T: IntoIterator<Item = Option<RowKind>>>(kinds: T) -> Self {
        let mut runs: Vec<(Option<RowKind>, usize)> = Vec::new();
        for kind in kinds {
            match runs.last_mut() {
                Some((last, count)) if *last == kind => *count += 1,
                _ => runs.push((kind, 1)),
            }
        }
        Self(runs.into())
    }
}

impl RowKinds {
    /// `count` rows of one kind.
    pub(crate) fn alike(kind: RowKind, count: usize) -> Self {
        Self(
            (count > 0)
                .then_some((Some(kind), count))
                .into_iter()
                .collect(),
        )
    }

    /// The rows at `range` alone.
    pub(crate) fn part(&self, range: Range<usize>) -> Self {
        let mut start = 0;
        let runs = self.0.iter().filter_map(|(kind, count)| {
            let run = start.max(range.start)..(start + count).min(range.end);
            start += count;
            (!run.is_empty()).then(|| (*kind, run.len()))
        });
        Self(runs.collect())
    }
}

/// How tall each kind of row is, kept by the view that draws the list.
#[derive(Clone, Default)]
pub(crate) struct RowHeights(Rc<RefCell<HashMap<HeightKey, Pixels>>>);

/// The kind, the screen's scale and the zoom.
type HeightKey = (RowKind, [u32; 2]);

/// Told where a run of equally tall rows is laid out: which rows, how tall one is, and how far
/// apart their tops are.
type Placed = Box<dyn FnMut(Range<usize>, LayoutId, Pixels, Pixels)>;
type Build = Box<dyn FnMut(usize, &mut Window, &mut App) -> AnyElement>;

/// `build` makes the row at an index, as wide as the list. `zoom` is what its sizes are scaled by.
pub(crate) fn rows_on_screen(
    kinds: RowKinds,
    heights: &RowHeights,
    zoom: f32,
    build: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> RowsOnScreen {
    RowsOnScreen {
        kinds,
        heights: heights.clone(),
        zoom,
        gap: px(0.0),
        always: None,
        tall: None,
        follows: None,
        placed: None,
        build: Box::new(build),
    }
}

pub(crate) struct RowsOnScreen {
    kinds: RowKinds,
    heights: RowHeights,
    zoom: f32,
    gap: Pixels,
    always: Option<usize>,
    tall: Option<Pixels>,
    follows: Option<(ScrollHandle, FollowsFocus)>,
    placed: Option<Placed>,
    build: Build,
}

pub(crate) enum Part {
    /// Equally tall rows, one layout node for all of them.
    Lines {
        rows: Range<usize>,
        height: Pixels,
        layout: Option<LayoutId>,
    },
    Own(AnyElement),
}

impl RowsOnScreen {
    /// The room between two rows.
    pub(crate) fn gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
        self
    }

    /// Builds this row wherever it is: the one the pointer was on has to hear that it left.
    pub(crate) fn always(mut self, row: Option<usize>) -> Self {
        self.always = row;
        self
    }

    /// How tall every row is, for a list that says it.
    pub(crate) fn tall(mut self, height: Pixels) -> Self {
        self.tall = Some(height);
        self
    }

    /// Scrolls the list to a row when the keyboard goes into it.
    pub(crate) fn follows_focus(mut self, scroll: &ScrollHandle, follows: &FollowsFocus) -> Self {
        self.follows = Some((scroll.clone(), follows.clone()));
        self
    }

    pub(crate) fn placed(
        mut self,
        placed: impl FnMut(Range<usize>, LayoutId, Pixels, Pixels) + 'static,
    ) -> Self {
        self.placed = Some(Box::new(placed));
        self
    }

    /// How tall a row of `kind` is, from the one at `row` the first time.
    fn height(&mut self, kind: RowKind, row: usize, window: &mut Window, cx: &mut App) -> Pixels {
        if let Some(height) = self.tall {
            return window.pixel_snap(height);
        }
        let key = (kind, [window.scale_factor(), self.zoom].map(f32::to_bits));
        if let Some(height) = self.heights.0.borrow().get(&key) {
            return *height;
        }
        // Wide enough for any row: a kind's rows are equally tall at every width.
        let room = size(px(800.0 * self.zoom).into(), AvailableSpace::MinContent);
        let height = (self.build)(row, window, cx)
            .layout_as_root(room, window, cx)
            .height;
        self.heights.0.borrow_mut().insert(key, height);
        height
    }
}

/// The rows on screen, and where the one under the pointer is.
pub(crate) struct Built {
    rows: Vec<AnyElement>,
    pointed: Option<Bounds<Pixels>>,
}

impl IntoElement for RowsOnScreen {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for RowsOnScreen {
    type RequestLayoutState = Vec<Part>;
    type PrepaintState = Built;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Vec<Part>) {
        let gap = window.pixel_snap(self.gap);
        let kinds = self.kinds.clone();
        let mut parts: Vec<Part> = Vec::new();
        let mut index = 0;
        for &(kind, count) in kinds.0.iter() {
            let here = index..index + count;
            index += count;
            let Some(kind) = kind else {
                parts.extend(here.map(|row| Part::Own((self.build)(row, window, cx))));
                continue;
            };
            let tall = self.height(kind, here.start, window, cx);
            match parts.last_mut() {
                Some(Part::Lines { rows, height, .. }) if *height == tall => rows.end = here.end,
                _ => parts.push(Part::Lines {
                    rows: here,
                    height: tall,
                    layout: None,
                }),
            }
        }
        let children: Vec<LayoutId> = parts
            .iter_mut()
            .map(|part| match part {
                Part::Own(row) => row.request_layout(window, cx),
                Part::Lines {
                    rows,
                    height,
                    layout,
                } => {
                    let whole = *height * rows.len() as f32 + gap * (rows.len() - 1) as f32;
                    let style = Style {
                        size: size(relative(1.0).into(), whole.into()),
                        flex_shrink: 0.0,
                        ..Default::default()
                    };
                    let id = window.request_layout(style, None, cx);
                    *layout = Some(id);
                    if let Some(placed) = &mut self.placed {
                        placed(rows.clone(), id, *height, *height + gap);
                    }
                    id
                }
            })
            .collect();
        let mut style = Style {
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            flex_shrink: 0.0,
            ..Default::default()
        };
        style.size.width = relative(1.0).into();
        style.min_size.width = px(0.0).into();
        style.gap.height = gap.into();
        (window.request_layout(style, children, cx), parts)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        parts: &mut Vec<Part>,
        window: &mut Window,
        cx: &mut App,
    ) -> Built {
        let gap = window.pixel_snap(self.gap);
        let seen = window.content_mask().bounds;
        let pointer = Some(window.mouse_position()).filter(|at| seen.contains(at));
        let mut pointed = None;
        let mut built = Vec::new();
        for part in parts.drain(..) {
            let (rows, height, layout) = match part {
                Part::Own(mut row) => {
                    row.prepaint(window, cx);
                    built.push(row);
                    continue;
                }
                Part::Lines {
                    rows,
                    height,
                    layout: Some(layout),
                } => (rows, height, layout),
                Part::Lines { .. } => continue,
            };
            let lines = window.layout_bounds(layout);
            let step = height + gap;
            let near = near_rows(
                seen.top() - PAST - lines.top(),
                seen.bottom() + PAST - lines.top(),
                step,
                rows.len(),
            );
            let always = (self.always)
                .and_then(|row| row.checked_sub(rows.start))
                .filter(|row| *row < rows.len() && !near.contains(row));
            let tall = match self.tall {
                Some(_) => height.into(),
                None => AvailableSpace::MinContent,
            };
            let room = size(lines.size.width.into(), tall);
            for row in near.chain(always) {
                let at = point(lines.left(), lines.top() + step * row as f32);
                let mut row = (self.build)(rows.start + row, window, cx);
                row.layout_as_root(room, window, cx);
                let focus = row.prepaint_at(at, window, cx);
                let place = Bounds::new(at, size(lines.size.width, height));
                if pointer.is_some_and(|pointer| place.contains(&pointer)) {
                    pointed = Some(place);
                }
                if let (Some(focus), Some((scroll, follows))) = (focus, &self.follows) {
                    follow_focus(scroll, follows, &focus, place, window);
                }
                built.push(row);
            }
        }
        Built {
            rows: built,
            pointed,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Vec<Part>,
        built: &mut Built,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in &mut built.rows {
            row.paint(window, cx);
        }
        // A row that a scroll brought under a still pointer is drawn as hovered, but gpui only
        // learns that it was from the next move. When that move already leaves the row, and the row
        // hovered before the scroll is no longer built, nothing else would draw it at rest again.
        if let Some(row) = built.pointed {
            let view = window.current_view();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && !row.contains(&event.position) {
                    cx.notify(view);
                }
            });
        }
    }
}

/// The rows between `top` and `bottom`, both from the first row's top, of `count` rows `step` apart.
fn near_rows(top: Pixels, bottom: Pixels, step: Pixels, count: usize) -> Range<usize> {
    if step <= px(0.0) {
        return 0..count;
    }
    // A negative number goes to 0.
    let end = ((bottom / step).ceil() as usize).min(count);
    ((top / step).floor() as usize).min(end)..end
}
