//! The side panel in a window of its own. Pop out (the header's pop-out button, the third part of
//! the side panel's Expand button, Cmd+Shift+P, or its hotkey) moves the project's whole side
//! panel, its tab strip and every tab, into a plain top-level window; the main window's chat takes
//! the freed space, and its side panel button brings that window forward instead. Each project has
//! its own window, drawn by an app of its own on that project (instance.rs), so it stays as it was
//! while the main window shows another project.
//!
//! CDXC:SidePanel 2026-12-03 DECISION:
//! User (28 Nov): "I want to be able to pop out all the side panel tabs (Exact same ui we have on right side of the app but in separate window. Each project's side panel separate window if popped out. Also button to show hide side panel becomes button to jump to popped out window if the sidepanel has been popped out. Also add button to always keep on top for the popped out side panel. Also i want ability to pop out just 1 tab of the side panel by right clicking the tab and selecting pop out. Should work similar to popping out a chat". On 3 Dec they picked on the layouts page: Pop out is joined to the Expand button (Q5811); the window's title bar is the panel's tab strip with the project's name before the tabs and Keep on Top and Bring Back after them (Q5812); the main window's side panel button keeps its icon with a small arrow badge and brings the window forward (Q5813); closing the window brings the panel back (Q5815). For Q5816 they wrote: "Keep showing as usual no change on it when project that's shown changes. If b gets popped out too then the 2 side panels are eachshown in a separate window". So a window stays bound to its project through project switches, and popping out a second project's panel opens a second window. Whether a project's panel is out, its window's frame and its Keep on Top are saved per project; the window of the project on screen at launch opens again, the others when their project is next shown.
//!
//! CDXC:SidePanel 2026-12-05 WHY:
//! While a panel is out, the main window keeps no copy of it: popping out hands the project's tabs to the window's app and leaves the main window's panel for that project empty, and Bring Back or closing the window hands them back. Two copies would load every page twice and leave the main window's hidden copy acting on opens meant for the window, so an open aimed at the project's panel (a view from the menu or a hotkey, a link to the Browser) goes to its window instead.
//!
//! SEE-ALSO: side_panel_window/instance.rs (the window's own app), app/session_popup/mod.rs (the chats' and terminals' own windows), app/render/root_actions.rs (the action handlers every window carries).

mod instance;
mod parked;
mod render;
mod saved;
mod tab_window;

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Pixels, Styled as _, TitlebarOptions,
    WeakEntity, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;

use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;
use crate::app::model::*;

pub(crate) use instance::{SidePanelInstance, SidePanelSeed};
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

    /// A popped-out panel's own app: its panel is the window, never out.
    fn forget_out(&mut self) {
        self.out.clear();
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
    /// The app that draws it (instance.rs).
    app: WeakEntity<GhostexGpuiApp>,
    /// The window's NSView, HWND or X11 id, for Keep on Top.
    native: Option<platform::NativeWindow>,
    pub(crate) pinned: bool,
}

/// What every popped-out window keeps to hand its pages back and to pin itself.
pub(super) struct OpenedWindow {
    pub(super) handle: AnyWindowHandle,
    pub(super) native: Option<platform::NativeWindow>,
    pub(super) main_native_parent: usize,
}

/// The slot a project's panel app keeps its saved state in while the panel is out: one per
/// project, far above the workspace windows' slots (which count up from 0).
fn instance_slot(project: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in project.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    1_000_000 + hash % 1_000_000_000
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

    /// The app drawing the side panel window of the project on screen, while its panel is out:
    /// opens meant for the panel go there.
    pub(crate) fn popped_out_side_panel_app(&self) -> Option<gpui::Entity<GhostexGpuiApp>> {
        self.side_panel_window().and_then(|open| open.app.upgrade())
    }

    /// Pop out side panel (the Expand button's third part, its hotkey, Cmd+Shift+P), or Bring
    /// Back while it is out.
    pub(crate) fn toggle_side_panel_popped_out(&mut self, cx: &mut Context<Self>) {
        if self.is_side_panel_instance() {
            self.with_side_panel_owner(cx, |owner, project, cx| {
                owner.bring_back_side_panel_for(project, cx)
            });
        } else if self.side_panel_popped_out() {
            self.bring_back_side_panel(cx);
        } else {
            self.pop_out_side_panel(cx);
        }
    }

    /// The header's pop-out button: pops the project's side panel out, or brings its window
    /// forward when it is already out.
    pub(crate) fn pop_out_or_focus_side_panel(&mut self, cx: &mut Context<Self>) {
        if self.is_side_panel_instance() {
            return;
        }
        if self.side_panel_popped_out() {
            self.focus_side_panel_window(cx);
        } else {
            self.pop_out_side_panel(cx);
        }
    }

    /// The project's side panel, with its tabs, moves into a window of its own. A closed panel
    /// opens first on the tab it was last on (or the picker).
    pub(crate) fn pop_out_side_panel(&mut self, cx: &mut Context<Self>) {
        if self.is_side_panel_instance() {
            return;
        }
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
        // Its tabs out on their own go along: the whole panel moves at once.
        self.bring_back_all_browser_tabs(&project, cx);
        let seed = self.side_panel_seed();
        self.hand_off_side_panel(cx);
        self.side_panel_windows.out.insert(project.clone());
        saved::update_project(&project, |saved| saved.out = true);
        self.open_side_panel_window(project, Some(seed), cx);
        self.side_panel_settle(cx);
    }

    /// The main window's copy of the project's panel goes once its window has it: no tabs, no
    /// pages.
    fn hand_off_side_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(project) = self.agents_workspace_project_id.clone() {
            self.project_view_states_by_project.remove(&project);
        }
        self.view_panel_picker_open = false;
        self.apply_project_view_state_for_active_project(cx);
        let empty = BrowserTabModel::shell_address_only_with_profile(
            self.browser_profiles.active_profile_id(),
        );
        self.replace_live_browser_tabs(empty, cx);
    }

    /// The pages of the Browser tabs the panel brought along: they were live where it came from, so
    /// they load again here rather than wait for a click. Returns false while this window's
    /// browser engine is not up yet (a panel window's first frames); its render asks again.
    pub(crate) fn load_adopted_browser_pages(&mut self, cx: &mut Context<Self>) -> bool {
        if !crate::cef::context_initialized() || self.parent_ns_view.is_null() {
            return false;
        }
        let _ = self.reload_loaded_browser_tabs_matching(None, cx);
        self.update_active_mode_cef_child_visibility(cx);
        true
    }

    /// The project on screen gets `model` as its Browser's tabs; the pages of the tabs it had
    /// close.
    fn replace_live_browser_tabs(&mut self, model: BrowserTabModel, cx: &mut Context<Self>) {
        self.drop_all_browser_surfaces(cx);
        self.browser_tabs_project_epoch = self.browser_tabs_project_epoch.wrapping_add(1);
        self.browser_tabs_runtime_key = self.browser_tabs_project_epoch;
        self.browser_tabs = model;
        self.browser_url = self.browser_tabs.active_address_value();
        self.browser_tab_scroll_handles.clear();
        self.browser_leaf_layout_bounds.clear();
        self.browser_split_layout_metrics.clear();
        self.browser_tab_opener = None;
        self.browser_media_permission_prompts.clear();
    }

    /// `project`'s panel as another app last had it (its window's, or the main window's on pop
    /// out) becomes this app's: on screen at once when the project already is, else for when it
    /// is next shown. Either app may already show the project when the panel arrives.
    pub(crate) fn adopt_side_panel(
        &mut self,
        project: &str,
        seed: SidePanelSeed,
        cx: &mut Context<Self>,
    ) {
        self.project_view_states_by_project
            .insert(project.to_string(), seed.view);
        if self.agents_workspace_project_id.as_deref() == Some(project) {
            self.apply_project_view_state_for_active_project(cx);
            if self.active_mode.is_project_editor_mode() {
                self.mark_project_editor_mode_awake(self.active_mode, cx);
            }
        }
        if self.browser_tabs_project_id.as_deref() == Some(project) {
            self.replace_live_browser_tabs(seed.browser, cx);
            self.load_adopted_browser_pages(cx);
        } else {
            self.parked_browser_tabs_by_project
                .insert(project.to_string(), seed.browser);
            self.parked_browser_runtimes_by_project.remove(project);
        }
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// Bring Back for the project on screen (the hotkey, Cmd+Shift+P).
    pub(crate) fn bring_back_side_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(project) = self.side_panel_project_id().map(str::to_string) {
            self.bring_back_side_panel_for(&project, cx);
        }
    }

    /// Bring Back (its button, the hotkey): the panel is back on the right of the main window with
    /// the same tabs. For the project on screen the main window comes forward; another project's
    /// panel docks again for when it is next shown.
    pub(crate) fn bring_back_side_panel_for(&mut self, project: &str, cx: &mut Context<Self>) {
        if !self.side_panel_windows.out.contains(project) {
            return;
        }
        let seed = self
            .side_panel_windows
            .open
            .get(project)
            .and_then(|open| open.app.upgrade())
            .map(|app| app.read(cx).side_panel_seed());
        self.side_panel_back(project, seed, cx);
    }

    /// The user closed `project`'s window (instance.rs): its panel docks again with the tabs the
    /// window had.
    pub(crate) fn side_panel_instance_closed(
        &mut self,
        project: &str,
        seed: Option<SidePanelSeed>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = self.side_panel_windows.open.remove(project) {
            crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        }
        self.side_panel_back(project, seed, cx);
    }

    fn side_panel_back(
        &mut self,
        project: &str,
        seed: Option<SidePanelSeed>,
        cx: &mut Context<Self>,
    ) {
        let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
        if !self.side_panel_windows.out.remove(project) {
            return;
        }
        saved::update_project(project, |saved| saved.out = false);
        if let Some(seed) = seed {
            self.adopt_side_panel(project, seed, cx);
        }
        self.close_side_panel_window(project, cx);
        crate::app::workspace_windows::discard_workspace_window_slot_files(instance_slot(project));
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

    /// Opens the window of the project on screen when its panel is out (a launch with it out):
    /// called from the main window's render and after every change. Windows of other projects
    /// stay as they are; one whose panel is no longer out closes.
    pub(crate) fn sync_side_panel_window(&mut self, cx: &mut Context<Self>) {
        // They come back with Gx Max (app/gx_air/).
        if self.gx_air_on() {
            return;
        }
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
        self.open_side_panel_window(project, None, cx);
    }

    /// Closes them all for Gx Air; their panels stay out, so Gx Max opens them again.
    pub(crate) fn close_side_panel_windows_for_switch(&mut self, cx: &mut Context<Self>) {
        let open: Vec<String> = self.side_panel_windows.open.keys().cloned().collect();
        for project in open {
            self.close_side_panel_window(&project, cx);
        }
    }

    /// Closes `project`'s window quietly.
    fn close_side_panel_window(&mut self, project: &str, cx: &mut Context<Self>) {
        let Some(open) = self.side_panel_windows.open.remove(project) else {
            return;
        };
        crate::app::helpers::set_own_glass_window(open.window.window_id(), false);
        let handle = open.window;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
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
        let app = open.app.clone();
        saved::update_project(project, |saved| saved.pinned = pinned);
        let _ = app.update(cx, |_, cx| cx.notify());
        cx.notify();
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
    /// side, a frame later (the click that asks for it arrives inside a window update, where
    /// opening a window is refused). With `seed` its app starts on the tabs the main window just
    /// handed over; without, it starts from what it saved itself (a launch with the panel out).
    fn open_side_panel_window(
        &mut self,
        project: String,
        seed: Option<SidePanelSeed>,
        cx: &mut Context<Self>,
    ) {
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
        let title = format!(
            "{}: side panel",
            crate::app::screenshot_mode::masked_string(self.project_name.clone())
        );
        let options = popped_out_window_options(
            title.clone(),
            bounds,
            display_id,
            (MIN_WIDTH, MIN_HEIGHT),
            cx,
        );
        let slot = instance_slot(&project);
        let start = match seed {
            Some(seed) => {
                // Anything an earlier window of this project left in its slot goes first.
                crate::app::workspace_windows::discard_workspace_window_slot_files(slot);
                instance::InstanceStart::Seeded {
                    seed,
                    workspace_id: self.gx_store_window_workspace_id(),
                }
            }
            None => instance::InstanceStart::Saved,
        };
        self.side_panel_windows.opening.insert(project.clone());
        let app = cx.entity();
        cx.defer(move |cx| {
            let wanted = {
                let app = app.read(cx);
                app.side_panel_windows.opening.contains(&project)
                    && app.side_panel_windows.out.contains(&project)
                    && !app.side_panel_windows.open.contains_key(&project)
            };
            let opened = wanted
                .then(|| {
                    instance::open_instance_window(
                        app.downgrade(),
                        project.clone(),
                        slot,
                        start,
                        options,
                        title,
                        cx,
                    )
                })
                .flatten();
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
                        app: opened.app,
                        native: opened.native,
                        pinned,
                    },
                );
                app.update_active_mode_cef_child_visibility(cx);
                cx.notify();
            });
        });
    }

    /// Opens a project's popped-out tabs window a frame later:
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
        let options = popped_out_window_options(
            title.clone(),
            bounds,
            display_id,
            (min_width, min_height),
            cx,
        );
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
                    let _ = on_close.update(cx, |app, cx| {
                        app.browser_tab_window_should_close(window_id, cx)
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

/// A popped-out window's options: a plain top-level window whose title band the app draws.
fn popped_out_window_options(
    title: String,
    bounds: Bounds<Pixels>,
    display_id: Option<gpui::DisplayId>,
    (min_width, min_height): (f32, f32),
    cx: &gpui::App,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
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
    }
}
