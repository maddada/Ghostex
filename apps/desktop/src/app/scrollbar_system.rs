//! Whether this computer asks for scrollbars that always show, for Scrollbars' System choice
//! (CDXC:DesignSystem 2026-12-05 in window/native_modal_kit/app_scrollbar.rs). Read when the app
//! starts, each time its main window comes to the front, when Scrollbars is switched back to
//! System and, on Windows and macOS, every 2 seconds while a Ghostex window is in front
//! (`watch_system_scrollbars`), so a change in the system's settings applies without a restart.
//!
//! Windows answers through `UISettings.AutoHideScrollBars` (off when "Always show scrollbars" is
//! on) and macOS through `NSScroller.preferredScrollerStyle` ("Show scroll bars: Always"), both
//! read live by gpui's `should_auto_hide_scrollbars`. On Linux gpui always says "don't hide", so
//! the answer comes from GNOME's `overlay-scrolling`: off means always show.

use crate::app::window::native_modal_kit::{
    ScrollbarsChoice, note_system_scrollbars_always, scrollbars_choice,
};
use gpui::App;

/// A `gsettings` read is running; another focus change waits for its answer instead of starting
/// a second one.
#[cfg(target_os = "linux")]
static READING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Reads the system's answer while Scrollbars is on System and redraws every window when it
/// changes what the bars do. Always and While scrolling ignore the system, so nothing is read.
pub(crate) fn refresh_system_scrollbars(cx: &mut App) {
    if scrollbars_choice() != ScrollbarsChoice::System {
        return;
    }
    #[cfg(not(target_os = "linux"))]
    {
        if note_system_scrollbars_always(!cx.should_auto_hide_scrollbars()) {
            cx.refresh_windows();
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::sync::atomic::Ordering;
        if READING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let read = cx
            .background_executor()
            .spawn(async { gnome_overlay_scrolling_off() });
        cx.spawn(async move |cx| {
            let always = read.await;
            READING.store(false, Ordering::Release);
            let _ = cx.update(|cx| {
                if note_system_scrollbars_always(always) {
                    cx.refresh_windows();
                }
            });
        })
        .detach();
    }
}

/// How often Windows and macOS are asked again while a Ghostex window is active.
#[cfg(not(target_os = "linux"))]
const SYSTEM_SCROLLBARS_POLL: std::time::Duration = std::time::Duration::from_secs(2);

/// Keeps System current on Windows and macOS while Ghostex is in front, whichever of its windows
/// is (Settings, Quick Access and the other dialogs included), and when the setting changes while
/// Ghostex keeps the focus.
///
/// WHY: gpui passes no notice of the change on (Windows' WM_SETTINGCHANGE for "Always show
/// scrollbars" is handled inside gpui_windows without a callback, and AppKit's scroller-style
/// notification is not observed), and only the main windows' activation reached this file. The
/// read is a live in-process call on both, so asking every 2 seconds costs nothing; Linux, where
/// the answer takes a `gsettings` process, keeps reading on activation only.
#[cfg(not(target_os = "linux"))]
pub(crate) fn watch_system_scrollbars(cx: &mut App) {
    // One watch for the app, however many workspace windows start it.
    static WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if WATCHING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(SYSTEM_SCROLLBARS_POLL).await;
            cx.update(|cx| {
                if cx.active_window().is_some() {
                    refresh_system_scrollbars(cx);
                }
            });
        }
    })
    .detach();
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
