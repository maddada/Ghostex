//! How often Chromium paints a windowless page: at the refresh rate of the display its window is
//! on, so a page animates and scrolls at 120Hz on a ProMotion Mac or a high-refresh Linux screen.
//!
//! CDXC:CefRuntime 2026-12-10 DECISION:
//! User, on the Windowless web views setting: "pls if possible make it 120hz also". With the
//! setting on, a windowless page whose frames stay on the GPU (the chat extension slots included:
//! they are small and draw in the same window, so they keep its pace) asks Chromium for the rate
//! of the display its window is on each time the page is drawn, clamped to 60..=240, and 60 when
//! the platform does not say. The rate comes from GPUI (`Window::refresh_interval`, kept current
//! when the window moves to another display) and, on X11 where GPUI has none, from XRandR
//! (`cef/linux_x11_refresh.rs`). With the setting off every page keeps 60, as before. A hidden
//! page is only marked hidden (`was_hidden`), so it keeps its rate and paints nothing.
//!
//! CDXC:CefRuntime 2026-12-10 WHY:
//! CEF 158 documents no upper limit for `windowless_frame_rate` / `SetWindowlessFrameRate` (only
//! a minimum of 1), and a page asked for 120 runs `requestAnimationFrame` at 120/s on the CPU path
//! too. CPU frames stay at 60 all the same: each is a full-page BGRA copy out of Chromium and
//! another upload into GPUI, and on Xvfb asking 120 instead of 60 dropped the window's own redraws
//! from about 16/s to about 7/s while Chromium managed 43 to 80 copies a second. Rates above the
//! display's are never asked for, since GPUI presents at most once per refresh.

use std::ffi::c_int;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The rate a page starts at, and keeps while the platform does not report its display's rate.
pub(crate) const OFFSCREEN_FRAME_RATE: c_int = 60;
const MIN_DISPLAY_FRAME_RATE: c_int = 60;
const MAX_DISPLAY_FRAME_RATE: c_int = 240;

/// The frame rate a windowless page asks for on a display that refreshes every `refresh`; `gpu`
/// is whether its frames arrive as shared textures.
pub(crate) fn display_frame_rate(refresh: Option<Duration>, gpu: bool) -> c_int {
    if !crate::cef::windowless_pages() || !gpu {
        return OFFSCREEN_FRAME_RATE;
    }
    let refresh = display_hz_override()
        .map(|hertz| Duration::from_secs_f64(1.0 / hertz))
        .or(refresh);
    let Some(refresh) = refresh.filter(|refresh| !refresh.is_zero()) else {
        return OFFSCREEN_FRAME_RATE;
    };
    let hertz = (1.0 / refresh.as_secs_f64()).round();
    if !hertz.is_finite() {
        return OFFSCREEN_FRAME_RATE;
    }
    (hertz as c_int).clamp(MIN_DISPLAY_FRAME_RATE, MAX_DISPLAY_FRAME_RATE)
}

/// One page's frame rate as last told to Chromium, and the trace counters.
pub struct PageFrameRate {
    asked: AtomicI32,
    cef_paints: AtomicU32,
    gpu_paints: AtomicU32,
    gpui_paints: AtomicU32,
    window_start: Mutex<Option<Instant>>,
}

impl Default for PageFrameRate {
    fn default() -> Self {
        Self {
            asked: AtomicI32::new(OFFSCREEN_FRAME_RATE),
            cef_paints: AtomicU32::new(0),
            gpu_paints: AtomicU32::new(0),
            gpui_paints: AtomicU32::new(0),
            window_start: Mutex::new(None),
        }
    }
}

impl PageFrameRate {
    /// Asks `browser` for `rate` when it is not what it was last asked for.
    pub(crate) fn follow(&self, browser: &cef::Browser, rate: c_int) {
        if self.asked.swap(rate, Ordering::Relaxed) == rate {
            return;
        }
        if let Some(host) = cef::ImplBrowser::host(browser) {
            cef::ImplBrowserHost::set_windowless_frame_rate(&host, rate);
        }
        if trace() {
            eprintln!(
                "ghostex-frame-rate: page {} now asks for {rate} fps",
                cef::ImplBrowser::identifier(browser)
            );
        }
    }

    /// Counts a frame Chromium painted (`gpu` for a shared texture).
    pub(crate) fn note_cef_paint(&self, gpu: bool) {
        if trace() {
            self.cef_paints.fetch_add(1, Ordering::Relaxed);
            if gpu {
                self.gpu_paints.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Counts a GPUI frame that drew the page, and prints the last second's counts.
    pub(crate) fn note_gpui_paint(&self, page: i32) {
        if !trace() {
            return;
        }
        self.gpui_paints.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        let mut start = self
            .window_start
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let begun = *start.get_or_insert(now);
        let elapsed = now.duration_since(begun);
        if elapsed < Duration::from_secs(1) {
            return;
        }
        *start = Some(now);
        let seconds = elapsed.as_secs_f64();
        let per_second = |counter: &AtomicU32| counter.swap(0, Ordering::Relaxed) as f64 / seconds;
        eprintln!(
            "ghostex-frame-rate: page {page} asks {} fps; Chromium painted {:.1}/s ({:.1}/s GPU); GPUI drew the page {:.1}/s",
            self.asked.load(Ordering::Relaxed),
            per_second(&self.cef_paints),
            per_second(&self.gpu_paints),
            per_second(&self.gpui_paints),
        );
    }
}

/// `GHOSTEX_CEF_FRAME_RATE_TRACE=1`: one stderr line a second per animating page with the rate it
/// asks for, the frames Chromium painted and the ones GPUI drew (diagnostics only).
fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("GHOSTEX_CEF_FRAME_RATE_TRACE").is_some())
}

/// `GHOSTEX_CEF_DISPLAY_HZ=<hertz>`: pages take this as their display's rate (diagnostics only:
/// a virtual X display such as Xvfb reports no refresh rate, so measuring 120Hz needs it).
fn display_hz_override() -> Option<f64> {
    static HZ: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *HZ.get_or_init(|| {
        std::env::var("GHOSTEX_CEF_DISPLAY_HZ")
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|hertz| hertz.is_finite() && *hertz > 0.0)
    })
}
