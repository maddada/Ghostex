//! A popped-out tab window whose project is not the one on screen (Q5816: it keeps showing its own
//! project). The project's browser pages are parked, still live (browser_parked_runtime.rs), so
//! the window keeps drawing them and they stay usable; a page that went to sleep waits hidden
//! until the project is shown again. (A popped-out side panel has an app of its own on its
//! project, instance.rs, so it needs none of this.)

use std::collections::HashSet;

use crate::GhostexGpuiApp;
use crate::app::model::*;

impl GhostexGpuiApp {
    /// The page `project`'s tab window shows while the project is not on screen: its selected
    /// tab while that page is alive, else its first live one.
    pub(crate) fn parked_tab_window_tab(&self, project: &str) -> Option<BrowserTabId> {
        let open = self.browser_tab_window_for(project)?;
        let live = |tab: BrowserTabId| self.parked_browser_surface(project, tab).is_some();
        open.selected.filter(|tab| live(*tab)).or_else(|| {
            self.popped_out_browser_tabs_for(project)
                .iter()
                .copied()
                .find(|tab| live(*tab))
        })
    }

    /// Parked pages of projects with a window open: the page each window shows is on screen,
    /// every other parked page stays hidden. Run by the visibility pass after the live pages
    /// (terminal_sync/cef_and_command_terminal_focus.rs).
    pub(crate) fn update_parked_window_page_visibility(&self, cx: &mut gpui::Context<Self>) {
        let mut shown: HashSet<(String, BrowserTabId)> = HashSet::new();
        for project in self.browser_tab_windows_of_other_projects() {
            if let Some(tab) = self.parked_tab_window_tab(&project) {
                shown.insert((project, tab));
            }
        }
        for (project, runtime) in &self.parked_browser_runtimes_by_project {
            let tabs = self.parked_browser_tabs_by_project.get(project);
            for (tab_id, surface) in &runtime.surfaces {
                let crashed = tabs
                    .and_then(|tabs| tabs.tab(*tab_id))
                    .is_some_and(|tab| tab.runtime_crash.is_some());
                // Broadcast mode keeps a covered page hidden (app/broadcast_cover.rs).
                let visible = !crashed
                    && shown.contains(&(project.clone(), *tab_id))
                    && !crate::app::broadcast_cover::browser_tab_covered_in(tabs, *tab_id);
                surface.update(cx, |surface, _| surface.set_visible(visible));
            }
        }
    }

    /// The parked page of `project`'s tab `tab_id`, while it is alive.
    pub(crate) fn parked_browser_surface(
        &self,
        project: &str,
        tab_id: BrowserTabId,
    ) -> Option<gpui::Entity<crate::app::element::cef_surface::CefSurface>> {
        self.parked_browser_runtimes_by_project
            .get(project)
            .and_then(|runtime| runtime.surfaces.get(&tab_id).cloned())
    }
}
