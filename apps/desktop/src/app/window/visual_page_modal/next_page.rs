//! The page that takes the shown one's place: it loads in the same window, under the page on screen,
//! and the two swap once it has something to show.
//!
//! CDXC:SessionChat 2027-01-02 DECISION:
//! Asked whether the old page should stay on screen until the next one is ready, after every row of Chat Resources and every press of Previous or Next left the screen without a page for about half a second to a second, the user said: "do it now fix this". Each page had a window of its own, and the old one closed before the new one had loaded.

use super::{GpuiVisualPageModalWindow, VisualPageModalCommand};
use ghostex_gx_chat_core::PageStep;
use gpui::{
    App, Context, Entity, InteractiveElement as _, ParentElement as _, Styled as _, Window, div,
};
use std::time::Instant;

pub(super) struct NextPage {
    page: Entity<GpuiVisualPageModalWindow>,
    /// The shown page's own place in the list, for when it stays after all.
    step: Option<PageStep>,
}

impl GpuiVisualPageModalWindow {
    /// `page` loads under this one, in place of another that did. The band counts it at once.
    pub(crate) fn load_under(&mut self, page: Entity<Self>, cx: &mut Context<Self>) {
        self.drop_next_page();
        let step = self.step;
        self.step = page.read(cx).step;
        let over = cx.weak_entity();
        page.update(cx, |page, _| page.under = Some(over));
        self.next = Some(NextPage { page, step });
        cx.notify();
    }

    /// The page that loads under this one, when its key is `key`, to be shown in its place.
    pub(crate) fn take_next_page(&mut self, key: u64, cx: &App) -> Option<Entity<Self>> {
        self.next
            .take_if(|next| next.page.read(cx).key == key)
            .map(|next| next.page)
    }

    pub(crate) fn next_page(&self) -> Option<&Entity<Self>> {
        self.next.as_ref().map(|next| &next.page)
    }

    /// This page stays: the one under it is not waited for any more.
    pub(crate) fn drop_next_page(&mut self) {
        if let Some(next) = self.next.take() {
            self.step = next.step;
        }
    }

    /// The page Previous and Next count from: the newest one asked for.
    pub(super) fn step_from(&self, cx: &App) -> Option<String> {
        match self.next_page() {
            Some(next) => next.read(cx).page_id.clone(),
            None => self.page_id.clone(),
        }
    }

    /// Drawn with its own layout, so its browser has its place and size, but not seen or pressed.
    pub(super) fn next_page_under(&self) -> Option<gpui::Div> {
        let page = self.next_page()?.clone();
        Some(
            div()
                .absolute()
                .inset_0()
                .child(div().size_full().opacity(0.0).child(page))
                .child(div().absolute().inset_0().occlude()),
        )
    }

    pub(super) fn is_under(&self) -> bool {
        self.under.is_some()
    }

    /// The browser just made goes under the shown page's.
    pub(super) fn stay_under(&self, cx: &mut Context<Self>) {
        let over = (self.under.as_ref())
            .and_then(|over| over.upgrade())
            .and_then(|over| over.read(cx).surface.clone());
        if let Some(over) = over {
            over.update(cx, |surface, _| surface.order_front());
        }
    }

    /// CDXC:SessionChat 2027-01-02 WHY:
    /// Two animation frames in the document still left four blank frames on Previous. Chromium had run the script while the browser view was still held out of sight. Wait for both placement and the same first paint that releases the view (cef/shell/page_first_paint.rs).
    pub(super) fn arrive_once_painted(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.is_under() || self.page_pending() {
            return;
        }
        let Some(surface) = &self.surface else {
            return;
        };
        let view = surface.read(cx);
        if let Some(browser) = view.browser()
            && (!browser.frames_shown()
                || (browser.is_windowless() && !view.has_drawn_windowless_frame()))
        {
            window.request_animation_frame();
            return;
        }
        // Place the new view above the old one before retiring the old one. A windowless
        // page instead takes over in GPUI's next draw.
        surface.update(cx, |surface, _| surface.order_front());
        self.arrive(cx);
    }

    /// Asks the app to show this page now, if it still waits under another.
    pub(super) fn arrive(&mut self, cx: &mut Context<Self>) {
        if self.under.take().is_some() {
            (self.host)(VisualPageModalCommand::Arrived, cx);
        }
    }

    /// This page is the window's now.
    pub(crate) fn take_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.under = None;
        self.shown_at = Instant::now();
        self.focus_handle.focus(window, cx);
        cx.notify();
    }
}
