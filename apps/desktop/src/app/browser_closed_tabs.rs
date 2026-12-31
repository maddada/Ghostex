//! Reopen Closed Tab and Duplicate Tab on a browser tab's right-click menu.

use ghostex_islands_core::ContentId;
use gpui::Window;

use crate::app::model::*;
use crate::cef;
use crate::*;

/// The oldest go first.
const MOST: usize = 50;

pub(crate) struct ClosedBrowserTab {
    /// As the Browser keeps its tabs (`browser_tabs_project_id`).
    project: Option<String>,
    pub(crate) tab: BrowserTab,
    /// The tab left of it in Classic's strip.
    behind: Option<BrowserTabId>,
    /// The tab left of it in its pane, in Flow.
    pub(crate) behind_in_pane: Option<ContentId>,
}

/// CDXC:Browser 2027-01-01 DECISION:
/// User: "please add reopen last tab as right click on browser tabs in flow aslo add duplicate tab if not there already". Classic's strip has both rows too.
///
/// CDXC:Browser 2027-01-01 WHY:
/// The list is this window's and only in memory: what someone closed is not written to disk. A project reopens only its own tabs, since its strip shows no other project's. The rows show no key: the usual one, Cmd+Shift+T, is New Terminal.
#[derive(Default)]
pub(crate) struct ClosedBrowserTabs(Vec<ClosedBrowserTab>);

impl ClosedBrowserTabs {
    fn index(&self, project: Option<&str>) -> Option<usize> {
        self.0
            .iter()
            .rposition(|closed| closed.project.as_deref() == project)
    }

    pub(crate) fn any(&self, project: Option<&str>) -> bool {
        self.index(project).is_some()
    }

    /// `drawn_order`: the project's tabs as its strip draws them, the closing one included.
    pub(crate) fn remember(
        &mut self,
        project: Option<&str>,
        tab: &BrowserTab,
        drawn_order: &[BrowserTabId],
    ) {
        if tab.has_no_page() {
            return;
        }
        let at = drawn_order.iter().position(|drawn| *drawn == tab.id);
        self.0.push(ClosedBrowserTab {
            project: project.map(str::to_string),
            tab: tab.clone(),
            behind: at.and_then(|at| Some(drawn_order[at.checked_sub(1)?])),
            behind_in_pane: None,
        });
        if self.0.len() > MOST {
            self.0.remove(0);
        }
    }

    /// Where the tab that just closed was in its pane.
    pub(crate) fn note_pane(&mut self, project: &str, tab: BrowserTabId, behind: ContentId) {
        if let Some(closed) = self.0.last_mut()
            && closed.project.as_deref() == Some(project)
            && closed.tab.id == tab
        {
            closed.behind_in_pane = Some(behind);
        }
    }

    pub(crate) fn take_last(&mut self, project: Option<&str>) -> Option<ClosedBrowserTab> {
        Some(self.0.remove(self.index(project)?))
    }
}

impl BrowserTab {
    /// Makes a new tab at the same address the tab that closed.
    pub(crate) fn come_back_as(&mut self, closed: &BrowserTab) {
        self.profile_id = closed.profile_id;
        self.remote_machine_id = closed.remote_machine_id.clone();
        self.title = closed.title.clone();
        self.runtime_page_title = closed.runtime_page_title.clone();
        self.runtime_favicon_url = closed.runtime_favicon_url.clone();
        self.runtime_favicon_image = closed.runtime_favicon_image.clone();
        self.runtime_favicon_fetch = closed.runtime_favicon_fetch.clone();
        self.muted = closed.muted;
        self.navigation_history = closed.navigation_history.clone();
        self.device_view = closed.device_view;
    }
}

impl GhostexGpuiApp {
    pub(crate) fn reopen_closed_browser_tab(
        &mut self,
        pane_id: BrowserPaneId,
        clicked: BrowserTabId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.titlebar_mode_available(TitlebarMode::Browser) {
            return;
        }
        let project = self.browser_tabs_project_id.clone();
        let Some(closed) = self.browser_closed_tabs.take_last(project.as_deref()) else {
            return;
        };
        let behind = closed
            .behind
            .filter(|behind| self.browser_tabs.has_tab(*behind))
            .unwrap_or(clicked);
        let made = self.add_browser_tab_behind(pane_id, &closed.tab, behind, cx);
        if let Some(tab) = made.and_then(|made| self.browser_tab_mut(made)) {
            tab.come_back_as(&closed.tab);
        }
        self.show_added_browser_tab(window, cx);
    }

    /// The same address in a tab right behind, with the sign-ins the page has.
    pub(crate) fn duplicate_browser_tab(
        &mut self,
        pane_id: BrowserPaneId,
        tab_id: BrowserTabId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.titlebar_mode_available(TitlebarMode::Browser) {
            return;
        }
        let tab = self.browser_tabs.tab(tab_id).cloned();
        let Some(tab) = tab.filter(|tab| !tab.has_no_page()) else {
            return;
        };
        let made = self.add_browser_tab_behind(pane_id, &tab, tab_id, cx);
        if let Some(made) = made {
            if let Some(copy) = self.browser_tab_mut(made) {
                copy.remote_machine_id = tab.remote_machine_id.clone();
            }
            self.inherit_claude_cloud_tab_profile(tab_id, &tab.url, made);
        }
        self.show_added_browser_tab(window, cx);
    }

    fn browser_tab_mut(&mut self, id: BrowserTabId) -> Option<&mut BrowserTab> {
        self.browser_tabs.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn add_browser_tab_behind(
        &mut self,
        pane_id: BrowserPaneId,
        like: &BrowserTab,
        behind: BrowserTabId,
        cx: &mut gpui::Context<Self>,
    ) -> Option<BrowserTabId> {
        self.browser_tabs.focus_pane(pane_id);
        let made = self.browser_tabs.open_loaded_popup_tab(
            like.url.clone(),
            like.profile_id,
            cef::BrowserPopupPlacement::Selected,
        )?;
        self.record_open_view_tab(TitlebarMode::Browser);
        self.reveal_new_browser_tab(made);
        let behind = ViewStripTabKey::Browser(behind);
        let row = self.browser_pages_drawn_row();
        if let Some(at) = row.iter().position(|entry| entry.key() == behind) {
            self.move_view_strip_tab(ViewStripTabKey::Browser(made), at + 1, cx);
        }
        Some(made)
    }

    fn show_added_browser_tab(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.change_active_mode_with_pane_state(TitlebarMode::Browser, cx);
        self.mark_project_editor_mode_awake(TitlebarMode::Browser, cx);
        let pane = ShellFocusTarget::BrowserPane(self.browser_tabs.focused_pane);
        self.focus_shell_target(pane, cx);
        self.sync_active_browser_tab_to_surface(window, cx);
        self.scroll_focused_browser_pane_active_tab();
        self.persist_shell_layout_state();
        cx.notify();
    }
}
