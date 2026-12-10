//! An agent's DevTools session that resizes a page the user can see (`Emulation.setDeviceMetricsOverride`,
//! as `ghostex_screenshot` with a width and height does, or an agent's own DevTools script) works on
//! the page only once the page is hidden behind its latest picture, and the page comes back after
//! the agent clears the size or hangs up.
//!
//! CDXC:Browser 2026-12-09 DECISION:
//! User (Q997 = "Screenshot tool takes a size", with the note "for a page that's shown on screen then we can resize it to any size agent wants then take screenshot but hide it from ghostex when doing this and show a screenshot of it (as it was when it was small size)", W115): agents forced pages to 1650×962 for their screenshots, and a page on screen drew past its box and out of the window, which looked broken. Now the size change is held in the relay (devtools_relay.rs) while the page's paint covers it with the picture it keeps for menus (app/element/cef_surface_picture.rs, CDXC:CefRuntime 2026-11-29); once the page's view is off screen the held commands go to the page. A page that is not on screen (a background tab, a parked project) is resized at once, since nobody sees it. If no paint hides the page within `COVER_GIVE_UP` (a minimized window draws nothing) the commands go anyway. Clearing the size, or the session ending (Chromium drops the size then), lets the page come back after `UNCOVER_AFTER`, so it has laid itself out at its own size again. A windowless page (Windowless web views on) is not covered: its element keeps showing its last frame instead (app/element/page_frame.rs `set_frozen`), and the held commands go once it froze.
//! SEE-ALSO: apps/desktop/src/cef/shell/devtools_relay.rs (`send_to_page`, `detach_session`), apps/desktop/src/cef/shell/browser.rs (`set_visible`, `set_covered`), apps/desktop/src/app/element/cef_surface_picture.rs (`paint_page_picture`), server/src/ghostex_cli/browser_mcp/mcp_tools.rs (`browser_mcp_screenshot`).
use super::*;
use cef::post_delayed_task;

/// How long a size change waits for the page to be hidden before it goes anyway.
const COVER_GIVE_UP_MS: i64 = 1_000;
/// How long after the size is cleared the page stays behind its picture.
const UNCOVER_AFTER_MS: i64 = 400;

/// A page an agent's session is resizing.
struct HeldPage {
    /// Commands waiting for the page to be off screen, in the order the sessions sent them.
    queued: Vec<(u64, String)>,
    /// The page is off screen (or the wait gave up), so commands go straight through.
    passing: bool,
    /// Counts each hold and release, so a late timer of an older one does nothing.
    generation: u64,
}

thread_local! {
    /// Pages whose native view is on screen and not covered.
    static ON_SCREEN: RefCell<HashSet<c_int>> = RefCell::new(HashSet::new());
    static HELD: RefCell<HashMap<c_int, HeldPage>> = RefCell::new(HashMap::new());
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
    }
}

/// The relay is about to send `message` from `session` to `browser_id`'s page. Returns the
/// message when it may go now, or `None` when it waits for the page to be off screen.
pub(crate) fn hold_agent_page_command(
    browser_id: c_int,
    session: u64,
    method: Option<&str>,
    message: &str,
) -> Option<String> {
    let waiting = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let Some(page) = held.get_mut(&browser_id) else {
            return false;
        };
        if page.passing {
            return false;
        }
        page.queued.push((session, message.to_string()));
        true
    });
    if waiting {
        return None;
    }
    match method {
        Some("Emulation.setDeviceMetricsOverride") => {
            let on_screen = ON_SCREEN.with(|pages| pages.borrow().contains(&browser_id));
            let generation = next_generation();
            let already_held = HELD.with(|held| {
                let mut held = held.borrow_mut();
                if let Some(page) = held.get_mut(&browser_id) {
                    // A new size while still held (and off screen): keep it held.
                    page.generation = generation;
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
                        generation,
                    },
                );
                false
            });
            if already_held || !on_screen {
                return Some(message.to_string());
            }
            redraw();
            let mut task = GhostexAgentPageSizeFlush::new(browser_id, generation);
            if post_delayed_task(ThreadId::UI, Some(&mut task), COVER_GIVE_UP_MS) == 0 {
                flush_held_page(browser_id, generation);
            }
            None
        }
        Some("Emulation.clearDeviceMetricsOverride") => {
            release_held_page_later(browser_id);
            Some(message.to_string())
        }
        _ => Some(message.to_string()),
    }
}

/// A session on `browser_id`'s page ended: Chromium drops its size, so the page comes back.
pub(crate) fn agent_page_session_ended(browser_id: c_int) {
    let queued = HELD.with(|held| {
        held.borrow_mut()
            .get_mut(&browser_id)
            .map(|page| std::mem::take(&mut page.queued))
    });
    if queued.is_some() {
        release_held_page_later(browser_id);
    }
}

/// A page that went away is forgotten.
pub(crate) fn agent_page_closed(browser_id: c_int) {
    HELD.with(|held| held.borrow_mut().remove(&browser_id));
    ON_SCREEN.with(|pages| pages.borrow_mut().remove(&browser_id));
}

fn release_held_page_later(browser_id: c_int) {
    let generation = next_generation();
    let held = HELD.with(|held| {
        held.borrow_mut()
            .get_mut(&browser_id)
            .map(|page| page.generation = generation)
            .is_some()
    });
    if !held {
        return;
    }
    let mut task = GhostexAgentPageSizeRelease::new(browser_id, generation);
    if post_delayed_task(ThreadId::UI, Some(&mut task), UNCOVER_AFTER_MS) == 0 {
        release_held_page(browser_id, generation);
    }
}

fn release_held_page(browser_id: c_int, generation: u64) {
    let released = HELD.with(|held| {
        let mut held = held.borrow_mut();
        if held
            .get(&browser_id)
            .is_some_and(|page| page.generation == generation)
        {
            held.remove(&browser_id).map(|page| page.queued)
        } else {
            None
        }
    });
    if let Some(queued) = released {
        for (session, message) in queued {
            relay_send_to_page(session, &message);
        }
        redraw();
    }
}

/// Lets the held commands go: the page is off screen, or `generation`'s wait gave up (0: any).
fn flush_held_page(browser_id: c_int, generation: u64) {
    let queued = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let page = held.get_mut(&browser_id)?;
        if page.passing || (generation != 0 && page.generation != generation) {
            return None;
        }
        page.passing = true;
        Some(std::mem::take(&mut page.queued))
    });
    for (session, message) in queued.unwrap_or_default() {
        relay_send_to_page(session, &message);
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
