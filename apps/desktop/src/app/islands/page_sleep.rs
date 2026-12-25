//! Browser Auto Sleep for the strip's pages (`web_page_sleep` has the rule and asks every page the
//! same): one that is out of view for that long gives its memory back, and loads again when it is
//! back in view. In the overview its card shows its icon and address meanwhile.

use std::time::Duration;

use ghostex_islands_core::ContentId;
use gpui::{App, Context};

use crate::GhostexGpuiApp;
use crate::app::broadcast_cover::browser_tab_cover;
use crate::app::web_page_sleep::web_page_is_due;

impl GhostexGpuiApp {
    /// Returns whether any went to sleep.
    pub(crate) fn sleep_hidden_island_pages(
        &mut self,
        limit: Duration,
        cx: &mut Context<Self>,
    ) -> bool {
        let due = self.island_pages_due(limit, cx);
        for id in &due {
            // One an agent opened that is in no island stays a tab of its project's Browser.
            self.islands.unseen.remove(id);
            self.sleep_island_page(*id, cx);
        }
        !due.is_empty()
    }

    /// The same for the pages of the views in panes, by the Auto Sleep time each view has in Classic.
    pub(crate) fn sleep_hidden_island_views(
        &mut self,
        view_limit: Option<Duration>,
        code_limit: Option<Duration>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sleep_view_pages(
            |slot, page, cx| {
                let limit = match slot.is_code_editor() {
                    true => code_limit,
                    false => view_limit,
                };
                limit.is_some_and(|limit| web_page_is_due(page, limit, cx))
            },
            cx,
        )
    }

    /// Those that run and are not on screen.
    fn island_pages_out_of_view(&self, cx: &App) -> Vec<ContentId> {
        let pages = self.islands.pages.keys().copied();
        let hidden = pages.filter(|id| {
            let surface = self.island_page_surface(*id);
            // A page with something in its place may be on screen.
            surface.is_some_and(|surface| !surface.read(cx).is_visible())
                && self.island_page_stand_in(*id).is_none()
        });
        hidden.collect()
    }

    /// Sleep Inactive in the sidebar's sweep, which also takes the pages nobody sees.
    pub(crate) fn sleep_island_pages_out_of_view(&mut self, cx: &mut Context<Self>) {
        for id in self.island_pages_out_of_view(cx) {
            self.islands.unseen.remove(&id);
            self.sleep_island_page(id, cx);
        }
        // One with something typed in it stays.
        self.sleep_view_pages(|_, page, cx| web_page_is_due(page, Duration::ZERO, cx), cx);
    }

    fn island_pages_due(&self, limit: Duration, cx: &App) -> Vec<ContentId> {
        let pages = self.islands.pages.keys().copied();
        let due = pages.filter(|id| {
            let Some(surface) = self.island_page_surface(*id) else {
                return false;
            };
            let tab = self.islands.contents.page(*id);
            let tab = tab.and_then(|page| self.island_page_tab(page));
            // A page with something in its place may be on screen.
            !tab.is_some_and(|tab| {
                browser_tab_cover(tab).is_some()
                    || tab.runtime_crash.is_some()
                    || self.keeps_claude_cloud_page_awake(&tab.url)
            }) && web_page_is_due(surface, limit, cx)
        });
        due.collect()
    }
}
