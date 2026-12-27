//! Brings back a page that stopped drawing when Chromium's GPU process died.
//!
//! CDXC:Browser 2026-12-25 WHY:
//! CEF 158 sends a page's next external BeginFrame only after the last one was acknowledged (`CefExternalBeginFrameRequestState`). A GPU process that dies takes that answer with it, and nothing public clears the wait: input, hiding and showing, resizing and `Invalidate` all leave the page frozen; only a new document gets a new view. So after a new GPU process starts, a page on screen is asked to draw again, and only one that stays silent is reloaded. A page that had no frame under way draws on and keeps what was typed in it; one that guards unsaved text asks first, as on any reload. CEF's master still had this on 2026-12-25; delete the reload once it resets the wait when the GPU process is lost.
//!
//! CDXC:Browser 2026-12-25 WHY:
//! After three GPU crashes within minutes Chromium drops to drawing in software. Pages that hand over GPU frames cannot draw there: on Linux that process crashed too (`GmbVideoFramePoolContext`), and Chromium then ended Ghostex itself ("GPU process isn't usable. Goodbye."). So Linux turns that limit off (gpu_frames/linux.rs), and a GPU process that keeps dying takes pages back to windowed drawing with the switched-back card instead (`watch_for_repeated_losses`).

use futures::StreamExt as _;
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How long a page on screen may take to answer. A new GPU process draws well within it.
const ANSWER_TIME: Duration = Duration::from_millis(900);
/// A longer pause between two requests means the page was off screen, so its time starts again.
const ASKING_PAUSE: Duration = Duration::from_millis(500);

/// This many losses within `LOSS_WINDOW` (Chromium's own limit) end Windowless web views.
const TOO_MANY_LOSSES: usize = 3;
const LOSS_WINDOW: Duration = Duration::from_secs(5 * 60);

static GPU_PROCESS_STARTS: AtomicU32 = AtomicU32::new(0);
static LOSSES: OnceLock<futures::channel::mpsc::UnboundedSender<()>> = OnceLock::new();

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
    let starts = GPU_PROCESS_STARTS.fetch_add(1, Ordering::AcqRel);
    if starts > 0 {
        crate::crash_report::record_gpu_helper_crash("gpuProcessRestarted", starts);
        if let Some(losses) = LOSSES.get() {
            let _ = losses.unbounded_send(());
        }
    }
}

/// Runs `on_repeated` once when the GPU process keeps dying. Armed by the first windowless app
/// page on screen; later calls do nothing.
pub(crate) fn watch_for_repeated_losses(cx: &mut gpui::App, on_repeated: fn(&mut gpui::App)) {
    if LOSSES.get().is_some() || !crate::cef::windowless_pages() {
        return;
    }
    let (sender, mut lost) = futures::channel::mpsc::unbounded();
    if LOSSES.set(sender).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        let mut recent: VecDeque<Instant> = VecDeque::new();
        while lost.next().await.is_some() {
            recent.push_back(Instant::now());
            recent.retain(|at| at.elapsed() < LOSS_WINDOW);
            if recent.len() >= TOO_MANY_LOSSES {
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
