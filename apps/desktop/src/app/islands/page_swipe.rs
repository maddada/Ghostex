//! A swipe to the side over a page, or over a view that scrolls that way: theirs while they can use
//! it, the strip's from their edge on.

use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use ghostex_islands_core::{Hit, Phase, Point, Route, Sideways};
use gpui::{App, Window};
use gpui_base::horizontal_scroll_room;

use super::stage::IslandsStage;
use crate::cef::{CefBrowser, PageSwipe};

/// A page too busy to say by then does not hold the strip up any longer.
const PATIENCE: Duration = Duration::from_millis(100);

/// What the page under the fingers was asked.
pub(super) struct Asked {
    /// Not held: a page whose pane closes would go on, with its sound, until the next touch.
    page: Weak<CefBrowser>,
    question: PageSwipe,
    at: Instant,
    /// The page has the swipe's events so far.
    sees_it: bool,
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
        match asked.question.uses_it() {
            Some(true) => Sideways::Content,
            Some(false) => Sideways::Strip,
            None if asked.at.elapsed() < PATIENCE => Sideways::Asked,
            None => Sideways::Strip,
        }
    }

    /// A page the strip takes the swipe from is told that it is over.
    pub(super) fn swipe_went(&mut self, route: Route) {
        if let Some(asked) = &mut self.asked {
            let strips = route == Route::Taken;
            if strips
                && asked.sees_it
                && let Some(page) = asked.page.upgrade()
            {
                page.end_swipe();
            }
            asked.sees_it = !strips;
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
        let page = body.page(cx)?.read(cx).browser();
        Some(Asked {
            question: page.ask_about_swipe()?,
            page: Rc::downgrade(page),
            at: Instant::now(),
            sees_it: false,
        })
    }
}
