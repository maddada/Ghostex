//! Kept places and sizes of windows, in the points of the screen each stands on.
//!
//! CDXC:PlatformSupport 2026-12-29 WHY:
//! On Linux the app draws every window at one scale, which follows the window in use to its monitor. Places were kept in the points of that moment, so a Live page, Settings or a session's own window left on a monitor of 100% opened half as large again and on another spot from a main window on one of 150%. The monitor's name is kept with them now, and they are turned into the points of the moment when a window opens. What older versions kept has no name and is read as before, and macOS and Windows need none.
//! A place counts from its monitor's corner: the X server has the monitors in the order they appeared, so after a restart or a dock the same numbers were on the other one.

use gpui::{Bounds, Pixels, Point, Window};

/// The X server's pixels in one of the app's points now.
#[cfg(target_os = "linux")]
pub(crate) fn pixels_in_a_point() -> f32 {
    crate::linux_x11_scale::scale_of_monitor_in_use()
        .map_or_else(crate::app::app_zoom::main_window_scale, |scale| {
            scale * crate::app::app_zoom::app_zoom()
        })
}

/// The monitors there are now, in the app's points, by name. GPUI knows only one screen on X11, all
/// of them together as they were when the app started.
#[cfg(target_os = "linux")]
pub(crate) fn monitors() -> Vec<(String, Bounds<Pixels>)> {
    let pixels = pixels_in_a_point();
    let at = |value: f32| gpui::px(value / pixels);
    crate::app::ghostex_capture::grab_wayland::monitors()
        .into_iter()
        .map(|monitor| {
            let bounds = Bounds::new(
                gpui::point(at(monitor.x as f32), at(monitor.y as f32)),
                gpui::size(at(monitor.width as f32), at(monitor.height as f32)),
            );
            (monitor.name, bounds)
        })
        .collect()
}

/// `frame` without a window's shadow, in the X server's pixels with it.
#[cfg(target_os = "linux")]
fn pixels_with_shadow(window: &Window, frame: Bounds<Pixels>) -> Bounds<Pixels> {
    let scale = window.scale_factor();
    with_shadow(window, frame).map(|side| gpui::px((f32::from(side) * scale).round()))
}

/// `frame` without a window's shadow, with it: a window's own frame has it on Linux, one it opens
/// at or that is kept does not.
pub(crate) fn with_shadow(window: &Window, frame: Bounds<Pixels>) -> Bounds<Pixels> {
    if !cfg!(target_os = "linux") {
        return frame;
    }
    let (outer, inner) = (
        window.window_bounds().get_bounds(),
        window.inner_window_bounds().get_bounds(),
    );
    Bounds::from_corners(
        frame.origin + (outer.origin - inner.origin),
        frame.bottom_right() + (outer.bottom_right() - inner.bottom_right()),
    )
}

/// Shows a window that just opened from the workspace `in_use` on the monitor it was left on
/// (`usable_areas::return_opened_window`).
#[cfg(target_os = "linux")]
pub(crate) fn return_to(window: &Window, frame: Bounds<Pixels>, in_use: i64) {
    if let Ok(native) = crate::app::helpers::cef_parent_native_view(window) {
        crate::linux_hyprland::usable_areas::return_opened_window(
            native as usize as u32,
            pixels_with_shadow(window, frame),
            in_use,
        );
    }
}

/// Gives a window that opened at `frame` the room for its shadow, where the window manager didn't.
///
/// CDXC:PlatformSupport 2026-12-30 WHY:
/// KDE grows a window by its shadow when it hears of the shadow after it took the window in. When it hears of it before, it takes the frame as one with the shadow, and about one in ten session windows opened 40 pixels smaller than it was left and stayed so. By the time this looks, KDE has done one or the other, and the frame it sets has the shadow either way.
#[cfg(target_os = "linux")]
pub(crate) fn leave_room_for_shadow(
    handle: gpui::AnyWindowHandle,
    native: crate::app::ghostex_capture::platform::NativeWindow,
    frame: Bounds<Pixels>,
    cx: &mut gpui::App,
) {
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(600))
            .await;
        let _ = cx.update(|cx| {
            handle.update(cx, |_, window, _| {
                let whole = with_shadow(window, frame);
                let opened = window.window_bounds().get_bounds();
                // Also where it has the room: a window of a fixed size still says the size without.
                if whole != frame && (same(opened, frame) || same(opened, whole)) {
                    crate::app::ghostex_capture::platform::set_shown_frame(
                        native,
                        frame,
                        window.scale_factor(),
                    );
                }
            })
        });
    })
    .detach();
}

/// The same frame, but for rounding.
#[cfg(target_os = "linux")]
fn same(one: Bounds<Pixels>, other: Bounds<Pixels>) -> bool {
    let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() <= 1.0;
    near(one.origin.x, other.origin.x)
        && near(one.origin.y, other.origin.y)
        && near(one.size.width, other.size.width)
        && near(one.size.height, other.size.height)
}

/// The screen a kept frame belongs to.
#[derive(Debug, Default)]
pub(crate) struct OnScreen {
    pub(crate) name: Option<String>,
    /// Its corner in the app's points now, which places are kept from. Zero where screens have no
    /// name: places are kept from the corner all of them share.
    pub(crate) corner: Point<Pixels>,
    /// The scale the app has now, by the screen's own; 1 where there is one scale.
    zoomed: Option<f32>,
}

impl OnScreen {
    /// What the app's points are multiplied by to be kept.
    pub(crate) fn to_keep(&self) -> f32 {
        self.zoomed.unwrap_or(1.0)
    }

    /// What kept points are multiplied by now.
    pub(crate) fn kept(&self) -> f32 {
        1.0 / self.to_keep()
    }

    #[cfg(target_os = "linux")]
    fn named(name: String) -> Option<Self> {
        let (own, corner) = crate::linux_hyprland::usable_areas::known_screen(&name)?;
        let pixels = pixels_in_a_point();
        Some(Self {
            name: Some(name),
            corner: corner.map(|side| side / pixels),
            zoomed: crate::linux_x11_scale::scale_of_monitor_in_use().map(|now| now / own),
        })
    }
}

/// The screen a window at `frame` stands on, to be kept with it.
#[cfg(target_os = "linux")]
pub(crate) fn stands_on(frame: Bounds<Pixels>) -> OnScreen {
    let pixels = pixels_in_a_point();
    crate::linux_hyprland::usable_areas::screen_of(frame.map(|side| side * pixels))
        .and_then(OnScreen::named)
        .unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn stands_on(_: Bounds<Pixels>) -> OnScreen {
    OnScreen::default()
}

/// The screen a frame was kept with. One that is gone gives its place to the one in use.
#[cfg(target_os = "linux")]
pub(crate) fn kept_on(name: Option<&str>) -> OnScreen {
    let Some(name) = name else {
        return OnScreen::default();
    };
    let in_use = || {
        let used = crate::linux_hyprland::usable_areas::screen_in_use()?;
        Some(OnScreen {
            zoomed: None,
            ..OnScreen::named(used)?
        })
    };
    OnScreen::named(name.to_string())
        .or_else(in_use)
        .unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn kept_on(_: Option<&str>) -> OnScreen {
    OnScreen::default()
}
