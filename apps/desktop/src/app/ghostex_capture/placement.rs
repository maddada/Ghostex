//! Where the button's window goes and how big it is, for each layout.

use gpui::{App, Bounds, DisplayId, Pixels, Point, Size, point, px, size};

use super::model::*;
use super::persistence::{SavedPlacement, SavedWindowFrame};

/// One screen, keyed the way placements are saved. Its frames are in the shared space the pointer,
/// screenshots and `platform::set_window_frame` use (`popup_frame::place_global`), so every window
/// here opens through `place_global`.
#[derive(Clone, Debug)]
pub(crate) struct Screen {
    pub(crate) key: String,
    pub(crate) id: DisplayId,
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) visible: Bounds<Pixels>,
}

pub(crate) fn screens(cx: &App) -> Vec<Screen> {
    #[cfg(target_os = "linux")]
    if let Some(whole) = cx.primary_display() {
        let monitors = crate::app::window::screen_points::monitors();
        if !monitors.is_empty() {
            return monitors
                .into_iter()
                .map(|(key, bounds)| Screen {
                    key,
                    id: whole.id(),
                    bounds,
                    visible: bounds,
                })
                .collect();
        }
    }
    cx.displays()
        .into_iter()
        .map(|display| {
            let (bounds, visible) =
                crate::app::window::popup_frame::global_display_frames(&*display);
            Screen {
                key: display
                    .uuid()
                    .map(|uuid| uuid.to_string())
                    .unwrap_or_else(|_| format!("{:?}", display.id())),
                id: display.id(),
                bounds,
                visible,
            }
        })
        .collect()
}

/// How far `at` is from `screen`: a button docked to an edge is partly past it.
#[cfg(target_os = "linux")]
fn away(at: Point<Pixels>, screen: Bounds<Pixels>) -> f32 {
    let near = at.max(&screen.origin).min(&screen.bottom_right());
    f32::from((near.x - at.x).abs() + (near.y - at.y).abs())
}

/// Gives what older versions kept on Linux to the monitors it is on: they knew one screen there, all
/// monitors together.
#[cfg(target_os = "linux")]
pub(crate) fn name_kept_screens(saved: &mut super::persistence::SavedCaptureState, cx: &App) {
    const ALL_TOGETHER: &str = "00000000-0000-0000-0000-000000000000";
    let all = screens(cx);
    let ours = |length: f32| px(crate::app::app_zoom::from_system_points(length.into()));
    let kept = |length: Pixels| crate::app::app_zoom::system_points(length.into()) as f32;
    let on = |x: f32, y: f32| {
        let at = point(ours(x), ours(y));
        let screen = all
            .iter()
            .min_by(|a, b| away(at, a.bounds).total_cmp(&away(at, b.bounds)))?;
        let corner = screen.bounds.origin;
        Some((screen.key.clone(), kept(corner.x), kept(corner.y)))
    };
    if saved.display.as_deref() == Some(ALL_TOGETHER) {
        saved.display = None;
    }
    if let Some(spot) = saved.placements.remove(ALL_TOGETHER)
        && let Some((screen, left, top)) = on(spot.x, spot.y)
    {
        let spot = SavedPlacement {
            x: spot.x - left,
            y: spot.y - top,
            ..spot
        };
        saved.placements.entry(screen.clone()).or_insert(spot);
        saved.display.get_or_insert(screen);
    }
    for frame in [
        &mut saved.prompt_position,
        &mut saved.panel_position,
        &mut saved.editor_frame,
    ]
    .into_iter()
    .flatten()
    .filter(|frame| frame.display == ALL_TOGETHER)
    {
        if let Some((screen, left, top)) = on(frame.x, frame.y) {
            (frame.display, frame.x, frame.y) = (screen, frame.x - left, frame.y - top);
        }
    }
    if let Some(area) = saved
        .last_area
        .as_mut()
        .filter(|area| area.display == ALL_TOGETHER)
        && let Some((screen, left, top)) = on(area.left, area.top)
    {
        area.display = screen;
        (area.left, area.right) = (area.left - left, area.right - left);
        (area.top, area.bottom) = (area.top - top, area.bottom - top);
    }
}

pub(crate) fn screen_at(point: Point<Pixels>, cx: &App) -> Option<Screen> {
    screens(cx)
        .into_iter()
        .find(|screen| screen.bounds.contains(&point))
}

/// The screen the button belongs on: the one it was last on, else the primary screen.
pub(crate) fn home_screen(saved_key: Option<&str>, cx: &App) -> Option<Screen> {
    let all = screens(cx);
    let primary = cx.primary_display().map(|display| display.id());
    saved_key
        .and_then(|key| all.iter().find(|screen| screen.key == key).cloned())
        .or_else(|| primary.and_then(|id| all.iter().find(|screen| screen.id == id).cloned()))
        .or_else(|| all.into_iter().next())
}

/// A first-run spot: floating near the right edge, a little below the middle.
pub(crate) fn default_placement(screen: &Screen) -> SavedPlacement {
    let visible = screen.visible;
    let icon = point(
        visible.right() - px(ICON_SIZE + 72.0),
        visible.top() + visible.size.height * 0.62,
    );
    placement_for(screen, icon, None)
}

fn digits(value: u64) -> usize {
    value.to_string().len()
}

/// The non-zero counts in drawing order (top to bottom), with their colors.
///
/// CDXC:GhostexCapture 2026-09-30 DECISION:
/// User: the numbers sit in a narrow column beside the icon, the icon's height, "3 numbers centered
/// inside it vertically on top of each other": Attention, Question, Working.
pub(crate) fn shown_counts(counts: CaptureCounts) -> Vec<(u64, u32)> {
    [
        (counts.attention, 0x0093fe),
        (counts.question, 0xf472b6),
        (counts.working, 0xc68a06),
    ]
    .into_iter()
    .filter(|(value, _)| *value > 0)
    .collect()
}

pub(crate) const COUNT_CHAR_WIDTH: f32 = 7.0;
pub(crate) const TRAY_PAD: f32 = 6.0;

/// The tray's full width including the part under the icon; 0 without counts. The numbers are
/// stacked, so the widest one sets it.
pub(crate) fn tray_width(counts: CaptureCounts) -> f32 {
    let shown = shown_counts(counts);
    let Some(widest) = shown.iter().map(|(value, _)| digits(*value)).max() else {
        return 0.0;
    };
    TRAY_TUCK + TRAY_PAD + widest as f32 * COUNT_CHAR_WIDTH + TRAY_PAD
}

fn tray_visible(counts: CaptureCounts) -> f32 {
    (tray_width(counts) - TRAY_TUCK).max(0.0)
}

pub(crate) const TAB_ROW: f32 = 16.0;

fn tab_height(counts: CaptureCounts) -> f32 {
    let rows = shown_counts(counts).len();
    if rows == 0 {
        36.0
    } else {
        16.0 + rows as f32 * TAB_ROW
    }
}

pub(crate) fn window_size(layout: IconLayout, counts: CaptureCounts) -> Size<Pixels> {
    match layout {
        IconLayout::Docked(_) => size(px(TAB_WIDTH), px(tab_height(counts))),
        IconLayout::Floating { .. } | IconLayout::DockedOpen(_) => size(
            px(ICON_PAD * 2.0 + ICON_SIZE + tray_visible(counts)),
            px(ICON_PAD * 2.0 + ICON_SIZE),
        ),
    }
}

/// Whether the tray is drawn on the icon's left.
pub(crate) fn tray_on_left(layout: IconLayout) -> bool {
    match layout {
        IconLayout::Floating { tray_left } => tray_left,
        IconLayout::DockedOpen(edge) => edge == DockEdge::Right,
        IconLayout::Docked(_) => false,
    }
}

/// The icon's top-left corner inside its window.
pub(crate) fn icon_offset(layout: IconLayout, counts: CaptureCounts) -> Point<Pixels> {
    let left = if tray_on_left(layout) {
        ICON_PAD + tray_visible(counts)
    } else {
        ICON_PAD
    };
    point(px(left), px(ICON_PAD))
}

/// The icon's top-left corner on screen for a saved placement, kept inside the screen.
pub(crate) fn icon_origin(screen: &Screen, placement: SavedPlacement) -> Point<Pixels> {
    let visible = screen.visible;
    let x = (screen.bounds.left()
        + px(crate::app::app_zoom::from_system_points(placement.x.into())))
    .max(visible.left())
    .min(visible.right() - px(ICON_SIZE));
    let y = (screen.bounds.top()
        + px(crate::app::app_zoom::from_system_points(placement.y.into())))
    .max(visible.top())
    .min(visible.bottom() - px(ICON_SIZE));
    point(x, y)
}

/// The layout a placement asks for: docked or floating with the tray where it fits.
pub(crate) fn resting_layout(
    screen: &Screen,
    placement: SavedPlacement,
    counts: CaptureCounts,
) -> IconLayout {
    if let Some(edge) = placement.dock {
        return IconLayout::Docked(edge);
    }
    let origin = icon_origin(screen, placement);
    let tray_right_edge = origin.x + px(ICON_SIZE + tray_visible(counts) + ICON_PAD);
    IconLayout::Floating {
        tray_left: tray_right_edge > screen.visible.right(),
    }
}

/// The window frame for a layout on a screen.
pub(crate) fn window_frame(
    screen: &Screen,
    placement: SavedPlacement,
    layout: IconLayout,
    counts: CaptureCounts,
) -> Bounds<Pixels> {
    let window = window_size(layout, counts);
    let icon = icon_origin(screen, placement);
    let visible = screen.visible;
    let origin = match layout {
        IconLayout::Floating { .. } => icon - icon_offset(layout, counts),
        IconLayout::Docked(edge) => {
            let y = icon.y + px(ICON_SIZE / 2.0) - window.height / 2.0;
            match edge {
                DockEdge::Left => point(visible.left(), y),
                DockEdge::Right => point(visible.right() - window.width, y),
            }
        }
        IconLayout::DockedOpen(edge) => {
            let y = icon.y - px(ICON_PAD);
            match edge {
                DockEdge::Left => point(visible.left(), y),
                DockEdge::Right => point(visible.right() - window.width, y),
            }
        }
    };
    Bounds::new(origin, window)
}

/// The edge a drop at `icon` should dock to, if any.
pub(crate) fn dock_edge_for(screen: &Screen, icon: Point<Pixels>) -> Option<DockEdge> {
    let visible = screen.visible;
    if icon.x - visible.left() < px(DOCK_SNAP) {
        Some(DockEdge::Left)
    } else if visible.right() - (icon.x + px(ICON_SIZE)) < px(DOCK_SNAP) {
        Some(DockEdge::Right)
    } else {
        None
    }
}

/// Saves an on-screen icon position relative to its screen, in the display's points.
pub(crate) fn placement_for(
    screen: &Screen,
    icon: Point<Pixels>,
    dock: Option<DockEdge>,
) -> SavedPlacement {
    SavedPlacement {
        x: crate::app::app_zoom::system_points((icon.x - screen.bounds.left()).into()) as f32,
        y: crate::app::app_zoom::system_points((icon.y - screen.bounds.top()).into()) as f32,
        dock,
    }
}

/// The panel's frame next to the button: below it when it fits, else above, lined up with the
/// side of the button nearer the screen edge.
pub(crate) fn panel_frame(
    screen: &Screen,
    icon_window: Bounds<Pixels>,
    panel_height: f32,
) -> Bounds<Pixels> {
    let visible = screen.visible;
    let height = px(panel_height).min(visible.size.height - px(PANEL_GAP * 2.0));
    let width = px(PANEL_WIDTH);
    let below = icon_window.bottom() + px(PANEL_GAP);
    let y = if below + height <= visible.bottom() {
        below
    } else {
        (icon_window.top() - px(PANEL_GAP) - height).max(visible.top())
    };
    let x = if icon_window.center().x > visible.center().x {
        icon_window.right() - width
    } else {
        icon_window.left()
    };
    let x = x.max(visible.left()).min(visible.right() - width);
    Bounds::new(point(x, y), size(width, height))
}

/// `frame` moved the least it takes to lie inside the screen's visible area.
pub(crate) fn fit_on_screen(screen: &Screen, frame: Bounds<Pixels>) -> Bounds<Pixels> {
    let visible = screen.visible;
    let x = frame
        .origin
        .x
        .min(visible.right() - frame.size.width)
        .max(visible.left());
    let y = frame
        .origin
        .y
        .min(visible.bottom() - frame.size.height)
        .max(visible.top());
    Bounds::new(point(x, y), frame.size)
}

/// A saved window frame back on its screen, kept inside it: `extent` (in the points of the app's
/// scale there) unless the save has its own size. `None` when that screen is not connected.
pub(crate) fn restore_frame(
    saved: &SavedWindowFrame,
    extent: Size<Pixels>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let screen = screens(cx)
        .into_iter()
        .find(|screen| screen.key == saved.display)?;
    let visible = screen.visible;
    // Saved in the display's points, so the window stays put when the app's zoom changes.
    let now = crate::app::window::screen_points::kept_on(Some(&saved.display)).kept();
    let ours = |length: f32| px(crate::app::app_zoom::from_system_points(length.into()) * now);
    let extent = size(
        saved
            .width
            .map(ours)
            .unwrap_or(extent.width * now)
            .min(visible.size.width),
        saved
            .height
            .map(ours)
            .unwrap_or(extent.height * now)
            .min(visible.size.height),
    );
    let origin = point(
        screen.bounds.left() + ours(saved.x),
        screen.bounds.top() + ours(saved.y),
    );
    Some(fit_on_screen(&screen, Bounds::new(origin, extent)))
}

/// `frame` saved relative to the screen it is on, with its size when `with_size`. `None` when it
/// is on no screen (a window a capture moved off screen, for example).
pub(crate) fn save_frame(
    frame: Bounds<Pixels>,
    with_size: bool,
    cx: &App,
) -> Option<SavedWindowFrame> {
    let screen = screen_at(frame.center(), cx).or_else(|| screen_at(frame.origin, cx))?;
    let own = crate::app::window::screen_points::kept_on(Some(&screen.key)).to_keep();
    let on_screen =
        |length: Pixels| crate::app::app_zoom::system_points(length.into()) as f32 * own;
    Some(SavedWindowFrame {
        x: on_screen(frame.origin.x - screen.bounds.left()),
        y: on_screen(frame.origin.y - screen.bounds.top()),
        width: with_size.then(|| on_screen(frame.size.width)),
        height: with_size.then(|| on_screen(frame.size.height)),
        display: screen.key,
    })
}

/// The screen under the pointer, else the primary one.
pub(crate) fn pointer_screen(scale: f32, cx: &App) -> Option<Screen> {
    super::platform::pointer(scale)
        .and_then(|pointer| screen_at(pointer, cx))
        .or_else(|| home_screen(None, cx))
}

/// A window of `extent` in the middle of `screen`.
pub(crate) fn centered(screen: &Screen, extent: Size<Pixels>) -> Bounds<Pixels> {
    let center = screen.visible.center();
    let origin = point(
        center.x - extent.width / 2.0,
        center.y - extent.height / 2.0,
    );
    fit_on_screen(screen, Bounds::new(origin, extent))
}

/// Where an open window is right now, in the space `platform::set_window_frame` places it in.
pub(crate) fn live_frame<V: 'static>(
    handle: gpui::WindowHandle<V>,
    native: Option<super::platform::NativeWindow>,
    cx: &mut App,
) -> Option<Bounds<Pixels>> {
    native
        .and_then(super::platform::window_frame)
        .or_else(|| handle.update(cx, |_, window, _| window.bounds()).ok())
}
