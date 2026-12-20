//! macOS idle policy for automatic CEF page pictures.

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
}

pub(super) fn paused() -> bool {
    // kCGEventSourceStateHIDSystemState includes input delivered directly to the native page.
    // SAFETY: CoreGraphics takes the HID state and kCGAnyInputEventType by value.
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(1, u32::MAX) };
    pause_after_idle(seconds)
}

// CDXC:CefRuntime 2026-12-21 WHY:
// Each Page.captureScreenshot briefly holds a macOS "Capturing" display assertion (#1954).
// Even unchanged pictures reset the display timer. Pause before asking Chromium, keeping
// the last picture for overlays until input resumes. Only automatic previews use this gate.
fn pause_after_idle(seconds: f64) -> bool {
    seconds >= 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_page_stops_requesting_pictures_at_every_refresh_rate() {
        for interval in [2.5, 5.0, 10.0, 15.0, 30.0] {
            let requests = (1..=120)
                .map(|tick| interval * tick as f64)
                .filter(|&seconds| (10.0..=300.0).contains(&seconds))
                .filter(|&seconds| !pause_after_idle(seconds))
                .count();
            assert_eq!(requests, 0, "interval {interval}s");
        }
    }

    #[test]
    fn new_input_resumes_pictures() {
        assert!(!pause_after_idle(9.99));
        assert!(pause_after_idle(10.0));
        assert!(!pause_after_idle(0.0));
    }
}
