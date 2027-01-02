/*
CDXC:AppModal 2026-09-15 WHY:
Standalone preview of the native GPUI app modals so their look can be checked
against the React Storybook stories without launching Ghostex. Run with:
    cargo run --release --bin native-modal-demo
Environment:
    GHOSTEX_NATIVE_MODAL_DEMO=export-transcript|go-back|header-more|custom-links|custom-link-dialog|crash-report|ghostex-way|updates-menu|start-menu|chief-row|notice-modal|gbot-team|new-gbot|new-bot|... (which modal; default export-transcript)
    GHOSTEX_NATIVE_MODAL_DEMO_THEME=dark|light                (default dark)
    GHOSTEX_NATIVE_MODAL_DEMO_SIDEBAR_THEME=dark-green|...    (a dark theme's text colours)
    GHOSTEX_NATIVE_MODAL_DEMO_CHROME=<rrggbb>                 (tint the modal from a theme chrome)
    GHOSTEX_NATIVE_MODAL_DEMO_GLASS=1                         (the frosted dialog palette, as under window glass)
    GHOSTEX_NATIVE_MODAL_DEMO_STATE=<per-modal state name>    (default: the opening state)
    GHOSTEX_NATIVE_MODAL_DEMO_LANGUAGE=<packages/i18n/locales/de.json>  (the words of that language)
    GHOSTEX_NATIVE_MODAL_DEMO_BACKGROUND=1                    (open without taking focus, for screenshots)
    GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT=<png>                  (any preview, built with
        --features modal-demo-snapshot: draw offscreen to <png> and quit;
        GHOSTEX_NATIVE_MODAL_DEMO_HOVER=<x>,<y> points at that spot first, for a tooltip;
        GHOSTEX_NATIVE_MODAL_DEMO_CLICKS=<x>,<y>;<x>,<y> clicks each spot in turn, for a click-through
            (`hover:<x>,<y>` in the list only points there, for a tooltip after the clicks);
            (GHOSTEX_NATIVE_MODAL_DEMO_CLICK_WAIT_MS=<ms> waits less than a second after each click,
            an entry `wait:<ms>` waits there);
        GHOSTEX_NATIVE_MODAL_DEMO_FILM=<dir> also saves about ten pictures a second while the clicks
            run, and `moves.txt` with when and where each click was, to make a film of it;
        GHOSTEX_NATIVE_MODAL_DEMO_KEYS=<key>,<key> then presses each key, for a typing check;
        on Linux GHOSTEX_NATIVE_MODAL_DEMO_HEADLESS=1 draws it with no window at all)
    GHOSTEX_EXPORT_MODAL_DEMO_PREFS=<file>                    (Export's saved choices)
Hosts simulate the daemon: a primary action answers after one second with a
fake success, or with a failure message when the state is `failed`. Closing
actions quit the demo.
*/
#![allow(dead_code)]
#[path = "../assets.rs"]
mod assets;
#[path = "../data_url_image.rs"]
mod data_url_image;
#[path = "../app/window/export_transcript_modal.rs"]
mod export_transcript_modal;
#[path = "../fold_motion.rs"]
mod fold_motion;
#[path = "../host_name.rs"]
mod host_name;
#[path = "../hotkey_label.rs"]
mod hotkey_label;
// Settings > Interface's Linux-only Display scale row reads what the app found at launch (#503).
#[cfg(target_os = "linux")]
#[path = "../linux_x11_scale.rs"]
mod linux_x11_scale;

/// The preview never hides `WAYLAND_DISPLAY` the way the app does (main.rs), so it inherited none.
#[cfg(target_os = "linux")]
pub(crate) fn linux_inherited_wayland_display() -> Option<&'static str> {
    None
}

/// Settings > Browser > Pages' "Draw web pages in the window" row reads what the app chose at
/// launch (cef/windowless_pages.rs); the preview opens no web pages, so nothing was chosen.
mod cef {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum WindowedReason {
        SoftwareGraphics,
    }

    pub(crate) fn windowed_reason() -> Option<WindowedReason> {
        None
    }

    pub(crate) fn windowless_saved_at_start() -> bool {
        false
    }
}

// The row's Restart Now button (app/actions.rs); the preview has no handler for it.
gpui::actions!(ghostex_gpui, [RestartGhostexGpui]);
#[path = "../app/window/native_modal_kit/mod.rs"]
mod native_modal_kit;
#[path = "../ui_fonts.rs"]
mod ui_fonts;
#[allow(dead_code)]
#[path = "../app/helpers/window_art_style.rs"]
mod window_art_style;
// DEMO-MODULES: one `#[path]` include per converted modal, plus its demo module under native_modal_demo/.
#[path = "../app/native_chat/account_switch_card_view.rs"]
mod account_switch_card_view;
#[path = "native_modal_demo/account_switch.rs"]
mod account_switch_demo;
#[path = "native_modal_demo/add_project.rs"]
mod add_project_demo;
#[path = "../app/window/add_project_modal/mod.rs"]
mod add_project_modal;
#[path = "native_modal_demo/agent_hooks_required.rs"]
mod agent_hooks_required_demo;
#[path = "../app/window/agent_hooks_required_modal.rs"]
mod agent_hooks_required_modal;
#[path = "native_modal_demo/agents_hub.rs"]
mod agents_hub_demo;
#[path = "../app/window/agents_hub/mod.rs"]
mod agents_hub_modal;
#[path = "native_modal_demo/browser_route_icon.rs"]
mod browser_route_icon_demo;
#[path = "native_modal_demo/chief_row.rs"]
mod chief_row_demo;
#[path = "../app/native_sidebar/chief_row_view.rs"]
mod chief_row_view;
#[path = "native_modal_demo/close_buttons.rs"]
mod close_buttons_demo;
#[path = "native_modal_demo/connect_app.rs"]
mod connect_app_demo;
#[path = "../app/window/connect_app_modal.rs"]
mod connect_app_modal;
#[path = "native_modal_demo/connect_device.rs"]
mod connect_device_demo;
#[path = "../app/window/connect_device_modal.rs"]
mod connect_device_modal;
#[path = "../app/window/coordinator_control.rs"]
mod coordinator_control;
#[path = "native_modal_demo/coordinator_control.rs"]
mod coordinator_control_demo;
#[path = "native_modal_demo/coordinator_details.rs"]
mod coordinator_details_demo;
#[path = "../app/window/coordinator_details_modal.rs"]
mod coordinator_details_modal;
#[path = "native_modal_demo/create_worktree.rs"]
mod create_worktree_demo;
#[path = "../app/window/create_worktree_modal.rs"]
mod create_worktree_modal;
#[path = "../app/window/custom_link_modal.rs"]
mod custom_link_modal;
#[path = "native_modal_demo/custom_links.rs"]
mod custom_links_demo;
#[path = "native_modal_demo/delayed_send.rs"]
mod delayed_send_demo;
#[path = "../app/window/delayed_send_modal.rs"]
mod delayed_send_modal;
#[path = "native_modal_demo/delete_worktree.rs"]
mod delete_worktree_demo;
#[path = "../app/window/delete_worktree_modal.rs"]
mod delete_worktree_modal;
#[path = "native_modal_demo/downgrade.rs"]
mod downgrade_demo;
#[path = "../app/window/downgrade_modal/mod.rs"]
mod downgrade_modal;
#[path = "../app/window/easy_fallback.rs"]
mod easy_fallback;
#[path = "native_modal_demo/extension_menu.rs"]
mod extension_menu_demo;
#[path = "native_modal_demo/feedback_parts.rs"]
mod feedback_modal;
#[path = "native_modal_demo/flow_hello.rs"]
mod flow_hello_demo;
#[path = "../app/window/flow_hello_modal/mod.rs"]
mod flow_hello_modal;
/// A GBot's face, which project_tile.rs draws for its project.
#[allow(dead_code)]
#[path = "../app/native_sidebar/gbot_face.rs"]
mod gbot_face;
#[path = "native_modal_demo/gbot_settings.rs"]
mod gbot_settings_demo;
#[path = "../app/window/gbot_settings_modal/mod.rs"]
mod gbot_settings_modal;
#[path = "native_modal_demo/gbot_team.rs"]
mod gbot_team_demo;
#[path = "../app/window/gbot_team_modal/mod.rs"]
mod gbot_team_modal;
#[path = "native_modal_demo/ghostex_way.rs"]
mod ghostex_way_demo;
#[path = "../app/window/ghostex_way_modal/mod.rs"]
mod ghostex_way_modal;
#[path = "native_modal_demo/header_more.rs"]
mod header_more_demo;
#[path = "native_modal_demo/hex_setup.rs"]
mod hex_setup_demo;
#[path = "../app/window/hex_setup_modal.rs"]
mod hex_setup_modal;
#[path = "native_modal_demo/hey_ghostex_setup.rs"]
mod hey_ghostex_setup_demo;
#[path = "../app/window/hey_ghostex_setup_modal.rs"]
mod hey_ghostex_setup_modal;
/// The project icons of Settings > Projects; project_tile.rs reads `super::images`.
#[allow(dead_code)]
#[path = "../app/native_sidebar/images.rs"]
mod images;
#[allow(dead_code)]
#[path = "../app/window/menu_press.rs"]
mod menu_press;
#[path = "native_modal_demo/missing_project_folder.rs"]
mod missing_project_folder_demo;
#[path = "../app/window/missing_project_folder_modal.rs"]
mod missing_project_folder_modal;
#[path = "native_modal_demo/native_mode_intro.rs"]
mod native_mode_intro_demo;
#[path = "../app/window/native_mode_intro_modal.rs"]
mod native_mode_intro_modal;
#[path = "native_modal_demo/new_bot.rs"]
mod new_bot_demo;
#[path = "../app/window/new_bot_modal.rs"]
mod new_bot_modal;
#[path = "native_modal_demo/new_coordinator.rs"]
mod new_coordinator_demo;
#[path = "../app/window/new_coordinator_modal.rs"]
mod new_coordinator_modal;
#[path = "native_modal_demo/new_gbot.rs"]
mod new_gbot_demo;
#[path = "../app/window/new_gbot_modal.rs"]
mod new_gbot_modal;
#[path = "../app/window/notice_modal.rs"]
mod notice_modal;
#[path = "native_modal_demo/notice_modal.rs"]
mod notice_modal_demo;
#[path = "../app/window/onboarding/mod.rs"]
mod onboarding;
#[path = "native_modal_demo/onboarding.rs"]
mod onboarding_demo;
#[path = "../app/window/page_band_geometry.rs"]
mod page_band_geometry;
#[path = "native_modal_demo/page_window_band.rs"]
mod page_window_band_demo;
#[path = "../app/window/visual_page_modal/busy_screen.rs"]
mod page_window_busy_card;
#[path = "native_modal_demo/page_window_busy.rs"]
mod page_window_busy_demo;
#[path = "native_modal_demo/page_window_menu.rs"]
mod page_window_menu_demo;
#[path = "../app/window/visual_page_modal/more_menu_panel.rs"]
mod page_window_menu_panel;
#[path = "native_modal_demo/permission_guide.rs"]
mod permission_guide_demo;
#[path = "../app/os_integration/permission_guide/tag.rs"]
mod permission_guide_tag;
#[path = "../app/window/popup_dismissal.rs"]
mod popup_dismissal;
#[allow(dead_code)]
#[path = "../app/native_sidebar/project_tile.rs"]
mod project_tile;
#[path = "native_modal_demo/remote_gxserver_install.rs"]
mod remote_gxserver_install_demo;
#[path = "../app/window/remote_gxserver_install_modal.rs"]
mod remote_gxserver_install_modal;
#[path = "native_modal_demo/remote_screen.rs"]
mod remote_screen;
#[path = "native_modal_demo/remote_screen_bar.rs"]
mod remote_screen_bar_demo;
#[path = "../app/window/remote_screen/shared_bar.rs"]
mod remote_screen_shared_bar;
#[path = "native_modal_demo/remove_getting_started.rs"]
mod remove_getting_started_demo;
#[path = "../app/window/remove_getting_started_modal.rs"]
mod remove_getting_started_modal;
#[path = "native_modal_demo/rename_session.rs"]
mod rename_session_demo;
#[path = "../app/window/rename_session_modal.rs"]
mod rename_session_modal;
#[path = "native_modal_demo/rename_worktree.rs"]
mod rename_worktree_demo;
#[path = "../app/window/rename_worktree_modal.rs"]
mod rename_worktree_modal;
#[path = "../app/window/round_close_button.rs"]
mod round_close_button;
#[path = "native_modal_demo/security_upgrade.rs"]
mod security_upgrade_demo;
#[path = "../app/window/security_upgrade_modal.rs"]
mod security_upgrade_modal;
#[path = "native_modal_demo/session_note.rs"]
mod session_note_demo;
#[path = "../app/window/session_note_modal.rs"]
mod session_note_modal;
#[path = "native_modal_demo/settings.rs"]
mod settings_demo;
#[path = "../app/window/settings_modal/mod.rs"]
mod settings_modal;
#[path = "native_modal_demo/theme_modals_showcase.rs"]
mod theme_modals_showcase_demo;
#[path = "../app/window/work_kinds.rs"]
mod work_kinds;
// The chat header's Share popover (Ghostex Collab), drawn from the app's own view.
#[path = "native_modal_demo/share_link_popover.rs"]
mod share_link_popover_demo;
/// The Share window's own drawing; the preview only gives it made-up states.
#[allow(dead_code)]
#[path = "../app/window/share_link_popover/view.rs"]
mod share_link_view;
#[path = "native_modal_demo/share_popover.rs"]
mod share_popover_demo;
#[path = "../app/window/share_popover_view.rs"]
mod share_popover_view;
// The work area header's jobs button and popover, drawn from the app's own view.
#[path = "native_modal_demo/automation_dialog.rs"]
mod automation_dialog_demo;
#[path = "native_modal_demo/crash_report_core.rs"]
mod crash_report_core;
#[path = "native_modal_demo/crash_report.rs"]
mod crash_report_demo;
#[path = "../app/window/crash_report_modal.rs"]
mod crash_report_modal;
#[path = "native_modal_demo/go_back.rs"]
mod go_back_demo;
#[path = "../app/window/go_back_modal.rs"]
mod go_back_modal;
#[path = "native_modal_demo/jobs_popover.rs"]
mod jobs_popover_demo;
#[path = "../app/window/jobs_popover_view.rs"]
mod jobs_popover_view;
#[path = "native_modal_demo/space_editor.rs"]
mod space_editor_demo;
#[path = "../app/window/space_editor_modal.rs"]
mod space_editor_modal;
#[path = "native_modal_demo/start_menu_click.rs"]
mod start_menu_click_demo;
#[path = "native_modal_demo/start_menu.rs"]
mod start_menu_demo;
#[path = "native_modal_demo/update_available.rs"]
mod update_available_demo;
// The top bar's Updates button and list: `app` holds the stand-ins its rows file reads.
#[path = "native_modal_demo/updates_menu_app.rs"]
mod app;
#[path = "../app/window/release_notice.rs"]
mod release_notice;
/// The Resources pop-up, drawn from the app's own titlebar_panels/resources.rs.
#[path = "native_modal_demo/resources_popup.rs"]
mod resources_popup_demo;
#[path = "../app/window/update_available_modal.rs"]
mod update_available_modal;
#[path = "native_modal_demo/updates_menu.rs"]
mod updates_menu_demo;
/// An account usage pop-up, drawn from the app's own account_usage files.
#[path = "native_modal_demo/usage_popup.rs"]
mod usage_popup_demo;
#[path = "../whats_new/news.rs"]
mod whats_new;
#[path = "native_modal_demo/whats_new.rs"]
mod whats_new_demo;
#[path = "../app/window/whats_new_modal.rs"]
mod whats_new_modal;
/// The pop-up's "Updated 45s ago" reads ISO times through notification_feed/mod.rs.
pub(crate) use usage_popup_demo::notification_feed;
pub(crate) use usage_popup_demo::prelude::*;
/// Usage's Cost view while its computers are read, drawn from the app's own render.rs and data.rs.
#[allow(dead_code)]
#[path = "native_modal_demo/usage_loading.rs"]
mod usage_loading_demo;
/// The voice panel's confirm card reads `super::controls` and `super::rows`, as in the panel.
#[path = "../app/voice_agent/panel_confirm_card.rs"]
mod voice_confirm_card;
#[path = "../app/voice_agent/panel_controls.rs"]
mod voice_panel_controls;
use voice_panel_controls as controls;
#[allow(dead_code)]
#[path = "../app/voice_agent/rows.rs"]
mod rows;
#[path = "native_modal_demo/voice_panel.rs"]
mod voice_panel_demo;
/// The panel's size limits, the voice list's scroll and the Scroll to bottom pill, as in the panel.
#[allow(dead_code)]
#[path = "../app/voice_agent/panel_layout.rs"]
mod voice_panel_layout;
#[path = "native_modal_demo/web_runtime_prompt.rs"]
mod web_runtime_prompt_demo;
#[path = "../app/window/web_runtime_prompt_modal.rs"]
mod web_runtime_prompt_modal;

use export_transcript_modal::*;
use gpui::{
    App, AppContext as _, Bounds, Entity, Render, Styled as _, WindowBounds, WindowHandle,
    WindowOptions, point, px, size,
};
use gpui_component::Root;
use native_modal_kit::ModalPalette;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const FAKE_PATH: &str = "/Users/you/Library/Application Support/ghostex/exports/fix-hookless-agent-modal-g04t1-20260915-081928.md";

fn env(name: &str) -> String {
    std::env::var(name)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

struct DemoEnv {
    modal: String,
    state: String,
    palette: ModalPalette,
}

impl DemoEnv {
    fn read() -> Self {
        let modal = env("GHOSTEX_NATIVE_MODAL_DEMO");
        use_language();
        Self {
            modal: if modal.is_empty() {
                "export-transcript".to_string()
            } else {
                modal
            },
            state: env("GHOSTEX_NATIVE_MODAL_DEMO_STATE"),
            palette: demo_palette(),
        }
    }
}

/// `GHOSTEX_NATIVE_MODAL_DEMO_LANGUAGE=<packages/i18n/locales/de.json>`: the preview speaks the
/// language of that file, as it is in the working copy.
fn use_language() {
    let Some(path) = std::env::var_os("GHOSTEX_NATIVE_MODAL_DEMO_LANGUAGE") else {
        return;
    };
    let path = std::path::PathBuf::from(path);
    let language = path
        .file_stem()
        .and_then(|code| ghostex_i18n::Language::from_code(&code.to_string_lossy()));
    let lines = std::fs::read_to_string(&path).ok().and_then(|text| {
        serde_json::from_str::<std::collections::BTreeMap<String, String>>(&text).ok()
    });
    let (Some(language), Some(lines)) = (language, lines) else {
        eprintln!("no language file: {}", path.display());
        return;
    };
    let table: serde_json::Map<String, serde_json::Value> = lines
        .into_iter()
        .map(|(english, line)| (ghostex_i18n::string_key(&english), line.into()))
        .collect();
    let table = serde_json::Value::Object(table).to_string();
    match ghostex_i18n::install_table(language, "preview", &table) {
        Ok(_) => _ = ghostex_i18n::set_language(language),
        Err(error) => eprintln!("{error}"),
    }
}

/// The demo's palette: `GHOSTEX_NATIVE_MODAL_DEMO_THEME`, plus
/// `GHOSTEX_NATIVE_MODAL_DEMO_SIDEBAR_THEME=dark-green|dark-blue|...` (a dark theme's text colours)
/// and `GHOSTEX_NATIVE_MODAL_DEMO_CHROME=<rrggbb>` (the theme chrome the app tints modals from), so
/// the theme colours of Settings > Interface can be previewed.
fn demo_palette() -> ModalPalette {
    let sidebar_theme = env("GHOSTEX_NATIVE_MODAL_DEMO_SIDEBAR_THEME");
    let palette = ModalPalette::resolve(
        env("GHOSTEX_NATIVE_MODAL_DEMO_THEME") == "light",
        (!sidebar_theme.is_empty()).then_some(sidebar_theme.as_str()),
    );
    let palette = match u32::from_str_radix(
        env("GHOSTEX_NATIVE_MODAL_DEMO_CHROME").trim_start_matches('#'),
        16,
    ) {
        Ok(chrome) => palette.tinted(gpui::rgb(chrome)),
        Err(_) => palette,
    };
    // The form dialogs' palette under window glass: the surface at the macOS frosted alpha (75%
    // light, 60% dark, helpers/window_glass.rs), over whatever the snapshot is laid on.
    if env("GHOSTEX_NATIVE_MODAL_DEMO_GLASS") == "1" {
        let alpha = if palette.light { 0.75 } else { 0.6 };
        return palette.frosted_dialog(native_modal_kit::rgba_of(palette.surface, alpha));
    }
    palette
}

/// Opens one modal window the way the app does: centered, borderless, at the
/// modal's first-frame size, with a gpui-component `Root` as the window root.
fn open_modal_window<V: Render>(
    width: f32,
    initial_height: f32,
    build: impl FnOnce(&mut gpui::Window, &mut App) -> Entity<V>,
    cx: &mut App,
) -> (WindowHandle<Root>, Entity<V>) {
    let window_size = size(px(width), px(initial_height));
    // GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT=<png> (with --features modal-demo-snapshot) draws any
    // preview in a window far off every screen, writes its frame after
    // GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT_WAIT ms (2500) and quits, as updates_menu.rs does for its own.
    let snapshot = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT").unwrap_or_default();
    let snapshot = snapshot.trim().to_string();
    let bounds = if !snapshot.is_empty() {
        Bounds::new(point(px(-10000.0), px(-10000.0)), window_size)
    } else {
        cx.primary_display()
            .map(|display| Bounds::centered_at(display.bounds().center(), window_size))
            .unwrap_or_else(|| Bounds::new(point(px(240.0), px(160.0)), window_size))
    };
    // GHOSTEX_NATIVE_MODAL_DEMO_BACKGROUND=1 opens the window without taking
    // focus, so an agent can screenshot it while the user keeps typing elsewhere.
    let background = env("GHOSTEX_NATIVE_MODAL_DEMO_BACKGROUND") == "1" || !snapshot.is_empty();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        focus: !background,
        show: true,
        is_resizable: false,
        is_minimizable: false,
        titlebar: None,
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let slot: Rc<RefCell<Option<Entity<V>>>> = Rc::new(RefCell::new(None));
    let out = slot.clone();
    let window = cx
        .open_window(options, move |window, cx| {
            window.set_window_title("");
            if !background {
                window.activate_window();
            }
            let view = build(window, cx);
            *out.borrow_mut() = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx).bg(gpui::transparent_black()))
        })
        .expect("open the demo window");
    let view = slot.borrow_mut().take().expect("the demo view");
    if !snapshot.is_empty() {
        snapshot_after_wait(window, snapshot, cx);
    } else if background {
        keep_drawing(window, cx);
    }
    (window, view)
}

/// A preview opened without focus belongs to an app macOS never activates, so its window is never
/// reported visible and gpui never starts its display link: it draws the frames AppKit asks for
/// while showing it, then nothing, and whatever lands later (an image gpui decodes in the
/// background, a reply the preview fakes) stays off screen. Asking AppKit to display the view
/// draws a frame through the same path, so the preview asks a few times a second.
fn keep_drawing(window: WindowHandle<Root>, cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let drawn = cx.update_window(window.into(), |_, window, _| {
                request_view_display(window);
            });
            if drawn.is_err() {
                break;
            }
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn request_view_display(window: &gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{c_char, c_void};
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend();
    }
    // gpui's own `Window::window_handle` is a different handle.
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: `ns_view` is the live NSView of this gpui window, read on the main thread, and
    // `setNeedsDisplay:` takes one BOOL.
    unsafe {
        let send: unsafe extern "C" fn(*mut c_void, *const c_void, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        send(
            handle.ns_view.as_ptr(),
            sel_registerName(c"setNeedsDisplay:".as_ptr()),
            true,
        );
    }
}

/// Other platforms keep drawing an unfocused window.
#[cfg(not(target_os = "macos"))]
fn request_view_display(_window: &gpui::Window) {}

#[cfg(feature = "modal-demo-snapshot")]
fn snapshot_after_wait(window: WindowHandle<Root>, path: String, cx: &mut App) {
    let wait = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT_WAIT")
        .ok()
        .and_then(|ms| ms.trim().parse::<u64>().ok())
        .unwrap_or(2500);
    // GHOSTEX_NATIVE_MODAL_DEMO_HOVER=<x>,<y>: point there before drawing, for a hover or tooltip.
    let hover = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_HOVER")
        .ok()
        .and_then(|spot| {
            let (x, y) = spot.split_once(',')?;
            Some(point(
                px(x.trim().parse().ok()?),
                px(y.trim().parse().ok()?),
            ))
        });
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(wait))
            .await;
        if let Some(position) = hover {
            // Through the plain window handle: a typed update would hold the root the event reads.
            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: gpui::Modifiers::default(),
                    }),
                    cx,
                );
                window.refresh();
            });
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
        }
        let film = std::env::var_os("GHOSTEX_NATIVE_MODAL_DEMO_FILM").map(std::path::PathBuf::from);
        let began = std::time::Instant::now();
        if let Some(folder) = film.clone() {
            film_window(window, folder, began, cx);
        }
        // GHOSTEX_NATIVE_MODAL_DEMO_CLICKS=<x>,<y>;<x>,<y>…: left-click each point in turn (a
        // second apart) before drawing, for a click-through check (a tile, then Back). An entry
        // `key:<key>` presses that key at its place in the list (click a field, type, click Send),
        // and `hover:<x>,<y>` only points there (a tooltip on a page the clicks opened).
        let steps: Vec<(Result<gpui::Point<gpui::Pixels>, String>, bool)> =
            std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_CLICKS")
                .unwrap_or_default()
                .split(';')
                .filter_map(|spot| {
                    if let Some(key) = spot.strip_prefix("key:") {
                        return Some((Err(key.to_string()), false));
                    }
                    if spot.starts_with("wait:") {
                        return Some((Err(spot.to_string()), false));
                    }
                    let (spot, hover_only) = match spot.strip_prefix("hover:") {
                        Some(spot) => (spot, true),
                        None => (spot, false),
                    };
                    let (x, y) = spot.split_once(',')?;
                    Some((
                        Ok(point(
                            px(x.trim().parse().ok()?),
                            px(y.trim().parse().ok()?),
                        )),
                        hover_only,
                    ))
                })
                .collect();
        for (step, hover_only) in steps {
            if let Err(wait) = &step
                && let Some(ms) = wait.strip_prefix("wait:")
            {
                let ms = ms.trim().parse().unwrap_or(1000);
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(ms))
                    .await;
                continue;
            }
            if let (Some(folder), Ok(position)) = (&film, &step) {
                use std::io::Write as _;
                let (x, y) = (f32::from(position.x), f32::from(position.y));
                let kind = if hover_only { "point" } else { "click" };
                let _ = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(folder.join("moves.txt"))
                    .and_then(|mut file| {
                        writeln!(file, "{} {kind} {x} {y}", began.elapsed().as_millis())
                    });
            }
            let position = match step {
                Ok(position) if hover_only => {
                    let _ = cx.update_window(window.into(), |_, window, cx| {
                        window.dispatch_event(
                            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                position,
                                pressed_button: None,
                                modifiers: gpui::Modifiers::default(),
                            }),
                            cx,
                        );
                        window.refresh();
                    });
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1500))
                        .await;
                    continue;
                }
                Ok(position) => position,
                Err(key) => {
                    let _ = cx.update_window(window.into(), |_, window, cx| {
                        press_demo_key(window, key, cx)
                    });
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                    continue;
                }
            };
            let _ = cx.update_window(window.into(), |_, window, cx| {
                let modifiers = gpui::Modifiers::default();
                window.dispatch_event(
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers,
                    }),
                    cx,
                );
                window.dispatch_event(
                    gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                        button: gpui::MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                window.dispatch_event(
                    gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                        button: gpui::MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                    }),
                    cx,
                );
                window.refresh();
            });
            // GHOSTEX_NATIVE_MODAL_DEMO_CLICK_WAIT_MS=<ms> (default 1000): a shorter wait catches
            // a transition mid-way (Settings > Sidebar's preview folding a part away).
            let wait = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_CLICK_WAIT_MS")
                .ok()
                .and_then(|ms| ms.trim().parse().ok())
                .unwrap_or(1000);
            cx.background_executor()
                .timer(std::time::Duration::from_millis(wait))
                .await;
        }
        // GHOSTEX_NATIVE_MODAL_DEMO_KEYS=<key>,<key>…: press each key in turn after the clicks (a
        // letter types itself; `escape`, `enter` and the like are named), for a typing check.
        let keys: Vec<String> = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_KEYS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_string)
            .collect();
        for key in keys {
            let _ = cx.update_window(window.into(), |_, window, cx| {
                press_demo_key(window, key, cx)
            });
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1000))
                .await;
        }
        // The window is off every screen, so macOS gives it no frames: draw the last one here. The
        // headless window doesn't report a resize either, so a dialog that fitted itself reads its
        // new size first, and once more for a fit that this draw asked for.
        for _ in 0..2 {
            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.bounds_changed(cx);
                window.draw(cx).clear(cx);
            });
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
        }
        let _ = window.update(cx, |_, window, _| match window.render_to_image() {
            Ok(image) => match image.save(&path) {
                Ok(()) => eprintln!("wrote {path}"),
                Err(error) => eprintln!("couldn't write {path}: {error}"),
            },
            Err(error) => eprintln!("couldn't draw the snapshot: {error}"),
        });
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Saves what the window shows about ten times a second, named by the milliseconds since `began`.
#[cfg(feature = "modal-demo-snapshot")]
fn film_window(
    window: WindowHandle<Root>,
    folder: std::path::PathBuf,
    began: std::time::Instant,
    cx: &mut gpui::AsyncApp,
) {
    cx.spawn(async move |cx| {
        let mut saving = Vec::new();
        loop {
            let drawn = cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                window.render_to_image()
            });
            let Ok(image) = drawn else {
                return;
            };
            if let Ok(image) = image {
                let file = folder.join(format!("{:07}.png", began.elapsed().as_millis()));
                // Its own thread: headless, the background executor is this thread too.
                saving.retain(|thread: &std::thread::JoinHandle<()>| !thread.is_finished());
                if saving.len() < 6 {
                    saving.push(std::thread::spawn(move || {
                        let _ = image.save(file);
                    }));
                }
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(80))
                .await;
        }
    })
    .detach();
}

/// Presses `key` in the preview as gpui's own tests do, so a character reaches a focused text
/// field: a single character types itself (`space` types a space); `escape`, `enter` and the
/// like are named.
#[cfg(feature = "modal-demo-snapshot")]
fn press_demo_key(window: &mut gpui::Window, key: String, cx: &mut App) {
    let os = cx.platform_info().os;
    let Ok(keystroke) = gpui::Keystroke::parse_with_os(&key, os) else {
        eprintln!("unknown key {key:?}");
        return;
    };
    window.dispatch_keystroke(keystroke, cx);
    window.refresh();
}

#[cfg(not(feature = "modal-demo-snapshot"))]
fn snapshot_after_wait(_window: WindowHandle<Root>, _path: String, cx: &mut App) {
    eprintln!("snapshots need: cargo build --bin native-modal-demo --features modal-demo-snapshot");
    cx.quit();
}

/// `open_modal_window` for the large panel modals (Settings, Agents Hub, Commit Changes, File
/// Diff), which the app opens 10% bigger than their base frame.
fn open_large_modal_window<V: Render>(
    width: f32,
    height: f32,
    build: impl FnOnce(&mut gpui::Window, &mut App) -> Entity<V>,
    cx: &mut App,
) -> (WindowHandle<Root>, Entity<V>) {
    let (width, height) = native_modal_kit::large_panel_modal_size(width, height);
    open_modal_window(width, height, build, cx)
}

/// `open_modal_window` for the Settings dialog, which the app opens 20% bigger than the other
/// large panels (CDXC:Settings 2026-10-14 in app/model/app_modal_kind.rs).
fn open_settings_dialog_window<V: Render>(
    width: f32,
    height: f32,
    build: impl FnOnce(&mut gpui::Window, &mut App) -> Entity<V>,
    cx: &mut App,
) -> (WindowHandle<Root>, Entity<V>) {
    let (width, height) = native_modal_kit::settings_dialog_modal_size(width, height);
    open_modal_window(width, height, build, cx)
}

fn deliver_export_result(
    window: WindowHandle<Root>,
    view: Entity<GpuiExportTranscriptModalWindow>,
    ok: bool,
    cx: &mut App,
) {
    let _ = window.update(cx, |_root, _window, cx| {
        view.update(cx, |modal, cx| {
            if ok {
                modal.receive_result(true, Some(FAKE_PATH.to_string()), true, None, None, cx);
            } else {
                modal.receive_result(
                    false,
                    None,
                    false,
                    None,
                    Some("This session has no transcript yet. Send a prompt first.".to_string()),
                    cx,
                );
            }
        });
    });
}

fn open_export_transcript(demo: &DemoEnv, cx: &mut App) {
    let slot: Rc<RefCell<Option<(WindowHandle<Root>, Entity<GpuiExportTranscriptModalWindow>)>>> =
        Rc::new(RefCell::new(None));
    let host_slot = slot.clone();
    let fail = demo.state == "failed";
    let host: ExportTranscriptModalHost = Rc::new(move |command, cx: &mut App| match command {
        ExportTranscriptModalCommand::RunExport {
            include,
            last_turns,
        } => {
            eprintln!(
                "run export: commands={} patches={} reasoning={} last_turns={last_turns:?}",
                include.commands, include.patches, include.reasoning
            );
            let slot = host_slot.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let target = slot.borrow().clone();
                if let Some((window, view)) = target {
                    cx.update(|cx| deliver_export_result(window, view, !fail, cx));
                }
            })
            .detach();
        }
        // A 120-turn conversation of about 3.6 KB a turn, a little more with each switch on.
        ExportTranscriptModalCommand::CountTurns(include) => {
            let slot = host_slot.clone();
            cx.defer(move |cx| {
                let open = slot.borrow().clone();
                if let Some((window, view)) = open {
                    let _ = window.update(cx, |_, _window, cx| {
                        view.update(cx, |modal, cx| {
                            let turn = 3_600
                                + 900 * usize::from(include.commands)
                                + 600 * usize::from(include.patches)
                                + 400 * usize::from(include.reasoning);
                            let sizes: Vec<usize> = (1..=120).map(|n| n * turn).collect();
                            modal.set_turn_count(
                                include,
                                ExportTranscriptTurnCount::Counted {
                                    turns: 120,
                                    whole_bytes: 120 * turn,
                                    last_turns_bytes: sizes,
                                },
                                cx,
                            );
                        })
                    });
                }
            });
        }
        ExportTranscriptModalCommand::Cancel => {
            eprintln!("cancel");
            cx.quit();
        }
        ExportTranscriptModalCommand::Reveal => {
            eprintln!("reveal");
            cx.quit();
        }
        ExportTranscriptModalCommand::PathCopied => eprintln!("path copied (copy feedback)"),
    });
    let config = ExportTranscriptModalConfig {
        palette: demo.palette,
        // A saved prefs file, to draw what a user comes back to.
        prefs_path: Some(env("GHOSTEX_EXPORT_MODAL_DEMO_PREFS"))
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from),
    };
    let (window, view) = open_modal_window(
        EXPORT_TRANSCRIPT_MODAL_WIDTH,
        EXPORT_TRANSCRIPT_MODAL_INITIAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| GpuiExportTranscriptModalWindow::new(config, host, window, cx))
        },
        cx,
    );
    *slot.borrow_mut() = Some((window, view.clone()));
    if demo.state == "done" || demo.state == "failed" {
        let ok = demo.state == "done";
        cx.defer(move |cx| deliver_export_result(window, view, ok, cx));
    }
}

fn main() {
    // It is set up by variables only. A call with `--help` is a question, not a wish for a window.
    if std::env::args_os().len() > 1 {
        eprintln!(
            "native-modal-demo takes no arguments: see the top of src/bin/native_modal_demo.rs"
        );
        std::process::exit(2);
    }
    let demo = DemoEnv::read();
    #[cfg(all(feature = "modal-demo-snapshot", target_os = "linux"))]
    if env("GHOSTEX_NATIVE_MODAL_DEMO_HEADLESS") == "1" {
        headless_snapshot(&demo);
        return;
    }
    gpui_platform::application()
        .with_assets(assets::GhostexAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            ui_fonts::register(cx);
            if !open_demo(&demo, cx) {
                cx.quit();
                return;
            }
            app::helpers::apply_gpui_component_theme(demo.palette.light, cx);
            // A background or snapshot run never takes focus from the app the user is typing in.
            if env("GHOSTEX_NATIVE_MODAL_DEMO_BACKGROUND") != "1"
                && env("GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT").is_empty()
            {
                cx.activate(true);
            }
        });
}

/// CDXC:AppModal 2026-11-29 WHY: on Linux a snapshot window can't be read back and a test compositor needs a working GPU, so `GHOSTEX_NATIVE_MODAL_DEMO_HEADLESS=1` draws the preview with gpui's headless renderer instead: no window on any display, and software Vulkan works (`VK_ICD_FILENAMES` naming SwiftShader's ICD). It runs on gpui's test clock, which this loop advances in step with real time, so a forwarded reply lands when it would in the app.
#[cfg(all(feature = "modal-demo-snapshot", target_os = "linux"))]
fn headless_snapshot(demo: &DemoEnv) {
    let path = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT").unwrap_or_default();
    let path = std::path::PathBuf::from(path.trim());
    if path.as_os_str().is_empty() {
        eprintln!("a headless run needs GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT=<png>");
        return;
    }
    let _ = std::fs::remove_file(&path);
    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        std::sync::Arc::new(assets::GhostexAssets),
        gpui_platform::current_headless_renderer,
    );
    cx.allow_parking();
    let opened = cx.update(|cx| {
        gpui_component::init(cx);
        ui_fonts::register(cx);
        let opened = open_demo(demo, cx);
        app::helpers::apply_gpui_component_theme(demo.palette.light, cx);
        opened
    });
    if !opened {
        return;
    }
    for _ in 0..1200 {
        cx.run_until_parked();
        if path.exists() {
            return;
        }
        cx.advance_clock(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!("no snapshot after 60s of preview time");
}

/// Opens the preview `demo` names; false for an unknown one.
fn open_demo(demo: &DemoEnv, cx: &mut App) -> bool {
    match demo.modal.as_str() {
        "export-transcript" => open_export_transcript(&demo, cx),
        // DEMO-ARMS: one arm per converted modal.
        "account-switch" => account_switch_demo::open(&demo, cx),
        "theme-modals" => theme_modals_showcase_demo::open(&demo, cx),
        "add-project" => add_project_demo::open(&demo, cx),
        "go-back" => go_back_demo::open(&demo, cx),
        "crash-report" => crash_report_demo::open(&demo, cx),
        "update-available" => update_available_demo::open(&demo, cx),
        "whats-new" => whats_new_demo::open(&demo, cx),
        "downgrade" => downgrade_demo::open(&demo, cx),
        "notice-modal" => notice_modal_demo::open(&demo, cx),
        "remote-screen-bar" => remote_screen_bar_demo::open(&demo, cx),
        "updates-menu" => updates_menu_demo::open(&demo, cx),
        "usage-loading" => usage_loading_demo::open(&demo, cx),
        "usage-popup" => usage_popup_demo::open(&demo, cx),
        "resources-popup" => resources_popup_demo::open(&demo, cx),
        "share-popover" => share_popover_demo::open(&demo, cx),
        "share-link-popover" => share_link_popover_demo::open(&demo, cx),
        "share-inbox-ping" => share_link_popover_demo::open_inbox_ping(&demo, cx),
        "share-transcript-card" => share_link_popover_demo::open_transcript_card(&demo, cx),
        "jobs-popover" => jobs_popover_demo::open(&demo, cx),
        "start-menu" => start_menu_demo::open(&demo, cx),
        "start-menu-click" => start_menu_click_demo::open(&demo, cx),
        "connect-app" => connect_app_demo::open(&demo, cx),
        "connect-device" | "remote-setup" => connect_device_demo::open(&demo, cx),
        "delayed-send" => delayed_send_demo::open(&demo, cx),
        "space-editor" => space_editor_demo::open(&demo, cx),
        "settings" => settings_demo::open(&demo, cx),
        "theme-editor" => settings_demo::open_theme_editor(&demo, cx),
        "create-worktree" => create_worktree_demo::open(&demo, cx),
        "remote-gxserver-install" => remote_gxserver_install_demo::open(&demo, cx),
        "delete-worktree" => delete_worktree_demo::open(&demo, cx),
        "rename-worktree" => rename_worktree_demo::open(&demo, cx),
        "missing-project-folder" => missing_project_folder_demo::open(&demo, cx),
        "rename-session" => rename_session_demo::open(&demo, cx),
        "new-orchestrator" => new_coordinator_demo::open(&demo, cx),
        "coordinator-control" => coordinator_control_demo::open(&demo, cx),
        "orchestrator-memory" => coordinator_details_demo::open(&demo, cx),
        "gbot-settings" => gbot_settings_demo::open(&demo, cx),
        "gbot-team" => gbot_team_demo::open(&demo, cx),
        "new-gbot" => new_gbot_demo::open(&demo, cx),
        "new-bot" => new_bot_demo::open(&demo, cx),
        "flow-hello" => flow_hello_demo::open(&demo, cx),
        "native-mode-intro" => native_mode_intro_demo::open(&demo, cx),
        "hex-setup" => hex_setup_demo::open(&demo, cx),
        "hey-ghostex-setup" => hey_ghostex_setup_demo::open(&demo, cx),
        "ghostex-way" => ghostex_way_demo::open(&demo, cx),
        "remove-getting-started" => remove_getting_started_demo::open(&demo, cx),
        "close-buttons" => close_buttons_demo::open(&demo, cx),
        "browser-route-icon" => browser_route_icon_demo::open(&demo, cx),
        "page-window-band" => page_window_band_demo::open(&demo, cx),
        "page-window-menu" => page_window_menu_demo::open(&demo, cx),
        "page-window-busy" => page_window_busy_demo::open(&demo, cx),
        "session-note" => session_note_demo::open(&demo, cx),
        "automation-dialog" => automation_dialog_demo::open(&demo, cx),
        "chief-row" => chief_row_demo::open(&demo, cx),
        "extension-menu" => extension_menu_demo::open(&demo, cx),
        "header-more" => header_more_demo::open(&demo, cx),
        "custom-links" => custom_links_demo::open(&demo, cx),
        "custom-link-dialog" => custom_links_demo::open_dialog(&demo, cx),
        "voice-panel" => voice_panel_demo::open(&demo, cx),
        "permission-guide" => permission_guide_demo::open(&demo, cx),
        "install-hooks" => agent_hooks_required_demo::open(&demo, cx),
        "security-upgrade" => security_upgrade_demo::open(&demo, cx),
        "agents-hub" => agents_hub_demo::open(&demo, cx),
        "onboarding" => onboarding_demo::open(&demo, cx),
        "web-runtime-prompt" => web_runtime_prompt_demo::open(&demo, cx),
        other => {
            eprintln!("unknown modal {other:?}");
            return false;
        }
    }
    true
}

/// CDXC:AppModal 2026-10-08 WHY:
/// The demo compiles the app's modals without the app's AppKit glue. `popup_dismissal`'s click-away check calls `GhostexGpuiApplicationIsActive`, and the only definitions live in Objective-C objects that also reference symbols defined in the main app, so linking them into the demo failed the 10.15.5 macOS build. The demo answers "active" itself: clicking another app never closes a demo modal.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub extern "C" fn GhostexGpuiApplicationIsActive() -> bool {
    true
}
