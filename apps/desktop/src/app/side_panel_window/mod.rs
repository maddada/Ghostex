//! The side panel in a window of its own. Pop out (the third part of the side panel's Expand
//! button, Cmd+Shift+P, or its hotkey) moves the project's whole side panel, its tab strip and
//! every tab, into a plain top-level window drawn on the same app state; the main window's chat
//! takes the freed space, and its side panel button brings that window forward instead.
//!
//! CDXC:SidePanel 2026-12-03 DECISION:
//! User (28 Nov): "I want to be able to pop out all the side panel tabs (Exact same ui we have on right side of the app but in separate window. Each project's side panel separate window if popped out. Also button to show hide side panel becomes button to jump to popped out window if the sidepanel has been popped out. Also add button to always keep on top for the popped out side panel. Also i want ability to pop out just 1 tab of the side panel by right clicking the tab and selecting pop out. Should work similar to popping out a chat". On 3 Dec they picked "Build it" on the status page. Built with the layouts page's recommended picks (Q5811 to Q5816): Pop out is the third part of the Expand button; the window's title bar is the panel's tab strip with the project's name before the tabs and Keep on Top and Bring Back after them; the main window's side panel button keeps its icon, highlighted with a small arrow, and brings the window forward; closing the window brings the panel back, as closing a chat popout does; while the main window shows another project the window steps aside and comes back with its project. Whether a project's panel is out, its window's frame and its Keep on Top are saved per project, and a window that was open at quit opens again at launch.
//!
//! CDXC:SidePanel 2026-12-03 WHY:
//! Every view in the panel is app state drawn by the app's own render functions, so the window draws the same functions on the same app entity (as the session popups do) and the main window draws its work area as if the panel were closed. A page drawn in another window moves there live: `CefSurface::render` hands its native view to the window it is drawn in (an NSView on macOS, the page's HWND on Windows, its X11 embed host on Linux), so no page reloads. The window keeps `view_panel_open()` true, so every view's own visibility gate behaves as with the panel docked; only the main window's layout reads `side_panel_popped_out()`. Closing the window (or the main window switching project) first hands every page it holds back to the main window, because Windows destroys a closing window's child windows with it.
//!
//! SEE-ALSO: app/session_popup/mod.rs (the chats' and terminals' own windows), app/render/root_actions.rs (the action handlers both windows carry), cef/shell/native_view.rs `move_native_views_between_windows`.

mod render;
mod saved;
mod tab_window;

use std::collections::HashSet;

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

/// This workspace window's side panel windows: which projects' panels are out, and the window of
/// the one the main window shows.
pub(crate) struct SidePanelWindows {
    out: HashSet<String>,
    open: Option<SidePanelWindow>,
    /// The project whose window is being opened (the open is deferred a frame).
    opening: Option<String>,
    /// Single browser tabs popped out on their own (tab_window.rs).
    tabs: tab_window::TabWindows,
}

impl SidePanelWindows {
    pub(crate) fn load() -> Self {
        Self {
            out: saved::projects_out().into_iter().collect(),
            open: None,
            opening: None,
            tabs: tab_window::TabWindows::default(),
        }
    }
}

impl Default for SidePanelWindows {
    fn default() -> Self {
        Self::load()
    }
}

/// The open side panel window.
pub(crate) struct SidePanelWindow {
    pub(crate) project_id: String,
    pub(crate) window: AnyWindowHandle,
    /// The window's NSView, HWND or X11 id, for Keep on Top.
    native: Option<platform::NativeWindow>,
    /// The native parent the window's pages sit in, and the main window's, so the pages go back
    /// before the window closes.
    native_parent: usize,
    main_native_parent: usize,
    pub(crate) pinned: bool,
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

    /// The side panel's window, while it is open.
    pub(crate) fn side_panel_window(&self) -> Option<&SidePanelWindow> {
        self.side_panel_windows.open.as_ref()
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

    /// Bring Back (its button, the window's close button, the hotkey): the panel is back on the
    /// right of the main window with the same tabs and pages, and the main window comes forward.
    pub(crate) fn bring_back_side_panel(&mut self, cx: &mut Context<Self>) {
        let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
        let Some(project) = self.side_panel_project_id().map(str::to_string) else {
            return;
        };
        if !self.side_panel_windows.out.remove(&project) {
            return;
        }
        saved::update_project(&project, |saved| saved.out = false);
        self.close_side_panel_window(cx);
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
        let Some(handle) = self
            .side_panel_windows
            .open
            .as_ref()
            .map(|open| open.window)
        else {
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

    /// Opens, keeps or closes the window so it matches the project on screen: called from the main
    /// window's render and after every change. A project switch closes the previous project's
    /// window (its panel stays out and its window comes back with it) and opens the next one's.
    pub(crate) fn sync_side_panel_window(&mut self, cx: &mut Context<Self>) {
        let desired = self
            .side_panel_popped_out()
            .then(|| self.side_panel_project_id().map(str::to_string))
            .flatten();
        if self
            .side_panel_windows
            .open
            .as_ref()
            .is_some_and(|open| Some(&open.project_id) != desired.as_ref())
        {
            self.close_side_panel_window(cx);
        }
        let Some(project) = desired else {
            return;
        };
        if self.side_panel_windows.open.is_some()
            || self.side_panel_windows.opening.as_ref() == Some(&project)
            || self.main_window_handle.is_none()
        {
            return;
        }
        self.open_side_panel_window(project, cx);
    }

    /// Closes the window quietly, its pages handed back to the main window first.
    fn close_side_panel_window(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.side_panel_windows.open.take() else {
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

    /// The window's close button: its pages go back to the main window at once (the window is
    /// gone right after this returns), then the panel docks again.
    fn side_panel_window_should_close(&mut self, closed: gpui::WindowId, cx: &mut Context<Self>) {
        let current = self
            .side_panel_windows
            .open
            .as_ref()
            .is_some_and(|open| open.window.window_id() == closed);
        if !current {
            return;
        }
        if let Some(open) = self.side_panel_windows.open.take() {
            crate::cef::move_native_views_between_windows(
                open.native_parent as *mut std::ffi::c_void,
                open.main_native_parent as *mut std::ffi::c_void,
            );
            crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        }
        let app = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.bring_back_side_panel(cx));
        });
    }

    /// Keep on Top: the window stays above other apps' windows, or stops.
    pub(crate) fn toggle_side_panel_window_pin(&mut self, cx: &mut Context<Self>) {
        if !crate::app::session_popup::pin_supported() {
            return;
        }
        let Some(open) = self.side_panel_windows.open.as_mut() else {
            return;
        };
        open.pinned = !open.pinned;
        if let Some(native) = open.native {
            platform::set_window_stays_on_top(native, open.pinned);
        }
        let pinned = open.pinned;
        saved::update_project(&open.project_id, |saved| saved.pinned = pinned);
        cx.notify();
    }

    /// The window moved or changed size: it opens there next time.
    pub(crate) fn side_panel_window_note_bounds(
        &mut self,
        bounds: Bounds<Pixels>,
        display: Option<gpui::DisplayId>,
    ) {
        let Some(open) = self.side_panel_windows.open.as_ref() else {
            return;
        };
        saved::update_project(&open.project_id, |saved| {
            saved.frame = Some(saved::SavedFrame {
                bounds,
                display: display.map(u64::from),
            })
        });
    }

    /// Where a window with nothing saved opens: over the right side of the main window, where the
    /// panel was.
    fn side_panel_window_default_bounds(&self) -> Bounds<Pixels> {
        let main = self.main_window_bounds;
        let width =
            (f32::from(main.size.width) * 0.42).max(DEFAULT_WIDTH.min(f32::from(main.size.width)));
        let height = (f32::from(main.size.height) - 48.0).max(MIN_HEIGHT);
        Bounds::new(
            gpui::point(
                main.origin.x + main.size.width - px(width) - px(24.0),
                main.origin.y + px(24.0),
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
        let title = format!("{}: side panel", self.project_name);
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
            // The header holds draggable tabs, so the app decides which drags there move it.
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
        self.side_panel_windows.opening = Some(project.clone());
        let app = cx.entity();
        let main = self.main_window_handle;
        // Deferred: the click arrives inside a window update, where opening a window is refused.
        cx.defer(move |cx| {
            let still_wanted = {
                let app = app.read(cx);
                app.side_panel_windows.opening.as_ref() == Some(&project)
                    && app.side_panel_popped_out()
                    && app.side_panel_project_id() == Some(project.as_str())
                    && app.side_panel_windows.open.is_none()
            };
            if !still_wanted {
                app.update(cx, |app, _| {
                    if app.side_panel_windows.opening.as_ref() == Some(&project) {
                        app.side_panel_windows.opening = None;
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
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title(&title);
                let root = cx.new(|cx| {
                    SidePanelWindowRoot::new(observed, SidePanelWindowKind::Panel, window, cx)
                });
                let window_id = window.window_handle().window_id();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = on_close.update(cx, |app, cx| {
                        app.side_panel_window_should_close(window_id, cx)
                    });
                    true
                });
                cx.new(|cx| Root::new(root, window, cx).bg(gpui::transparent_black()))
            });
            let Ok(handle) = opened else {
                app.update(cx, |app, _| app.side_panel_windows.opening = None);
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
                app.side_panel_windows.opening = None;
                app.side_panel_windows.open = Some(SidePanelWindow {
                    project_id: project,
                    window: handle,
                    native,
                    native_parent: native.unwrap_or_default(),
                    main_native_parent,
                    pinned,
                });
                app.update_active_mode_cef_child_visibility(cx);
                cx.notify();
            });
        });
    }

    /// Forgets the window and returns it for the caller to close: a workspace window closing takes
    /// it along (workspace_windows/close.rs). The panel stays out, so it opens again with its
    /// project.
    pub(crate) fn take_side_panel_window(&mut self) -> Option<AnyWindowHandle> {
        let open = self.side_panel_windows.open.take()?;
        crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        Some(open.window)
    }
}
