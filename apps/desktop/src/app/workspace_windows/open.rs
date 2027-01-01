//! Opening a workspace window: the ones the app reopens at launch and File > New Window.
//!
//! CDXC:AppWindows 2026-10-01 DECISION:
//! User: "two windows of the Ghostex app be able to launch simultaneously by clicking on New Window", so Ghostex can be used on two or more monitors or Spaces at once (an agent testing the app in one window while the user works in another); any number of windows, every UX choice left to the agent.
//! Each window is its own `GhostexGpuiApp` in this one process, with its own gxserver socket, sidebar focus, open views, panes, terminals, chats and saved layout; settings, themes, hotkeys, projects, sessions, the chat host and the web runtime are shared. A New Window opens on the project of the window it came from with no session open, cascaded from it on the same display and never full screen, so it does not take a new Space and does not resize a terminal the other window shows. The same session can still be opened in both windows: each attaches its own zmx client, and zmx already gives the grid to whichever client last claimed it visible or typed into it.
//! SEE-ALSO: apps/desktop/src/main.rs (opens the saved windows at launch), apps/desktop/src/app/core.rs (`Drop`), apps/desktop/src/app/app_new.rs.

use gpui::{App, AppContext as _, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;

use super::close::install_workspace_window_close_handler;
use super::registry::{
    active_workspace_window, lead_workspace_window, note_workspace_window_activated,
    register_workspace_window,
};
use super::slots::*;
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::os_cli::app_state_persistence::*;
use crate::app::helpers::os_cli::main_menus::*;
use crate::app::helpers::remote::editor_daemon::*;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use crate::app::helpers::titlebar::window_caption::*;
use crate::app::helpers::window_glass::*;
use crate::app::helpers::work_area_frame::*;
use crate::app::window::space_editor_modal::*;
use crate::app::window::titlebar_panels::*;
use crate::cef;
use crate::gpui_platform_window_app_id;
use crate::gpui_platform_window_icon;
use crate::prelude::*;
use crate::support_logs;
use crate::support_logs::*;

/// How far a New Window opens from the window it was opened from, down and to the right.
const NEW_WINDOW_CASCADE_OFFSET: f32 = 28.0;

/// How a workspace window starts.
pub(crate) enum WorkspaceWindowStart {
    /// A window the app reopens at launch from its saved slot; the first one leads.
    Restore { slot: u32, lead: bool },
    /// File > New Window: a fresh slot, on the project and workspace of the window it was opened
    /// from, or on the workspace the workspace tile's menu chose.
    New {
        slot: u32,
        active_project_id: Option<String>,
        workspace_id: Option<String>,
    },
}

impl WorkspaceWindowStart {
    pub(crate) fn slot(&self) -> u32 {
        match self {
            Self::Restore { slot, .. } | Self::New { slot, .. } => *slot,
        }
    }

    pub(crate) fn lead(&self) -> bool {
        matches!(self, Self::Restore { lead: true, .. })
    }
}

/// The window options every workspace window opens with. `display_id` must come with the bounds:
/// the macOS window opener resolves bounds against it (CDXC:Workarea 2026-09-19 DECISION in
/// helpers/os_cli/app_state_persistence.rs).
pub(crate) fn workspace_window_options(
    window_bounds: WindowBounds,
    display_id: Option<gpui::DisplayId>,
    cx: &App,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(window_bounds),
        // Opens where glass can be switched live (CDXC:Theming 2026-11-02 in helpers/window_glass.rs).
        window_background: live_glass_window_creation_background(),
        display_id,
        window_min_size: Some(size(
            px(GPUI_WINDOW_FRAME_MIN_WIDTH / cx.zoom()),
            px(GPUI_WINDOW_FRAME_MIN_HEIGHT / cx.zoom()),
        )),
        app_id: crate::gpui_platform_window_app_id(),
        icon: crate::gpui_platform_window_icon(),
        /*
        Linux draws the same integrated Ghostex titlebar and caption
        controls as Windows, so the X11 host must ask KWin (or another
        window manager) to remove its server-side frame. GPUI translates
        this request into the standard _MOTIF_WM_HINTS decoration hint.
        The rendered decoration mode remains authoritative: if the X11
        session cannot provide client decorations, Ghostex keeps the
        server frame and omits its own caption buttons.
        */
        #[cfg(target_os = "linux")]
        window_decorations: Some(gpui::WindowDecorations::Client),
        /*
        CDXC:Titlebar 2026-09-20 WHY:
        The lights are placed against whatever row owns the window's top-left corner, and that
        row is no longer the 28px titlebar this offset was measured for. It is the sidebar's
        35px Search row while the sidebar is docked and the 36px work area header while it is
        collapsed, and both centre their own contents near y = 18. At the old y = 8 the lights
        sat three and a half pixels above everything beside them in both states; 11.5 puts a
        12px light on that same centreline. Inside the work area frame both rows start one
        gutter lower and the card one gutter in, and the lights move down and in with them
        (`workspace_traffic_light_position`).
        */
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(TITLEBAR_PROJECT_LABEL_FALLBACK.into()),
            appears_transparent: true,
            traffic_light_position: Some(crate::app::helpers::workspace_traffic_light_position()),
        }),
        // See `window_drag_region`: the top band holds draggable tabs, so the app, not AppKit,
        // decides which drags there move the window.
        app_owns_titlebar_drag: true,
        ..Default::default()
    }
}

fn default_workspace_window_bounds(cx: &App) -> WindowBounds {
    WindowBounds::centered(size(px(1280.0 / cx.zoom()), px(820.0 / cx.zoom())), cx)
}

/// How long Ghostex waits before each new try to open its first window.
const FIRST_WINDOW_RETRIES: [std::time::Duration; 4] = [
    std::time::Duration::from_millis(300),
    std::time::Duration::from_secs(1),
    std::time::Duration::from_secs(2),
    std::time::Duration::from_secs(4),
];

/// The first window could not be opened: waits and starts over, or gives up after the last try. The
/// wait runs in the app's own loop, because Windows hands a new graphics device over as a message.
fn try_first_window_again(tried: usize, error: &anyhow::Error, cx: &mut App) {
    let Some(wait) = FIRST_WINDOW_RETRIES.get(tried) else {
        no_first_window(error)
    };
    eprintln!("Ghostex: the first window could not be opened, trying again: {error:#}");
    cx.spawn(async move |cx| {
        cx.background_executor().timer(*wait).await;
        cx.update(|cx| open_saved_windows(tried + 1, cx));
    })
    .detach();
}

/// Ghostex can't go on without a first window: says so in plain words and quits.
///
/// CDXC:PlatformSupport 2027-01-01 DECISION:
/// The user picked "Retry, then show a plain message" for GitHub #3626: right after Windows woke or its graphics driver restarted, the graphics card refused the first window for a moment, and Ghostex closed without a word.
fn no_first_window(error: &anyhow::Error) -> ! {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        eprintln!("Ghostex: the first window could not be opened: {error:#}");
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
        let title = wide("Ghostex");
        let body = wide(&ghostex_i18n::tr(
            "Ghostex couldn't open its window because the graphics card isn't ready.\n\nClose other programs that use a lot of graphics memory, or restart the computer, then open Ghostex again. Your chats keep running.",
        ));
        // On a thread of its own: the message's own loop would otherwise run the app's events while
        // the app is in the middle of this one.
        let shown = std::thread::spawn(move || {
            // SAFETY: both texts end with a zero and outlive the call, which returns when it is closed.
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    body.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONERROR,
                )
            };
        });
        let _ = shown.join();
        std::process::exit(1)
    }
    // Elsewhere the crash report says what happened.
    #[cfg(not(target_os = "windows"))]
    panic!("failed to open GPUI window: {error:#}")
}

/// Launch: every window open when the app last quit comes back where it was, the first one as the
/// lead and the key window; the others open behind it without taking focus.
pub(crate) fn open_saved_workspace_windows(cx: &mut App) {
    open_saved_windows(0, cx);
}

/// `tried`: how often the first window could not be opened before.
fn open_saved_windows(tried: usize, cx: &mut App) {
    let mut lead_window = None;
    for (index, slot) in saved_workspace_window_slots().into_iter().enumerate() {
        let lead = index == 0;
        let (window_bounds, display_id) = match restored_workspace_window_bounds(slot, cx) {
            Some((window_bounds, display_id)) => (window_bounds, Some(display_id)),
            None => (default_workspace_window_bounds(cx), None),
        };
        // Asked before the window opens and changes the answer.
        #[cfg(target_os = "linux")]
        let in_use = (display_id.is_some() && matches!(window_bounds, WindowBounds::Windowed(_)))
            .then(crate::linux_hyprland::usable_areas::workspace_in_use)
            .flatten();
        let mut options = workspace_window_options(window_bounds, display_id, cx);
        options.focus = lead;
        let opened =
            open_workspace_window(options, WorkspaceWindowStart::Restore { slot, lead }, cx);
        #[cfg(target_os = "linux")]
        if let (Some(in_use), Ok(window)) = (in_use, &opened) {
            let _ = window.update(cx, |_, window, _| {
                crate::app::window::screen_points::return_to(
                    window,
                    window_bounds.get_bounds(),
                    in_use,
                )
            });
        }
        if lead {
            match opened {
                Ok(window) => lead_window = Some(window),
                Err(error) => return try_first_window_again(tried, &error, cx),
            }
        }
    }
    write_workspace_windows_manifest();
    if let Some(lead_window) = lead_window {
        let _ = lead_window.update(cx, |_, window, _| window.activate_window());
    }
}

/// File > New Window: a window on the active window's project, cascaded from it.
pub(crate) fn open_new_workspace_window(cx: &mut App) {
    let source = active_workspace_window(cx);
    open_new_workspace_window_from(source, cx);
}

/// New Window from a command that knows which window it was used in (Quick Access, the sidebar's
/// More menu): the new window cascades from that one and opens on its project.
pub(crate) fn open_new_workspace_window_from(
    source: Option<(gpui::AnyWindowHandle, gpui::WeakEntity<GhostexGpuiApp>)>,
    cx: &mut App,
) {
    let workspace_id = source.as_ref().and_then(|(_, app)| {
        app.upgrade()
            .and_then(|app| app.read(cx).gx_store_window_workspace_id())
    });
    open_new_workspace_window_on(source, workspace_id, cx);
}

/// A New Window on `workspace_id` (`None` = the default workspace), cascaded from `source`. It
/// starts on `source`'s project only when it shows the same workspace; on another one it starts
/// the way switching to that workspace does (workspace_landing.rs).
pub(crate) fn open_new_workspace_window_on(
    source: Option<(gpui::AnyWindowHandle, gpui::WeakEntity<GhostexGpuiApp>)>,
    workspace_id: Option<String>,
    cx: &mut App,
) {
    let (frame, active_project_id) = source
        .and_then(|(handle, app)| {
            handle
                .update(cx, |_, window, cx| {
                    let frame = gpui_window_frame_state_from_window(window, cx);
                    let project = app.upgrade().and_then(|app| {
                        let app = app.read(cx);
                        app.shows_same_workspace_as(workspace_id.as_deref())
                            .then(|| {
                                app.sidebar_gxserver_presentation_focus_state
                                    .active_project_id
                                    .clone()
                            })
                            .flatten()
                    });
                    (frame, project)
                })
                .ok()
        })
        .unwrap_or((None, None));
    let (window_bounds, display_id) = cascaded_workspace_window_bounds(frame, cx)
        .map(|(window_bounds, display_id)| (window_bounds, Some(display_id)))
        .unwrap_or_else(|| (default_workspace_window_bounds(cx), None));
    let slot = allocate_workspace_window_slot();
    let start = WorkspaceWindowStart::New {
        slot,
        active_project_id,
        workspace_id,
    };
    match open_workspace_window(
        workspace_window_options(window_bounds, display_id, cx),
        start,
        cx,
    ) {
        Ok(_) => write_workspace_windows_manifest(),
        Err(error) => support_logs::append(
            support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.host.newWindowFailed",
            serde_json::json!({ "error": format!("{error:#}") }),
        ),
    }
}

/// The source frame moved down and to the right, kept on its display, and always windowed: a New
/// Window opened from a full-screen one should not take a new Space.
fn cascaded_workspace_window_bounds(
    frame: Option<GpuiWindowFrameState>,
    cx: &App,
) -> Option<(WindowBounds, gpui::DisplayId)> {
    let mut frame = frame?;
    frame.state = "windowed".to_string();
    frame.relative_origin_x += NEW_WINDOW_CASCADE_OFFSET;
    frame.relative_origin_y += NEW_WINDOW_CASCADE_OFFSET;
    restored_gpui_window_bounds_from_state(
        frame,
        GPUI_WINDOW_FRAME_MIN_WIDTH,
        GPUI_WINDOW_FRAME_MIN_HEIGHT,
        cx,
    )
}

/// The second look at menus that stayed open while `window` lost the focus
/// (`floating_reveal_took_focus_along`): with no window of Ghostex active by then, the user went to
/// another app, and they close as they would have.
#[cfg(target_os = "linux")]
fn close_menus_unless_focus_returns(window: &Window, cx: &mut gpui::Context<GhostexGpuiApp>) {
    let window = gpui::Window::window_handle(window);
    cx.spawn(async move |app, cx| {
        cx.background_executor()
            .timer(crate::app::floating_reveal::model::FLOATING_REVEAL_FOCUS_RETURNS)
            .await;
        let _ = window.update(cx, |_, window, cx| {
            if cx.active_window().is_some() {
                return;
            }
            let _ = app.update(cx, |app, cx| {
                if !app.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Resources) {
                    app.close_gpui_titlebar_popup(None, window, cx);
                }
                app.dismiss_native_sidebar_menu(cx);
            });
        });
    })
    .detach();
}

/// Opens one workspace window.
pub(crate) fn open_workspace_window(
    options: WindowOptions,
    start: WorkspaceWindowStart,
    cx: &mut App,
) -> anyhow::Result<gpui::WindowHandle<Root>> {
    let lead = start.lead();
    let slot = start.slot();
    let activate = options.focus;
    // A window the app reopens at launch reopens its sessions' own windows (app/session_popup/).
    let reopen_popups = matches!(start, WorkspaceWindowStart::Restore { .. });
    /*
    CDXC:CefRuntime 2026-06-14-13:10:
    CEF surfaces need an actual GPUI platform window before they attach native AppKit children. Create the GPUI window first, then let the CEF bridge wait for non-zero layout bounds before creating browser hosts. (CEF is optional since 2026-09-28: see app/helpers/web_runtime.rs.)

    CDXC:CefRuntime 2026-06-14-13:09:
    CEF startup must run after GPUI completes the first frame because initializing native Chromium children during root construction can stall the GPUI launch path without producing helper processes. The first frame only installs the listener that starts CEF when a web view is shown, then explicitly refreshes the window so the sidebar and browser elements enter the normal GPUI layout pass.
    */
    cx.open_window(options, move |window, cx| {
        // Capture places its button before the first frame.
        crate::app::app_zoom::set_display_scale(window);
        if activate {
            window.activate_window();
        }
        let view = GhostexGpuiApp::new_workspace_window(window, &start, false, cx)
            .expect("failed to create Ghostex app");
        view.update(cx, |app, _| app.restore_window_workspace(&start));
        let window_handle = gpui::Window::window_handle(window);
        register_workspace_window(
            window_handle,
            view.downgrade(),
            slot,
            gpui_window_frame_state_from_window(window, cx),
        );
        if lead {
            register_ghostex_gpui_main_menu_actions(view.downgrade(), window_handle, cx);
        }
        if activate {
            note_workspace_window_activated(window, false, cx);
            crate::app::gx_store::client_presence::note_user_interaction(cx);
        } else {
            cx.defer(refresh_ghostex_gpui_main_menus);
        }
        let view_for_cef = view.clone();
        window.on_next_frame(move |window, cx| {
            if lead {
                support_logs::append(
                    support_logs::GpuiSupportLog::HostLifecycle,
                    "gpui.host.firstFrame",
                    serde_json::json!({
                        "pid": std::process::id(),
                        "sinceLaunchMs": support_logs::ms_since_launch(),
                    }),
                );
                // What the sidebar showed on that frame (gx_store/local_last_seen.rs).
                let facts = view_for_cef.read(cx).gx_store_startup_sidebar_facts();
                support_logs::append_startup_timing("firstFrame", facts);
                // Warm system speech voices off the UI thread so Settings opens immediately.
                crate::app::read_aloud::warm_voice_options();
                // Register the vendored terminal Nerd Font faces after first paint so they don't
                // block pre-window startup. A Terminal view opening earlier registers them
                // synchronously on demand.
                cx.defer(|cx| {
                    crate::terminal_gpui_engine::register_gpui_terminal_engine_fonts(cx);
                });
                #[cfg(target_os = "linux")]
                crate::ui_fonts::warm_text_fonts(
                    &[
                        crate::app::native_chat::chat_text_look::CHAT_BODY_FONT,
                        crate::app::native_chat::chat_text_look::CHAT_MONO_FONT,
                    ],
                    cx,
                );
                crate::app::first_use::keep_after_first_frame();
                crate::app::native_docs::code_grammars::install(cx);
                crate::app::drawings::install(cx);
            }
            view_for_cef.update(cx, |app, cx| {
                if reopen_popups {
                    app.reopen_saved_session_popups(true, cx);
                }
                #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
                app.begin_deferred_cef_startup(cx);
                #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
                app.initialize_cef(cx);
            });
            window.refresh();
        });
        install_workspace_window_close_handler(view.downgrade(), window, cx);
        view.update(cx, |app, cx| {
            if lead {
                app.start_gpui_support_log_maintenance(cx);
                /*
                CDXC:ServerDaemon 2026-09-09 DECISION:
                User: do not show the "Loading sessions" toast when the app starts.
                */
                app.start_gpui_local_gxserver_bootstrap(false, cx);
            } else {
                // The lead starts gxserver; this window only connects to it.
                app.replay_sidebar_gxserver_bootstrap(cx);
                app.refresh_titlebar_accounts(cx);
                // The lead runs the updater; this window shows what it found (updater.rs).
                if let Some(lead) = lead_workspace_window(cx).and_then(|(_, lead)| lead.upgrade()) {
                    let lead = lead.read(cx);
                    let (available, downloading, progress) = (
                        lead.update_available,
                        lead.update_downloading,
                        lead.update_download_progress,
                    );
                    app.update_available = available;
                    app.update_downloading = downloading;
                    app.update_download_progress = progress;
                }
            }
            app.start_gpui_workspace_open_target_availability_scan(cx);
            if lead {
                app.start_gpui_updater(cx);
                app.start_gpui_spaceo_health_watch(cx);
                // The last run's crash, if it crashed (crash_report_modal_lifecycle.rs).
                app.offer_pending_crash_report(cx);
                app.tell_downgrade_story(cx);
                app.show_whats_new_once(cx);
                #[cfg(target_os = "linux")]
                app.offer_interface_scale_reset_for_display_scale(cx);
            }
            cx.on_app_quit(move |this, cx| {
                let wait = this.flush_gpui_quit_persistence(cx);
                persist_workspace_window_slot_frame(slot);
                #[cfg(target_os = "windows")]
                let editor_shutdown = {
                    static SHUTDOWN_SENT: std::sync::atomic::AtomicBool =
                        std::sync::atomic::AtomicBool::new(false);
                    if !SHUTDOWN_SENT.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        Some(
                            cx.background_executor()
                                .spawn(async { gpui_shutdown_idle_ghostex_editor_daemon() }),
                        )
                    } else {
                        None
                    }
                };
                async move {
                    wait.await;
                    #[cfg(target_os = "windows")]
                    if let Some(task) = editor_shutdown {
                        task.await;
                    }
                }
            })
            .detach();
        });
        view.update(cx, |_, cx| {
            record_opened_workspace_window_frame(slot, window, cx);
            super::owned_windows::follow_owner_window_frame(window, cx);
            #[cfg(target_os = "windows")]
            crate::app_icon_badge::watch_window(window);
            cx.observe_window_bounds(window, |app, window, cx| {
                app.main_window_bounds = window.bounds();
                app.main_window_display_id = window.display(cx).map(|display| display.id());
                super::owned_windows::follow_owner_window_frame(window, cx);
                #[cfg(target_os = "windows")]
                crate::app_icon_badge::refresh_for_display_scale();
                /*
                macOS delivers bounds observer callbacks for window events
                that do not actually change the frame (e.g. key/order
                churn when a child panel opens). Close the anchored
                titlebar dropdown only when the frame genuinely moved or
                resized, otherwise every dropdown open self-closed within
                one frame.
                */
                let change = note_workspace_window_frame(window, cx);
                if change == WorkspaceWindowFrameChange::Resized {
                    app.close_floating_windows_on_resize(window, cx);
                }
                if change != WorkspaceWindowFrameChange::Unchanged {
                    app.close_gpui_titlebar_popup(None, window, cx);
                }
            })
            .detach();
            #[cfg(target_os = "linux")]
            crate::app::helpers::follow_window_minimize_place(window, cx);
            cx.observe_window_activation(window, |app, window, cx| {
                app.sync_client_viewed_sessions(window, cx);
                if window.is_window_active() {
                    crate::app::gx_store::client_presence::note_user_interaction(cx);
                    // Scrollbars' System choice follows a system setting changed while away.
                    crate::app::scrollbar_system::refresh_system_scrollbars(cx);
                    // Text replacements added in System Settings apply once the user is back.
                    crate::app::text_replacements::refresh_text_replacements(cx);
                    // Refresh remote machine tabs and menu host facts immediately on window focus
                    // instead of waiting for the idle sidebar housekeeping cadence. Drop the 1s
                    // shared-settings read cache first so an external settings edit made while
                    // away is observed now rather than reused behind the 10s tab/menu-host caches.
                    crate::shared_settings::invalidate_shared_sidebar_settings_cache();
                    app.gx_store_sync_remote_clients(true, cx);
                    app.gx_store_poll_menu_host(true, cx);
                    // The computer whose project is on screen is where a terminal is opened next.
                    if let Some(project) = app
                        .agents_workspace_project_id
                        .as_deref()
                        .and_then(crate::app::helpers::gpui_remote_project_reference_from_project_id)
                    {
                        crate::app::helpers::remote::terminal_sign_in::gpui_want_remote_terminal_sign_in(
                            &project.remote_machine_id,
                        );
                    }
                }
                if !window.is_window_active() {
                    app.voice_agent_window_deactivated(cx);
                    app.dictate_hotkey_window_deactivated(window, cx);
                    // CDXC:Resources 2026-12-17 WHY:
                    // Keep the Resources popup open across brief OS focus shifts (such as Hyprland /
                    // macOS screenshot tools or inspecting a PID in a terminal); clicking back in
                    // the main Ghostex window or pressing Escape still closes it.
                    let menus_stay = app.floating_reveal_took_focus_along();
                    #[cfg(target_os = "linux")]
                    if menus_stay {
                        close_menus_unless_focus_returns(window, cx);
                    }
                    if !menus_stay
                        && !app.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Resources)
                    {
                        app.close_gpui_titlebar_popup(None, window, cx);
                    }
                    // A sidebar tooltip and the Main Hub card beside the sidebar go with the
                    // window's focus, so neither is left up while the user is in another app
                    // (CDXC:Chief 2026-12-06 in window/main_hub_card.rs).
                    gpui_component::Root::hide_tooltip(window, cx);
                    app.dismiss_main_hub_card(cx);
                    /*
                    CDXC:Sidebar 2026-08-02:
                    Pointer-moved events stop arriving once the window is
                    no longer active, so the last crossing the observer saw
                    may have been an enter. Report the pointer as outside
                    and close any open sidebar context menu, the same way
                    leaving for another app closes a native menu.

                    CDXC:Sidebar 2026-08-20:
                    Route the "outside" report through the AppKit observer
                    instead of writing the page flag here. This used to
                    call `dispatch_gpui_sidebar_pointer_inside(false)`
                    directly, which left the observer's cache saying
                    "inside" while the page said "false"; the next real
                    crossing back into the sidebar then matched the cache
                    and was dropped as redundant, so hovering a session row
                    showed neither the row background nor the hover-only
                    Close button until the pointer left the sidebar and
                    came back. Clicking a tab in the tab strip churns window
                    activation, which is why that click was the reliable way
                    to get into the broken state.
                    */
                    #[cfg(target_os = "macos")]
                    {
                        cef::report_sidebar_pointer_outside();
                        app.dispatch_gpui_sidebar_dismiss_context_menus(cx);
                    }
                    #[cfg(not(target_os = "macos"))]
                    if !menus_stay {
                        app.dismiss_native_sidebar_menu(cx);
                    }
                } else {
                    #[cfg(target_os = "macos")]
                    let source_focus = app.source_workarea_cef_menu_passthrough_active;
                    #[cfg(not(target_os = "macos"))]
                    let source_focus = false;
                    note_workspace_window_activated(window, source_focus, cx);
                    // What waited while the user was in another app opens now that they are back.
                    super::schedule_release_all_popups_held_for_return(cx);
                    crate::app::window::popup_dismissal::note_workspace_window_activation(
                        gpui::Window::window_handle(window).window_id(),
                        cx,
                    );
                    /*
                    CDXC:Sidebar 2026-08-20:
                    Coming back active is the other half: the pointer can
                    already be sitting on a session row, and a pointer that
                    does not move produces no event to recompute from, so
                    resolve the crossing from the real pointer location.
                    */
                    #[cfg(target_os = "macos")]
                    cef::refresh_sidebar_pointer_inside();
                }
            })
            .detach();
            // A click in a page of this window closes the popups drawn in it, as a click anywhere
            // else in the window does (popup_dismissal::PagePointerPress). The sidebar's menu
            // closes without handing focus back, so the page keeps the keyboard it was clicked for.
            cx.observe_global_in::<crate::app::window::popup_dismissal::PagePointerPress>(
                window,
                |app, window, cx| {
                    crate::app::gx_store::client_presence::note_user_interaction(cx);
                    let press =
                        *cx.global::<crate::app::window::popup_dismissal::PagePointerPress>();
                    let own_window = gpui::Window::window_handle(window).window_id();
                    if crate::app::window::popup_dismissal::page_press_closes_popups_in(
                        own_window, press,
                    ) {
                        app.dispatch_gpui_sidebar_dismiss_context_menus(cx);
                        app.close_gpui_titlebar_popup(None, window, cx);
                    }
                },
            )
            .detach();
        });
        cx.new(|cx| {
            // Transparent rather than unset, which would paint the theme's opaque
            // background: the app view's root paints the window's fill and follows window
            // glass, which this style (set once, here) could not.
            let root = Root::new(view, window, cx).bg(gpui::transparent_black());
            /*
            Ghostex owns an exact, non-overlapping Linux resize frame
            inside its main view. Disable gpui-component's generic
            shadow overlay there so resize input never extends across
            the workspace or embedded CEF children.
            */
            #[cfg(target_os = "linux")]
            let root = root.bordered(false);
            root
        })
    })
}
