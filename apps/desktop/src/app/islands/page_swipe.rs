//! A swipe to the side over a page: the page's while it can use it, the strip's from its edge on.

use std::rc::Rc;
use std::time::{Duration, Instant};

use ghostex_islands_core::{Hit, Phase, Point, Route, Sideways};
use gpui::App;

use super::body::Body;
use super::stage::IslandsStage;
use crate::cef::{CefBrowser, PageSwipe};

/// A page too busy to say by then does not hold the strip up any longer.
const PATIENCE: Duration = Duration::from_millis(100);

/// What the page under the fingers was asked.
pub(super) struct Asked {
    page: Rc<CefBrowser>,
    question: PageSwipe,
    at: Instant,
    /// The page has the swipe's events so far.
    sees_it: bool,
}

impl IslandsStage {
    /// Whose this swipe is, should it go to the side. The page is asked as the fingers come down.
    pub(super) fn whose_swipe(&mut self, at: Point, phase: Phase, cx: &App) -> Sideways {
        if phase == Phase::Began {
            self.asked = self.ask_page_under(at, cx);
        }
        let Some(asked) = &self.asked else {
            return Sideways::Strip;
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
            if strips && asked.sees_it {
                asked.page.end_swipe();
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
        let Some(Body::Page(pane)) = &self.face(content)?.body else {
            return None;
        };
        let page = pane.read(cx).page()?.read(cx).browser().clone();
        Some(Asked {
            question: page.ask_about_swipe()?,
            page,
            at: Instant::now(),
            sees_it: false,
        })
    }
}
