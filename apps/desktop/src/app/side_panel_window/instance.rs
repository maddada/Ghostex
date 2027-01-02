//! A popped-out side panel is its own app instance on its project: the same `GhostexGpuiApp` a
//! New Window makes (its own views, pages, Files, Changes, Code, Terminal and side chats), whose
//! window draws only the side panel. Nothing it shows depends on the project in the main window,
//! so switching the main window to another project leaves it as it was.
//!
//! CDXC:SidePanel 2026-12-05 DECISION:
//! User (5 Dec): "when i pop out the sidebar for project A then i switch to project B in the actual main window of ghostex PLEASE keep project A's popped out sidepanel shown as normal ... i want each project's sidepanel to be able to be popped out by itself basically." So a popped-out window keeps every view of its project live and usable while the main window shows another project, and each project can have its own window at once. Supersedes the 2026-12-03 window drawn on the main window's state, whose off-screen project showed only its parked browser pages.
//!
//! CDXC:SidePanel 2026-12-05 WHY:
//! The app holds one project's views at a time (Files alone is several hundred call sites on the app's own state), and drawing a second project from the same app would leave every click, timer and load answer acting on the main window's project. A separate instance is how New Window already shows two projects at once, so the panel reuses it. It is seeded with only its project's panel (the tabs, the view on screen, the Browser's tabs), never the main window's sessions, terminals, delayed sends or cleanups, and keeps its own saved state in a slot of its own while out; Bring Back and closing the window hand its tabs back to the main window. Pages load again once when the panel moves: a live page belongs to the instance that made it (its handlers report to that instance), so it cannot change instance.
//!
//! SEE-ALSO: side_panel_window/mod.rs (the main window's side), app/workspace_windows/open.rs (a New Window), app/app_new.rs.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, InteractiveElement as _,
    IntoElement, MouseDownEvent, ParentElement as _, Pixels, Styled as _, WeakEntity, Window,
};
use gpui_component::{Root, v_flex};

use super::saved;
use crate::GhostexGpuiApp;
use crate::app::consts::*;
use crate::app::ghostex_capture::platform;
use crate::app::model::*;
use crate::app::workspace_windows::WorkspaceWindowStart;

/// What makes an app instance a popped-out side panel: the main window's app it belongs to and
/// its project.
pub(crate) struct SidePanelInstance {
    pub(crate) owner: WeakEntity<GhostexGpuiApp>,
    pub(crate) project: String,
    /// Handed over from the main window, where its view was on screen: that view wakes once the
    /// project is shown here, so the window opens on it as it was rather than asleep.
    wake_pending: bool,
}

/// A project's side panel as it moves between the main window and its own window: the tabs and
/// the view on screen, and the Browser's tabs.
pub(crate) struct SidePanelSeed {
    pub(crate) view: GpuiProjectViewState,
    pub(crate) browser: BrowserTabModel,
}

/// The window an instance was opened in, for the main window's records.
pub(super) struct OpenedInstance {
    pub(super) handle: AnyWindowHandle,
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    pub(super) native: Option<platform::NativeWindow>,
}

/// How an instance starts: on its project with the main window's copy of its panel, or from the
/// state it saved itself (a relaunch while it was out).
pub(super) enum InstanceStart {
    Seeded {
        seed: SidePanelSeed,
        workspace_id: Option<String>,
    },
    Saved,
}

/// Opens `project`'s panel instance in a window of its own. Called a frame after the click that
/// asked for it (opening a window inside a window update is refused).
#[allow(clippy::too_many_arguments)]
pub(super) fn open_instance_window(
    owner: WeakEntity<GhostexGpuiApp>,
    project: String,
    slot: u32,
    start: InstanceStart,
    options: gpui::WindowOptions,
    title: String,
    cx: &mut App,
) -> Option<OpenedInstance> {
    let (start, seed) = match start {
        InstanceStart::Seeded { seed, workspace_id } => (
            WorkspaceWindowStart::New {
                slot,
                active_project_id: Some(project.clone()),
                workspace_id,
            },
            Some(seed),
        ),
        InstanceStart::Saved => (WorkspaceWindowStart::Restore { slot, lead: false }, None),
    };
    let instance_project = project.clone();
    let opened = cx.open_window(options, move |window, cx| {
        window.set_window_title(&title);
        let app = GhostexGpuiApp::new_workspace_window(window, &start, true, cx)
            .expect("failed to create the side panel's app");
        app.update(cx, |app, cx| {
            app.side_panel_instance = Some(SidePanelInstance {
                owner: owner.clone(),
                project: instance_project.clone(),
                wake_pending: seed.is_some(),
            });
            // Its own panel is never "out": it is the panel.
            app.side_panel_windows.forget_out();
            app.restore_window_workspace(&start);
            if let Some(seed) = seed {
                app.adopt_side_panel(&instance_project, seed, cx);
            }
        });
        let bounds_project = instance_project.clone();
        app.update(cx, |_, cx| {
            #[cfg(target_os = "windows")]
            crate::app_icon_badge::watch_window(window);
            cx.observe_window_bounds(window, move |app, window, cx| {
                app.main_window_bounds = window.bounds();
                app.main_window_display_id = window.display(cx).map(|display| display.id());
                note_frame(
                    &bounds_project,
                    app.main_window_bounds,
                    app.main_window_display_id,
                );
                #[cfg(target_os = "windows")]
                crate::app_icon_badge::refresh_for_display_scale();
            })
            .detach();
            cx.observe_window_activation(window, |app, window, cx| {
                app.sync_client_viewed_sessions(window, cx);
                if window.is_window_active() {
                    crate::app::gx_store::client_presence::note_user_interaction(cx);
                    crate::app::workspace_windows::schedule_release_all_popups_held_for_return(cx);
                }
            })
            .detach();
        });
        let closing = app.downgrade();
        let close_owner = owner.clone();
        let close_project = instance_project.clone();
        let window_id = window.window_handle().window_id();
        window.on_window_should_close(cx, move |_, cx| {
            crate::app::gx_store::client_presence::clear_window_viewed_sessions(window_id, cx);
            // The instance goes with its window, so its tabs are taken now, before it does.
            let seed = closing.upgrade().map(|app| app.read(cx).side_panel_seed());
            let owner = close_owner.clone();
            let project = close_project.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |owner, cx| {
                    owner.side_panel_instance_closed(&project, seed, cx)
                });
            });
            true
        });
        let first_frame = app.clone();
        window.on_next_frame(move |window, cx| {
            first_frame.update(cx, |app, cx| {
                #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
                app.begin_deferred_cef_startup(cx);
                #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
                app.initialize_cef(cx);
            });
            window.refresh();
        });
        app.update(cx, |app, cx| {
            // The lead starts gxserver; this window only connects to it, as a New Window does.
            app.replay_sidebar_gxserver_bootstrap(cx);
            cx.on_app_quit(|this, cx| this.flush_gpui_quit_persistence(cx))
                .detach();
        });
        let view = app.clone();
        cx.new(|cx| {
            let root = Root::new(view, window, cx).bg(gpui::transparent_black());
            #[cfg(target_os = "linux")]
            let root = root.bordered(false);
            root
        })
    });
    let handle: AnyWindowHandle = opened.ok()?.into();
    crate::app::helpers::set_own_glass_window(handle.window_id(), true);
    let app = handle
        .update(cx, |root, _, cx| {
            root.downcast::<Root>()
                .ok()
                .and_then(|root| {
                    root.read(cx)
                        .view()
                        .clone()
                        .downcast::<GhostexGpuiApp>()
                        .ok()
                })
                .map(|app| app.downgrade())
        })
        .ok()
        .flatten()?;
    let native = handle
        .update(cx, |_, window, _| {
            crate::app::helpers::cef_parent_native_view(window)
                .ok()
                .map(|view| view as usize)
        })
        .ok()
        .flatten();
    Some(OpenedInstance {
        handle,
        app,
        native,
    })
}

impl GhostexGpuiApp {
    /// Whether this app is a popped-out side panel (instance.rs), not a workspace window.
    pub(crate) fn is_side_panel_instance(&self) -> bool {
        self.side_panel_instance.is_some()
    }

    /// All open panel instances, including projects no longer shown in the owner.
    pub(crate) fn popped_out_side_panel_apps(
        &self,
    ) -> impl Iterator<Item = gpui::Entity<Self>> + '_ {
        self.side_panel_windows
            .open
            .values()
            .filter_map(|panel| panel.app.upgrade())
    }

    /// This project's side panel as it is now, to hand to another instance.
    pub(crate) fn side_panel_seed(&self) -> SidePanelSeed {
        SidePanelSeed {
            view: self.current_project_view_state(),
            browser: self.browser_tabs.clone(),
        }
    }

    /// The panel's window, for the main window's records.
    fn side_panel_instance_owner_record<R>(
        &self,
        cx: &App,
        read: impl FnOnce(&super::SidePanelWindow) -> R,
    ) -> Option<R> {
        let instance = self.side_panel_instance.as_ref()?;
        let owner = instance.owner.upgrade()?;
        owner
            .read(cx)
            .side_panel_window_for(&instance.project)
            .map(read)
    }

    /// Keep on Top's state for the panel window this instance draws.
    pub(crate) fn side_panel_instance_pinned(&self, cx: &App) -> bool {
        self.side_panel_instance_owner_record(cx, |open| open.pinned)
            .unwrap_or(false)
    }

    /// Runs `f` on the main window's app this panel belongs to, on the next turn.
    pub(crate) fn with_side_panel_owner(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut GhostexGpuiApp, &str, &mut Context<GhostexGpuiApp>) + 'static,
    ) {
        let Some(instance) = self.side_panel_instance.as_ref() else {
            return;
        };
        let owner = instance.owner.clone();
        let project = instance.project.clone();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |owner, cx| f(owner, &project, cx));
        });
    }

    /// What the instance's window draws: the panel's tab strip as its title bar, with the
    /// project's name before the tabs and Keep on Top and Bring Back after them, then the view on
    /// screen. Built inside the instance, so its menus, shortcuts and drags reach its own handlers.
    pub(crate) fn render_side_panel_instance(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::app::helpers::sync_own_window_glass(window);
        let wake = self.side_panel_instance.as_ref().is_some_and(|instance| {
            instance.wake_pending
                && self.agents_workspace_project_id.as_deref() == Some(instance.project.as_str())
                && self.browser_tabs_project_id.as_deref() == Some(instance.project.as_str())
        });
        if wake {
            if self.active_mode.is_project_editor_mode() {
                self.mark_project_editor_mode_awake(self.active_mode, cx);
            }
            if self.load_adopted_browser_pages(cx)
                && let Some(instance) = self.side_panel_instance.as_mut()
            {
                instance.wake_pending = false;
            }
        }
        self.sample_panel_motion(window, cx);
        self.prepare_focus_bounds_for_render(cx);
        self.sync_browser_page_row_focus(window, cx);
        self.drain_pending_keyboard_handoff_in_render(window, cx);
        // Its own popped-out browser tabs (tab_window.rs).
        self.sync_browser_tab_window(cx);
        let inner = self.render_side_panel_window(window, cx);
        let art = crate::app::helpers::window_art_backdrop(cx);
        self.with_root_action_handlers(v_flex(), cx)
            // A GPUI click is always outside a page, so it hands the keyboard back to the window,
            // as in the main window (render/root.rs).
            .capture_any_mouse_down(cx.listener(|app, _: &MouseDownEvent, _, cx| {
                crate::app::gx_store::client_presence::note_user_interaction(cx);
                app.reclaim_gpui_root_for_chrome_input_focus();
            }))
            .when(self.active_mode == TitlebarMode::Browser, |this| {
                this.key_context(BROWSER_KEY_CONTEXT)
            })
            .relative()
            .size_full()
            .children(art)
            .child(inner)
            // Its menus drawn in its window with Windowless web views on (titlebar/in_window_popup.rs).
            .children(self.render_in_window_titlebar_popup(window, cx))
            .children(self.render_outside_notice(window, cx))
            .into_any_element()
    }
}

/// Saves where `project`'s panel window is (both the main window's records and the instance read
/// this file).
fn note_frame(project: &str, bounds: Bounds<Pixels>, display: Option<gpui::DisplayId>) {
    saved::update_project(project, |saved| {
        saved.frame = Some(saved::SavedFrame {
            bounds,
            display: display.map(u64::from),
        })
    });
}
