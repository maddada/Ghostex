//! Wakes a page that is not on screen, out of sight, while an agent's DevTools session takes a
//! picture of it or gives it input, and puts it back to sleep after.
//!
//! CDXC:Browser 2026-12-30 WHY:
//! GitHub #3371 and the second half of #3353: Chromium draws nothing for a hidden page, so on a tab behind another one `Page.captureScreenshot` waited for a frame that never came and timed out, and each press waited 5 seconds and was then given up, so `ghostex_click` fell back to the script click, which opens no new tab. Only the commands in `needs_frames` wake a page, so a hidden page costs nothing while no agent asks. The first of them (and what follows it) waits `WAKE_SETTLE_MS` for Chromium to notice, and the page sleeps again `SLEEP_AFTER_MS` after the last answer, so one click or sized screenshot is one waking.
//! The page still counts as hidden everywhere in Ghostex (`cef_native_view_is_hidden`, `CefBrowser::is_shown`): it takes no keyboard focus, raises no panel, and its popups open behind. The user never sees it: on Windows and macOS its view is shown `OUT_OF_SIGHT` to the left, where the window clips it; on Linux its window stays unmapped, since Chromium there only follows the window's state (`set_native_view_asleep`); a windowless page is told it is shown and asked for its frames here, since the element that asks for them otherwise is not on screen.
//! SEE-ALSO: apps/desktop/src/cef/shell/devtools_relay.rs (`send_to_page`, `RelayObserver`), apps/desktop/src/cef/shell/browser.rs (`set_visible`, `set_bounds`), apps/desktop/src/cef/shell/agent_page_size.rs (a page on screen that an agent resizes).
use super::*;
use cef::post_delayed_task;

/// How long a woken page gets to notice before the command that woke it is sent.
const WAKE_SETTLE_MS: i64 = 100;
/// How long after the last answer the page stays awake: the steps of one click or one sized
/// screenshot are closer together than this.
const SLEEP_AFTER_MS: i64 = 1_000;
/// The longest a page stays awake for a command it never answers.
const ANSWER_WAIT_MS: i64 = 15_000;
/// How often a woken windowless page is asked for a frame, where Chromium draws one only when asked.
const FRAME_EVERY_MS: i64 = 16;
/// How far left of its place a woken page's view is shown, in GPUI logical pixels: past any
/// window, and within the 16-bit coordinates of Windows' messages at 400%.
#[cfg(not(target_os = "linux"))]
const OUT_OF_SIGHT: f64 = 8_000.0;
/// The window stays unmapped on Linux, so it stays in its place.
#[cfg(target_os = "linux")]
const OUT_OF_SIGHT: f64 = 0.0;

struct AwakePage {
    browser: cef::Browser,
    /// This waking, so a late timer of an earlier one of the same page does nothing.
    id: u64,
    /// Commands waiting for Chromium to notice the page is awake; `None` once they were sent.
    queued: Option<Vec<(u64, String)>>,
    /// Relay ids of the waking commands the page has not answered.
    unanswered: HashSet<i64>,
    /// Counts each new time to sleep, so a late timer of an older one does nothing.
    generation: u64,
}

thread_local! {
    /// Windowless pages Chromium draws only when asked (`PageFrameRate::external_begin_frame`).
    static ASKED_FOR_FRAMES: RefCell<HashSet<c_int>> = RefCell::new(HashSet::new());
    static AWAKE: RefCell<HashMap<c_int, AwakePage>> = RefCell::new(HashMap::new());
    static NEXT_WAKE_GENERATION: Cell<u64> = const { Cell::new(1) };
}

fn next_wake_generation() -> u64 {
    NEXT_WAKE_GENERATION.with(|next| next.replace(next.get() + 1))
}

/// The DevTools commands that a hidden page cannot carry out, because they wait for a frame. A
/// size change belongs to the picture that follows it, which needs the page laid out anew.
fn needs_frames(method: &str) -> bool {
    method.starts_with("Input.")
        || matches!(
            method,
            "Page.captureScreenshot" | "Emulation.setDeviceMetricsOverride"
        )
}

/// How far a page's view is from its place while it is awake out of sight, for
/// `CefBrowser::set_bounds`.
pub(crate) fn agent_wake_offset(browser_id: c_int) -> f64 {
    let awake = AWAKE.with(|awake| awake.borrow().contains_key(&browser_id));
    if awake { -OUT_OF_SIGHT } else { 0.0 }
}

/// Sends a session's command to `browser`'s page, waking the page first when the command needs it
/// drawn and it is hidden.
pub(crate) fn wake_and_send_to_page(
    session: u64,
    browser: &cef::Browser,
    method: Option<&str>,
    message: &str,
) {
    let browser_id = browser.identifier();
    // Behind the command that is waking the page, everything keeps its order.
    let waits = AWAKE.with(|awake| {
        awake
            .borrow_mut()
            .get_mut(&browser_id)
            .and_then(|page| page.queued.as_mut())
            .map(|queued| queued.push((session, message.to_string())))
            .is_some()
    });
    if waits {
        return;
    }
    let awake = AWAKE.with(|awake| awake.borrow().contains_key(&browser_id));
    let hidden = browser
        .host()
        .is_some_and(|host| cef_native_view_is_hidden(host_view_key(&host)));
    if awake || !hidden || !method.is_some_and(needs_frames) {
        relay_send_to_page(session, message);
        return;
    }
    let id = next_wake_generation();
    AWAKE.with(|awake| {
        awake.borrow_mut().insert(
            browser_id,
            AwakePage {
                browser: browser.clone(),
                id,
                queued: Some(vec![(session, message.to_string())]),
                unanswered: HashSet::new(),
                generation: next_wake_generation(),
            },
        )
    });
    draw_out_of_sight(browser, true);
    let mut task = GhostexAgentPageWakeFlush::new(browser_id, id);
    if post_delayed_task(ThreadId::UI, Some(&mut task), WAKE_SETTLE_MS) == 0 {
        flush_waking_page(browser_id, id);
    }
    if ASKED_FOR_FRAMES.with(|pages| pages.borrow().contains(&browser_id)) {
        ask_for_frame(browser_id, id);
    }
}

/// The relay sends `browser_id`'s page a command as `relay_id`: an awake page stays awake for it.
pub(crate) fn note_awake_page_command(browser_id: c_int, relay_id: i64, method: Option<&str>) {
    if !method.is_some_and(needs_frames) {
        return;
    }
    let awake = AWAKE.with(|awake| {
        awake
            .borrow_mut()
            .get_mut(&browser_id)
            .map(|page| page.unanswered.insert(relay_id))
            .is_some()
    });
    if awake {
        sleep_after(browser_id, ANSWER_WAIT_MS);
    }
}

/// `browser_id`'s page answered the command sent as `relay_id`.
pub(crate) fn note_awake_page_answer(browser_id: c_int, relay_id: i64) {
    let done = AWAKE.with(|awake| {
        awake
            .borrow_mut()
            .get_mut(&browser_id)
            .is_some_and(|page| page.unanswered.remove(&relay_id) && page.unanswered.is_empty())
    });
    if done {
        sleep_after(browser_id, SLEEP_AFTER_MS);
    }
}

/// The page's session hung up: nothing it asked for is waited for any more.
pub(crate) fn note_awake_page_session_ended(browser_id: c_int) {
    let awake = AWAKE.with(|awake| {
        awake
            .borrow_mut()
            .get_mut(&browser_id)
            .map(|page| page.unanswered.clear())
            .is_some()
    });
    if awake {
        sleep_after(browser_id, SLEEP_AFTER_MS);
    }
}

/// The app is about to show the page, which ends its waking: its view is hidden again and back in
/// its place, and commands that waited go to the page. Returns whether it was awake.
pub(crate) fn end_agent_page_wake(browser_id: c_int) -> bool {
    let Some(page) = AWAKE.with(|awake| awake.borrow_mut().remove(&browser_id)) else {
        return false;
    };
    draw_out_of_sight(&page.browser, false);
    if let Some(queued) = page.queued {
        // Later: this runs inside the page's own visibility change. From the start, since a size
        // change on a page the user now sees has to wait for its picture (agent_page_size.rs).
        for (session, message) in queued {
            let mut task = GhostexAgentPageWakeSend::new(session, message);
            post_task(ThreadId::UI, Some(&mut task));
        }
    }
    true
}

/// The page closed: its view is gone or going, so nothing is put back.
pub(crate) fn forget_agent_page_wake(browser_id: c_int) {
    // Dropped after the borrow: the last reference to a browser may run its own teardown.
    ASKED_FOR_FRAMES.with(|pages| pages.borrow_mut().remove(&browser_id));
    let forgotten = AWAKE.with(|awake| awake.borrow_mut().remove(&browser_id));
    drop(forgotten);
}

fn sleep_after(browser_id: c_int, delay_ms: i64) {
    let generation = next_wake_generation();
    let awake = AWAKE.with(|awake| {
        awake
            .borrow_mut()
            .get_mut(&browser_id)
            .map(|page| page.generation = generation)
            .is_some()
    });
    if !awake {
        return;
    }
    let mut task = GhostexAgentPageSleep::new(browser_id, generation);
    if post_delayed_task(ThreadId::UI, Some(&mut task), delay_ms) == 0 {
        sleep_now(browser_id, generation);
    }
}

fn sleep_now(browser_id: c_int, generation: u64) {
    let due = AWAKE.with(|awake| {
        awake
            .borrow()
            .get(&browser_id)
            .is_some_and(|page| page.generation == generation)
    });
    if due {
        end_agent_page_wake(browser_id);
    }
}

/// Chromium had its moment to notice: the commands that waited go to the page.
fn flush_waking_page(browser_id: c_int, id: u64) {
    let Some(queued) = AWAKE.with(|awake| {
        awake
            .borrow_mut()
            .get_mut(&browser_id)
            .filter(|page| page.id == id)
            .and_then(|page| page.queued.take())
    }) else {
        return;
    };
    // Also when every session that asked is gone by now, so nothing below is sent.
    sleep_after(browser_id, SLEEP_AFTER_MS);
    for (session, message) in queued {
        relay_send_to_page(session, &message);
    }
}

/// `browser_id`'s page is windowless and drawn only when asked, which its element does while it is
/// on screen.
pub(crate) fn note_page_asked_for_frames(browser_id: c_int) {
    ASKED_FOR_FRAMES.with(|pages| pages.borrow_mut().insert(browser_id));
}

/// Asks a woken page for its next frame, and again until it sleeps.
fn ask_for_frame(browser_id: c_int, id: u64) {
    let Some(browser) = AWAKE.with(|awake| {
        awake
            .borrow()
            .get(&browser_id)
            .filter(|page| page.id == id)
            .map(|page| page.browser.clone())
    }) else {
        return;
    };
    if let Some(host) = browser.host() {
        host.send_external_begin_frame();
    }
    let mut task = GhostexAgentPageFrame::new(browser_id, id);
    post_delayed_task(ThreadId::UI, Some(&mut task), FRAME_EVERY_MS);
}

/// Lets Chromium draw a hidden page where nobody sees it, or stops it again.
fn draw_out_of_sight(browser: &cef::Browser, awake: bool) {
    let Some(host) = browser.host() else {
        return;
    };
    if host.is_window_rendering_disabled() != 0 {
        host.was_hidden(c_int::from(!awake));
        if awake {
            host.invalidate(cef::PaintElementType::VIEW);
        }
        return;
    }
    platform::set_native_view_awake_out_of_sight(
        platform::native_view_ptr(host.window_handle()),
        awake,
        OUT_OF_SIGHT,
    );
}

wrap_task! {
    struct GhostexAgentPageWakeFlush {
        browser_id: c_int,
        id: u64,
    }

    impl Task {
        fn execute(&self) {
            flush_waking_page(self.browser_id, self.id);
        }
    }
}

wrap_task! {
    struct GhostexAgentPageFrame {
        browser_id: c_int,
        id: u64,
    }

    impl Task {
        fn execute(&self) {
            ask_for_frame(self.browser_id, self.id);
        }
    }
}

wrap_task! {
    struct GhostexAgentPageWakeSend {
        session: u64,
        message: String,
    }

    impl Task {
        fn execute(&self) {
            send_to_page(self.session, &self.message);
        }
    }
}

wrap_task! {
    struct GhostexAgentPageSleep {
        browser_id: c_int,
        generation: u64,
    }

    impl Task {
        fn execute(&self) {
            sleep_now(self.browser_id, self.generation);
        }
    }
}
