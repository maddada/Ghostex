//! The side panel in a window of its own. Pop out (the third part of the side panel's Expand
//! button, Cmd+Shift+P, or its hotkey) moves the project's whole side panel, its tab strip and
//! every tab, into a plain top-level window drawn on the same app state; the main window's chat
//! takes the freed space, and its side panel button brings that window forward instead. Each
//! project has its own window, and it stays open while the main window shows another project.
//!
//! CDXC:SidePanel 2026-12-03 DECISION:
//! User (28 Nov): "I want to be able to pop out all the side panel tabs (Exact same ui we have on right side of the app but in separate window. Each project's side panel separate window if popped out. Also button to show hide side panel becomes button to jump to popped out window if the sidepanel has been popped out. Also add button to always keep on top for the popped out side panel. Also i want ability to pop out just 1 tab of the side panel by right clicking the tab and selecting pop out. Should work similar to popping out a chat". On 3 Dec they picked on the layouts page: Pop out is joined to the Expand button (Q5811); the window's title bar is the panel's tab strip with the project's name before the tabs and Keep on Top and Bring Back after them (Q5812); the main window's side panel button keeps its icon with a small arrow badge and brings the window forward (Q5813); closing the window brings the panel back (Q5815). For Q5816 they wrote: "Keep showing as usual no change on it when project that's shown changes. If b gets popped out too then the 2 side panels are eachshown in a separate window". So a window stays bound to its project through project switches, and popping out a second project's panel opens a second window. Whether a project's panel is out, its window's frame and its Keep on Top are saved per project; the window of the project on screen at launch opens again, the others when their project is next shown.
//!
//! CDXC:SidePanel 2026-12-03 WHY:
//! Every view in the panel is app state drawn by the app's own render functions, so the window of the project on screen draws the same functions on the same app entity (as the session popups do) and the main window draws its work area as if the panel were closed. A page drawn in another window moves there live: `CefSurface::render` hands its native view to the window it is drawn in (an NSView on macOS, the page's HWND on Windows, its X11 embed host on Linux), so no page reloads. The app holds one project's views at a time; only browser pages are kept live per project (parked, browser_parked_runtime.rs). So the window of a project that is not on screen draws that project's parked browser pages, still live and usable, and hides its other views' tabs (Files, Changes, Code) until the project is back on screen, with the panel's own empty view (not clickable) when no live page is left. Coordinator for the user, 2026-12-03: no card or other new wording in that window, and its shortcuts and menus do nothing rather than act on the main window's project (render.rs); live views for two projects at once (per-project view state) waits for the user's pick after 12.8.0. Closing a window first hands every page it holds back to the main window, because Windows destroys a closing window's child windows with it.
//!
//! SEE-ALSO: app/session_popup/mod.rs (the chats' and terminals' own windows), app/render/root_actions.rs (the action handlers every window carries), cef/shell/native_view.rs `move_native_views_between_windows`, app/browser_parked_runtime.rs.

mod parked;
mod render;
mod saved;
mod tab_window;

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Pixels, Styled as _, TitlebarOptions,
    WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;

use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;

pub(crate) use render::{SidePanelWindowKind, SidePanelWindowRoot};

const DEFAULT_WIDTH: f32 = 640.0;
const MIN_WIDTH: f32 = 420.0;
const MIN_HEIGHT: f32 = 360.0;

/// This workspace window's side panel windows: which projects' panels are out, and their windows.
pub(crate) struct SidePanelWindows {
    out: HashSet<String>,
    open: HashMap<String, SidePanelWindow>,
    /// The projects whose window is being opened (the open is deferred a frame).
    opening: HashSet<String>,
    /// Single browser tabs popped out on their own (tab_window.rs).
    tabs: tab_window::TabWindows,
}

impl SidePanelWindows {
    pub(crate) fn load() -> Self {
        Self {
            out: saved::projects_out().into_iter().collect(),
            open: HashMap::new(),
            opening: HashSet::new(),
            tabs: tab_window::TabWindows::default(),
        }
    }
}

impl Default for SidePanelWindows {
    fn default() -> Self {
        Self::load()
    }
}

/// An open side panel window.
pub(crate) struct SidePanelWindow {
    pub(crate) window: AnyWindowHandle,
    /// The project's name when the window opened, for its title chip while another project is on
    /// screen.
    pub(crate) project_name: String,
    /// The window's NSView, HWND or X11 id, for Keep on Top.
    native: Option<platform::NativeWindow>,
    /// The native parent the window's pages sit in, and the main window's, so the pages go back
    /// before the window closes.
    native_parent: usize,
    main_native_parent: usize,
    pub(crate) pinned: bool,
}

/// What every popped-out window keeps to hand its pages back and to pin itself.
pub(super) struct OpenedWindow {
    pub(super) handle: AnyWindowHandle,
    pub(super) native: Option<platform::NativeWindow>,
    pub(super) main_native_parent: usize,
}

impl GhostexGpuiApp {
    /// The project whose side panel this window's state holds (the one on screen).
    pub(crate) fn side_panel_project_id(&self) -> Option<&str> {
        self.browser_tabs_project_id.as_deref()
    }

    /// Whether the side panel of the project on screen is in its own window: the main window then
    /// draws its work area as if the panel were closed, and its side panel button goes to the
    /// window.
    pub(crate) fn side_panel_popped_out(&self) -> bool {
        self.side_panel_project_id()
            .is_some_and(|project| self.side_panel_windows.out.contains(project))
    }

    /// The side panel window of the project on screen, while it is open.
    pub(crate) fn side_panel_window(&self) -> Option<&SidePanelWindow> {
        self.side_panel_project_id()
            .and_then(|project| self.side_panel_windows.open.get(project))
    }

    /// `project`'s side panel window, while it is open.
    pub(crate) fn side_panel_window_for(&self, project: &str) -> Option<&SidePanelWindow> {
        self.side_panel_windows.open.get(project)
    }

    /// The projects not on screen whose side panel window is open: their parked pages show there.
    pub(crate) fn side_panel_windows_of_other_projects(&self) -> Vec<String> {
        let current = self.side_panel_project_id();
        self.side_panel_windows
            .open
            .keys()
            .filter(|project| Some(project.as_str()) != current)
            .cloned()
            .collect()
    }

    /// Pop out side panel (the Expand button's third part, its hotkey, Cmd+Shift+P), or Bring
    /// Back while it is out.
    pub(crate) fn toggle_side_panel_popped_out(&mut self, cx: &mut Context<Self>) {
        if self.side_panel_popped_out() {
            self.bring_back_side_panel(cx);
        } else {
            self.pop_out_side_panel(cx);
        }
    }

    /// The header's pop-out button: pops the project's side panel out, or brings its window
    /// forward when it is already out.
    pub(crate) fn pop_out_or_focus_side_panel(&mut self, cx: &mut Context<Self>) {
        if self.side_panel_popped_out() {
            self.focus_side_panel_window(cx);
        } else {
            self.pop_out_side_panel(cx);
        }
    }

    /// The project's side panel, with its tabs and their live pages, moves into a window of its
    /// own. A closed panel opens first on the tab it was last on (or the picker).
    pub(crate) fn pop_out_side_panel(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.side_panel_project_id().map(str::to_string) else {
            self.dispatch_gpui_app_modal_toast(
                "info",
                "Open a project first",
                "The side panel opens in its own window once a project is open.",
                cx,
            );
            return;
        };
        if !self.view_panel_open() {
            match self.view_panel_toggle_target() {
                Some(target) => {
                    self.activate_mode(target, cx);
                }
                None => self.open_view_picker(cx),
            }
        }
        self.side_panel_windows.out.insert(project.clone());
        saved::update_project(&project, |saved| saved.out = true);
        self.side_panel_settle(cx);
    }

    /// Bring Back for the project on screen (the hotkey, Cmd+Shift+P).
    pub(crate) fn bring_back_side_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(project) = self.side_panel_project_id().map(str::to_string) {
            self.bring_back_side_panel_for(&project, cx);
        }
    }

    /// Bring Back (its button, the window's close button): the panel is back on the right of the
    /// main window with the same tabs and pages. For the project on screen the main window comes
    /// forward; another project's panel docks again for when it is next shown.
    pub(crate) fn bring_back_side_panel_for(&mut self, project: &str, cx: &mut Context<Self>) {
        let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
        if !self.side_panel_windows.out.remove(project) {
            return;
        }
        saved::update_project(project, |saved| saved.out = false);
        self.close_side_panel_window(project, cx);
        if self.side_panel_project_id() != Some(project) {
            self.update_active_mode_cef_child_visibility(cx);
            cx.notify();
            return;
        }
        self.side_panel_settle(cx);
        if let Some(main) = self.main_window_handle {
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, _| {
                    crate::app::window_activation::activate_window_if_allowed(
                        window,
                        was_frontmost,
                        "side panel brought back",
                    );
                });
            });
        }
    }

    /// The main window's side panel button while the panel is out: its window comes forward (or
    /// opens, if it is still on its way).
    pub(crate) fn focus_side_panel_window(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.side_panel_window().map(|open| open.window) else {
            self.sync_side_panel_window(cx);
            return;
        };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        });
    }

    /// After the panel moved between windows: what is on screen is reconciled and both windows
    /// redraw.
    fn side_panel_settle(&mut self, cx: &mut Context<Self>) {
        self.view_panel_maximized = false;
        self.sync_side_panel_window(cx);
        self.reconcile_agents_pane_surfaces(cx);
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// Opens the window of the project on screen when its panel is out: called from the main
    /// window's render and after every change. Windows of other projects stay as they are; one
    /// whose panel is no longer out closes.
    pub(crate) fn sync_side_panel_window(&mut self, cx: &mut Context<Self>) {
        let stale = self
            .side_panel_windows
            .open
            .keys()
            .filter(|project| !self.side_panel_windows.out.contains(*project))
            .cloned()
            .collect::<Vec<_>>();
        for project in stale {
            self.close_side_panel_window(&project, cx);
        }
        if !self.side_panel_popped_out() {
            return;
        }
        let Some(project) = self.side_panel_project_id().map(str::to_string) else {
            return;
        };
        if self.side_panel_windows.open.contains_key(&project)
            || self.side_panel_windows.opening.contains(&project)
            || self.main_window_handle.is_none()
        {
            return;
        }
        self.open_side_panel_window(project, cx);
    }

    /// Closes `project`'s window quietly, its pages handed back to the main window first.
    fn close_side_panel_window(&mut self, project: &str, cx: &mut Context<Self>) {
        let Some(open) = self.side_panel_windows.open.remove(project) else {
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

    /// A window's close button: its pages go back to the main window at once (the window is gone
    /// right after this returns), then its project's panel docks again.
    fn side_panel_window_should_close(&mut self, closed: gpui::WindowId, cx: &mut Context<Self>) {
        let Some(project) = self
            .side_panel_windows
            .open
            .iter()
            .find(|(_, open)| open.window.window_id() == closed)
            .map(|(project, _)| project.clone())
        else {
            return;
        };
        if let Some(open) = self.side_panel_windows.open.remove(&project) {
            crate::cef::move_native_views_between_windows(
                open.native_parent as *mut std::ffi::c_void,
                open.main_native_parent as *mut std::ffi::c_void,
            );
            crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        }
        let app = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.bring_back_side_panel_for(&project, cx));
        });
    }

    /// Keep on Top: `project`'s window stays above other apps' windows, or stops.
    pub(crate) fn toggle_side_panel_window_pin(&mut self, project: &str, cx: &mut Context<Self>) {
        if !crate::app::session_popup::pin_supported() {
            return;
        }
        let Some(open) = self.side_panel_windows.open.get_mut(project) else {
            return;
        };
        open.pinned = !open.pinned;
        if let Some(native) = open.native {
            platform::set_window_stays_on_top(native, open.pinned);
        }
        let pinned = open.pinned;
        saved::update_project(project, |saved| saved.pinned = pinned);
        cx.notify();
    }

    /// `project`'s window moved or changed size: it opens there next time.
    pub(crate) fn side_panel_window_note_bounds(
        &mut self,
        project: &str,
        bounds: Bounds<Pixels>,
        display: Option<gpui::DisplayId>,
    ) {
        if !self.side_panel_windows.open.contains_key(project) {
            return;
        }
        saved::update_project(project, |saved| {
            saved.frame = Some(saved::SavedFrame {
                bounds,
                display: display.map(u64::from),
            })
        });
    }

    /// Where a window with nothing saved opens: over the right side of the main window, where the
    /// panel was, a step further in for each other project's window already open.
    fn side_panel_window_default_bounds(&self) -> Bounds<Pixels> {
        let main = self.main_window_bounds;
        let width =
            (f32::from(main.size.width) * 0.42).max(DEFAULT_WIDTH.min(f32::from(main.size.width)));
        let height = (f32::from(main.size.height) - 48.0).max(MIN_HEIGHT);
        let step = px(28.0 * self.side_panel_windows.open.len() as f32);
        Bounds::new(
            gpui::point(
                main.origin.x + main.size.width - px(width) - px(24.0) - step,
                main.origin.y + px(24.0) + step,
            ),
            size(px(width), px(height)),
        )
    }

    /// Opens the window for `project`'s panel, where it was last or over the main window's right
    /// side.
    fn open_side_panel_window(&mut self, project: String, cx: &mut Context<Self>) {
        let saved = saved::project(&project);
        let pinned = crate::app::session_popup::pin_supported() && saved.pinned;
        let (bounds, display_id) = saved
            .frame
            .and_then(|frame| match frame.display.map(gpui::DisplayId::new) {
                Some(id) => cx.find_display(id).map(|_| (frame.bounds, Some(id))),
                None => Some((frame.bounds, self.main_window_display_id)),
            })
            .unwrap_or_else(|| {
                (
                    self.side_panel_window_default_bounds(),
                    self.main_window_display_id,
                )
            });
        let project_name = self.project_name.clone();
        let title = format!("{project_name}: side panel");
        self.side_panel_windows.opening.insert(project.clone());
        let app = cx.entity();
        let wanted = project.clone();
        self.open_popped_out_window(
            SidePanelWindowKind::Panel,
            project.clone(),
            title,
            bounds,
            display_id,
            (MIN_WIDTH, MIN_HEIGHT),
            move |app| {
                app.side_panel_windows.opening.contains(&wanted)
                    && app.side_panel_windows.out.contains(&wanted)
                    && !app.side_panel_windows.open.contains_key(&wanted)
            },
            move |opened, cx| {
                app.update(cx, |app, cx| {
                    app.side_panel_windows.opening.remove(&project);
                    let Some(opened) = opened else {
                        return;
                    };
                    if pinned && let Some(native) = opened.native {
                        platform::set_window_stays_on_top(native, true);
                    }
                    app.side_panel_windows.open.insert(
                        project,
                        SidePanelWindow {
                            window: opened.handle,
                            project_name,
                            native: opened.native,
                            native_parent: opened.native.unwrap_or_default(),
                            main_native_parent: opened.main_native_parent,
                            pinned,
                        },
                    );
                    app.update_active_mode_cef_child_visibility(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Opens one popped-out window (a side panel's or a project's popped-out tabs) a frame later:
    /// the click that asks for it arrives inside a window update, where opening a window is
    /// refused. `still_wanted` is asked again then; `done` gets the window, or nothing.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_popped_out_window(
        &self,
        kind: SidePanelWindowKind,
        project: String,
        title: String,
        bounds: Bounds<Pixels>,
        display_id: Option<gpui::DisplayId>,
        (min_width, min_height): (f32, f32),
        still_wanted: impl FnOnce(&GhostexGpuiApp) -> bool + 'static,
        done: impl FnOnce(Option<OpenedWindow>, &mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            titlebar: Some(TitlebarOptions {
                title: Some(title.clone().into()),
                appears_transparent: true,
                traffic_light_position: cfg!(target_os = "macos")
                    .then(|| gpui::point(px(11.0), px(11.5))),
            }),
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            // The header holds clickable tabs, so the app decides which drags there move it.
            #[cfg(target_os = "macos")]
            app_owns_titlebar_drag: true,
            window_background: crate::app::helpers::live_glass_window_creation_background(),
            window_min_size: Some(size(px(min_width), px(min_height))),
            app_id: crate::gpui_platform_window_app_id(),
            icon: crate::gpui_platform_window_icon(),
            focus: crate::app::window_activation::may_take_keyboard(cx),
            show: true,
            ..Default::default()
        };
        let app = cx.entity();
        let main = self.main_window_handle;
        cx.defer(move |cx| {
            if !still_wanted(app.read(cx)) {
                done(None, cx);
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
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title(&title);
                let root =
                    cx.new(|cx| SidePanelWindowRoot::new(observed, kind, project, window, cx));
                let window_id = window.window_handle().window_id();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = on_close.update(cx, |app, cx| match kind {
                        SidePanelWindowKind::Panel => {
                            app.side_panel_window_should_close(window_id, cx)
                        }
                        SidePanelWindowKind::Tabs => {
                            app.browser_tab_window_should_close(window_id, cx)
                        }
                    });
                    true
                });
                cx.new(|cx| Root::new(root, window, cx).bg(gpui::transparent_black()))
            });
            let Ok(handle) = opened else {
                done(None, cx);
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
            done(
                Some(OpenedWindow {
                    handle,
                    native,
                    main_native_parent,
                }),
                cx,
            );
        });
    }

    /// Forgets every side panel and tab window and returns them for the caller to close: a
    /// workspace window closing takes them along (workspace_windows/close.rs). The panels and tabs
    /// stay out, so each opens again with its project.
    pub(crate) fn take_side_panel_windows(&mut self) -> Vec<AnyWindowHandle> {
        let mut handles = Vec::new();
        for (_, open) in self.side_panel_windows.open.drain() {
            crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
            handles.push(open.window);
        }
        handles.extend(self.take_browser_tab_windows());
        handles
    }
}
