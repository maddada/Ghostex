//! A popped-out window whose project is not the one on screen (Q5816: it keeps showing its own
//! project). The project's browser pages are parked, still live (browser_parked_runtime.rs), so
//! the window keeps drawing them and they stay usable. Its other views follow the main window's
//! project, so their tabs are hidden, and so is a page that went to sleep, until the project is
//! shown again.

use std::collections::HashSet;

use crate::GhostexGpuiApp;
use crate::app::model::*;

impl GhostexGpuiApp {
    /// The pages a project's side panel window lists while the project is not on screen: its
    /// loaded tabs with a live page, in strip order, without the ones out in its tab window.
    pub(crate) fn parked_side_panel_tabs(&self, project: &str) -> Vec<BrowserTabId> {
        let Some(model) = self.parked_browser_tabs_by_project.get(project) else {
            return Vec::new();
        };
        let popped = self.popped_out_browser_tabs_for(project);
        let mut tabs = Vec::new();
        for pane_id in model.rendered_leaf_order() {
            let Some(leaf) = model.find_leaf(pane_id) else {
                continue;
            };
            for pane_tab in &leaf.tab_group.tabs {
                if popped.contains(&pane_tab.tab_id) {
                    continue;
                }
                if model
                    .tab(pane_tab.tab_id)
                    .is_some_and(|tab| tab.state == BrowserTabState::Loaded)
                    && self
                        .parked_browser_surface(project, pane_tab.tab_id)
                        .is_some()
                {
                    tabs.push(pane_tab.tab_id);
                }
            }
        }
        tabs
    }

    /// The page that window shows: the project's selected tab, or its first page.
    pub(crate) fn parked_side_panel_selected_tab(&self, project: &str) -> Option<BrowserTabId> {
        let tabs = self.parked_side_panel_tabs(project);
        let model = self.parked_browser_tabs_by_project.get(project)?;
        Some(model.active_tab)
            .filter(|tab| tabs.contains(tab))
            .or_else(|| tabs.first().copied())
    }

    /// A tab chip in that window: the project's own tab model selects it, so the panel shows it
    /// too when the project comes back.
    pub(crate) fn select_parked_side_panel_tab(
        &mut self,
        project: &str,
        tab_id: BrowserTabId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(model) = self.parked_browser_tabs_by_project.get_mut(project) else {
            return;
        };
        let Some(pane_id) = find_browser_leaf_id_for_tab(&model.root, tab_id) else {
            return;
        };
        if model.select_tab_in_pane(pane_id, tab_id) {
            self.update_active_mode_cef_child_visibility(cx);
            self.persist_shell_layout_state();
            cx.notify();
        }
    }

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
        for project in self.side_panel_windows_of_other_projects() {
            if let Some(tab) = self.parked_side_panel_selected_tab(&project) {
                shown.insert((project, tab));
            }
        }
        for project in self.browser_tab_windows_of_other_projects() {
            if let Some(tab) = self.parked_tab_window_tab(&project) {
                shown.insert((project, tab));
            }
        }
        for (project, runtime) in &self.parked_browser_runtimes_by_project {
            for (tab_id, surface) in &runtime.surfaces {
                let visible = shown.contains(&(project.clone(), *tab_id));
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
