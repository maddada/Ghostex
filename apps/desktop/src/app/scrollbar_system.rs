//! Whether this computer asks for scrollbars that always show, for Scrollbars' System choice
//! (CDXC:DesignSystem 2026-12-05 in window/native_modal_kit/app_scrollbar.rs). Read when the app
//! starts and again each time its main window comes to the front, so a change in the system's
//! settings applies without a restart.
//!
//! Windows answers through `UISettings.AutoHideScrollBars` (off when "Always show scrollbars" is
//! on) and macOS through `NSScroller.preferredScrollerStyle` ("Show scroll bars: Always"), both
//! read live by gpui's `should_auto_hide_scrollbars`. On Linux gpui always says "don't hide", so
//! the answer comes from GNOME's `overlay-scrolling`: off means always show.

use gpui::App;

/// Reads the system's answer and redraws every window when it changes what the bars do.
pub(crate) fn refresh_system_scrollbars(cx: &mut App) {
    #[cfg(not(target_os = "linux"))]
    {
        let always = !cx.should_auto_hide_scrollbars();
        if crate::app::window::native_modal_kit::note_system_scrollbars_always(always) {
            cx.refresh_windows();
        }
    }
    #[cfg(target_os = "linux")]
    {
        let read = cx
            .background_executor()
            .spawn(async { gnome_overlay_scrolling_off() });
        cx.spawn(async move |cx| {
            let always = read.await;
            let _ = cx.update(|cx| {
                if crate::app::window::native_modal_kit::note_system_scrollbars_always(always) {
                    cx.refresh_windows();
                }
            });
        })
        .detach();
    }
}

/// `gsettings get org.gnome.desktop.interface overlay-scrolling` answered `false`. Without
/// gsettings, or on a desktop without that key, the bars behave as when it is on.
#[cfg(target_os = "linux")]
fn gnome_overlay_scrolling_off() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "overlay-scrolling"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .is_some_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "false")
}
