//! A windowless page that stays blank: it is asked to draw again, and when that does not help it is
//! opened once more with CPU frames.
//!
//! CDXC:Browser 2026-12-24 WHY:
//! CEF fixes a page's kind of frames when the page is made, so one whose GPU frames never arrive, or start failing, stays blank or frozen for its whole life while pages made after it draw. Only that page is made again, once: with CPU frames there is nothing left to change, so a page that is still blank is left alone and keeps its own notice (app/islands/page_notice.rs). Only the time counts in which it could have drawn: on screen, loaded, and asked for frames. A page whose last edited field holds text waits until it does not, because making it again would lose the text. The steps and their times follow opencode's software_mode.rs (MIT).
//! SEE-ALSO: app/browser_blank_page.rs (makes the page again), cef/shell/offscreen/gpu_frames/mod.rs (the frames that fail).

use std::time::Duration;

use gpui::{Context, Entity, EventEmitter};

use super::CefSurface;

const LOOK: Duration = Duration::from_millis(500);
/// How many looks at a blank page until it is asked to draw again.
const DRAW_AGAIN: u32 = 3;
/// And until it is given up on.
const GIVE_UP: u32 = 6;
/// How long the page's word that it holds no typed text stands.
const ANSWER_STANDS: Duration = Duration::from_secs(2);

/// The page shows nothing with GPU frames and holds nothing the user would lose: whoever owns it
/// can make it again with CPU frames. Sent once at most.
pub(crate) struct PageStaysBlank;

impl EventEmitter<PageStaysBlank> for CefSurface {}

#[derive(Default)]
pub(super) struct BlankCheck {
    running: bool,
    /// It was given up on.
    done: bool,
}

impl CefSurface {
    /// Called while the page is drawn without a picture; runs until it has one.
    pub(super) fn check_for_blank_page(surface: &Entity<Self>, cx: &mut gpui::App) {
        let check = &surface.read(cx).blank_check;
        if check.running || check.done {
            return;
        }
        let surface = surface.downgrade();
        cx.spawn(async move |cx| {
            // The page is being drawn right now, so the check is noted here and not there.
            let started = surface.update_in(cx, |surface, _, _| {
                !std::mem::replace(&mut surface.blank_check.running, true)
            });
            if !started.unwrap_or(false) {
                return;
            }
            let mut blank = 0;
            loop {
                cx.background_executor().timer(LOOK).await;
                let goes_on = surface.update_in(cx, |surface, _, cx| {
                    let goes_on = surface.look_at_blank_page(&mut blank, cx);
                    surface.blank_check.running = goes_on;
                    goes_on
                });
                match goes_on {
                    Ok(true) => {}
                    Ok(false) => return,
                    // The app is busy, or the page is gone.
                    Err(_) if surface.upgrade().is_some() => {}
                    Err(_) => return,
                }
            }
        })
        .detach();
    }

    fn look_at_blank_page(&mut self, blank: &mut u32, cx: &mut Context<Self>) -> bool {
        if crate::cef::gpu_pages_paused() {
            return false;
        }
        let Some(browser) = self.browser.as_ref() else {
            return false;
        };
        let view = browser.offscreen_view();
        if !view.frames().picture_missing() {
            return false;
        }
        let could_draw =
            self.visible && view.frame_rate().asked_within(2 * LOOK) && !browser.is_loading();
        if !could_draw {
            return true;
        }
        *blank += 1;
        if *blank == DRAW_AGAIN {
            browser.draw_again();
        }
        if *blank < GIVE_UP {
            return true;
        }
        if view.takes_gpu_frames() {
            // Only a fresh answer counts: the user may have typed since an older one.
            match browser.page_kept_awake_within(ANSWER_STANDS) {
                Some(false) => cx.emit(PageStaysBlank),
                Some(true) => return true,
                None => {
                    self.ask_page_keep_awake();
                    return true;
                }
            }
        }
        self.blank_check.done = true;
        false
    }
}
