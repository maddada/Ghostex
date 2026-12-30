//! A swipe to the side over a page, or over a view that scrolls that way: theirs while they can use
//! it, the strip's from their edge on.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use ghostex_islands_core::{Hit, Phase, Point, Route, Sideways};
use gpui::{App, Window};
use gpui_base::horizontal_scroll_room;

use super::stage::IslandsStage;
use crate::app::element::page_frame::PageFrame;
use crate::cef::{CefBrowser, PageSwipe};

/// A page too busy to say by then does not hold the strip up any longer.
const PATIENCE: Duration = Duration::from_millis(100);

/// What the page under the fingers was asked.
pub(super) struct Asked {
    /// Not held: a page whose pane closes would go on, with its sound, until the next touch.
    page: Weak<CefBrowser>,
    /// Not held: it has the page's last picture.
    frame: Weak<RefCell<PageFrame>>,
    question: PageSwipe,
    at: Instant,
    /// The last of the swipe's events, while the page has them all.
    seen: Option<Phase>,
}

impl Asked {
    fn says(&self) -> Sideways {
        match self.question.uses_it() {
            Some(true) => Sideways::Content,
            Some(false) => Sideways::Strip,
            None if self.at.elapsed() < PATIENCE => Sideways::Asked,
            None => Sideways::Strip,
        }
    }
}

impl IslandsStage {
    /// Whose this swipe is, should it go to the side. A page is asked as the fingers come down; it
    /// cannot say in time for a notch of a mouse wheel, which is the strip's there.
    pub(super) fn whose_swipe(
        &mut self,
        at: Point,
        phase: Phase,
        window: &Window,
        cx: &App,
    ) -> Sideways {
        if phase == Phase::Began {
            // The one before it gets no more time.
            self.end_waiting_swipe(true);
            self.asked = self.ask_page_under(at, cx);
        }
        let Some(asked) = self.asked.as_ref().filter(|_| phase != Phase::Wheel) else {
            return match horizontal_scroll_room(window) {
                Some(room) => Sideways::Scrolls {
                    to_start: room.to_start,
                    to_end: room.to_end,
                },
                None => Sideways::Strip,
            };
        };
        asked.says()
    }

    /// A quick flick can be over before the page has said anything: once it has, or was given its
    /// time, the swipe goes where it belongs.
    pub(super) fn swipe_waits_for_page(&mut self) {
        self.end_waiting_swipe(false);
    }

    fn end_waiting_swipe(&mut self, now: bool) {
        if !self.scene.waits_for_page() {
            return;
        }
        let whose = match self.asked.as_ref().map_or(Sideways::Strip, Asked::says) {
            Sideways::Asked if !now => return,
            Sideways::Asked => Sideways::Strip,
            whose => whose,
        };
        if self.scene.page_said(whose) == Route::Taken {
            self.swipe_went(Route::Taken, Phase::Ended);
        }
    }

    /// A page the strip takes the swipe from is told that it is over.
    pub(super) fn swipe_went(&mut self, route: Route, phase: Phase) {
        // A notch of a mouse wheel is no part of the swipe before it.
        let asked = self.asked.as_mut().filter(|_| phase != Phase::Wheel);
        let Some(asked) = asked else {
            return;
        };
        if route == Route::Content {
            asked.seen = Some(phase);
            return;
        }
        match asked.seen.take() {
            // It knows already that the fingers left.
            None | Some(Phase::Ended) => {}
            // Where the system doesn't say the phases, the frame made up the coasting's beginning.
            Some(Phase::Momentum) if !cfg!(target_os = "macos") => {
                if let Some(frame) = asked.frame.upgrade() {
                    frame.borrow_mut().end_coasting();
                }
            }
            seen => {
                if let Some(page) = asked.page.upgrade() {
                    page.end_swipe(seen == Some(Phase::Momentum));
                }
            }
        }
    }

    fn ask_page_under(&self, at: Point, cx: &App) -> Option<Asked> {
        let Hit::Island {
            tile,
            bar: false,
            whole: true,
        } = self.scene.hit(at)
        else {
            return None;
        };
        if self.scene.in_overview() {
            return None;
        }
        let content = self.scene.lanes.tile(tile)?.content().id;
        let body = self.face(content)?.body.as_ref()?;
        let surface = body.page(cx)?.read(cx);
        let page = surface.browser()?;
        Some(Asked {
            question: page.ask_about_swipe()?,
            page: Rc::downgrade(page),
            frame: Rc::downgrade(surface.frame()),
            at: Instant::now(),
            seen: None,
        })
    }
}
