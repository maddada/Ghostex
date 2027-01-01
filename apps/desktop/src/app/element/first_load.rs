//! The first load of a windowless page. Until it is over, a picture from before shows more of the page
//! than the page does (app/islands/picture_live.rs).
//!
//! CDXC:Islands 2026-12-31 WHY:
//! A page paints its empty ground before its site answers, what it loaded a moment after the load is over, and its empty ground once more when it loaded while it was hidden. The overview took each of these for the page and turned it white for a moment, or for good when the page then left the screen. So the load is over only when the page was on screen, drawn and loaded, at two looks in a row. One that goes on and on counts as loaded after as long as a view stays behind its skeleton.

use std::time::{Duration, Instant};

use gpui::{Context, Subscription, Task};

use super::CefSurface;
use crate::app::element::page_frame::retry_while_app_borrowed;
use crate::app::model::runtime_state::PROJECT_WORKAREA_PAGE_SKELETON_MAX;

const LOOK: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct FirstLoad {
    /// Nothing once it is over.
    since: Option<Instant>,
    /// It is looked at since then. A hidden page paints nothing, so that waits until it is shown.
    watch: Option<(Instant, Task<()>)>,
    _shown: Option<Subscription>,
}

impl CefSurface {
    /// Whoever pictures the page calls this as it gets one that may be new.
    pub(crate) fn note_first_load(&mut self, cx: &mut Context<Self>) {
        // On the Mac nothing asks for it.
        let windowless = self.browser.as_ref().is_some_and(|it| it.is_windowless());
        let new = windowless && !self.has_drawn_windowless_frame();
        if cfg!(target_os = "macos") || !new || self.first_load.since.is_some() {
            return;
        }
        self.first_load.since = Some(Instant::now());
        // It says so when it is shown, and with every frame.
        let shown = cx.observe_self(|this, cx| this.watch_first_load(cx));
        self.first_load._shown = Some(shown);
        self.watch_first_load(cx);
    }

    /// The page loads for the first time, since then.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn loads_since(&self) -> Option<Instant> {
        let load = &self.first_load;
        // Should the word that it is over be lost, it ends all the same.
        let most = PROJECT_WORKAREA_PAGE_SKELETON_MAX + 4 * LOOK;
        let watch = load.watch.as_ref();
        if watch.is_some_and(|(start, _)| start.elapsed() > most) {
            return None;
        }
        load.since
    }

    fn has_loaded(&self) -> bool {
        let loading = self.browser.as_ref().is_none_or(|it| it.is_loading());
        self.has_drawn_windowless_frame() && !loading
    }

    fn watch_first_load(&mut self, cx: &mut Context<Self>) {
        let load = &self.first_load;
        if load.since.is_none() || load.watch.is_some() || !self.visible {
            return;
        }
        let watch = cx.spawn(async move |this, cx| {
            let start = Instant::now();
            let mut loaded = false;
            let over = loop {
                cx.background_executor().timer(LOOK).await;
                let before = loaded;
                let seen = this.read_with(cx, |this, _| (this.visible, this.has_loaded()));
                let (visible, now) = seen.unwrap_or((true, false));
                loaded = now;
                if !visible {
                    break false;
                }
                if before && loaded || start.elapsed() >= PROJECT_WORKAREA_PAGE_SKELETON_MAX {
                    break true;
                }
            };
            let executor = cx.background_executor().clone();
            let end = || this.update(cx, |this, cx| this.end_watch(over, cx)).is_ok();
            retry_while_app_borrowed(executor, end).await;
        });
        self.first_load.watch = Some((Instant::now(), watch));
    }

    fn end_watch(&mut self, over: bool, cx: &mut Context<Self>) {
        if over {
            self.first_load = FirstLoad::default();
            cx.notify();
        } else {
            self.first_load.watch = None;
            self.watch_first_load(cx);
        }
    }
}
