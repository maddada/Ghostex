/*
CDXC:CefRuntime 2026-07-04:
Windowed-CEF module layout: `shell` owns every OS-agnostic piece (runtime
init/shutdown, app/client/bridge handlers, the CefBrowser wrapper) and calls
into exactly one `platform` module for the truly per-OS glue (framework
loading, message-pump scheduling, child-view frame/visibility/focus,
child WindowInfo construction). Each supported OS provides that module via
`#[path]` so shared code never branches on target_os. OSes without an
adapter keep the explicit `unsupported` stub instead of a fallback backend.
*/
pub(crate) mod sidebar_bridge_manifest;
// Settings > Browser > Pages > Draw web pages in the window, fixed once per run, and the ways
// back to windowed pages.
mod start_guard;
mod windowless_pages;
pub(crate) use start_guard::{
    flow_pages_gave_up, gx_air_gave_up, note_finished_start, note_flow_page, note_gx_air,
};
pub(crate) use windowless_pages::{
    WINDOWLESS_WEB_VIEWS_KEY, WindowedReason, arm_blank_page_watchdog, gpui_draws_in_software,
    note_windowless_frame, start_windowless_pages, take_switched_back, windowed_reason,
    windowless_pages, windowless_patch, windowless_saved_at_start, windowless_setting_saved_as,
};
// The chat extension slot bridge's renderer half and shared names (shell/offscreen/ is the
// browser half); the helper binary includes the same file.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod offscreen_slot_bridge;
// Which frames of a Browser page play media: the renderer half, also in the helper binary.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod page_sound_bridge;
// Renderer-side WebRTC lockdown for sandboxed extension web pages; also in the helper binary.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod extension_sandbox_bridge;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod shell;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
// Linux is X11-only for v1: CEF child windows require an X11 host window,
// so the adapter (and the whole app) targets X11/XWayland; see linux_x11.rs.
#[cfg(target_os = "linux")]
#[path = "linux_x11.rs"]
mod platform;
// libcef.so is loaded by full path when CEF starts (the app does not link it).
#[cfg(target_os = "linux")]
pub(crate) mod linux_libcef_loader;
// The monitor refresh rate under an X11 window (windowless pages' frame rate).
#[cfg(target_os = "linux")]
mod linux_x11_refresh;
#[cfg(target_os = "linux")]
pub(crate) use linux_x11_refresh::x11_window_refresh_interval;
// Pure bookkeeping for the X11 adapter, also compiled into tests on every OS.
#[cfg(any(target_os = "linux", test))]
mod linux_x11_lost_scroll;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub use shell::*;

#[cfg(target_os = "linux")]
pub(crate) use platform::x11_input_focus_belongs_to_ghostex;
#[cfg(target_os = "macos")]
pub(crate) use platform::{
    current_scroll_age, current_scroll_wheel_phases, main_menu_takes_current_function_key,
    text_is_stray_key_character,
};

/// Seconds since the scroll being handled now happened; 0 where that is not known.
#[cfg(target_os = "linux")]
pub(crate) fn current_scroll_age() -> f64 {
    gpui_platform::current_event_age()
}

/// Seconds since the scroll being handled now happened; 0 where that is not known.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn current_scroll_age() -> f64 {
    0.0
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn current_scroll_wheel_phases() -> Option<(u32, u32)> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod unsupported;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub use unsupported::*;
