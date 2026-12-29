//! Brings back a page that stopped drawing when Chromium's GPU process died, and stops endless
//! GPU-helper crash loops once repeated crashes confirm the GPU path is broken.
//!
//! CDXC:Browser 2026-12-25 WHY:
//! CEF 158 sends a page's next external BeginFrame only after the last one was acknowledged (`CefExternalBeginFrameRequestState`). A GPU process that dies takes that answer with it, and nothing public clears the wait: input, hiding and showing, resizing and `Invalidate` all leave the page frozen; only a new document gets a new view. So after a new GPU process starts, a page on screen is asked to draw again, and only one that stays silent is reloaded. A page that had no frame under way draws on and keeps what was typed in it; one that guards unsaved text asks first, as on any reload. CEF's master still had this on 2026-12-25; delete the reload once it resets the wait when the GPU process is lost.
//!
//! CDXC:Browser 2026-12-30 WHY:
//! Supersedes the 2026-12-25 repeated-loss note. After three GPU crashes within minutes Chromium drops to software drawing (`DISPLAY_COMPOSITOR`, where `GpuServiceImpl::GetContextState()` is null). On Linux, any live page created with `shared_texture_enabled = 1` hits `CHECK(context_state_)` in `viz::GmbVideoFramePoolContext::InitializeOnGpu` and crashes that fallback process too until Chromium ends Ghostex itself ("GPU process isn't usable. Goodbye."). So Linux turns Chromium's crash limit off when GPU frames are enabled (`gpu_frames/linux.rs`), and Ghostex enforces the three-crash limit itself: restarts are recorded immediately from `note_child_process_launch` (before the first page paints, and for sign-in windows and chat slots too), and at the limit Ghostex stops reloads and closes/pauses windowless pages so Chromium stops respawning the crashing helper even if the user clicks Later on the "Web pages switched back" card. Where Chromium's own crash limit stays active (CPU-frame runs without `--disable-gpu-process-crash-limit`, macOS, Windows), Chromium runs `OnBeforeChildProcessLaunch` before `AppendGpuCommandLine` adds `--use-gl=disabled`, so the third restart can be Chromium's working software fallback; we wait briefly for a frame from that process and only switch back if software drawing crashes again or stays silent while a visible page asks for frames.

use futures::StreamExt as _;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a page on screen may take to answer. A new GPU process draws well within it.
const ANSWER_TIME: Duration = Duration::from_millis(900);
/// A longer pause between two requests means the page was off screen, so its time starts again.
const ASKING_PAUSE: Duration = Duration::from_millis(500);

/// This many losses within `LOSS_WINDOW` (Chromium's own limit) end Windowless web views.
const TOO_MANY_LOSSES: usize = 3;
const LOSS_WINDOW: Duration = Duration::from_secs(5 * 60);
/// When Chromium's own crash limit is active, how long a visible page asking for frames waits
/// after the third restart for Chromium's software fallback to paint before switching back.
const SOFTWARE_FALLBACK_SETTLE: Duration = Duration::from_secs(3);
/// Poll cadence while waiting to see whether Chromium's software fallback paints frames.
const SOFTWARE_FALLBACK_POLL: Duration = Duration::from_millis(500);

static GPU_PROCESS_STARTS: AtomicU32 = AtomicU32::new(0);
static LAST_PAINT_START: AtomicU32 = AtomicU32::new(0);
static LAST_ASK_START: AtomicU32 = AtomicU32::new(0);
static GPU_PAGES_PAUSED: AtomicBool = AtomicBool::new(false);
static TRACKER: Mutex<LossTracker> = Mutex::new(LossTracker::new());
static WAKE: OnceLock<futures::channel::mpsc::UnboundedSender<()>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingSoftwareCheck {
    start_gen: u32,
    ask_since: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LossDecision {
    Idle,
    WaitSoftwareCheck(Duration),
    Trip,
}

struct LossTracker {
    recent: VecDeque<Instant>,
    latest_start: u32,
    pending_software_check: Option<PendingSoftwareCheck>,
    tripped: bool,
}

impl LossTracker {
    const fn new() -> Self {
        Self {
            recent: VecDeque::new(),
            latest_start: 0,
            pending_software_check: None,
            tripped: false,
        }
    }

    fn record_restart(&mut self, now: Instant, start_gen: u32) {
        self.recent.push_back(now);
        self.latest_start = self.latest_start.max(start_gen);
    }

    fn evaluate(
        &mut self,
        now: Instant,
        crash_limit_disabled: bool,
        last_paint_start: u32,
        last_ask_start: u32,
    ) -> LossDecision {
        if self.tripped {
            return LossDecision::Idle;
        }
        self.recent
            .retain(|at| now.saturating_duration_since(*at) < LOSS_WINDOW);

        if crash_limit_disabled {
            if self.recent.len() >= TOO_MANY_LOSSES {
                self.tripped = true;
                self.pending_software_check = None;
                return LossDecision::Trip;
            }
            return LossDecision::Idle;
        }

        // Chromium's own crash limit is on: a 4th restart within LOSS_WINDOW means even the
        // software fallback process crashed.
        if self.recent.len() > TOO_MANY_LOSSES {
            self.tripped = true;
            self.pending_software_check = None;
            return LossDecision::Trip;
        }

        if self.recent.len() == TOO_MANY_LOSSES {
            match &mut self.pending_software_check {
                Some(pending) if pending.start_gen == self.latest_start => {}
                slot => {
                    *slot = Some(PendingSoftwareCheck {
                        start_gen: self.latest_start,
                        ask_since: None,
                    });
                }
            }
        } else if self.recent.is_empty() {
            self.pending_software_check = None;
            return LossDecision::Idle;
        }

        let Some(pending) = self.pending_software_check.as_mut() else {
            return LossDecision::Idle;
        };

        // Software drawing painted at least one frame under the fallback process: keep running
        // windowless in software instead of switching back.
        if last_paint_start >= pending.start_gen {
            self.recent.clear();
            self.pending_software_check = None;
            return LossDecision::Idle;
        }

        if last_ask_start >= pending.start_gen {
            let asked_at = *pending.ask_since.get_or_insert(now);
            let elapsed = now.saturating_duration_since(asked_at);
            if elapsed >= SOFTWARE_FALLBACK_SETTLE {
                self.tripped = true;
                self.pending_software_check = None;
                return LossDecision::Trip;
            }
            let remaining = SOFTWARE_FALLBACK_SETTLE - elapsed;
            return LossDecision::WaitSoftwareCheck(remaining.min(SOFTWARE_FALLBACK_POLL));
        }

        // No visible windowless page has asked for a frame yet under the fallback process.
        LossDecision::WaitSoftwareCheck(SOFTWARE_FALLBACK_POLL)
    }
}

/// Whether windowless web pages were taken out of use for the rest of this run after repeated
/// GPU-process crashes.
pub(crate) fn gpu_pages_paused() -> bool {
    GPU_PAGES_PAUSED.load(Ordering::Acquire)
}

/// Marks windowless web pages paused for the rest of this run and turns GPU frames off for any
/// pages made later.
pub(crate) fn pause_gpu_pages() {
    GPU_PAGES_PAUSED.store(true, Ordering::Release);
    super::gpu_frames::disable_for_new_pages();
}

/// Any windowless page delivered a frame (`on_paint` or `on_accelerated_paint`).
pub(super) fn note_any_paint() {
    let starts = GPU_PROCESS_STARTS.load(Ordering::Acquire);
    if starts > 0 {
        LAST_PAINT_START.fetch_max(starts, Ordering::AcqRel);
    }
}

/// Any visible windowless page asked Chromium for a frame.
pub(super) fn note_any_ask() {
    let starts = GPU_PROCESS_STARTS.load(Ordering::Acquire);
    if starts > 0 {
        LAST_ASK_START.fetch_max(starts, Ordering::AcqRel);
    }
}

/// Chromium is about to start a child process with this command line.
pub(crate) fn note_child_process_launch(command_line: &cef::CommandLine) {
    use cef::ImplCommandLine as _;
    let value = |name: &str| {
        let value = command_line.switch_value(Some(&cef::CefString::from(name)));
        cef::CefString::from(&value).to_string()
    };
    // Windows also starts one without GL, only to read what the GPU can do.
    if value("type") != "gpu-process" || value("use-gl") == "disabled" {
        return;
    }
    // The first one replaces none.
    let prev = GPU_PROCESS_STARTS.fetch_add(1, Ordering::AcqRel);
    let current = prev.saturating_add(1);
    if prev == 0 || gpu_pages_paused() {
        return;
    }
    crate::crash_report::record_gpu_helper_crash("gpuProcessRestarted", prev);
    {
        let mut tracker = TRACKER.lock().unwrap_or_else(|poison| poison.into_inner());
        tracker.record_restart(Instant::now(), current);
    }
    if let Some(wake) = WAKE.get() {
        let _ = wake.unbounded_send(());
    }
}

/// Runs `on_repeated` once when the GPU process keeps dying. Armed as soon as CEF initializes
/// (and idempotently from windowless views), so crashes before the first paint or in sign-in
/// windows are never missed.
pub(crate) fn watch_for_repeated_losses(cx: &mut gpui::App, on_repeated: fn(&mut gpui::App)) {
    if WAKE.get().is_some() || !crate::cef::windowless_pages() {
        return;
    }
    let (sender, mut woken) = futures::channel::mpsc::unbounded();
    if WAKE.set(sender).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            let decision = {
                let mut tracker = TRACKER.lock().unwrap_or_else(|poison| poison.into_inner());
                tracker.evaluate(
                    Instant::now(),
                    super::gpu_frames::crash_limit_disabled(),
                    LAST_PAINT_START.load(Ordering::Acquire),
                    LAST_ASK_START.load(Ordering::Acquire),
                )
            };
            match decision {
                LossDecision::Trip => {
                    pause_gpu_pages();
                    crate::crash_report::record_gpu_helper_crash(
                        "gpuRepeatedLossFallback",
                        GPU_PROCESS_STARTS.load(Ordering::Acquire).saturating_sub(1),
                    );
                    eprintln!(
                        "Ghostex: Chromium's GPU process keeps crashing; switching web pages back"
                    );
                    let _ = cx.update(on_repeated);
                    return;
                }
                LossDecision::Idle => {
                    if woken.next().await.is_none() {
                        return;
                    }
                }
                LossDecision::WaitSoftwareCheck(delay) => {
                    let next_wake = woken.next();
                    let timer = cx.background_executor().timer(delay);
                    futures::pin_mut!(next_wake, timer);
                    match futures::future::select(next_wake, timer).await {
                        futures::future::Either::Left((None, _)) => return,
                        futures::future::Either::Left((Some(()), _))
                        | futures::future::Either::Right(((), _)) => {}
                    }
                }
            }
        }
    })
    .detach();
}

/// Which GPU process a page last drew with.
#[derive(Default)]
pub(super) struct GpuLoss {
    drew_with: u32,
    asked_first: Option<Instant>,
    asked_last: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Nothing,
    AskToDraw,
    Reload,
}

impl GpuLoss {
    pub(super) fn new() -> Self {
        Self {
            drew_with: GPU_PROCESS_STARTS.load(Ordering::Acquire),
            ..Default::default()
        }
    }

    pub(super) fn note_paint(&mut self) {
        *self = Self::new();
    }

    fn step(&mut self, starts: u32, now: Instant) -> Step {
        // The first GPU process may start after the first page was made: that is no loss.
        if starts <= self.drew_with.max(1) {
            return Step::Nothing;
        }
        let paused = self
            .asked_last
            .replace(now)
            .is_none_or(|last| now.saturating_duration_since(last) > ASKING_PAUSE);
        match self.asked_first {
            Some(first) if !paused => {
                if now.saturating_duration_since(first) < ANSWER_TIME {
                    return Step::Nothing;
                }
                self.drew_with = starts;
                self.asked_first = None;
                self.asked_last = None;
                Step::Reload
            }
            _ => {
                self.asked_first = Some(now);
                Step::AskToDraw
            }
        }
    }
}

/// The page is on the way to its first address, whose document gets a new view by itself.
///
/// CDXC:Browser 2026-12-28 WHY:
/// Chromium starts its GPU process again at the start of the app where there is no graphics card, and a page that opens then is slow, not lost. Reloading it loaded the `about:blank` it is made with and dropped the address it was on the way to, so it stayed empty.
fn opens_its_first_page(browser: &cef::Browser) -> bool {
    cef::ImplBrowser::is_loading(browser) != 0
        && !crate::cef::shell::browser_committed_a_page(browser)
}

/// Called with each BeginFrame a page on screen is asked for.
pub(super) fn check(
    loss: &std::sync::Mutex<GpuLoss>,
    browser: &cef::Browser,
    host: &cef::BrowserHost,
    now: Instant,
) {
    if gpu_pages_paused() {
        return;
    }
    let starts = GPU_PROCESS_STARTS.load(Ordering::Acquire);
    let step = {
        let mut loss = loss.lock().unwrap_or_else(|poison| poison.into_inner());
        if starts > loss.drew_with.max(1) && opens_its_first_page(browser) {
            // Its time starts once the page is there.
            loss.asked_first = None;
            return;
        }
        loss.step(starts, now)
    };
    match step {
        Step::Nothing => {}
        Step::AskToDraw => {
            cef::ImplBrowserHost::invalidate(host, cef::PaintElementType::VIEW);
        }
        Step::Reload => {
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::CrashReports,
                "gpui.cefSurface.reloadedAfterGpuLoss",
                serde_json::json!({ "page": cef::ImplBrowser::identifier(browser) }),
            );
            cef::ImplBrowser::reload(browser);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_limit_disabled_trips_immediately_on_third_restart_even_if_recorded_before_watch() {
        let t0 = Instant::now();
        let mut tracker = LossTracker::new();
        tracker.record_restart(t0, 2);
        tracker.record_restart(t0 + Duration::from_secs(1), 3);
        tracker.record_restart(t0 + Duration::from_secs(2), 4);
        assert_eq!(
            tracker.evaluate(t0 + Duration::from_secs(2), true, 0, 0),
            LossDecision::Trip
        );
        // Once tripped, subsequent evaluations stay Idle and never double-trip.
        tracker.record_restart(t0 + Duration::from_secs(3), 5);
        assert_eq!(
            tracker.evaluate(t0 + Duration::from_secs(3), true, 0, 0),
            LossDecision::Idle
        );
    }

    #[test]
    fn working_software_fallback_does_not_trip_switch_back() {
        let t0 = Instant::now();
        let mut tracker = LossTracker::new();
        tracker.record_restart(t0, 2);
        assert_eq!(tracker.evaluate(t0, false, 1, 1), LossDecision::Idle);
        tracker.record_restart(t0 + Duration::from_secs(1), 3);
        assert_eq!(
            tracker.evaluate(t0 + Duration::from_secs(1), false, 2, 2),
            LossDecision::Idle
        );
        // Crash #3 launches Chromium's software DISPLAY_COMPOSITOR (start_gen = 4).
        let t3 = t0 + Duration::from_secs(2);
        tracker.record_restart(t3, 4);
        assert!(matches!(
            tracker.evaluate(t3, false, 2, 4),
            LossDecision::WaitSoftwareCheck(_)
        ));
        // Software fallback paints a frame under start_gen = 4: clears history and stays windowless.
        assert_eq!(
            tracker.evaluate(t3 + Duration::from_secs(1), false, 4, 4),
            LossDecision::Idle
        );
        assert!(tracker.recent.is_empty());
        assert!(tracker.pending_software_check.is_none());
        assert!(!tracker.tripped);
    }

    #[test]
    fn silent_software_fallback_trips_after_settle_window_when_page_asks() {
        let t0 = Instant::now();
        let mut tracker = LossTracker::new();
        tracker.record_restart(t0, 2);
        tracker.record_restart(t0 + Duration::from_secs(1), 3);
        let t3 = t0 + Duration::from_secs(2);
        tracker.record_restart(t3, 4);
        // No page asked yet: polls quietly without tripping.
        assert_eq!(
            tracker.evaluate(t3 + Duration::from_secs(5), false, 2, 2),
            LossDecision::WaitSoftwareCheck(SOFTWARE_FALLBACK_POLL)
        );
        // A visible page starts asking under start_gen = 4, but zero paints arrive.
        let t_ask = t3 + Duration::from_secs(6);
        assert!(matches!(
            tracker.evaluate(t_ask, false, 2, 4),
            LossDecision::WaitSoftwareCheck(_)
        ));
        assert_eq!(
            tracker.evaluate(t_ask + SOFTWARE_FALLBACK_SETTLE, false, 2, 4),
            LossDecision::Trip
        );
    }

    #[test]
    fn crashing_software_fallback_trips_immediately_on_fourth_restart() {
        let t0 = Instant::now();
        let mut tracker = LossTracker::new();
        tracker.record_restart(t0, 2);
        tracker.record_restart(t0 + Duration::from_secs(1), 3);
        tracker.record_restart(t0 + Duration::from_secs(2), 4);
        assert!(matches!(
            tracker.evaluate(t0 + Duration::from_secs(2), false, 2, 4),
            LossDecision::WaitSoftwareCheck(_)
        ));
        tracker.record_restart(t0 + Duration::from_secs(3), 5);
        assert_eq!(
            tracker.evaluate(t0 + Duration::from_secs(3), false, 2, 4),
            LossDecision::Trip
        );
    }
}
