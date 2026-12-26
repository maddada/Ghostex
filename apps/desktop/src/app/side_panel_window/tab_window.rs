//! One browser tab of the side panel in a window of its own: Pop Out on the tab's right-click
//! menu. The tab leaves the panel's strip and its page moves live into a small window with the
//! tab's title, Keep on Top and Bring Back, as a chat's popout does. A second tab popped out from
//! the same project joins that window as a second tab (Q5814 "join as tabs").
//!
//! CDXC:SidePanel 2026-12-03 DECISION:
//! User (28 Nov): "Also i want ability to pop out just 1 tab of the side panel by right clicking the tab and selecting pop out. Should work similar to popping out a chat". Built for browser tabs, the side panel tabs that hold a live page; the views (Files, Changes, Code) pop out with the whole panel. Closing the window or Bring Back returns every tab in it to the pane it came from, selected there. Like a side panel window (Q5816), a project's tab window stays open, its pages live, while the main window shows another project. Which tabs are out is kept for the run only: a relaunch opens them in the panel again.
//!
//! SEE-ALSO: side_panel_window/mod.rs (the whole panel's window), side_panel_window/parked.rs (pages of a project not on screen), session_popup/mod.rs (a chat's own window).

use std::collections::{HashMap, HashSet};

use gpui::{AnyWindowHandle, Bounds, Context, Pixels, px, size};

use super::render::SidePanelWindowKind;
use super::saved;
use crate::GhostexGpuiApp;
use crate::app::core::*;
use crate::app::ghostex_capture::platform;
use crate::app::helpers::window_glass::*;
use crate::app::model::browser_tabs::runtime_policy::*;
use crate::app::model::browser_tabs::types::*;
use crate::app::model::browser_tree::*;
use crate::app::model::titlebar_mode::*;
use crate::app::screenshot_mode::*;
use crate::app::window::agent_update_password_modal::*;
use crate::prelude::*;

const DEFAULT_WIDTH: f32 = 760.0;
const MIN_WIDTH: f32 = 360.0;
const MIN_HEIGHT: f32 = 300.0;

/// The browser tabs out in their own window, by project, and each project's window.
#[derive(Default)]
pub(crate) struct TabWindows {
    out: HashMap<String, Vec<BrowserTabId>>,
    open: HashMap<String, TabWindow>,
    /// The projects whose window is being opened (the open is deferred a frame).
    opening: HashSet<String>,
}

pub(crate) struct TabWindow {
    window: AnyWindowHandle,
    native: Option<platform::NativeWindow>,
    native_parent: usize,
    main_native_parent: usize,
    pub(crate) pinned: bool,
    /// The tab whose page the window shows.
    pub(crate) selected: Option<BrowserTabId>,
}

impl GhostexGpuiApp {
    /// The tabs of the project on screen that are out in their own window, in the window's order.
    pub(crate) fn popped_out_browser_tabs(&self) -> &[BrowserTabId] {
        match self.side_panel_project_id() {
            Some(project) => self.popped_out_browser_tabs_for(project),
            None => &[],
        }
    }

    /// `project`'s tabs out in their own window.
    pub(crate) fn popped_out_browser_tabs_for(&self, project: &str) -> &[BrowserTabId] {
        self.side_panel_windows
            .tabs
            .out
            .get(project)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(crate) fn browser_tab_popped_out(&self, tab_id: BrowserTabId) -> bool {
        self.popped_out_browser_tabs().contains(&tab_id)
    }

    /// `project`'s tab window, while it is open.
    pub(crate) fn browser_tab_window_for(&self, project: &str) -> Option<&TabWindow> {
        self.side_panel_windows.tabs.open.get(project)
    }

    /// The page the tab window of the project on screen shows, for the visibility pass: it stays
    /// on screen whatever view the panel shows.
    pub(crate) fn browser_tab_window_visible_tab(&self) -> Option<BrowserTabId> {
        self.side_panel_project_id()
            .and_then(|project| self.browser_tab_window_for(project))
            .and_then(|open| open.selected)
    }

    /// The projects not on screen whose tab window is open.
    pub(crate) fn browser_tab_windows_of_other_projects(&self) -> Vec<String> {
        let current = self.side_panel_project_id();
        self.side_panel_windows
            .tabs
            .open
            .keys()
            .filter(|project| Some(project.as_str()) != current)
            .cloned()
            .collect()
    }

    /// Pop Out on a browser tab's right-click menu (always a tab of the project on screen).
    pub(crate) fn pop_out_browser_tab(&mut self, tab_id: BrowserTabId, cx: &mut Context<Self>) {
        let Some(project) = self.side_panel_project_id().map(str::to_string) else {
            return;
        };
        let Some(tab) = self.browser_tabs.tab(tab_id) else {
            return;
        };
        if tab.state != BrowserTabState::Loaded {
            self.dispatch_gpui_app_modal_toast(
                "info",
                "Nothing to pop out yet",
                "Open a page in this tab first, then pop it out.",
                cx,
            );
            return;
        }
        let url = tab.cef_url();
        let profile_id = tab.profile_id;
        if self.browser_tab_popped_out(tab_id) {
            self.select_browser_tab_window_tab(&project, tab_id, cx);
            self.focus_browser_tab_window(&project, cx);
            return;
        }
        // The pane it leaves shows its next tab, as when a tab is dragged away.
        if let Some(pane_id) = find_browser_leaf_id_for_tab(&self.browser_tabs.root, tab_id)
            && let Some(leaf) = self.browser_tabs.find_leaf(pane_id)
            && leaf.tab_group.active_tab_id() == Some(tab_id)
        {
            let popped = self.popped_out_browser_tabs();
            let ids = leaf
                .tab_group
                .tabs
                .iter()
                .map(|tab| tab.tab_id)
                .collect::<Vec<_>>();
            let at = ids.iter().position(|id| *id == tab_id).unwrap_or_default();
            let next = ids[at + 1..]
                .iter()
                .chain(ids[..at].iter().rev())
                .copied()
                .find(|id| !popped.contains(id));
            if let Some(next) = next {
                self.browser_tabs.select_tab_in_pane(pane_id, next);
            }
        }
        let _ = self.ensure_browser_surface_for_tab(tab_id, url, profile_id, cx);
        self.side_panel_windows
            .tabs
            .out
            .entry(project.clone())
            .or_default()
            .push(tab_id);
        if let Some(open) = self.side_panel_windows.tabs.open.get_mut(&project) {
            open.selected = Some(tab_id);
        }
        self.browser_tab_window_settle(cx);
        self.focus_browser_tab_window(&project, cx);
    }

    /// Bring Back on one tab of `project`'s window: it goes back to its pane, selected there.
    pub(crate) fn bring_back_browser_tab(
        &mut self,
        project: &str,
        tab_id: BrowserTabId,
        cx: &mut Context<Self>,
    ) {
        let Some(list) = self.side_panel_windows.tabs.out.get_mut(project) else {
            return;
        };
        let Some(at) = list.iter().position(|id| *id == tab_id) else {
            return;
        };
        list.remove(at);
        let remaining = list.get(at.min(list.len().saturating_sub(1))).copied();
        if list.is_empty() {
            self.side_panel_windows.tabs.out.remove(project);
        }
        if let Some(open) = self.side_panel_windows.tabs.open.get_mut(project)
            && open.selected == Some(tab_id)
        {
            open.selected = remaining;
        }
        self.show_browser_tab_in_panel(project, tab_id, cx);
        self.browser_tab_window_settle(cx);
    }

    /// The window's own Bring Back (and its close button): every tab in it goes back.
    pub(crate) fn bring_back_all_browser_tabs(&mut self, project: &str, cx: &mut Context<Self>) {
        let Some(list) = self.side_panel_windows.tabs.out.remove(project) else {
            return;
        };
        if let Some(first) = list.first().copied() {
            self.show_browser_tab_in_panel(project, first, cx);
        }
        self.browser_tab_window_settle(cx);
        if self.side_panel_project_id() == Some(project)
            && let Some(main) = self.main_window_handle
        {
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, _| window.activate_window());
            });
        }
    }

    /// A tab back from its window is selected in its pane, and (for the project on screen) the
    /// panel shows the Browser.
    fn show_browser_tab_in_panel(
        &mut self,
        project: &str,
        tab_id: BrowserTabId,
        cx: &mut Context<Self>,
    ) {
        if self.side_panel_project_id() != Some(project) {
            if let Some(model) = self.parked_browser_tabs_by_project.get_mut(project)
                && let Some(pane_id) = find_browser_leaf_id_for_tab(&model.root, tab_id)
            {
                model.select_tab_in_pane(pane_id, tab_id);
            }
            return;
        }
        if let Some(pane_id) = find_browser_leaf_id_for_tab(&self.browser_tabs.root, tab_id) {
            self.browser_tabs.select_tab_in_pane(pane_id, tab_id);
        }
        if self.active_mode != TitlebarMode::Browser {
            self.activate_mode(TitlebarMode::Browser, cx);
        }
        self.mark_project_editor_mode_awake(TitlebarMode::Browser, cx);
    }

    /// A tab chip in `project`'s window: its page is the one shown.
    pub(crate) fn select_browser_tab_window_tab(
        &mut self,
        project: &str,
        tab_id: BrowserTabId,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.side_panel_windows.tabs.open.get_mut(project) else {
            return;
        };
        if open.selected == Some(tab_id) {
            return;
        }
        open.selected = Some(tab_id);
        if self.side_panel_project_id() == Some(project)
            && !self.browser_surfaces.contains_key(&tab_id)
            && let Some(tab) = self.browser_tabs.tab(tab_id)
        {
            let (url, profile_id) = (tab.cef_url(), tab.profile_id);
            let _ = self.ensure_browser_surface_for_tab(tab_id, url, profile_id, cx);
        }
        self.update_active_mode_cef_child_visibility(cx);
        cx.notify();
    }

    /// The sleeping page of a tab in the window of the project on screen loads again.
    pub(crate) fn wake_browser_tab_window_tab(
        &mut self,
        tab_id: BrowserTabId,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.browser_tabs.tab(tab_id) else {
            return;
        };
        let (url, profile_id) = (tab.cef_url(), tab.profile_id);
        let _ = self.ensure_browser_surface_for_tab(tab_id, url, profile_id, cx);
        self.update_active_mode_cef_child_visibility(cx);
        cx.notify();
    }

    fn focus_browser_tab_window(&mut self, project: &str, cx: &mut Context<Self>) {
        let Some(handle) = self
            .side_panel_windows
            .tabs
            .open
            .get(project)
            .map(|open| open.window)
        else {
            return;
        };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        });
    }

    fn browser_tab_window_settle(&mut self, cx: &mut Context<Self>) {
        self.sync_browser_tab_window(cx);
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// Opens the tab window of the project on screen when it has tabs out, and closes any window
    /// left with none: called from the main window's render and after every change. A tab closed
    /// elsewhere (an agent, the CLI) leaves its window.
    pub(crate) fn sync_browser_tab_window(&mut self, cx: &mut Context<Self>) {
        let current = self.side_panel_project_id().map(str::to_string);
        let projects = self
            .side_panel_windows
            .tabs
            .out
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for project in projects {
            let model = if current.as_deref() == Some(project.as_str()) {
                Some(&self.browser_tabs)
            } else {
                self.parked_browser_tabs_by_project.get(&project)
            };
            let Some(list) = self.side_panel_windows.tabs.out.get_mut(&project) else {
                continue;
            };
            match model {
                Some(model) => list.retain(|id| model.tab(*id).is_some()),
                None => list.clear(),
            }
            if list.is_empty() {
                self.side_panel_windows.tabs.out.remove(&project);
            }
        }
        let stale = self
            .side_panel_windows
            .tabs
            .open
            .keys()
            .filter(|project| !self.side_panel_windows.tabs.out.contains_key(*project))
            .cloned()
            .collect::<Vec<_>>();
        for project in stale {
            self.close_browser_tab_window(&project, cx);
        }
        for (project, open) in self.side_panel_windows.tabs.open.iter_mut() {
            let tabs = self
                .side_panel_windows
                .tabs
                .out
                .get(project)
                .cloned()
                .unwrap_or_default();
            if open
                .selected
                .is_none_or(|selected| !tabs.contains(&selected))
            {
                open.selected = tabs.last().copied();
            }
        }
        let Some(project) = current else {
            return;
        };
        if !self.side_panel_windows.tabs.out.contains_key(&project)
            || self.side_panel_windows.tabs.open.contains_key(&project)
            || self.side_panel_windows.tabs.opening.contains(&project)
            || self.main_window_handle.is_none()
        {
            return;
        }
        let selected = self.popped_out_browser_tabs().last().copied();
        self.open_browser_tab_window(project, selected, cx);
    }

    fn close_browser_tab_window(&mut self, project: &str, cx: &mut Context<Self>) {
        let Some(open) = self.side_panel_windows.tabs.open.remove(project) else {
            return;
        };
        crate::cef::move_native_views_between_windows(
            open.native_parent as *mut std::ffi::c_void,
            open.main_native_parent as *mut std::ffi::c_void,
        );
        crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        let handle = open.window;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
    }

    /// The window's close button: its pages go back to the main window at once, then every tab in
    /// it returns to the panel.
    pub(super) fn browser_tab_window_should_close(
        &mut self,
        closed: gpui::WindowId,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self
            .side_panel_windows
            .tabs
            .open
            .iter()
            .find(|(_, open)| open.window.window_id() == closed)
            .map(|(project, _)| project.clone())
        else {
            return;
        };
        if let Some(open) = self.side_panel_windows.tabs.open.remove(&project) {
            crate::cef::move_native_views_between_windows(
                open.native_parent as *mut std::ffi::c_void,
                open.main_native_parent as *mut std::ffi::c_void,
            );
            crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        }
        let app = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.bring_back_all_browser_tabs(&project, cx));
        });
    }

    pub(crate) fn toggle_browser_tab_window_pin(&mut self, project: &str, cx: &mut Context<Self>) {
        if !crate::app::session_popup::pin_supported() {
            return;
        }
        let Some(open) = self.side_panel_windows.tabs.open.get_mut(project) else {
            return;
        };
        open.pinned = !open.pinned;
        if let Some(native) = open.native {
            platform::set_window_stays_on_top(native, open.pinned);
        }
        let pinned = open.pinned;
        saved::update_tab_window(project, |saved| saved.pinned = pinned);
        cx.notify();
    }

    pub(crate) fn browser_tab_window_note_bounds(
        &mut self,
        project: &str,
        bounds: Bounds<Pixels>,
        display: Option<gpui::DisplayId>,
    ) {
        if !self.side_panel_windows.tabs.open.contains_key(project) {
            return;
        }
        saved::update_tab_window(project, |saved| {
            saved.frame = Some(saved::SavedFrame {
                bounds,
                display: display.map(u64::from),
            })
        });
    }

    /// A first tab window opens over the middle of the main window.
    fn browser_tab_window_default_bounds(&self) -> Bounds<Pixels> {
        let main = self.main_window_bounds;
        let width = DEFAULT_WIDTH
            .min(f32::from(main.size.width) - 48.0)
            .max(MIN_WIDTH);
        let height = (f32::from(main.size.height) * 0.75).max(MIN_HEIGHT);
        let step = px(28.0 * self.side_panel_windows.tabs.open.len() as f32);
        Bounds::new(
            gpui::point(
                main.origin.x + (main.size.width - px(width)) / 2.0 + step,
                main.origin.y + (main.size.height - px(height)) / 2.0 + step,
            ),
            size(px(width), px(height)),
        )
    }

    fn open_browser_tab_window(
        &mut self,
        project: String,
        selected: Option<BrowserTabId>,
        cx: &mut Context<Self>,
    ) {
        let saved = saved::tab_window(&project);
        let pinned = crate::app::session_popup::pin_supported() && saved.pinned;
        let (bounds, display_id) = saved
            .frame
            .and_then(|frame| match frame.display.map(gpui::DisplayId::new) {
                Some(id) => cx.find_display(id).map(|_| (frame.bounds, Some(id))),
                None => Some((frame.bounds, self.main_window_display_id)),
            })
            .unwrap_or_else(|| {
                (
                    self.browser_tab_window_default_bounds(),
                    self.main_window_display_id,
                )
            });
        let project_name = crate::app::screenshot_mode::masked_string(self.project_name.clone());
        let title = format!("{project_name}: page");
        self.side_panel_windows.tabs.opening.insert(project.clone());
        let app = cx.entity();
        let wanted = project.clone();
        self.open_popped_out_window(
            SidePanelWindowKind::Tabs,
            project.clone(),
            title,
            bounds,
            display_id,
            (MIN_WIDTH, MIN_HEIGHT),
            move |app| {
                app.side_panel_windows.tabs.opening.contains(&wanted)
                    && app.side_panel_windows.tabs.out.contains_key(&wanted)
                    && !app.side_panel_windows.tabs.open.contains_key(&wanted)
            },
            move |opened, cx| {
                app.update(cx, |app, cx| {
                    app.side_panel_windows.tabs.opening.remove(&project);
                    let Some(opened) = opened else {
                        return;
                    };
                    if pinned && let Some(native) = opened.native {
                        platform::set_window_stays_on_top(native, true);
                    }
                    let tabs = app.popped_out_browser_tabs_for(&project);
                    let selected = selected
                        .filter(|id| tabs.contains(id))
                        .or_else(|| tabs.last().copied());
                    app.side_panel_windows.tabs.open.insert(
                        project,
                        TabWindow {
                            window: opened.handle,
                            native: opened.native,
                            native_parent: opened.native.unwrap_or_default(),
                            main_native_parent: opened.main_native_parent,
                            pinned,
                            selected,
                        },
                    );
                    app.update_active_mode_cef_child_visibility(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Forgets every tab window and returns them for the caller to close (a workspace window
    /// closing).
    pub(super) fn take_browser_tab_windows(&mut self) -> Vec<AnyWindowHandle> {
        self.side_panel_windows
            .tabs
            .open
            .drain()
            .map(|(_, open)| {
                crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
                open.window
            })
            .collect()
    }
}
