//! One browser tab of the side panel in a window of its own: Pop Out on the tab's right-click
//! menu. The tab leaves the panel's strip and its page moves live into a small window with the
//! tab's title, Keep on Top and Bring Back, as a chat's popout does. A second tab popped out from
//! the same project joins that window as a second tab (Q5814 A).
//!
//! CDXC:SidePanel 2026-12-03 DECISION:
//! User (28 Nov): "Also i want ability to pop out just 1 tab of the side panel by right clicking the tab and selecting pop out. Should work similar to popping out a chat". Built for browser tabs, the side panel tabs that hold a live page; the views (Files, Changes, Code) pop out with the whole panel. Closing the window or Bring Back returns every tab in it to the pane it came from, selected there. A project switch closes the window and it opens again when the project comes back. Which tabs are out is kept for the run only: a relaunch opens them in the panel again.
//!
//! SEE-ALSO: side_panel_window/mod.rs (the whole panel's window), session_popup/mod.rs (a chat's own window).

use std::collections::HashMap;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Pixels, Styled as _, TitlebarOptions,
    Window, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;

use super::render::{SidePanelWindowKind, SidePanelWindowRoot};
use super::saved;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;
use crate::app::model::*;

const DEFAULT_WIDTH: f32 = 760.0;
const MIN_WIDTH: f32 = 360.0;
const MIN_HEIGHT: f32 = 300.0;

/// The browser tabs out in their own window, by project, and the window of the project on screen.
#[derive(Default)]
pub(crate) struct TabWindows {
    out: HashMap<String, Vec<BrowserTabId>>,
    open: Option<TabWindow>,
    /// The project whose window is being opened (the open is deferred a frame).
    opening: Option<String>,
}

pub(crate) struct TabWindow {
    project_id: String,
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
        self.side_panel_project_id()
            .and_then(|project| self.side_panel_windows.tabs.out.get(project))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(crate) fn browser_tab_popped_out(&self, tab_id: BrowserTabId) -> bool {
        self.popped_out_browser_tabs().contains(&tab_id)
    }

    /// The tab window, while it is open.
    pub(crate) fn browser_tab_window(&self) -> Option<&TabWindow> {
        self.side_panel_windows.tabs.open.as_ref()
    }

    /// The page the tab window shows, for the visibility pass: it stays on screen whatever view
    /// the panel shows.
    pub(crate) fn browser_tab_window_visible_tab(&self) -> Option<BrowserTabId> {
        let open = self.side_panel_windows.tabs.open.as_ref()?;
        (Some(open.project_id.as_str()) == self.side_panel_project_id())
            .then_some(open.selected)
            .flatten()
    }

    /// Pop Out on a browser tab's right-click menu.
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
            self.select_browser_tab_window_tab(tab_id, cx);
            self.focus_browser_tab_window(cx);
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
            .entry(project)
            .or_default()
            .push(tab_id);
        if let Some(open) = self.side_panel_windows.tabs.open.as_mut() {
            open.selected = Some(tab_id);
        }
        self.browser_tab_window_settle(cx);
        self.focus_browser_tab_window(cx);
    }

    /// Bring Back on one tab of the window: it goes back to its pane, selected there.
    pub(crate) fn bring_back_browser_tab(&mut self, tab_id: BrowserTabId, cx: &mut Context<Self>) {
        let Some(project) = self.side_panel_project_id().map(str::to_string) else {
            return;
        };
        let Some(list) = self.side_panel_windows.tabs.out.get_mut(&project) else {
            return;
        };
        let Some(at) = list.iter().position(|id| *id == tab_id) else {
            return;
        };
        list.remove(at);
        let remaining = list.get(at.min(list.len().saturating_sub(1))).copied();
        if list.is_empty() {
            self.side_panel_windows.tabs.out.remove(&project);
        }
        if let Some(open) = self.side_panel_windows.tabs.open.as_mut()
            && open.selected == Some(tab_id)
        {
            open.selected = remaining;
        }
        self.show_browser_tab_in_panel(tab_id, cx);
        self.browser_tab_window_settle(cx);
    }

    /// The window's own Bring Back (and its close button): every tab in it goes back.
    pub(crate) fn bring_back_all_browser_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.side_panel_project_id().map(str::to_string) else {
            return;
        };
        let Some(list) = self.side_panel_windows.tabs.out.remove(&project) else {
            return;
        };
        if let Some(first) = list.first().copied() {
            self.show_browser_tab_in_panel(first, cx);
        }
        self.browser_tab_window_settle(cx);
        if let Some(main) = self.main_window_handle {
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, _| window.activate_window());
            });
        }
    }

    /// A tab back from its window is selected in its pane and the panel shows the Browser.
    fn show_browser_tab_in_panel(&mut self, tab_id: BrowserTabId, cx: &mut Context<Self>) {
        if let Some(pane_id) = find_browser_leaf_id_for_tab(&self.browser_tabs.root, tab_id) {
            self.browser_tabs.select_tab_in_pane(pane_id, tab_id);
        }
        if self.active_mode != TitlebarMode::Browser {
            self.activate_mode(TitlebarMode::Browser, cx);
        }
        self.mark_project_editor_mode_awake(TitlebarMode::Browser, cx);
    }

    /// A tab chip in the window: its page is the one shown.
    pub(crate) fn select_browser_tab_window_tab(
        &mut self,
        tab_id: BrowserTabId,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.side_panel_windows.tabs.open.as_mut() else {
            return;
        };
        if open.selected == Some(tab_id) {
            return;
        }
        open.selected = Some(tab_id);
        if !self.browser_surfaces.contains_key(&tab_id)
            && let Some(tab) = self.browser_tabs.tab(tab_id)
        {
            let (url, profile_id) = (tab.cef_url(), tab.profile_id);
            let _ = self.ensure_browser_surface_for_tab(tab_id, url, profile_id, cx);
        }
        self.update_active_mode_cef_child_visibility(cx);
        cx.notify();
    }

    /// The sleeping page of a tab in the window loads again (its body's Load button).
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

    fn focus_browser_tab_window(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self
            .side_panel_windows
            .tabs
            .open
            .as_ref()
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

    /// Opens, keeps or closes the tab window so it matches the project on screen and its tabs:
    /// called from the main window's render and after every change. A tab closed elsewhere (an
    /// agent, the CLI) leaves the window; the last one gone closes it.
    pub(crate) fn sync_browser_tab_window(&mut self, cx: &mut Context<Self>) {
        let project = self.side_panel_project_id().map(str::to_string);
        if let Some(project) = project.as_ref()
            && let Some(list) = self.side_panel_windows.tabs.out.get_mut(project)
        {
            let tabs = &self.browser_tabs;
            list.retain(|id| tabs.tab(*id).is_some());
            if list.is_empty() {
                self.side_panel_windows.tabs.out.remove(project);
            }
        }
        let desired =
            project.filter(|project| self.side_panel_windows.tabs.out.contains_key(project));
        if self
            .side_panel_windows
            .tabs
            .open
            .as_ref()
            .is_some_and(|open| Some(&open.project_id) != desired.as_ref())
        {
            self.close_browser_tab_window(cx);
        }
        let Some(project) = desired else {
            return;
        };
        let tabs = self.popped_out_browser_tabs().to_vec();
        if let Some(open) = self.side_panel_windows.tabs.open.as_mut() {
            if open
                .selected
                .is_none_or(|selected| !tabs.contains(&selected))
            {
                open.selected = tabs.last().copied();
            }
            return;
        }
        if self.side_panel_windows.tabs.opening.as_ref() == Some(&project)
            || self.main_window_handle.is_none()
        {
            return;
        }
        self.open_browser_tab_window(project, tabs.last().copied(), cx);
    }

    fn close_browser_tab_window(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.side_panel_windows.tabs.open.take() else {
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
    fn browser_tab_window_should_close(&mut self, closed: gpui::WindowId, cx: &mut Context<Self>) {
        let current = self
            .side_panel_windows
            .tabs
            .open
            .as_ref()
            .is_some_and(|open| open.window.window_id() == closed);
        if !current {
            return;
        }
        if let Some(open) = self.side_panel_windows.tabs.open.take() {
            crate::cef::move_native_views_between_windows(
                open.native_parent as *mut std::ffi::c_void,
                open.main_native_parent as *mut std::ffi::c_void,
            );
            crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        }
        let app = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.bring_back_all_browser_tabs(cx));
        });
    }

    pub(crate) fn toggle_browser_tab_window_pin(&mut self, cx: &mut Context<Self>) {
        if !crate::app::session_popup::pin_supported() {
            return;
        }
        let Some(open) = self.side_panel_windows.tabs.open.as_mut() else {
            return;
        };
        open.pinned = !open.pinned;
        if let Some(native) = open.native {
            platform::set_window_stays_on_top(native, open.pinned);
        }
        let pinned = open.pinned;
        saved::update_tab_window(&open.project_id, |saved| saved.pinned = pinned);
        cx.notify();
    }

    pub(crate) fn browser_tab_window_note_bounds(
        &mut self,
        bounds: Bounds<Pixels>,
        display: Option<gpui::DisplayId>,
    ) {
        let Some(open) = self.side_panel_windows.tabs.open.as_ref() else {
            return;
        };
        saved::update_tab_window(&open.project_id, |saved| {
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
        Bounds::new(
            gpui::point(
                main.origin.x + (main.size.width - px(width)) / 2.0,
                main.origin.y + (main.size.height - px(height)) / 2.0,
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
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            titlebar: Some(TitlebarOptions {
                title: Some(format!("{}: page", self.project_name).into()),
                appears_transparent: true,
                traffic_light_position: cfg!(target_os = "macos")
                    .then(|| gpui::point(px(11.0), px(11.5))),
            }),
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            #[cfg(target_os = "macos")]
            app_owns_titlebar_drag: true,
            window_background: crate::app::helpers::live_glass_window_creation_background(),
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            app_id: crate::gpui_platform_window_app_id(),
            icon: crate::gpui_platform_window_icon(),
            focus: crate::app::window_activation::may_take_keyboard(cx),
            show: true,
            ..Default::default()
        };
        self.side_panel_windows.tabs.opening = Some(project.clone());
        let app = cx.entity();
        let main = self.main_window_handle;
        // Deferred: the menu row runs inside a window update, where opening a window is refused.
        cx.defer(move |cx| {
            let still_wanted = {
                let app = app.read(cx);
                app.side_panel_windows.tabs.opening.as_ref() == Some(&project)
                    && app.side_panel_project_id() == Some(project.as_str())
                    && app.side_panel_windows.tabs.out.contains_key(&project)
                    && app.side_panel_windows.tabs.open.is_none()
            };
            if !still_wanted {
                app.update(cx, |app, _| {
                    if app.side_panel_windows.tabs.opening.as_ref() == Some(&project) {
                        app.side_panel_windows.tabs.opening = None;
                    }
                });
                return;
            }
            let main_native_parent = main
                .and_then(|main| {
                    main.update(cx, |_, window, _| {
                        crate::app::helpers::cef_parent_native_view(window)
                            .ok()
                            .map(|view| view as usize)
                    })
                    .ok()
                    .flatten()
                })
                .unwrap_or_default();
            let observed = app.clone();
            let on_close = app.downgrade();
            let opened = cx.open_window(options, move |window: &mut Window, cx| {
                let root = cx.new(|cx| {
                    SidePanelWindowRoot::new(observed, SidePanelWindowKind::Tabs, window, cx)
                });
                let window_id = window.window_handle().window_id();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = on_close.update(cx, |app, cx| {
                        app.browser_tab_window_should_close(window_id, cx)
                    });
                    true
                });
                cx.new(|cx| Root::new(root, window, cx).bg(gpui::transparent_black()))
            });
            let Ok(handle) = opened else {
                app.update(cx, |app, _| app.side_panel_windows.tabs.opening = None);
                return;
            };
            let handle: AnyWindowHandle = handle.into();
            crate::app::helpers::set_own_glass_window(handle.window_id(), true);
            let native = handle
                .update(cx, |_, window, _| {
                    crate::app::helpers::cef_parent_native_view(window)
                        .ok()
                        .map(|view| view as usize)
                })
                .ok()
                .flatten();
            if pinned && let Some(native) = native {
                platform::set_window_stays_on_top(native, true);
            }
            app.update(cx, |app, cx| {
                app.side_panel_windows.tabs.opening = None;
                let tabs = app.popped_out_browser_tabs();
                let selected = selected
                    .filter(|id| tabs.contains(id))
                    .or_else(|| tabs.last().copied());
                app.side_panel_windows.tabs.open = Some(TabWindow {
                    project_id: project,
                    window: handle,
                    native,
                    native_parent: native.unwrap_or_default(),
                    main_native_parent,
                    pinned,
                    selected,
                });
                app.update_active_mode_cef_child_visibility(cx);
                cx.notify();
            });
        });
    }

    /// Forgets the tab window and returns it for the caller to close (a workspace window closing).
    pub(crate) fn take_browser_tab_window(&mut self) -> Option<AnyWindowHandle> {
        let open = self.side_panel_windows.tabs.open.take()?;
        crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        Some(open.window)
    }
}
