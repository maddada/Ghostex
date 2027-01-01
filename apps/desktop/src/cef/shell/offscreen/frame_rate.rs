//! How often Chromium paints a windowless page: driven in lockstep with GPUI's display link
//! (`external_begin_frame_enabled = 1`, `SendExternalBeginFrame`) whenever Windowless web views is
//! on or the page is an island's, so pages animate and scroll at the display's full refresh rate (120Hz on ProMotion Macs and
//! high-refresh Linux/Windows displays) without being downgraded to 60Hz by Chromium's Viz
//! `FrameIntervalDecider`.
//!
//! CDXC:CefRuntime 2026-12-10 DECISION:
//! User, on the Windowless web views setting: "pls if possible make it 120hz also". With the
//! setting on, a windowless page whose frames stay on the GPU asks for the rate of the display its
//! window is on, clamped to 60..=240, and 60 when the platform does not say. The rate comes from
//! GPUI (`Window::refresh_interval`, kept current when the window moves to another display) and,
//! on X11 where GPUI has none, from XRandR (`cef/linux_x11_refresh.rs`). With the setting off
//! every page keeps 60, as before. A hidden page is only marked hidden (`was_hidden`), so it
//! paints nothing.
//!
//! CDXC:CefRuntime 2026-12-12 DECISION:
//! User (Q1453, "Smoother scrolling in windowless Live pages"): drive Chromium from GPUI's display
//! link via `external_begin_frame_enabled = 1` and `SendExternalBeginFrame` across macOS, Linux
//! and Windows. Measured on a 14" M5 MacBook Pro (120Hz ProMotion): Chromium's internal offscreen
//! timer painted 120 fps before scrolling, then ~0.5s after scroll input began Viz's
//! `FrameIntervalDecider` (`MATCHER_TYPE_INPUT_BOOST`) fell back to 16,666 us (60Hz) because an
//! offscreen view has no native macOS display link registering 120Hz, leaving the page stuck at
//! 60 fps until reload while GPUI still drew 120/s. Driving BeginFrame from GPUI bypasses Viz's
//! offscreen timer completely, locks Chromium 1:1 with GPUI's vsync while scrolling or animating,
//! and lets GPUI's display link pause when the page is static (with a lightweight idle probe so
//! blinking carets, delayed timers, or newly started animations wake immediately).
//!
//! CDXC:CefRuntime 2026-12-12 WHY:
//! Software renderers (Xvfb/llvmpipe, detected via `WgpuContext::is_software_adapter`) keep CPU
//! frames capped at 60 fps because asking 120 on Xvfb dropped the window's own redraws from ~16/s
//! to ~7/s. On real hardware GPUs that still take CPU frames (Linux NVIDIA where dmabuf imports
//! read back empty, and Windows when GPUI draws on another adapter than Chromium, see `gpu_frames/d3d11.rs`), frames now upload via dirty-rect
//! `WgpuDynamicTexture::write_region` on Linux and target the display's refresh rate up to
//! `MAX_CPU_DISPLAY_FRAME_RATE` (144 fps, or a clean integer divisor such as 120 fps on a 240Hz
//! display; overrideable via `GHOSTEX_CEF_CPU_MAX_HZ`). Rates above the display's are never asked
//! for, since GPUI presents at most once per refresh.

use std::ffi::c_int;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The rate a page starts at, and keeps while the platform does not report its display's rate.
pub(crate) const OFFSCREEN_FRAME_RATE: c_int = 60;
const MIN_DISPLAY_FRAME_RATE: c_int = 60;
const MAX_DISPLAY_FRAME_RATE: c_int = 240;
/// Upper bound for CPU-frame pages on a real hardware GPU (NVIDIA Linux, Windows D3D11): monitors
/// at or below this rate (60, 120, 144Hz) run 1:1; higher monitors (240Hz, 360Hz) step down by an
/// integer divisor (240 -> 120, 360 -> 120) so cadence stays exact without saturating CPU readback.
const MAX_CPU_DISPLAY_FRAME_RATE: c_int = 144;

/// How long user interaction (scroll, click, key) keeps full display-rate BeginFrames running,
/// covering trackpad momentum tails and CSS transitions.
const INTERACTION_BOOST: Duration = Duration::from_millis(500);
/// How long unpressed pointer motion keeps full display-rate BeginFrames running for hover effects.
const HOVER_BOOST: Duration = Duration::from_millis(250);
/// How long page load, resize, or show keeps full display-rate BeginFrames running.
const LOAD_BOOST: Duration = Duration::from_millis(1500);
/// How long after Chromium's last delivered frame GPUI keeps pumping BeginFrames at display rate
/// (keeps CSS animations, videos, and requestAnimationFrame loops running smoothly without input).
const PAINT_TAIL: Duration = Duration::from_millis(250);
/// The same after a frame that came alone. A blinking caret is one every half second, and with the
/// whole tail after each it kept the window drawing at full rate half of the time.
const LONE_PAINT_TAIL: Duration = Duration::from_millis(50);
/// How often an idle visible page probes Chromium for spontaneous updates (blinking carets,
/// delayed timers, SSE/fetch DOM updates, newly started videos) without waking GPUI unless
/// Chromium actually paints a new frame.
pub(crate) const EXTERNAL_BEGIN_FRAME_IDLE_PROBE: Duration = Duration::from_millis(125);
/// How often a page that loads behind its skeleton is asked for a frame, about 30 times a second.
const LOADING_PROBE: Duration = Duration::from_millis(30);

/// `GHOSTEX_CEF_EXTERNAL_BEGIN_FRAME=0` leaves every page to Chromium's internal timer, for
/// diagnostics.
fn external_begin_frame_allowed() -> bool {
    static DISABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !*DISABLED.get_or_init(|| {
        std::env::var("GHOSTEX_CEF_EXTERNAL_BEGIN_FRAME").is_ok_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "off" | "false" | "no"
            )
        })
    })
}

/// True when GPUI draws on a software rasterizer (Xvfb / llvmpipe), where pushing CPU frames past
/// 60 fps starves the compositor.
fn is_software_renderer() -> bool {
    #[cfg(target_os = "linux")]
    {
        gpui_wgpu::WgpuContext::current().is_some_and(|context| context.is_software_adapter())
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Raw display refresh rate in Hz (clamped to `60..=240`), or `60` if the platform reports none.
fn raw_display_hz(refresh: Option<Duration>) -> c_int {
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

/// The frame rate a driven page targets on a display that refreshes every `refresh`; `gpu` is
/// whether its frames arrive as shared textures.
fn driven_frame_rate(refresh: Option<Duration>, gpu: bool) -> c_int {
    let display_hz = raw_display_hz(refresh);
    if gpu {
        return display_hz;
    }
    if is_software_renderer() {
        return OFFSCREEN_FRAME_RATE;
    }
    let cap = cpu_max_hz_override()
        .unwrap_or(MAX_CPU_DISPLAY_FRAME_RATE)
        .clamp(MIN_DISPLAY_FRAME_RATE, MAX_DISPLAY_FRAME_RATE);
    if display_hz <= cap {
        return display_hz;
    }
    // Step down by the smallest integer divisor `k >= 2` that fits within `cap` so BeginFrames
    // stay in exact lockstep with the display (e.g. 240Hz -> 120 fps, 360Hz -> 120 fps).
    let divisor = (display_hz + cap - 1) / cap;
    ((display_hz as f64 / divisor as f64).round() as c_int).clamp(MIN_DISPLAY_FRAME_RATE, cap)
}

#[derive(Default)]
struct ExternalBeginFrameState {
    last_begin_frame: Option<Instant>,
    last_paint: Option<Instant>,
    /// The frame before it came within `PAINT_TAIL`: the page moves.
    paints_in_a_row: bool,
    boost_until: Option<Instant>,
}

/// One page's frame rate as last told to Chromium, external BeginFrame pacing, and trace counters.
pub struct PageFrameRate {
    /// The page is drawn in step with the display, with frames that stay on the GPU. Every page is
    /// while Windowless web views is on, and a page in an island always; otherwise a chat extension
    /// slot, which runs on Chromium's own timer at 60 with CPU frames.
    driven: bool,
    /// Fixed when the browser is created (`OffscreenView::accelerated_paint`): whether this page
    /// was created with `shared_texture_enabled = 1`.
    takes_gpu_frames: AtomicBool,
    /// The highest `gpu_loss::gpu_process_starts()` generation under which this page delivered a
    /// frame (0 before its first paint).
    last_paint_gpu_start: AtomicU32,
    asked: AtomicI32,
    cef_paints: AtomicU32,
    gpu_paints: AtomicU32,
    gpui_paints: AtomicU32,
    begin_frames: AtomicU32,
    window_start: Mutex<Option<Instant>>,
    external: Mutex<ExternalBeginFrameState>,
    gpu_loss: Mutex<super::gpu_loss::GpuLoss>,
}

impl PageFrameRate {
    pub(super) fn new(driven: bool) -> Self {
        Self {
            driven,
            takes_gpu_frames: AtomicBool::new(false),
            last_paint_gpu_start: AtomicU32::new(0),
            asked: AtomicI32::new(OFFSCREEN_FRAME_RATE),
            cef_paints: AtomicU32::new(0),
            gpu_paints: AtomicU32::new(0),
            gpui_paints: AtomicU32::new(0),
            begin_frames: AtomicU32::new(0),
            window_start: Mutex::new(None),
            external: Mutex::new(ExternalBeginFrameState::default()),
            gpu_loss: Mutex::new(super::gpu_loss::GpuLoss::new()),
        }
    }

    pub(super) fn set_takes_gpu_frames(&self, gpu: bool) {
        self.takes_gpu_frames.store(gpu, Ordering::Release);
    }

    /// The highest `gpu_loss::gpu_process_starts()` generation under which this page delivered a
    /// frame.
    pub(crate) fn last_paint_gpu_start(&self) -> u32 {
        self.last_paint_gpu_start.load(Ordering::Acquire)
    }
}

impl PageFrameRate {
    pub(crate) fn driven(&self) -> bool {
        self.driven
    }

    /// Whether GPUI's display link starts the page's frames (`external_begin_frame_enabled = 1` +
    /// `SendExternalBeginFrame`) rather than Chromium's internal offscreen timer.
    pub(crate) fn external_begin_frame(&self) -> bool {
        self.driven && external_begin_frame_allowed()
    }

    /// The frame rate the page targets on a display that refreshes every `refresh`.
    pub(crate) fn display_frame_rate(&self, refresh: Option<Duration>, gpu: bool) -> c_int {
        if self.driven {
            driven_frame_rate(refresh, gpu)
        } else {
            OFFSCREEN_FRAME_RATE
        }
    }

    fn min_interval_for_rate(rate: c_int, display_hz: c_int) -> Duration {
        let hz = (rate.max(1)) as f64;
        if rate < display_hz {
            // Sub-divided pacing (e.g. 120 fps on a 240Hz or 360Hz monitor): 0.85x skips the
            // intermediate ticks cleanly and fires on every k-th vsync with no beat judder.
            Duration::from_secs_f64(0.85 / hz)
        } else {
            // 1:1 lockstep with the display: 0.6x prevents double BeginFrames within one vsync
            // while never skipping a real refresh tick due to ~1-2ms callback jitter.
            Duration::from_secs_f64(0.6 / hz)
        }
    }

    fn send_begin_frame(&self, browser: &cef::Browser, now: Instant) {
        if let Some(host) = cef::ImplBrowser::host(browser) {
            super::gpu_loss::note_any_ask(self.takes_gpu_frames.load(Ordering::Acquire));
            super::gpu_loss::check(&self.gpu_loss, browser, &host, now);
            cef::ImplBrowserHost::send_external_begin_frame(&host);
            if trace() {
                self.begin_frames.fetch_add(1, Ordering::Relaxed);
            }
            let mut state = self
                .external
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            state.last_begin_frame = Some(now);
        }
    }

    /// Chromium was asked for a frame in the last `time`.
    pub(crate) fn asked_within(&self, time: Duration) -> bool {
        let state = self
            .external
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state
            .last_begin_frame
            .is_some_and(|last| last.elapsed() < time)
    }

    /// Extends full display-rate BeginFrame pacing for `duration`. BeginFrames themselves are
    /// sent only on GPUI's display-link paint (`tick_external_begin_frame`) or the idle probe,
    /// never out-of-phase from input handlers, so Chromium never sees overlapping
    /// `IssueExternalBeginFrame` calls.
    fn note_activity(&self, duration: Duration) {
        if !self.external_begin_frame() {
            return;
        }
        let deadline = Instant::now() + duration;
        let mut state = self
            .external
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.boost_until.is_none_or(|current| deadline > current) {
            state.boost_until = Some(deadline);
        }
    }

    /// Active user interaction (scroll, click, key, drag, IME).
    pub(crate) fn note_interaction(&self, _browser: &cef::Browser) {
        self.note_activity(INTERACTION_BOOST);
    }

    /// Unpressed pointer movement over the page (hover transitions).
    pub(crate) fn note_hover(&self, _browser: &cef::Browser) {
        self.note_activity(HOVER_BOOST);
    }

    /// Page creation, navigation, reload, resize, or becoming visible.
    pub(crate) fn note_load_activity(&self, _browser: &cef::Browser) {
        self.note_activity(LOAD_BOOST);
    }

    /// Drives one BeginFrame on a GPUI paint pass when `external_begin_frame()` is enabled.
    /// Returns true while the page is active and GPUI should request the next animation frame.
    pub(crate) fn tick_external_begin_frame(
        &self,
        browser: &cef::Browser,
        refresh: Option<Duration>,
        gpu: bool,
        awaiting_frame: bool,
    ) -> bool {
        let display_hz = raw_display_hz(refresh);
        let rate = self.display_frame_rate(refresh, gpu || awaiting_frame);
        let prev = self.asked.swap(rate, Ordering::Relaxed);
        if prev != rate {
            // Even with external_begin_frame_enabled, CEF's CefVideoConsumerOSR still sets
            // ClientFrameSinkVideoCapturer::SetMinCapturePeriod from windowless_frame_rate, so
            // update it alongside BeginFrame pacing so OnAcceleratedPaint delivers at full Hz.
            if let Some(host) = cef::ImplBrowser::host(browser) {
                cef::ImplBrowserHost::set_windowless_frame_rate(&host, rate);
            }
            if trace() {
                eprintln!(
                    "ghostex-frame-rate: page {} external BeginFrame targets {rate} fps (display {display_hz} Hz, gpu={gpu})",
                    cef::ImplBrowser::identifier(browser)
                );
            }
        }
        let now = Instant::now();
        let min_interval = Self::min_interval_for_rate(rate, display_hz);
        let (active, should_send) = {
            let state = self
                .external
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let boosted = state.boost_until.is_some_and(|until| now < until);
            let tail = match state.paints_in_a_row {
                true => PAINT_TAIL,
                false => LONE_PAINT_TAIL,
            };
            let painting = state
                .last_paint
                .is_some_and(|last| now.saturating_duration_since(last) < tail);
            let active = awaiting_frame || boosted || painting;
            let should_send = active
                && state
                    .last_begin_frame
                    .is_none_or(|last| now.saturating_duration_since(last) >= min_interval);
            (active, should_send)
        };
        if should_send {
            self.send_begin_frame(browser, now);
        }
        active
    }

    /// Lightweight idle probe for a visible page when GPUI's display link is paused: asks Chromium
    /// once without waking GPUI. If nothing changed, Chromium skips painting and GPUI stays idle;
    /// if a caret blinked or an animation/video started, Chromium paints and wakes GPUI back to
    /// full display rate.
    pub(crate) fn idle_probe(&self, browser: &cef::Browser) {
        self.probe_every(EXTERNAL_BEGIN_FRAME_IDLE_PROBE, browser);
    }

    /// The same for a page that loads behind its skeleton.
    pub(crate) fn loading_probe(&self, browser: &cef::Browser) {
        self.probe_every(LOADING_PROBE, browser);
    }

    fn probe_every(&self, interval: Duration, browser: &cef::Browser) {
        if !self.external_begin_frame() {
            return;
        }
        let now = Instant::now();
        let should_send = {
            let state = self
                .external
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            state
                .last_begin_frame
                .is_none_or(|last| now.saturating_duration_since(last) >= interval)
        };
        if should_send {
            self.send_begin_frame(browser, now);
        }
    }

    /// Asks `browser` for `rate` when it is not what it was last asked for (internal-timer path).
    pub(crate) fn follow(&self, browser: &cef::Browser, rate: c_int) {
        super::gpu_loss::note_any_ask(self.takes_gpu_frames.load(Ordering::Acquire));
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
        let starts = super::gpu_loss::gpu_process_starts();
        if starts > 0 {
            self.last_paint_gpu_start
                .fetch_max(starts, Ordering::AcqRel);
        }
        if self.external_begin_frame() {
            self.gpu_loss
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .note_paint();
            let mut state = self
                .external
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            state.paints_in_a_row = state
                .last_paint
                .is_some_and(|last| last.elapsed() < PAINT_TAIL);
            state.last_paint = Some(Instant::now());
        }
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
        if self.external_begin_frame() {
            eprintln!(
                "ghostex-frame-rate: page {page} external BF {:.1}/s (target {} fps); Chromium painted {:.1}/s ({:.1}/s GPU); GPUI drew the page {:.1}/s",
                per_second(&self.begin_frames),
                self.asked.load(Ordering::Relaxed),
                per_second(&self.cef_paints),
                per_second(&self.gpu_paints),
                per_second(&self.gpui_paints),
            );
        } else {
            eprintln!(
                "ghostex-frame-rate: page {page} asks {} fps; Chromium painted {:.1}/s ({:.1}/s GPU); GPUI drew the page {:.1}/s",
                self.asked.load(Ordering::Relaxed),
                per_second(&self.cef_paints),
                per_second(&self.gpu_paints),
                per_second(&self.gpui_paints),
            );
        }
    }
}

/// `GHOSTEX_CEF_FRAME_RATE_TRACE=1`: one stderr line a second per animating page with the rate it
/// targets, external BeginFrames sent, frames Chromium painted and frames GPUI drew (diagnostics).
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

/// `GHOSTEX_CEF_CPU_MAX_HZ=<hertz>`: overrides the CPU-frame rate cap on hardware GPUs (diagnostics
/// and benchmarking, e.g. `240` on a 240Hz monitor).
fn cpu_max_hz_override() -> Option<c_int> {
    static MAX_HZ: std::sync::OnceLock<Option<c_int>> = std::sync::OnceLock::new();
    *MAX_HZ.get_or_init(|| {
        std::env::var("GHOSTEX_CEF_CPU_MAX_HZ")
            .ok()?
            .trim()
            .parse::<c_int>()
            .ok()
            .filter(|hertz| *hertz > 0)
    })
}
