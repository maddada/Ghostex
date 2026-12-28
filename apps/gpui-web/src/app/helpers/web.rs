//! The browser's answers to helpers whose desktop versions call the operating system.
use std::path::PathBuf;

use crate::app::model::GpuiRemoteGxserverRequestTarget;
use serde_json::Value;

/// `prefers-reduced-motion`, which is where a browser exposes the system setting the desktop reads from AppKit.
pub(crate) fn gpui_macos_reduce_motion_enabled() -> bool {
    web_sys::window()
        .and_then(|window| {
            window
                .match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
        })
        .is_some_and(|query| query.matches())
}

/// The desktop plays a system sound on copy; a page may not play audio it was not asked for.
pub(crate) fn gpui_play_copy_sound() {}

pub(crate) fn gpui_random_uuid_string() -> Result<String, String> {
    web_sys::window()
        .and_then(|window| window.crypto().ok())
        .map(|crypto| crypto.random_uuid())
        .ok_or_else(|| "crypto.randomUUID is not available".to_string())
}

/// There is no state directory in a browser. The one caller keeps a small remembered flag there; its read fails softly and its write is dropped.
pub(crate) fn ghostex_state_root() -> PathBuf {
    PathBuf::from("/ghostex-web-state")
}

pub(crate) fn gpui_remote_install_unique_id() -> String {
    gpui_random_uuid_string().unwrap_or_default()
}

/// The desktop's busy-computer failure (`helpers/remote/websocket_presentation.rs`), which the
/// shared `gx_store/create/agent.rs` matches; the page makes no remote requests, so it never occurs.
pub(crate) const GPUI_REMOTE_GXSERVER_BUSY: &str =
    "Remote gxserver request failed: the remote computer was busy.";

pub(crate) fn gpui_remote_gxserver_rpc_result(
    _target: &GpuiRemoteGxserverRequestTarget,
    _endpoint: &str,
    _params: &Value,
    _timeout: std::time::Duration,
) -> Result<Value, String> {
    Err("Remote machines are not available in the browser build yet.".to_string())
}

/// A remote machine's answer, shaped for the sidebar; the page refuses every remote request (`remote_conn/sidebar_rpc.rs`), so there is never one to shape.
pub(crate) fn gpui_remote_sidebar_response_payload(
    _path: &str,
    result: serde_json::Value,
) -> serde_json::Value {
    result
}

pub(crate) struct GpuiExtensionViewPresentation {
    pub(crate) title: String,
}

/// Extension and custom views are read from installed payloads on disk, which the browser build does not have, so none is ever offered.
pub(crate) fn gpui_extension_view_presentation(
    _id: crate::app::model::ExtensionId,
) -> Option<GpuiExtensionViewPresentation> {
    None
}

/// A view from the user's own list of websites; the page offers none (see above).
pub(crate) struct GpuiCustomView {
    pub(crate) url: String,
}

pub(crate) fn gpui_custom_view(_id: crate::app::model::ExtensionId) -> Option<GpuiCustomView> {
    None
}

/// The desktop also plays its copy feedback here; the page only writes the clipboard.
pub(crate) fn gpui_copy_to_clipboard(item: gpui::ClipboardItem, cx: &mut gpui::App) {
    cx.write_to_clipboard(item);
}

/// The desktop's copied notice says `name`; the page shows no copy feedback.
pub(crate) fn gpui_copy_named_to_clipboard(
    item: gpui::ClipboardItem,
    _name: &str,
    cx: &mut gpui::App,
) {
    cx.write_to_clipboard(item);
}

/// The desktop converts the picture to PNG and reads the clipboard back
/// (`helpers/copy_picture.rs`); the browser's clipboard write cannot be read back here, so the
/// page only writes it.
pub(crate) fn gpui_copy_picture_to_clipboard(picture: &gpui::Image, cx: &mut gpui::App) -> bool {
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(picture));
    true
}

/// The desktop shows the failure where "Copied!" would have shown; the page shows no copy
/// feedback.
pub(crate) fn gpui_copy_failed_feedback(_message: &'static str, _cx: &mut gpui::App) {}

/// A link the app opens outside itself (`gpui_open_external_url` in the desktop's os_cli/open_target.rs):
/// the browser opens it in a new tab, so there is no Wayland display to restore.
pub(crate) fn gpui_open_external_url(url: &str, cx: &gpui::App) {
    cx.open_url(url);
}

/// Window glass blurs the desktop behind a native window; a canvas has nothing behind it to blur,
/// so the only "glass" here is an art theme's artwork, which the page paints itself
/// (helpers/window_art.rs): the surfaces over it sit on it the way the desktop's sit on glass.
pub(crate) fn window_glass_active() -> bool {
    crate::app::helpers::window_art_active()
}

pub(crate) fn window_glass_active_in(_window: &gpui::Window) -> bool {
    window_glass_active()
}

pub(crate) fn window_glass_active_for(_window: Option<gpui::AnyWindowHandle>) -> bool {
    window_glass_active()
}

pub(crate) const WINDOW_GLASS_MENU_ALPHA: f32 = 0.78;

/// A menu's frosted blur samples the desktop behind its native window; a canvas menu has none.
pub(crate) fn apply_frosted_menu_blur(_window: &gpui::Window) {}

/// A dialog in the page has no window to blur behind either.
pub(crate) fn apply_frosted_dialog_blur(_window: &gpui::Window) {}

/// The page window's ⋯ menu's stronger blur; the page draws no page window.
pub(crate) fn apply_raised_menu_blur(_window: &gpui::Window) {}

/// A page has no window glass, so a tooltip bubble has no blur to set.
pub(crate) fn apply_frosted_tooltip_blur(_window: &gpui::Window) {}

/// The sidebar's tint over an art theme's artwork (the desktop's `sidebar_glass_tint`).
pub(crate) fn sidebar_glass_tint() -> gpui::Hsla {
    crate::app::helpers::space_tinted(
        sidebar_glass_base(),
        crate::app::helpers::SpaceTintPart::Chrome,
    )
}

/// [`sidebar_glass_tint`] before the selected Space's colour (the desktop's `sidebar_glass_base`).
pub(crate) fn sidebar_glass_base() -> gpui::Hsla {
    crate::app::helpers::titlebar_background()
        .opacity(crate::app::helpers::window_art_sidebar_alpha())
}

/// The work area's tint over an art theme's artwork (the desktop's `workspace_column_background`).
pub(crate) fn workspace_column_background() -> gpui::Hsla {
    let workspace = crate::app::helpers::workspace_background_color();
    if window_glass_active() {
        workspace.opacity(crate::app::helpers::window_art_work_area_alpha())
    } else {
        workspace
    }
}

pub(crate) fn sync_overlay_window_glass(
    _window: &gpui::Window,
    _main_origin: gpui::Point<gpui::Pixels>,
) {
}

/// The sidebar's fill: its tint over an art theme's artwork, else the opaque fill the desktop
/// draws with glass off.
pub(crate) fn sidebar_chrome_fill(glass: bool, angle: f32) -> gpui::Background {
    if glass {
        sidebar_glass_tint().into()
    } else {
        crate::app::helpers::sidebar_chrome_gradient_fill(angle)
    }
}

/// A page has no window glass, so an in-window surface keeps its colour (the desktop's
/// `glass_lifted_surface` in window_glass.rs).
pub(crate) fn glass_lifted_surface(fallback: gpui::Hsla) -> gpui::Hsla {
    fallback
}

/// A page has no window glass, so an in-window surface keeps its colour.
pub(crate) fn glass_lifted_opaque_surface(fallback: gpui::Hsla) -> gpui::Hsla {
    fallback
}

/// A page has no window glass, so a menu keeps its solid fill.
pub(crate) fn popup_window_surface(color: gpui::Hsla) -> gpui::Hsla {
    color
}

/// The desktop's `popup_menu_surface` (chrome_colors.rs): the sidebar menus' fill, solid on a page.
pub(crate) fn popup_menu_surface() -> gpui::Hsla {
    crate::app::helpers::titlebar_popup_menu_background()
}

/// A page has no window glass, so a menu keeps its solid fill.
pub(crate) fn frosted_menu_fill(color: gpui::Hsla) -> gpui::Hsla {
    color
}

/// The desktop's tooltip colour: the menu colour darkened toward black in dark mode (CDXC:Tooltips 2026-09-30 and 2026-12-01 on `TOOLTIP_DARKEN_DARK` in the desktop's `window_glass.rs`).
pub(crate) fn tooltip_background(menu: gpui::Hsla) -> gpui::Hsla {
    if crate::CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed) {
        menu
    } else {
        menu.blend(gpui::black().opacity(0.35))
    }
}

/// The desktop's `apply_gpui_component_theme` (chrome_colors.rs) without window glass, so
/// gpui-component's tooltips take the app's tooltip colours instead of the stock light theme.
pub(crate) fn apply_gpui_component_theme(cx: &mut gpui::App) {
    use gpui_component::{Theme, ThemeMode};
    let mode = if crate::CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed) {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }
    crate::app::window::native_modal_kit::set_app_scrollbar_light(mode == ThemeMode::Light);
    let menu = crate::app::helpers::titlebar_popup_menu_background();
    let theme = Theme::global_mut(cx);
    theme.popover = menu;
    theme.tokens.popover = tooltip_background(menu).into();
    theme.popover_foreground = crate::app::helpers::titlebar_popup_menu_foreground();
    theme.border = crate::app::helpers::titlebar_popup_menu_border_color();
}

/// A page has no window glass, so a tooltip keeps its solid fill.
pub(crate) fn frosted_tooltip_fill(menu: gpui::Hsla) -> gpui::Hsla {
    tooltip_background(menu)
}

/// The desktop's list-row tooltip (`list_row_tooltip` in its titlebar helpers), without the
/// titlebar tooltip metrics a page does not carry.
pub(crate) fn list_row_tooltip(
    text: impl Into<gpui_component::text::Text>,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> gpui::AnyView {
    gpui_component::tooltip::Tooltip::new(text).build(window, cx)
}

/// Overlay canvases in the browser use transparent WebGL + CSS `backdrop-filter: blur(20px)`
/// (`web_host/modals.rs`), matching the desktop's translucent glass modal fills.
pub(crate) fn frosted_modal_fill(color: gpui::Hsla) -> gpui::Hsla {
    let light = crate::CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed);
    color.opacity(if light { 0.88 } else { 0.82 })
}

/// Translucent glass fill for form dialogs in the browser (matches desktop `FROSTED_PANEL_ALPHA`).
pub(crate) fn frosted_dialog_fill(color: gpui::Hsla) -> gpui::Hsla {
    frosted_panel_fill(color)
}

/// Translucent glass fill for large panels in the browser (matches desktop `FROSTED_PANEL_ALPHA`).
pub(crate) fn frosted_panel_fill(color: gpui::Hsla) -> gpui::Hsla {
    let light = crate::CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed);
    color.opacity(if light { 0.78 } else { 0.68 })
}

/// The desktop's blocking typed-operation call, which only its quit path still makes synchronously (a client document's last push). A page cannot block on `fetch` and has no quit path, so the answer is a refusal.
pub(crate) fn gpui_gxserver_rpc_result(
    _endpoint: &str,
    _params: &Value,
    _timeout: std::time::Duration,
) -> Result<Value, String> {
    Err("A blocking gxserver call is not available in the browser.".to_string())
}

/// An Open In target (an editor, Finder). A page cannot launch an app, so the list it offers is empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiOpenTarget {
    pub(crate) id: String,
    pub(crate) label: String,
}

pub(crate) fn gpui_visible_open_targets_from_current_settings() -> Vec<GpuiOpenTarget> {
    Vec::new()
}

pub(crate) fn gpui_launch_open_target(
    _target: &GpuiOpenTarget,
    _project_path: &std::path::Path,
) -> Result<(), String> {
    Err("Open In needs the Ghostex app.".to_string())
}

/// The desktop's `refresh_gpui_visual_settings` (helpers/project/colors.rs) for the theme colours
/// only: the sidebar, title bar, menus and work area take the colours the page's `?settings=`
/// resolve to, so a theme can be checked in a browser. A page with no settings keeps the defaults.
pub(crate) fn apply_settings_theme_colours() {
    use crate::app::consts::{
        GPUI_TITLEBAR_BACKGROUND_RGB, GPUI_TITLEBAR_FOREGROUND_RGB,
        GPUI_TITLEBAR_GRADIENT_LEFT_RGB, GPUI_TITLEBAR_GRADIENT_RIGHT_RGB,
        GPUI_WORKSPACE_BACKGROUND_RGB,
    };
    use crate::app::helpers::*;
    use std::sync::atomic::Ordering;
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    let object = snapshot.object();
    let light = sidebar_uses_light_theme(object);
    crate::CHROME_LIGHT_APPEARANCE.store(light, Ordering::Relaxed);
    apply_theme_roles(object);
    let chrome = resolved_custom_sidebar_titlebar_background_for_variant(object, light);
    GPUI_TITLEBAR_BACKGROUND_RGB.store(u64::from(chrome), Ordering::Relaxed);
    /*
    CDXC:Theming 2026-11-28 DECISION:
    User, of the light themes in the browser build: the title bar and its text looked washed out,
    a white haze over them. The page never set the title bar's ink, so it kept the dark-mode white
    on a light chrome. It takes the desktop's rule (`refresh_gpui_visual_settings`): #262626 in
    light mode, the saved foreground (white by default) in dark mode.
    */
    let foreground = if light {
        0x262626
    } else {
        gpui_settings_hex_rgb(object.get("customSidebarTitlebarForegroundColor"))
            .unwrap_or(0xffffff)
    };
    GPUI_TITLEBAR_FOREGROUND_RGB.store(u64::from(foreground), Ordering::Relaxed);
    crate::GPUI_MENU_BACKGROUND_RGB.store(
        sidebar_titlebar_menu_background_for_chrome(chrome),
        Ordering::Relaxed,
    );
    let (left, right) = if light {
        (chrome, chrome)
    } else {
        sidebar_titlebar_gradient_stops_toward_full(
            chrome,
            theme_full_colour_fade(object, "themeSidebarContrast"),
        )
    };
    GPUI_TITLEBAR_GRADIENT_LEFT_RGB.store(u64::from(left), Ordering::Relaxed);
    GPUI_TITLEBAR_GRADIENT_RIGHT_RGB.store(u64::from(right), Ordering::Relaxed);
    GPUI_WORKSPACE_BACKGROUND_RGB.store(
        u64::from(work_area_background_for_variant(object, light)),
        Ordering::Relaxed,
    );
    crate::app::helpers::refresh_window_art(object);
    // The panels' slide speed (Settings > Window & Layout), which the floating sidebar slides at.
    crate::app::panel_motion::refresh_panel_motion_speed(object);
}
/// The browser has no remote machine settings to name in a hook-install toast.
pub(crate) fn gpui_remote_machine_name_from_settings(_machine_id: &str) -> Option<String> {
    None
}
/// A page cuts no terminals out of the work area's tint (the desktop's helpers/terminal_glass.rs), so
/// the card's notch has nothing to leave out of it.
pub(crate) fn terminal_glass_leave_out(
    _window: &gpui::Window,
    _parts: &[gpui::Bounds<gpui::Pixels>],
) {
}

/// The window's outermost fill (the desktop's `window_shell_background` in helpers/window_glass.rs):
/// clear over an art theme's artwork, which the page paints itself, the work area's colour otherwise.
pub(crate) fn window_shell_background() -> gpui::Hsla {
    if window_glass_active() {
        gpui::transparent_black()
    } else {
        workspace_background_color()
    }
}

/// The work area's colour (the desktop's `workspace_background_color` in helpers/project/colors.rs).
pub(crate) fn workspace_background_color() -> gpui::Hsla {
    gpui::rgb(
        crate::app::consts::GPUI_WORKSPACE_BACKGROUND_RGB.load(std::sync::atomic::Ordering::Relaxed)
            as u32,
    )
    .into()
}

/// Whether a remote machine's SSH tunnel is waiting for its password (desktop `helpers/remote/ssh_connection_share.rs`). The page opens no tunnels.
pub(crate) fn gpui_remote_ssh_sign_in_needed(_remote_machine_id: &str) -> bool {
    false
}

/// The page draws only a few views, so its picker never folds any under More views
/// (helpers/titlebar/mode_switcher.rs on the desktop).
pub(crate) fn view_shown_at_once(_mode: crate::app::model::TitlebarMode) -> bool {
    true
}
