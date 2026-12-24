//! Reverse mouse scrolling and Reverse trackpad scrolling (Settings > Devices > Remote screen).
//!
//! CDXC:RemoteScreen 2026-12-24 DECISION: User (Q2541): "just add setting to reverse scrolling on
//! mouse cursor and also one to reverse scrolling on trackpad". They belong to the computer the
//! person views from and turn around what it sends, so the viewed computer needs no setting of its
//! own; both are off by default, and scrolling inside Ghostex never changes.
//! SEE-ALSO: `handle_scroll` in native_viewer.rs (Linux), the `scrolling` and `wheelDevice` commands
//! in the vendored page's web/src/client/host.ts, `scrollWheel:` in
//! native/macos/GpuiRemoteScreenWebView.m, src/remoteScreen/preferences.ts in the phone app.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::shared_settings::SharedSidebarSettingsSnapshot;

static REVERSE_MOUSE: AtomicBool = AtomicBool::new(false);
static REVERSE_TRACKPAD: AtomicBool = AtomicBool::new(false);

/// Takes the two switches from the saved settings, and says whether one changed.
pub(super) fn read(settings: &SharedSidebarSettingsSnapshot) -> bool {
    let on = |key: &str| settings.object().get(key).and_then(|value| value.as_bool()) == Some(true);
    let mouse = on("remoteScreenReverseMouseScroll");
    let trackpad = on("remoteScreenReverseTrackpadScroll");
    let mouse_changed = REVERSE_MOUSE.swap(mouse, Ordering::Relaxed) != mouse;
    let trackpad_changed = REVERSE_TRACKPAD.swap(trackpad, Ordering::Relaxed) != trackpad;
    mouse_changed || trackpad_changed
}

/// Tells a wheel from a trackpad in what GPUI gives on Linux.
///
/// CDXC:RemoteScreen 2026-12-24 WHY: pixels are a trackpad, but lines can be one too. Xwayland
/// sends every device's scrolling as `xwayland-relative-pointer`, which GPUI does not know as a
/// pointer that may be a trackpad, so two-finger scrolling came as lines and followed Reverse
/// mouse scrolling. A trackpad moves by parts of a step and a wheel by whole ones; one part makes
/// the rest of that scroll a trackpad's. A wheel finer than whole steps counts as a trackpad here.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub(super) struct ScrollDevice {
    part_of_step_at: Option<std::time::Instant>,
}

#[cfg(target_os = "linux")]
impl ScrollDevice {
    pub(super) fn is_trackpad(&mut self, delta: &gpui::ScrollDelta) -> bool {
        /// The lines GPUI makes of one wheel step on X11 (its `SCROLL_LINES`).
        const LINES_PER_STEP: f32 = 3.0;
        const SAME_SCROLL: std::time::Duration = std::time::Duration::from_millis(250);
        let gpui::ScrollDelta::Lines(lines) = delta else {
            return true;
        };
        let part = |lines: f32| {
            let steps = lines / LINES_PER_STEP;
            (steps - steps.round()).abs() > 0.02
        };
        let now = std::time::Instant::now();
        if part(lines.x) || part(lines.y) {
            self.part_of_step_at = Some(now);
            return true;
        }
        self.part_of_step_at
            .is_some_and(|at| now.duration_since(at) < SAME_SCROLL)
    }
}

/// Whether scrolling from this kind of device is sent the other way around.
#[cfg(target_os = "linux")]
pub(super) fn reversed(trackpad: bool) -> bool {
    if trackpad {
        REVERSE_TRACKPAD.load(Ordering::Relaxed)
    } else {
        REVERSE_MOUSE.load(Ordering::Relaxed)
    }
}

/// The viewer page's command. A computer with an older page ignores it.
#[cfg(not(target_os = "linux"))]
pub(super) fn for_page() -> serde_json::Value {
    serde_json::json!({
        "t": "scrolling",
        "reverseMouse": REVERSE_MOUSE.load(Ordering::Relaxed),
        "reverseTrackpad": REVERSE_TRACKPAD.load(Ordering::Relaxed),
    })
}
