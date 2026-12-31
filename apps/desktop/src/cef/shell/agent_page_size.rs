//! An agent's DevTools session that resizes a page the user can see (`Emulation.setDeviceMetricsOverride`,
//! as `ghostex_screenshot` with a width and height does, or an agent's own DevTools script) works on
//! the page only once the page is hidden behind its latest picture, and the page comes back after
//! the agent clears the size or hangs up.
//!
//! CDXC:Browser 2026-12-09 DECISION:
//! User (Q997 = "Screenshot tool takes a size", with the note "for a page that's shown on screen then we can resize it to any size agent wants then take screenshot but hide it from ghostex when doing this and show a screenshot of it (as it was when it was small size)", W115): agents forced pages to 1650×962 for their screenshots, and a page on screen drew past its box and out of the window, which looked broken. Now the size change is held in the relay (devtools_relay.rs) while the page's paint covers it with the picture it keeps for menus (app/element/cef_surface_picture.rs, CDXC:CefRuntime 2026-11-29); once the page's view is off screen the held commands go to the page. A page that is not on screen (a background tab, a parked project) is resized at once, since nobody sees it. If no paint hides the page within `COVER_GIVE_UP` (a minimized window draws nothing) the commands go anyway. Clearing the size, or the session ending, lets the page come back after `UNCOVER_AFTER`, so it has laid itself out at its own size again. A windowless page (Windowless web views on) is not covered: its element keeps showing its last frame instead (app/element/page_frame.rs `set_frozen`), and the held commands go once it froze.
//!
//! CDXC:Browser 2026-12-30 WHY:
//! Added as implementation safeguards (not user-specified timings): (1) CEF's in-process DevTools client (`SendDevToolsMessage`) keeps `Emulation.setDeviceMetricsOverride` active even after a relay session disconnects, so we track per-page agent size overrides (`AGENT_SIZED`) for both visible and hidden tabs, clear the override explicitly when the session ends or when a stale hidden override comes on screen, and reapply any active phone viewport (`reapply_browser_mobile_metrics`) after every clear. (2) An on-screen hold is capped at `MAX_HOLD_MS` (5 s) from when the hold began (never reset by subsequent size commands while held), followed by a 5 s post-expiry pause (`EXPIRED_COOLDOWN`) so a visible page cannot be kept behind a frozen picture indefinitely; a session whose hold expired before it sent `clearDeviceMetricsOverride` receives a CDP error on that clear so `ghostex_screenshot` does not misreport the captured size.
//! SEE-ALSO: apps/desktop/src/cef/shell/devtools_relay.rs (`send_to_page`, `relay_forward_to_page`, `detach_session`), apps/desktop/src/cef/shell/browser_device_emulation.rs (`reapply_browser_mobile_metrics`), apps/desktop/src/cef/shell/browser.rs (`set_visible`, `set_covered`), apps/desktop/src/app/element/cef_surface_picture.rs (`paint_page_picture`), server/src/ghostex_cli/browser_mcp/mcp_tools.rs (`browser_mcp_screenshot`).
use super::*;
use cef::post_delayed_task;

/// How long a size change waits for the page to be hidden before it goes anyway.
const COVER_GIVE_UP_MS: i64 = 1_000;
/// How long after the size is cleared the page stays behind its picture.
const UNCOVER_AFTER_MS: i64 = 400;
/// The longest an on-screen page may stay hidden behind its picture for an agent's size override.
const MAX_HOLD_MS: i64 = 5_000;
/// Wait after an expired hold before an on-screen page may be covered by a size override again.
const EXPIRED_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(5);

/// What the relay should do with a command from an agent session.
pub(crate) enum AgentPageCommand {
    /// Send the command to the page now.
    Forward(String),
    /// Wait until the page is behind its picture; it will be sent when ready.
    Queued,
    /// Refuse the command with this CDP error message.
    Refuse(&'static str),
}

/// A page an agent's session is resizing while hidden behind its picture.
struct HeldPage {
    /// Commands waiting for the page to be off screen, in the order the sessions sent them.
    queued: Vec<(u64, String)>,
    /// The page is off screen (or the wait gave up), so commands go straight through.
    passing: bool,
    /// A clear arrived while commands were still queued; schedule uncover once flushed.
    clear_queued: bool,
    /// Counts each flush and release, so a late timer of an older one does nothing.
    generation: u64,
    /// Identifies when this hold began; never reset by later size commands while held, so
    /// `MAX_HOLD_MS` always bounds the total hold duration.
    hold_id: u64,
    /// True once `MAX_HOLD_MS` expired and the page is uncovering.
    expired: bool,
    /// The relay session that started this hold.
    session: u64,
}

/// Tracks an active `Emulation.setDeviceMetricsOverride` actually sent to CEF for a page.
struct SizedPage {
    session: u64,
    started_at: Instant,
}

thread_local! {
    /// Pages whose native view is on screen and not covered.
    static ON_SCREEN: RefCell<HashSet<c_int>> = RefCell::new(HashSet::new());
    static HELD: RefCell<HashMap<c_int, HeldPage>> = RefCell::new(HashMap::new());
    /// Pages with an active agent device-metrics override in CEF (on screen or hidden).
    static AGENT_SIZED: RefCell<HashMap<c_int, SizedPage>> = RefCell::new(HashMap::new());
    /// Pages whose hold timed out and must stay uncovered until this instant.
    static EXPIRED_UNTIL: RefCell<HashMap<c_int, Instant>> = RefCell::new(HashMap::new());
    /// Sessions whose size override was cleared by timeout before they sent their own clear, so
    /// their late `Emulation.clearDeviceMetricsOverride` gets an error.
    static EXPIRED_CLEAR_ERROR: RefCell<HashMap<c_int, u64>> = RefCell::new(HashMap::new());
    static NEXT_GENERATION: Cell<u64> = const { Cell::new(1) };
    /// Asks the app to draw its windows again, so a page's paint sees a hold start or end.
    static REDRAW: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// The app's way to draw its windows again (main.rs). Called from CEF tasks on the UI thread,
/// possibly inside a gpui update, so it must only schedule the redraw.
pub(crate) fn set_agent_page_size_redraw(redraw: Box<dyn Fn()>) {
    REDRAW.with(|slot| *slot.borrow_mut() = Some(redraw));
}

fn redraw() {
    REDRAW.with(|slot| {
        if let Some(redraw) = slot.borrow().as_ref() {
            redraw();
        }
    });
}

fn next_generation() -> u64 {
    NEXT_GENERATION.with(|next| {
        let generation = next.get();
        next.set(generation + 1);
        generation
    })
}

/// Whether the page's paint should hide it behind its picture for an agent's size change.
pub fn agent_holds_page_size(browser_id: c_int) -> bool {
    HELD.with(|held| held.borrow().contains_key(&browser_id))
}

/// Records that an agent's `Emulation.setDeviceMetricsOverride` was actually sent to CEF.
pub(crate) fn note_agent_size_sent(browser_id: c_int, session: u64) {
    EXPIRED_CLEAR_ERROR.with(|pending| pending.borrow_mut().remove(&browser_id));
    AGENT_SIZED.with(|sized| {
        let mut sized = sized.borrow_mut();
        sized
            .entry(browser_id)
            .and_modify(|entry| entry.session = session)
            .or_insert(SizedPage {
                session,
                started_at: Instant::now(),
            });
    });
}

/// Records that `Emulation.clearDeviceMetricsOverride` was sent to CEF for `browser_id`.
pub(crate) fn note_agent_size_cleared(browser_id: c_int) {
    AGENT_SIZED.with(|sized| sized.borrow_mut().remove(&browser_id));
}

/// `CefBrowser` reports where its native view is: on screen and uncovered, or not.
pub(crate) fn note_page_view_on_screen(browser_id: c_int, on_screen: bool) {
    ON_SCREEN.with(|pages| {
        let mut pages = pages.borrow_mut();
        if on_screen {
            pages.insert(browser_id);
        } else {
            pages.remove(&browser_id);
        }
    });
    if !on_screen {
        let waiting = HELD.with(|held| {
            held.borrow()
                .get(&browser_id)
                .is_some_and(|page| !page.passing)
        });
        if waiting {
            // Sent from a fresh task: this runs inside the page's own visibility change.
            let mut task = GhostexAgentPageSizeFlush::new(browser_id, 0);
            post_task(ThreadId::UI, Some(&mut task));
        }
        return;
    }
    // A hidden tab that an agent resized just came on screen: either clear an already-stale size
    // or cover it behind its picture for the remainder of `MAX_HOLD_MS`.
    let already_held = HELD.with(|held| held.borrow().contains_key(&browser_id));
    if already_held {
        return;
    }
    let sized = AGENT_SIZED.with(|sized| {
        sized
            .borrow()
            .get(&browser_id)
            .map(|entry| (entry.session, entry.started_at.elapsed()))
    });
    let Some((session, elapsed)) = sized else {
        return;
    };
    let max_hold = std::time::Duration::from_millis(MAX_HOLD_MS as u64);
    if elapsed >= max_hold {
        let mut task = GhostexAgentPageSizeClearStale::new(browser_id, session);
        post_task(ThreadId::UI, Some(&mut task));
        return;
    }
    let remaining_ms = (max_hold - elapsed)
        .as_millis()
        .clamp(1, MAX_HOLD_MS as u128) as i64;
    let generation = next_generation();
    HELD.with(|held| {
        held.borrow_mut().insert(
            browser_id,
            HeldPage {
                queued: Vec::new(),
                passing: true,
                clear_queued: false,
                generation,
                hold_id: generation,
                expired: false,
                session,
            },
        );
    });
    redraw();
    let mut expire_task = GhostexAgentPageSizeExpire::new(browser_id, generation);
    if post_delayed_task(ThreadId::UI, Some(&mut expire_task), remaining_ms) == 0 {
        expire_held_page(browser_id, generation);
    }
}

/// The relay is about to send `message` from `session` to `browser_id`'s page. Returns whether it
/// may go now, waits for the page to be off screen, or is refused.
pub(crate) fn hold_agent_page_command(
    browser_id: c_int,
    session: u64,
    method: Option<&str>,
    message: &str,
) -> AgentPageCommand {
    if method == Some("Emulation.clearDeviceMetricsOverride") {
        let timed_out = EXPIRED_CLEAR_ERROR.with(|pending| {
            let mut pending = pending.borrow_mut();
            if pending.get(&browser_id) == Some(&session) {
                pending.remove(&browser_id);
                true
            } else {
                false
            }
        });
        if timed_out {
            return AgentPageCommand::Refuse(
                "The page size override timed out before it was cleared; the screenshot may not match the requested size.",
            );
        }
    }
    let mut refused = false;
    let waiting = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let Some(page) = held.get_mut(&browser_id) else {
            return false;
        };
        if page.expired {
            if method == Some("Emulation.setDeviceMetricsOverride") {
                refused = true;
            }
            return false;
        }
        if page.passing {
            return false;
        }
        match method {
            Some("Emulation.clearDeviceMetricsOverride") => page.clear_queued = true,
            Some("Emulation.setDeviceMetricsOverride") => page.clear_queued = false,
            _ => {}
        }
        page.queued.push((session, message.to_string()));
        true
    });
    if refused {
        return AgentPageCommand::Refuse(
            "The page size hold timed out; wait until the page is visible again.",
        );
    }
    if waiting {
        return AgentPageCommand::Queued;
    }
    match method {
        Some("Emulation.setDeviceMetricsOverride") => {
            if EXPIRED_UNTIL.with(|until| {
                until
                    .borrow()
                    .get(&browser_id)
                    .is_some_and(|deadline| Instant::now() < *deadline)
            }) {
                return AgentPageCommand::Refuse(
                    "The page size hold timed out; wait a few seconds before resizing it again.",
                );
            }
            let on_screen = ON_SCREEN.with(|pages| pages.borrow().contains(&browser_id));
            let generation = next_generation();
            let already_held = HELD.with(|held| {
                let mut held = held.borrow_mut();
                if let Some(page) = held.get_mut(&browser_id) {
                    // A new size while still held (and off screen): keep it held without
                    // resetting `hold_id`, so the original `MAX_HOLD_MS` cap still fires.
                    page.generation = generation;
                    page.session = session;
                    return true;
                }
                if !on_screen {
                    return false;
                }
                held.insert(
                    browser_id,
                    HeldPage {
                        queued: vec![(session, message.to_string())],
                        passing: false,
                        clear_queued: false,
                        generation,
                        hold_id: generation,
                        expired: false,
                        session,
                    },
                );
                false
            });
            if already_held || !on_screen {
                return AgentPageCommand::Forward(message.to_string());
            }
            redraw();
            let mut flush_task = GhostexAgentPageSizeFlush::new(browser_id, generation);
            if post_delayed_task(ThreadId::UI, Some(&mut flush_task), COVER_GIVE_UP_MS) == 0 {
                flush_held_page(browser_id, generation);
            }
            let mut expire_task = GhostexAgentPageSizeExpire::new(browser_id, generation);
            if post_delayed_task(ThreadId::UI, Some(&mut expire_task), MAX_HOLD_MS) == 0 {
                expire_held_page(browser_id, generation);
            }
            AgentPageCommand::Queued
        }
        Some("Emulation.clearDeviceMetricsOverride") => {
            release_held_page_later(browser_id);
            AgentPageCommand::Forward(message.to_string())
        }
        _ => AgentPageCommand::Forward(message.to_string()),
    }
}

/// A session on `browser_id`'s page ended: clear any size override it left on the page (CEF's
/// in-process DevTools client keeps overrides after disconnect) and uncover the page.
pub(crate) fn agent_page_session_ended(browser_id: c_int, session: u64) {
    EXPIRED_CLEAR_ERROR.with(|pending| {
        let mut pending = pending.borrow_mut();
        if pending.get(&browser_id) == Some(&session) {
            pending.remove(&browser_id);
        }
    });
    let had_size = AGENT_SIZED.with(|sized| {
        sized
            .borrow()
            .get(&browser_id)
            .is_some_and(|entry| entry.session == session)
    });
    if had_size {
        clear_agent_page_device_metrics(browser_id);
    }
    enum EndedHold {
        None,
        /// Nothing had been sent to the page yet: remove the hold immediately so a new session
        /// cannot queue behind a releasing hold.
        RemovedBeforeFlush,
        /// Commands had already reached the page: keep covered for `UNCOVER_AFTER_MS` while the
        /// page lays itself out at its real size again.
        ReleaseLater,
    }
    let action = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let Some(page) = held.get_mut(&browser_id) else {
            return EndedHold::None;
        };
        if !page.passing {
            held.remove(&browser_id);
            return EndedHold::RemovedBeforeFlush;
        }
        page.queued.clear();
        EndedHold::ReleaseLater
    });
    match action {
        EndedHold::None => {}
        EndedHold::RemovedBeforeFlush => redraw(),
        EndedHold::ReleaseLater => release_held_page_later(browser_id),
    }
}

/// A page that went away is forgotten.
pub(crate) fn agent_page_closed(browser_id: c_int) {
    HELD.with(|held| held.borrow_mut().remove(&browser_id));
    ON_SCREEN.with(|pages| pages.borrow_mut().remove(&browser_id));
    AGENT_SIZED.with(|sized| sized.borrow_mut().remove(&browser_id));
    EXPIRED_UNTIL.with(|until| until.borrow_mut().remove(&browser_id));
    EXPIRED_CLEAR_ERROR.with(|pending| pending.borrow_mut().remove(&browser_id));
    forget_browser_mobile_user_agent(browser_id);
}

fn release_held_page_later(browser_id: c_int) {
    let generation = next_generation();
    let held = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let Some(page) = held.get_mut(&browser_id) else {
            return false;
        };
        if page.expired {
            return false;
        }
        page.generation = generation;
        true
    });
    if !held {
        return;
    }
    let mut task = GhostexAgentPageSizeRelease::new(browser_id, generation);
    if post_delayed_task(ThreadId::UI, Some(&mut task), UNCOVER_AFTER_MS) == 0 {
        release_held_page(browser_id, generation);
    }
}

/// Clears the agent's device metrics override in CEF and restores any phone-view metrics on the
/// tab without reloading.
fn clear_agent_page_device_metrics(browser_id: c_int) {
    note_agent_size_cleared(browser_id);
    let browser = CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| {
        browsers
            .borrow()
            .values()
            .find(|browser| browser.identifier() == browser_id)
            .cloned()
    });
    let Some(browser) = browser else {
        return;
    };
    if let Some(host) = browser.host() {
        host.execute_dev_tools_method(
            next_page_appearance_devtools_message_id(),
            Some(&CefString::from("Emulation.clearDeviceMetricsOverride")),
            None,
        );
    }
    reapply_browser_mobile_metrics(&browser);
}

/// Clears an already-stale size override on a hidden tab that just came on screen.
fn clear_stale_hidden_size(browser_id: c_int, session: u64) {
    let still_stale = AGENT_SIZED.with(|sized| {
        sized
            .borrow()
            .get(&browser_id)
            .is_some_and(|entry| entry.session == session)
    });
    if !still_stale {
        return;
    }
    EXPIRED_UNTIL.with(|until| {
        until
            .borrow_mut()
            .insert(browser_id, Instant::now() + EXPIRED_COOLDOWN);
    });
    EXPIRED_CLEAR_ERROR.with(|pending| {
        pending.borrow_mut().insert(browser_id, session);
    });
    clear_agent_page_device_metrics(browser_id);
}

/// Enforces `MAX_HOLD_MS`: clears the size override on the page and uncovers it after
/// `UNCOVER_AFTER_MS`, refusing new size commands during the uncover window and cooldown.
fn expire_held_page(browser_id: c_int, hold_id: u64) {
    let release_generation = next_generation();
    let expired_session = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let page = held.get_mut(&browser_id)?;
        if page.hold_id != hold_id || page.expired {
            return None;
        }
        page.expired = true;
        page.passing = true;
        page.queued.clear();
        page.generation = release_generation;
        Some(page.session)
    });
    let Some(session) = expired_session else {
        return;
    };
    EXPIRED_UNTIL.with(|until| {
        until
            .borrow_mut()
            .insert(browser_id, Instant::now() + EXPIRED_COOLDOWN);
    });
    EXPIRED_CLEAR_ERROR.with(|pending| {
        pending.borrow_mut().insert(browser_id, session);
    });
    clear_agent_page_device_metrics(browser_id);
    let mut task = GhostexAgentPageSizeRelease::new(browser_id, release_generation);
    if post_delayed_task(ThreadId::UI, Some(&mut task), UNCOVER_AFTER_MS) == 0 {
        release_held_page(browser_id, release_generation);
    }
}

fn release_held_page(browser_id: c_int, generation: u64) {
    let released = HELD.with(|held| {
        let mut held = held.borrow_mut();
        if held
            .get(&browser_id)
            .is_some_and(|page| page.generation == generation && page.queued.is_empty())
        {
            held.remove(&browser_id).is_some()
        } else {
            false
        }
    });
    if released {
        redraw();
    }
}

/// Lets the held commands go: the page is off screen, or `generation`'s wait gave up (0: any).
fn flush_held_page(browser_id: c_int, generation: u64) {
    let flushed = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let page = held.get_mut(&browser_id)?;
        if page.passing || page.expired || (generation != 0 && page.generation != generation) {
            return None;
        }
        page.passing = true;
        let clear_queued = std::mem::take(&mut page.clear_queued);
        Some((std::mem::take(&mut page.queued), clear_queued))
    });
    if let Some((queued, clear_queued)) = flushed {
        for (session, message) in queued {
            relay_forward_to_page(session, &message);
        }
        if clear_queued {
            release_held_page_later(browser_id);
        }
    }
}

wrap_task! {
    struct GhostexAgentPageSizeFlush {
        browser_id: c_int,
        generation: u64,
    }

    impl Task {
        fn execute(&self) {
            flush_held_page(self.browser_id, self.generation);
        }
    }
}

wrap_task! {
    struct GhostexAgentPageSizeExpire {
        browser_id: c_int,
        hold_id: u64,
    }

    impl Task {
        fn execute(&self) {
            expire_held_page(self.browser_id, self.hold_id);
        }
    }
}

wrap_task! {
    struct GhostexAgentPageSizeClearStale {
        browser_id: c_int,
        session: u64,
    }

    impl Task {
        fn execute(&self) {
            clear_stale_hidden_size(self.browser_id, self.session);
        }
    }
}

wrap_task! {
    struct GhostexAgentPageSizeRelease {
        browser_id: c_int,
        generation: u64,
    }

    impl Task {
        fn execute(&self) {
            release_held_page(self.browser_id, self.generation);
        }
    }
}
