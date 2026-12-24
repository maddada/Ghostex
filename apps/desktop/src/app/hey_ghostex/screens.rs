//! The screens to draw on and to place the tab and the card on.

use gpui::{App, Bounds, Pixels, Point, px};
#[cfg(target_os = "linux")]
use gpui::{point, size};

use crate::app::ghostex_capture::placement::{self, Screen};
use crate::app::ghostex_capture::platform;

/// Every monitor. GPUI's X11 knows only one screen that spans them all, so Linux asks RandR.
pub(super) fn all(_scale: f32, cx: &App) -> Vec<Screen> {
    let screens = placement::screens(cx);
    #[cfg(target_os = "linux")]
    if let Some(whole) = screens.first() {
        let monitors = crate::app::ghostex_capture::grab_wayland::monitors();
        if !monitors.is_empty() {
            return monitors
                .into_iter()
                .map(|monitor| {
                    let at = |value: f32| px(value / _scale);
                    let bounds = Bounds::new(
                        point(at(monitor.x as f32), at(monitor.y as f32)),
                        size(at(monitor.width as f32), at(monitor.height as f32)),
                    );
                    Screen {
                        key: monitor.name,
                        id: whole.id,
                        bounds,
                        visible: bounds,
                    }
                })
                .collect();
        }
    }
    screens
}

/// The screen with the mouse on it, else the first.
pub(super) fn with_pointer(screens: &[Screen], scale: f32) -> usize {
    platform::pointer(scale).map_or(0, |pointer| at(screens, pointer).unwrap_or(0))
}

pub(super) fn at(screens: &[Screen], point: Point<Pixels>) -> Option<usize> {
    screens
        .iter()
        .position(|screen| screen.bounds.contains(&point))
}
