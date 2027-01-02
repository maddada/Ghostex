//! The elements that draw the work area frame (`app/helpers/work_area_frame.rs` holds its sizes
//! and colours): the card, which records where it is for the panes and web pages inside it,
//! and the gutter ring under glass.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    PathBuilder, Pixels, Styled, Window, canvas, point, px,
};

use crate::app::helpers::{
    WORK_AREA_FRAME_BORDER, WORK_AREA_FRAME_INNER_RADIUS, WORK_AREA_FRAME_MARGIN,
    WORK_AREA_FRAME_RADIUS, sidebar_glass_tint, window_glass_active, workspace_column_background,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct BoundsBits(u32, u32, u32, u32);

impl BoundsBits {
    fn from_bounds(b: Bounds<Pixels>) -> Self {
        Self(
            b.origin.x.as_f32().to_bits(),
            b.origin.y.as_f32().to_bits(),
            b.size.width.as_f32().to_bits(),
            b.size.height.as_f32().to_bits(),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NotchBits(u32, u32);

impl NotchBits {
    fn from_notch(n: WorkAreaCardNotch) -> Self {
        Self(n.width.to_bits(), n.height.to_bits())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GlassGutterPathKey {
    bounds: BoundsBits,
    card: BoundsBits,
    side: u32,
    strip: u32,
    notch: NotchBits,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NotchedCardPathKey {
    bounds: BoundsBits,
    notch: NotchBits,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NotchBandSpacerPathKey {
    bounds: BoundsBits,
    card: BoundsBits,
    notch: NotchBits,
}

thread_local! {
    /// Each window's card this frame (its outer edge, border included), by window id. The card
    /// records itself in prepaint, before any element inside it prepaints, so the panes and web
    /// pages in it read this frame's bounds, never the last frame's.
    static CARD_BOUNDS: RefCell<HashMap<u64, Bounds<Pixels>>> = RefCell::new(HashMap::new());
    /// Each window's docked sidebar divider this frame, by window id: where the sidebar's own tint
    /// ends, as layout snapped it. Taken by the glass gutter when it paints.
    static SIDEBAR_DIVIDER_BOUNDS: RefCell<HashMap<u64, Bounds<Pixels>>> =
        RefCell::new(HashMap::new());
    /// Cached Lyon-tessellated frame paths per window so idle/30 FPS indicator repaints skip
    /// re-tessellating unchanged window chrome geometry.
    static GLASS_GUTTER_PATHS: RefCell<HashMap<u64, (GlassGutterPathKey, gpui::Path<Pixels>)>> =
        RefCell::new(HashMap::new());
    static NOTCHED_FILL_PATHS: RefCell<HashMap<u64, (NotchedCardPathKey, gpui::Path<Pixels>)>> =
        RefCell::new(HashMap::new());
    static NOTCH_OVERLAY_PATHS: RefCell<
        HashMap<
            u64,
            (
                NotchedCardPathKey,
                Option<gpui::Path<Pixels>>,
                Option<gpui::Path<Pixels>>,
            ),
        >,
    > = RefCell::new(HashMap::new());
    static NOTCH_BAND_SPACER_PATHS: RefCell<
        HashMap<u64, (NotchBandSpacerPathKey, gpui::Path<Pixels>)>,
    > = RefCell::new(HashMap::new());
}

fn window_key(window: &Window) -> u64 {
    window.window_handle().window_id().as_u64()
}

/// The card's outer edge in `window` this frame, once the window has drawn one.
pub(crate) fn work_area_frame_card_bounds(window: &Window) -> Option<Bounds<Pixels>> {
    CARD_BOUNDS.with(|cards| cards.borrow().get(&window_key(window)).copied())
}

/// The inside of the card's border, where its panes and web pages sit.
pub(crate) fn work_area_frame_inner_bounds(window: &Window) -> Option<Bounds<Pixels>> {
    work_area_frame_card_bounds(window).map(|card| {
        let border = px(WORK_AREA_FRAME_BORDER);
        Bounds::from_corners(
            point(card.left() + border, card.top() + border),
            point(card.right() - border, card.bottom() - border),
        )
    })
}

/// The corner radii a rectangle inside the card needs: the inner radius on each corner that sits on
/// one of the card's inner corners (within a device pixel or two), none elsewhere.
/// Which sides of `rect` lie on the inside of the card's border.
pub(crate) fn work_area_frame_touching_edges(
    rect: Bounds<Pixels>,
    window: &Window,
) -> Option<gpui::Edges<bool>> {
    let inner = work_area_frame_inner_bounds(window)?;
    let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(2.0);
    Some(gpui::Edges {
        left: near(rect.left(), inner.left()),
        right: near(rect.right(), inner.right()),
        top: near(rect.top(), inner.top()),
        bottom: near(rect.bottom(), inner.bottom()),
    })
}

pub(crate) fn work_area_frame_corner_radii(
    rect: Bounds<Pixels>,
    window: &Window,
) -> Option<gpui::Corners<Pixels>> {
    let gpui::Edges {
        left,
        right,
        top,
        bottom,
    } = work_area_frame_touching_edges(rect, window)?;
    let radius = |round: bool| {
        px(if round {
            WORK_AREA_FRAME_INNER_RADIUS
        } else {
            0.0
        })
    };
    Some(gpui::Corners {
        top_left: radius(top && left),
        top_right: radius(top && right),
        bottom_right: radius(bottom && right),
        bottom_left: radius(bottom && left),
    })
}

/// Wraps the work area column, which is styled as the card, and records its bounds.
pub(crate) struct WorkAreaFrameCard<E>(E);

pub(crate) fn work_area_frame_card<E: Element + Styled>(element: E) -> WorkAreaFrameCard<E> {
    WorkAreaFrameCard(element)
}

impl<E: Element + Styled> IntoElement for WorkAreaFrameCard<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: Element + Styled> Element for WorkAreaFrameCard<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.0.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.0.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        CARD_BOUNDS.with(|cards| {
            cards.borrow_mut().insert(window_key(window), bounds);
        });
        self.0.prepaint(id, inspector_id, bounds, state, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0
            .paint(id, inspector_id, bounds, state, prepaint, window, cx);
    }
}

/// Adds `bounds` as one closed square subpath.
fn add_rect(path: &mut PathBuilder, bounds: Bounds<Pixels>) {
    path.move_to(bounds.origin);
    path.line_to(point(bounds.right(), bounds.top()));
    path.line_to(point(bounds.right(), bounds.bottom()));
    path.line_to(point(bounds.left(), bounds.bottom()));
    path.close();
}

/// The step the card's top-left corner takes around the macOS traffic lights in the rail's top slot
/// while the sidebar is hidden (`work_area_card_notch` in sidebar_rail/render.rs): the rail's glass
/// reaches into it as a tab under the lights. `width` and `height` run from the card's outer left
/// and top edges.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct WorkAreaCardNotch {
    pub(crate) width: f32,
    pub(crate) height: f32,
}

/// The tab's rounded bottom-right corner, which the card's edge follows on the inside.
const WORK_AREA_CARD_NOTCH_RADIUS: f32 = 10.0;

impl WorkAreaCardNotch {
    /// The tab's corner radius: `WORK_AREA_CARD_NOTCH_RADIUS`, or the tab's width while it is
    /// narrower, as it gets while the sidebar slides open (`work_area_card_notch`).
    pub(crate) fn radius(self) -> f32 {
        WORK_AREA_CARD_NOTCH_RADIUS.min(self.width.max(0.0))
    }
}

/// The top corner an island leaves to the window's buttons: the left one to the macOS lights, the
/// right one to those Ghostex draws itself (islands/caption.rs).
#[cfg(not(ghostex_web))]
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum StepCorner {
    Left,
    Right,
}

/// A path whose points are given for a step in the left corner. `across` is the sum of the card's
/// left and right edges for a step in the right one, which is drawn as the mirror image.
struct StepPath<'a> {
    path: &'a mut PathBuilder,
    across: Option<Pixels>,
}

impl StepPath<'_> {
    fn at(&self, to: gpui::Point<Pixels>) -> gpui::Point<Pixels> {
        match self.across {
            Some(across) => point(across - to.x, to.y),
            None => to,
        }
    }

    /// The card's corner below the step: round at the window's right edge like its other corners,
    /// square beside the sidebar under the macOS lights.
    fn shoulder(&self, radius: Pixels) -> Option<Pixels> {
        self.across.map(|_| radius)
    }

    /// How far round the step's two curves go, as the shares of their radius they take across and
    /// up. A step wide enough for both has whole quarter turns with a line between them. In a
    /// narrower one, which a pane that only just reaches under the window's buttons gets, each
    /// curve ends where it meets the other: whole ones would cross.
    fn bend(&self, notch: WorkAreaCardNotch, radius: f32) -> (f32, f32) {
        if self.across.is_none() {
            return (1.0, 1.0);
        }
        let across = (notch.width / (notch.radius() + radius)).clamp(0.0, 1.0);
        (across, (across * (2.0 - across)).sqrt())
    }

    fn move_to(&mut self, to: gpui::Point<Pixels>) {
        self.path.move_to(self.at(to));
    }

    fn line_to(&mut self, to: gpui::Point<Pixels>) {
        self.path.line_to(self.at(to));
    }

    fn arc_to(&mut self, radius: Pixels, clockwise: bool, to: gpui::Point<Pixels>) {
        let clockwise = clockwise != self.across.is_some();
        self.path.arc_to(
            point(radius, radius),
            px(0.0),
            false,
            clockwise,
            self.at(to),
        );
    }
}

#[cfg(not(ghostex_web))]
fn step_path(path: &mut PathBuilder, card: Bounds<Pixels>, corner: StepCorner) -> StepPath<'_> {
    let across = (corner == StepCorner::Right).then(|| card.left() + card.right());
    StepPath { path, across }
}

/// Adds the card's outline with `notch` cut from its top-left corner as one closed subpath, `inset`
/// in from the card's outer edge (half the border for its centre line): the card's radius on its
/// other corners and on the step's top corner, the tab's rounded corner followed on the inside, and
/// a square corner where the card's left edge meets the tab's bottom, beside the rail.
fn add_notched_card(
    path: &mut PathBuilder,
    card: Bounds<Pixels>,
    notch: WorkAreaCardNotch,
    radius: f32,
    inset: f32,
) {
    let mut path = StepPath { path, across: None };
    add_stepped_card(&mut path, card, notch, radius, inset);
}

fn add_stepped_card(
    path: &mut StepPath,
    card: Bounds<Pixels>,
    notch: WorkAreaCardNotch,
    radius: f32,
    inset: f32,
) {
    let d = px(inset);
    let (left, top, right, bottom) = (
        card.left() + d,
        card.top() + d,
        card.right() - d,
        card.bottom() - d,
    );
    let (step_x, step_y) = notch_step(card, notch, inset);
    let below = covers_top(notch, card);
    let outer = match below {
        true => px(radius - inset).min((right - left) * 0.5),
        false => px(radius - inset),
    };
    if below {
        path.move_to(point(left + outer, step_y));
        path.line_to(point(right - outer, step_y));
        path.arc_to(outer, true, point(right, step_y + outer));
    } else {
        path.move_to(point(step_x + outer, top));
        path.line_to(point(right - outer, top));
        path.arc_to(outer, true, point(right, top + outer));
    }
    path.line_to(point(right, bottom - outer));
    path.arc_to(outer, true, point(right - outer, bottom));
    path.line_to(point(left + outer, bottom));
    path.arc_to(outer, true, point(left, bottom - outer));
    if below {
        path.line_to(point(left, step_y + outer));
        path.arc_to(outer, true, point(left + outer, step_y));
        path.path.close();
        return;
    }
    let (across, up) = path.bend(notch, radius);
    let step_y = step_y - d * (1.0 - up);
    match path.shoulder(outer) {
        Some(shoulder) => {
            path.line_to(point(left, step_y + shoulder * up));
            path.arc_to(shoulder, true, point(left + shoulder * across, step_y));
        }
        None => path.line_to(point(left, step_y)),
    }
    // Round the tab's corner up to its right edge, following the tab on the inside.
    let inner = px(notch.radius() + inset);
    path.line_to(point(step_x - inner * across, step_y));
    path.arc_to(inner, false, point(step_x, step_y - inner * up));
    path.line_to(point(step_x, top + outer));
    path.arc_to(outer, true, point(step_x + outer, top));
    path.path.close();
}

/// Whether the buttons take the whole top of a card, which then starts below them: a pane at the
/// strip's end that only peeks out under them has no room left for a step.
fn covers_top(notch: WorkAreaCardNotch, card: Bounds<Pixels>) -> bool {
    // The card's bounds may be rounded to whole pixels.
    px(notch.width + 1.0) >= card.size.width
}

/// Where the step's corner is on the edge of a surface whose outer bounds are `surface`, `inset` in
/// from that edge (half the border for its centre line).
fn notch_step(surface: Bounds<Pixels>, notch: WorkAreaCardNotch, inset: f32) -> (Pixels, Pixels) {
    let d = px(inset);
    (
        surface.left() + px(notch.width) + d,
        surface.top() + px(notch.height) + d,
    )
}

/// Adds the tab, the part of the card's rectangle the step leaves out, as one closed subpath.
fn add_card_notch_tab(path: &mut PathBuilder, card: Bounds<Pixels>, notch: WorkAreaCardNotch) {
    let (left, top) = (card.left(), card.top());
    let right = left + px(notch.width);
    let bottom = top + px(notch.height);
    let radius = px(notch.radius());
    path.move_to(point(left, top));
    path.line_to(point(right, top));
    path.line_to(point(right, bottom - radius));
    path.arc_to(
        point(radius, radius),
        px(0.0),
        false,
        true,
        point(right - radius, bottom),
    );
    path.line_to(point(left, bottom));
    path.close();
}

/// The same for an island, whose whole `radius` round rectangle the ground leaves out: the tab
/// also fills the corner outside the step's rounded top, where nothing else tints the glass.
#[cfg(not(ghostex_web))]
fn add_island_notch_tab(
    path: &mut StepPath,
    island: Bounds<Pixels>,
    notch: WorkAreaCardNotch,
    radius: f32,
) {
    let (left, top) = (island.left(), island.top());
    let right = left + px(notch.width);
    let bottom = top + px(notch.height);
    let (outer, inner) = (px(radius), px(notch.radius()));
    if covers_top(notch, island) {
        let outer = outer.min((right - left) * 0.5);
        path.move_to(point(left, top));
        path.line_to(point(right, top));
        path.line_to(point(right, bottom + outer));
        path.arc_to(outer, false, point(right - outer, bottom));
        path.line_to(point(left + outer, bottom));
        path.arc_to(outer, false, point(left, bottom + outer));
        path.path.close();
        return;
    }
    path.move_to(point(left, top));
    path.line_to(point(right + outer, top));
    path.arc_to(outer, false, point(right, top + outer));
    let (across, up) = path.bend(notch, radius);
    path.line_to(point(right, bottom - inner * up));
    path.arc_to(inner, true, point(right - inner * across, bottom));
    match path.shoulder(outer) {
        Some(shoulder) => {
            path.line_to(point(left + shoulder * across, bottom));
            path.arc_to(shoulder, false, point(left, bottom + shoulder * up));
        }
        None => path.line_to(point(left, bottom)),
    }
    path.path.close();
}

/// CDXC:Titlebar 2026-12-07 DECISION:
/// User (window buttons page, Q775 A "glass tab"): "Sidebar closed: the rail's glass reaches under the buttons as a tab (Q775 A), and the work area's corner steps around it." The card keeps its layout and its 1pt border's room; with the step it paints its fill (`work_area_card_notched_fill`, under glass), its tab (the rail's colour, `work_area_card_notch_overlay`) and its border as paths, and the header's band starts past the step (render/workarea_header/band.rs). Opaque themes paint the tab over the card, so nothing passing under the header shows in it; under glass the card leaves the tab out of its tint and the gutter ring tints it, so it reads as the rail's glass.
///
/// The card's fill under glass while it steps around the lights: the column's tint on the card's
/// shape, the tab left out. First child of the card, so everything in it paints over it.
pub(crate) fn work_area_card_notched_fill(notch: WorkAreaCardNotch) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let win_key = window_key(window);
            let cache_key = NotchedCardPathKey {
                bounds: BoundsBits::from_bounds(bounds),
                notch: NotchBits::from_notch(notch),
            };
            let path = NOTCHED_FILL_PATHS.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some((key, cached)) = cache.get(&win_key)
                    && *key == cache_key
                {
                    return Some(cached.clone());
                }
                let mut fill = PathBuilder::fill();
                add_notched_card(&mut fill, bounds, notch, WORK_AREA_FRAME_RADIUS, 0.0);
                let built = fill.build().ok()?;
                cache.insert(win_key, (cache_key, built.clone()));
                Some(built)
            });
            if let Some(path) = path {
                window.paint_path(path, workspace_column_background());
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The card's tab, left out of the column's tint while terminals are cut out of it
/// (`workspace_column_glass_tint`), as the two rectangles that cover it short of its rounded corner.
/// Child of the card after the tint.
pub(crate) fn work_area_card_notch_tint_holes(notch: WorkAreaCardNotch) -> impl IntoElement {
    canvas(
        move |_, window, _cx| {
            let Some(card) = work_area_frame_card_bounds(window) else {
                return;
            };
            let radius = px(notch.radius());
            let corner = |width: Pixels, height: Pixels| {
                Bounds::from_corners(card.origin, point(card.left() + width, card.top() + height))
            };
            crate::app::helpers::terminal_glass_leave_out(
                window,
                &[
                    corner(px(notch.width) - radius, px(notch.height)),
                    corner(px(notch.width), px(notch.height) - radius),
                ],
            );
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The tab under the lights and the card's border around the step, painted after the card (and
/// over what passes under its header). `tab` is the rail's colour there: its extra cover over the
/// gutter ring under glass, its fill's top colour on an opaque theme.
///
/// The same with a floating panel joined to the rail open: the panel steps around the tab
/// (`floating_reveal_lights_tab` in app/floating_reveal/model.rs), so this window draws the rail
/// and its tab together and all three lights sit on the rail's colour.
pub(crate) fn work_area_card_notch_overlay(
    notch: WorkAreaCardNotch,
    tab: gpui::Hsla,
    border: gpui::Hsla,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _cx| {
            let Some(card) = work_area_frame_card_bounds(window) else {
                return;
            };
            let win_key = window_key(window);
            let cache_key = NotchedCardPathKey {
                bounds: BoundsBits::from_bounds(card),
                notch: NotchBits::from_notch(notch),
            };
            let (fill_path, line_path) = NOTCH_OVERLAY_PATHS.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some((key, fill, line)) = cache.get(&win_key)
                    && *key == cache_key
                {
                    return (fill.clone(), line.clone());
                }
                let mut fill = PathBuilder::fill();
                add_card_notch_tab(&mut fill, card, notch);
                // The rail's cover runs up through the body row's top gutter to the window's top, so
                // the tab does too: under glass the gutter ring alone left a lighter strip above it.
                add_rect(
                    &mut fill,
                    Bounds::from_corners(
                        point(card.left(), card.top() - px(WORK_AREA_FRAME_MARGIN)),
                        point(card.left() + px(notch.width), card.top()),
                    ),
                );
                let built_fill = fill.build().ok();
                let mut line = PathBuilder::stroke(px(WORK_AREA_FRAME_BORDER));
                let inset = WORK_AREA_FRAME_BORDER / 2.0;
                add_notched_card(&mut line, card, notch, WORK_AREA_FRAME_RADIUS, inset);
                let built_line = line.build().ok();
                cache.insert(win_key, (cache_key, built_fill.clone(), built_line.clone()));
                (built_fill, built_line)
            });
            if let Some(path) = fill_path {
                window.paint_path(path, tab);
            }
            if let Some(path) = line_path {
                window.paint_path(path, border);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// An island of Flow under the window's buttons, `radius` round, which steps around them as the work
/// area card does around the macOS lights: its fill, under what it shows.
#[cfg(not(ghostex_web))]
pub(crate) fn island_step_fill(
    (corner, notch): (StepCorner, WorkAreaCardNotch),
    radius: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let mut fill = PathBuilder::fill();
            let mut path = step_path(&mut fill, bounds, corner);
            add_stepped_card(&mut path, bounds, notch, radius, 0.0);
            if let Ok(path) = fill.build() {
                window.paint_path(path, workspace_column_background());
            }
        },
    )
    .absolute()
    .size_full()
}

/// The same island's tab under the buttons and its border, over what it shows.
#[cfg(not(ghostex_web))]
pub(crate) fn island_step_overlay(
    (corner, notch): (StepCorner, WorkAreaCardNotch),
    radius: f32,
    border: gpui::Hsla,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let mut tab = PathBuilder::fill();
            let mut path = step_path(&mut tab, bounds, corner);
            add_island_notch_tab(&mut path, bounds, notch, radius);
            if let Ok(path) = tab.build() {
                // The ground leaves out the whole island, the tab with it.
                if window_glass_active() {
                    window.paint_path(path.clone(), sidebar_glass_tint());
                }
                window.paint_path(path, crate::app::helpers::work_area_card_notch_tab_color());
            }
            let mut line = PathBuilder::stroke(px(WORK_AREA_FRAME_BORDER));
            let inset = WORK_AREA_FRAME_BORDER / 2.0;
            let mut path = step_path(&mut line, bounds, corner);
            add_stepped_card(&mut path, bounds, notch, radius, inset);
            if let Ok(path) = line.build() {
                window.paint_path(path, border);
            }
        },
    )
    .absolute()
    .size_full()
}

/// The start of the header's band while the card steps around the lights: it paints the header's
/// colour on what of it lies inside the card (under the tab's rounded corner and the step's bottom
/// line), so the band reads as one piece, and nothing in the tab.
pub(crate) fn work_area_card_notch_band_spacer(
    notch: WorkAreaCardNotch,
    header: gpui::Hsla,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let Some(card) = work_area_frame_card_bounds(window) else {
                return;
            };
            let win_key = window_key(window);
            let cache_key = NotchBandSpacerPathKey {
                bounds: BoundsBits::from_bounds(bounds),
                card: BoundsBits::from_bounds(card),
                notch: NotchBits::from_notch(notch),
            };
            let path = NOTCH_BAND_SPACER_PATHS.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some((key, cached)) = cache.get(&win_key)
                    && *key == cache_key
                {
                    return Some(cached.clone());
                }
                let mut fill = PathBuilder::fill()
                    .with_style(gpui::PathStyle::Fill(gpui::FillOptions::even_odd()));
                add_rect(&mut fill, bounds);
                add_card_notch_tab(&mut fill, card, notch);
                let built = fill.build().ok()?;
                cache.insert(win_key, (cache_key, built.clone()));
                Some(built)
            });
            if let Some(path) = path {
                window.paint_path(path, header);
            }
        },
    )
    .size_full()
}

/// CDXC:Workarea 2026-11-05 WHY:
/// Under window glass the sidebar and the work area each tint the blurred desktop themselves and nothing tints the window beneath them (CDXC:Theming 2026-09-23 on `SIDEBAR_GLASS_PERCENT_DARK`), so the gutter cannot be a fill under the card: the card's own tint would stack on it. The gutter is the sidebar's tint painted as a ring around the card, from the sidebar's edge to the window's, with the card's rounded shape left out. Must come before the card in the body row.
/// `card_beside_rail`: the card starts at the rail's right edge (`work_area_frame_left_gutter`), so
/// no gutter lies left of it and the rail tints its own column.
///
/// CDXC:Workarea 2026-11-24 WHY:
/// The user on Windows: "i see a 2nd line between the native ... please remove this line here no need for it. on linux and mac i dont see this extra line". The ring's left edge was worked out as the card's left less the 6pt gutter, but layout snaps the divider (1pt) and the card's padding (5pt) to device pixels one by one. At 175% that is 2 + 9 = 11 device pixels, not the 10.5 the 6pt gutter comes to, so the ring started half a device pixel right of the sidebar and left a column that was barely tinted, where the blurred desktop showed through as a second line beside the card's border. At 200% every one of those is a whole pixel, which is why macOS never showed it. The ring now starts at the divider's own snapped edge, where the sidebar's tint ends (`work_area_frame_sidebar_edge_marker`).
///
/// With the card stepping around the lights (`notch`), the ring leaves the stepped shape out, so it
/// tints the tab too, which the rail's extra cover over it makes the rail's colour
/// (`work_area_card_notch_overlay`), with a floating panel open or not.
///
/// CDXC:Workarea 2026-12-27 WHY: without the step the ring is painted as rectangles
/// (`paint_glass_ground`), not as one path. A path is smoothed in a texture as large as the window and
/// laid over all of it, for a strip 6pt wide, and as it overlaps every other path the window could
/// not share that pass with them. A graphics card at rest runs at a tenth of its speed, and there this
/// was a third of every picture: the first 200 ms of any scroll stuttered.
pub(crate) fn work_area_frame_glass_gutter(
    card_beside_rail: bool,
    notch: Option<WorkAreaCardNotch>,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            if !window_glass_active() {
                return;
            }
            let Some(card) = work_area_frame_card_bounds(window) else {
                return;
            };
            // The gutter: the strip above the sidebar and the card, then everything right of the
            // sidebar down to the window's bottom edge.
            let margin = px(WORK_AREA_FRAME_MARGIN);
            let win_key = window_key(window);
            let divider =
                SIDEBAR_DIVIDER_BOUNDS.with(|dividers| dividers.borrow_mut().remove(&win_key));
            // A divider recorded in an earlier frame (glass turned on with the sidebar since
            // hidden) no longer sits left of the card and is ignored.
            let (side, strip) = match divider {
                Some(divider) if !card_beside_rail && divider.right() <= card.left() => {
                    (divider.left(), divider.top())
                }
                _ if card_beside_rail => (card.left(), bounds.top() + margin),
                _ => (card.left() - margin, bounds.top() + margin),
            };
            let Some(notch) = notch else {
                let card = (card, px(WORK_AREA_FRAME_RADIUS));
                paint_glass_ground(bounds, side, strip, &[card], window);
                return;
            };
            let cache_key = GlassGutterPathKey {
                bounds: BoundsBits::from_bounds(bounds),
                card: BoundsBits::from_bounds(card),
                side: side.as_f32().to_bits(),
                strip: strip.as_f32().to_bits(),
                notch: NotchBits::from_notch(notch),
            };
            let path = GLASS_GUTTER_PATHS.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some((key, cached)) = cache.get(&win_key)
                    && *key == cache_key
                {
                    return Some(cached.clone());
                }
                let mut ring = PathBuilder::fill()
                    .with_style(gpui::PathStyle::Fill(gpui::FillOptions::even_odd()));
                ring.move_to(bounds.origin);
                ring.line_to(point(bounds.right(), bounds.top()));
                ring.line_to(point(bounds.right(), bounds.bottom()));
                ring.line_to(point(side, bounds.bottom()));
                ring.line_to(point(side, strip));
                ring.line_to(point(bounds.left(), strip));
                ring.close();
                add_notched_card(&mut ring, card, notch, WORK_AREA_FRAME_RADIUS, 0.0);
                let built = ring.build().ok()?;
                cache.insert(win_key, (cache_key, built.clone()));
                Some(built)
            });
            if let Some(path) = path {
                window.paint_path(path, sidebar_glass_tint());
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The cards that lie on `work_area_frame_glass_ground`, each with its radius, as their owner last
/// laid them out.
#[cfg(not(ghostex_web))]
pub(crate) type GroundCards = std::rc::Rc<RefCell<Vec<(Bounds<Pixels>, Pixels)>>>;

/// A zero-paint box that adds itself to `cards`: put it where a card is, not inside its border.
#[cfg(not(ghostex_web))]
pub(crate) fn work_area_ground_card(cards: GroundCards, radius: Pixels) -> impl IntoElement {
    canvas(
        move |bounds, _, _| cards.borrow_mut().push((bounds, radius)),
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// The ground as rectangles that do not overlap: `bounds` right of `left`, and all of it above
/// `top`, but for the `cards`, which are cut off at `top`.
fn glass_ground_rects(
    bounds: Bounds<Pixels>,
    left: Pixels,
    top: Pixels,
    cards: &[(Bounds<Pixels>, Pixels)],
) -> Vec<Bounds<Pixels>> {
    let mut edges = vec![bounds.top(), top, bounds.bottom()];
    edges.extend(
        cards
            .iter()
            .flat_map(|(card, _)| [card.top(), card.bottom()]),
    );
    edges.retain(|y| *y >= bounds.top() && *y <= bounds.bottom());
    edges.sort_by(|a, b| a.as_f32().total_cmp(&b.as_f32()));
    edges.dedup();
    let mut rects = Vec::new();
    for band in edges.windows(2) {
        let (from, to) = (band[0], band[1]);
        let mut inside: Vec<_> = cards
            .iter()
            .filter(|(card, _)| card.top().max(top) <= from && card.bottom() >= to)
            .map(|(card, _)| (card.left(), card.right()))
            .collect();
        inside.sort_by(|a, b| a.0.as_f32().total_cmp(&b.0.as_f32()));
        inside.push((bounds.right(), bounds.right()));
        let mut x = if from < top { bounds.left() } else { left };
        for (card_left, card_right) in inside {
            let end = card_left.min(bounds.right());
            if end > x {
                rects.push(Bounds::from_corners(point(x, from), point(end, to)));
            }
            x = x.max(card_right);
        }
    }
    rects
}

/// Paints the sidebar's tint on `bounds` right of `left`, and on all of it above `top`, but for the
/// `cards` with their radii.
fn paint_glass_ground(
    bounds: Bounds<Pixels>,
    left: Pixels,
    top: Pixels,
    cards: &[(Bounds<Pixels>, Pixels)],
    window: &mut Window,
) {
    let tint = sidebar_glass_tint();
    for rect in glass_ground_rects(bounds, left, top, cards) {
        window.paint_quad(gpui::fill(rect, tint));
    }
    // What a card's rounded corners leave free: the inner edge of a border around the
    // card has the card's shape, and the mask leaves only the corners of the border. The border is
    // whole screen pixels wide: a width and an outer edge that are each rounded on their own move the
    // inner edge off the card. Its corner is two pixels rounder than the card's, so the tint reaches
    // under the card's edge: an edge pixel which both only partly cover shows what is behind the
    // tint, a dark line around the corner in a light look.
    let below = Bounds::from_corners(point(bounds.left(), top), bounds.bottom_right());
    let scale = window.scale_factor();
    for (card, radius) in cards {
        let card = window.pixel_snap_bounds(*card);
        let width = px((radius.as_f32() * scale).ceil() / scale);
        let inner = match *radius > px(0.0) {
            true => *radius + px(2.0 / scale),
            false => px(0.0),
        };
        let corners = gpui::ContentMask {
            bounds: card.intersect(&below),
        };
        window.with_content_mask(Some(corners), |window| {
            window.paint_quad(gpui::quad(
                card.dilate(width),
                inner + width,
                gpui::transparent_black(),
                width,
                tint,
                gpui::BorderStyle::Solid,
            ));
        });
    }
}

/// The sidebar's tint under a work area with no card of its own: the strip above the sidebar, then
/// everything right of it but the `cards` (Flow's islands), which tint themselves. `beside_rail` is
/// the rail's width while nothing is between the two.
///
/// CDXC:Islands 2026-12-24 WHY: this tinted the ground under the islands too, and an island's own tint on top of it hid the artwork or the desktop behind its chat almost completely (user: "the bg of the chat transcript isn't transparent it looks like. this has to match how it was in classic layout"). The cards are left out for the reason the gutter is a ring (CDXC:Workarea 2026-11-05 above). They are read in paint, after every card is laid out, and kept for the frames in which the cached strip is not. Rectangles and not one path with holes like the gutter: where two islands overlap, as while one is dragged, such a path is filled again.
#[cfg(not(ghostex_web))]
pub(crate) fn work_area_frame_glass_ground(
    beside_rail: Option<f32>,
    cards: GroundCards,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            if !window_glass_active() {
                return;
            }
            let win_key = window_key(window);
            let divider =
                SIDEBAR_DIVIDER_BOUNDS.with(|dividers| dividers.borrow_mut().remove(&win_key));
            let (left, top) = match (beside_rail, divider) {
                (None, Some(divider)) => (divider.left(), divider.top()),
                (rail, _) => (
                    bounds.left() + px(rail.unwrap_or_default()),
                    bounds.top() + px(WORK_AREA_FRAME_MARGIN),
                ),
            };
            paint_glass_ground(bounds, left, top, &cards.borrow(), window);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A zero-paint child of the docked sidebar's divider that records the divider's laid-out bounds
/// for the glass gutter this frame (see `work_area_frame_glass_gutter`). The divider comes before
/// the gutter in the body row, so its prepaint runs before the gutter paints.
pub(crate) fn work_area_frame_sidebar_edge_marker() -> impl IntoElement {
    canvas(
        |bounds, window, _cx| {
            SIDEBAR_DIVIDER_BOUNDS.with(|dividers| {
                dividers.borrow_mut().insert(window_key(window), bounds);
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Clips a web page's native view to the card's inner corners in `window`; nothing before the
/// window has drawn its card.
/// SEE-ALSO: native/macos/GpuiWindowCorners.h (`GhostexGpuiClipNativeViewToWorkAreaCard`).
#[cfg(target_os = "macos")]
pub(crate) fn refresh_native_work_area_frame_clip(
    native_view: *mut std::ffi::c_void,
    window: &Window,
) {
    unsafe extern "C" {
        fn GhostexGpuiCEFRefreshNativeViewWorkAreaCardCorners(
            native_view: *mut std::ffi::c_void,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
            radius: f64,
        );
        fn GhostexGpuiCEFClearNativeViewWorkAreaCardCorners(native_view: *mut std::ffi::c_void);
    }
    // A window with no card (a popped-out side panel) clears the clip: one
    // made in the window the page was last drawn in would cut it to that window's card.
    let Some(inner) = work_area_frame_inner_bounds(window) else {
        unsafe { GhostexGpuiCEFClearNativeViewWorkAreaCardCorners(native_view) };
        return;
    };
    unsafe {
        GhostexGpuiCEFRefreshNativeViewWorkAreaCardCorners(
            native_view,
            crate::app::app_zoom::system_points(inner.left().as_f32()),
            crate::app::app_zoom::system_points(inner.top().as_f32()),
            crate::app::app_zoom::system_points(inner.size.width.as_f32()),
            crate::app::app_zoom::system_points(inner.size.height.as_f32()),
            crate::app::app_zoom::system_points(WORK_AREA_FRAME_INNER_RADIUS),
        )
    }
}

/// Rounds a web page's native window on Windows and Linux to the card's inner corners in `window`
/// where it meets them; square where it does not and before the window has drawn its card.
/// SEE-ALSO: cef/linux_x11.rs and cef/windows.rs (`set_native_view_corner_radii`).
#[cfg(all(not(ghostex_web), any(target_os = "windows", target_os = "linux")))]
pub(crate) fn clip_native_view_to_work_area_frame(
    browser: &crate::cef::CefBrowser,
    bounds: Bounds<Pixels>,
    window: &Window,
) {
    let radii = work_area_frame_corner_radii(bounds, window).map_or([0.0; 4], |corners| {
        [
            corners.top_left.as_f32(),
            corners.top_right.as_f32(),
            corners.bottom_right.as_f32(),
            corners.bottom_left.as_f32(),
        ]
    });
    browser.set_corner_radii(radii, window.scale_factor());
}

/// Forgets what the frame recorded for a window that closed.
pub(crate) fn forget_work_area_frame_window(window_id: gpui::WindowId) {
    let key = window_id.as_u64();
    CARD_BOUNDS.with(|cards| cards.borrow_mut().remove(&key));
    SIDEBAR_DIVIDER_BOUNDS.with(|dividers| dividers.borrow_mut().remove(&key));
    GLASS_GUTTER_PATHS.with(|cache| cache.borrow_mut().remove(&key));
    NOTCHED_FILL_PATHS.with(|cache| cache.borrow_mut().remove(&key));
    NOTCH_OVERLAY_PATHS.with(|cache| cache.borrow_mut().remove(&key));
    NOTCH_BAND_SPACER_PATHS.with(|cache| cache.borrow_mut().remove(&key));
}

#[cfg(all(test, not(ghostex_web)))]
mod glass_ground_tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h)))
    }

    #[test]
    fn the_ground_is_not_tinted_under_the_cards() {
        let radius = px(12.0);
        let cards = [
            (rect(210.0, 0.0, 300.0, 594.0), radius),
            // Two in a column, the lower one under a dragged card, and one past the window's edge.
            (rect(516.0, 0.0, 200.0, 290.0), radius),
            (rect(516.0, 296.0, 200.0, 298.0), radius),
            (rect(600.0, 400.0, 200.0, 100.0), radius),
            (rect(806.0, 0.0, 700.0, 594.0), radius),
            // On its way out over the top, as while the lanes slide.
            (rect(720.0, -100.0, 80.0, 300.0), radius),
        ];
        let rects = glass_ground_rects(rect(0.0, 0.0, 1000.0, 600.0), px(200.0), px(6.0), &cards);
        let tints = |x: f32, y: f32| {
            let at = point(px(x), px(y));
            rects.iter().filter(|rect| rect.contains(&at)).count()
        };
        for (x, y) in [
            (351.0, 301.0),
            (401.0, 591.0),
            (601.0, 101.0),
            (650.0, 450.0),
            (750.0, 450.0),
            (750.0, 100.0),
            (997.0, 303.0),
        ] {
            assert_eq!(tints(x, y), 0, "under a card at {x},{y}");
        }
        for (x, y) in [
            (101.0, 3.0),
            (750.0, 3.0),
            (204.0, 301.0),
            (513.0, 303.0),
            (603.0, 293.0),
            (750.0, 300.0),
            (603.0, 597.0),
            (999.0, 597.0),
        ] {
            assert_eq!(tints(x, y), 1, "on the ground at {x},{y}");
        }
        assert_eq!(tints(101.0, 301.0), 0, "the sidebar tints itself");
    }
}
