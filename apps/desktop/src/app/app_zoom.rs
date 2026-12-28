//! Lengths between the zoomed app (gpui's `App::set_zoom`) and system calls that know nothing of
//! its zoom, such as AppKit's, which take the display's own points.

use std::sync::atomic::{AtomicU32, Ordering};

/// gpui's `App::zoom`, for native code with no app at hand.
static APP_ZOOM: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

pub(crate) fn app_zoom() -> f32 {
    f32::from_bits(APP_ZOOM.load(Ordering::Relaxed))
}

/// Only `interface_scale_zoom::sync_app_zoom` calls this.
#[allow(dead_code)] // The demos stay at 100%.
pub(crate) fn set(zoom: f32) {
    APP_ZOOM.store(zoom.to_bits(), Ordering::Relaxed);
}

/// How many pixels one of the display's own points is where the main window is; 0 before its first
/// frame.
static DISPLAY_SCALE: AtomicU32 = AtomicU32::new(0);

/// Each frame of a main window tells it. Of several on different displays, the one in use counts,
/// not one behind it that draws a chat.
#[allow(dead_code)] // The demos have no main window.
pub(crate) fn set_display_scale(window: &gpui::Window) {
    if window.is_window_active() || DISPLAY_SCALE.load(Ordering::Relaxed) == 0 {
        let scale = window.scale_factor() / window.zoom();
        DISPLAY_SCALE.store(scale.to_bits(), Ordering::Relaxed);
    }
}

/// The main window's `scale_factor`, for what reads the pointer or the screen while no window of
/// its own is open to ask.
#[allow(dead_code)]
pub(crate) fn main_window_scale() -> f32 {
    let display = match DISPLAY_SCALE.load(Ordering::Relaxed) {
        0 => 1.0,
        bits => f32::from_bits(bits),
    };
    display * app_zoom()
}

/// A length or position of ours in the display's own points, for AppKit and other system calls
/// that know nothing of the app's zoom. What takes the window's `scale_factor` has the zoom in it.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn system_points(length: f32) -> f64 {
    f64::from(length * app_zoom())
}

/// The size, place and scale a windowless page takes: a web page keeps its size when the app is
/// zoomed (it has its own zoom), so it is laid out in the display's points, as a native one is.
pub(crate) fn page_place(
    bounds: gpui::Bounds<gpui::Pixels>,
    scale_factor: f32,
) -> (gpui::Bounds<f32>, f32) {
    let zoom = app_zoom();
    (
        bounds.map(|length| length.as_f32() * zoom),
        scale_factor / zoom,
    )
}

/// The other way: a length or position the system gave.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn from_system_points(length: f64) -> f32 {
    length as f32 / app_zoom()
}
