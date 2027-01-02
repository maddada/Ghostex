//! Live pages: every page the agents made, on a page in the work area opened from the rail. Search
//! looks through the words on them and the user's answers; filters by project, answered, starred
//! and with a video; a click opens the page. Each connected computer answers for its own pages
//! (server/src/page_search/). The GPUI web build compiles these files too.
//!
//! CDXC:LivePages 2026-12-29 DECISION:
//! User, on a place for all Live pages: "yes put it as an icon in the rail but i really want to be able to searhc my typed answers and all the text in those and filter by projects in a dropdown and filter for answered or not and filter by starred or not etc". So the search is the first thing on the page and has the keyboard, the filters stand beside it, and the pages are pictures by day, or best match first while something is typed. The page keeps the sidebar like Usage and Storage; Escape or the button leave it again.
//! SEE-ALSO: packages/gx-core/src/quick_access/pages.rs (the same pages in the app's search).

mod model;
mod render;

pub(crate) use model::LivePagesPage;

use gpui::{AppContext as _, Context, Entity, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The Live pages place in the work area while its takeover is on, made on the first draw.
    pub(crate) fn live_pages_takeover_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<LivePagesPage> {
        if let Some(view) = self.live_pages_takeover.clone() {
            return view;
        }
        let app = cx.entity().downgrade();
        crate::app::page_pictures::ask_through(app.clone());
        let view = cx.new(|cx| LivePagesPage::new(app, window, cx));
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        // Its first look asks this app for the computers.
        let first_look = view.downgrade();
        cx.defer(move |cx| {
            let _ = first_look.update(cx, |page, cx| page.look(cx));
        });
        self.live_pages_takeover = Some(view.clone());
        view
    }

    #[cfg(not(ghostex_web))]
    pub(crate) fn show_live_pages_place(&mut self, cx: &mut Context<Self>) {
        self.show_takeover_page(crate::app::claude_web::TakeoverPage::LivePages, cx);
    }

    /// Escape on the page: leaves it the way its rail button does.
    #[cfg(not(ghostex_web))]
    pub(crate) fn leave_live_pages_place(&mut self, cx: &mut Context<Self>) {
        if self.takeover_page_on() == Some(crate::app::claude_web::TakeoverPage::LivePages) {
            self.turn_claude_off(cx);
        }
    }
}
