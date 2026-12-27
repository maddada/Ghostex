//! The screens and window frames `window_fit.rs` places the page window with, in the system's own
//! units: points on macOS, device pixels on Windows and Linux.
//!
//! CDXC:SessionChat 2026-12-27 WHY:
//! GPUI's own bounds can't be compared across windows and screens here. On Windows each is divided by the scale of the screen it is on, so with two screens of different scaling the main window's points are not the page window's, and on Linux the X display spans every monitor and knows nothing of panels.

use gpui::{App, AsyncWindowContext, Bounds, Pixels, Task, Window};

#[cfg(not(target_os = "linux"))]
use crate::app::ghostex_capture::platform;
use crate::app::helpers::{cef_parent_native_view, main_window_handle};

pub(super) struct Screen {
    /// The screen without its menu bar, Dock, taskbar or panels.
    pub(super) usable: Bounds<Pixels>,
    /// The system's units in one point.
    pub(super) unit: f32,
}

pub(super) struct Desktop {
    pub(super) screens: Vec<Screen>,
    /// The main window is minimised.
    pub(super) main_put_away: bool,
    /// The main window's frame, whether or not it shows; `None` once it is closed.
    pub(super) main: Option<Bounds<Pixels>>,
    /// The page window's.
    pub(super) page: Bounds<Pixels>,
}

fn native(window: &Window) -> Option<usize> {
    cef_parent_native_view(window)
        .ok()
        .map(|native| native as usize)
}

/// The main window's frame, whether or not it shows; `None` once it is closed.
pub(super) fn main_frame(cx: &mut App) -> Option<Bounds<Pixels>> {
    main_window_handle(cx)?
        .update(cx, |_, window, _| os::frame(window, true))
        .ok()
}

pub(super) fn frame(window: &Window) -> Bounds<Pixels> {
    os::frame(window, false)
}

pub(super) use os::{look, place};

#[cfg(target_os = "macos")]
mod os {
    use super::*;

    pub(in super::super) fn frame(window: &Window, _: bool) -> Bounds<Pixels> {
        super::super::frame::shared_frame(window)
    }

    pub(in super::super) fn look(window: &Window, cx: &mut App) -> Task<Desktop> {
        let (main, page) = (main_frame(cx), super::frame(window));
        let screens = cx
            .displays()
            .into_iter()
            .map(|display| Screen {
                usable: crate::app::window::popup_frame::global_display_frames(&*display).1,
                unit: 1.0,
            })
            .collect();
        let main_put_away = main_window_handle(cx)
            .and_then(|main| main.update(cx, |_, window, _| native(window)).ok()?)
            .is_some_and(platform::window_minimized);
        Task::ready(Desktop {
            screens,
            main_put_away,
            main,
            page,
        })
    }

    pub(in super::super) async fn place(
        frame: Bounds<Pixels>,
        _: bool,
        _: bool,
        cx: &mut AsyncWindowContext,
    ) {
        let Ok(Some(native)) = cx.update(|window, _| native(window)) else {
            return;
        };
        // Outside any update, as `frame::keep_moved_frame` moves it: AppKit reports the frame at once.
        platform::set_window_frame(native, frame, 1.0);
        cx.background_executor()
            .timer(std::time::Duration::from_millis(30))
            .await;
        // Closed meanwhile, its view is gone.
        if cx.update(|_, _| ()).is_ok() {
            platform::rejoin_carrying_window(native);
        }
    }
}

#[cfg(target_os = "windows")]
mod os {
    use super::*;
    use gpui::{point, px, size};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, USER_DEFAULT_SCREEN_DPI};

    const NOWHERE: RECT = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    fn bounds(rect: RECT) -> Bounds<Pixels> {
        Bounds::new(
            point(px(rect.left as f32), px(rect.top as f32)),
            size(
                px((rect.right - rect.left) as f32),
                px((rect.bottom - rect.top) as f32),
            ),
        )
    }

    /// `drawn`: without the invisible borders Windows puts around a window with a sizing frame.
    pub(in super::super) fn frame(window: &Window, drawn: bool) -> Bounds<Pixels> {
        let mut rect = NOWHERE;
        let Some(hwnd) = native(window).map(|native| native as HWND) else {
            return bounds(rect);
        };
        let read = drawn
            && unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                    (&mut rect as *mut RECT).cast(),
                    std::mem::size_of::<RECT>() as u32,
                )
            } == 0;
        if !read {
            unsafe { GetWindowRect(hwnd, &mut rect) };
        }
        bounds(rect)
    }

    unsafe extern "system" fn add_screen(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        screens: LPARAM,
    ) -> i32 {
        let screens = unsafe { &mut *(screens as *mut Vec<Screen>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: NOWHERE,
            rcWork: NOWHERE,
            dwFlags: 0,
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
            let (mut across, mut down) = (USER_DEFAULT_SCREEN_DPI, USER_DEFAULT_SCREEN_DPI);
            unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut across, &mut down) };
            screens.push(Screen {
                usable: bounds(info.rcWork),
                unit: across as f32 / USER_DEFAULT_SCREEN_DPI as f32,
            });
        }
        1
    }

    pub(in super::super) fn look(window: &Window, cx: &mut App) -> Task<Desktop> {
        let (main, page) = (main_frame(cx), super::frame(window));
        let mut screens: Vec<Screen> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(add_screen),
                &mut screens as *mut Vec<Screen> as LPARAM,
            )
        };
        let main_put_away = main_window_handle(cx)
            .and_then(|main| main.update(cx, |_, window, _| native(window)).ok()?)
            .is_some_and(platform::window_minimized);
        Task::ready(Desktop {
            screens,
            main_put_away,
            main,
            page,
        })
    }

    pub(in super::super) async fn place(
        frame: Bounds<Pixels>,
        _: bool,
        _: bool,
        cx: &mut AsyncWindowContext,
    ) {
        let Ok(Some(native)) = cx.update(|window, _| native(window)) else {
            return;
        };
        // Outside any update: `SetWindowPos` reports the new size at once.
        platform::set_window_frame(native, frame, 1.0);
        // On a screen with another scaling Windows answers the move with a size of its own.
        let moved = cx.update(|window, _| self::frame(window, false));
        if moved.is_ok_and(|moved| moved != frame) {
            platform::set_window_frame(native, frame, 1.0);
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;
    use crate::app::window::visual_page_modal::glass;
    use crate::linux_hyprland::usable_areas;
    use gpui::AppContext as _;

    /// Hyprland, and any window manager after a restore, takes a moment to let go of the maximized
    /// size; a frame asked for before that is dropped.
    const RESTORING: std::time::Duration = std::time::Duration::from_millis(150);
    /// The page has drawn itself at its new size by then.
    const DRAWN: std::time::Duration = std::time::Duration::from_millis(700);

    pub(in super::super) fn frame(window: &Window, _: bool) -> Bounds<Pixels> {
        let scale = window.scale_factor();
        window
            .bounds()
            .map(|side| gpui::px((f32::from(side) * scale).round()))
    }

    pub(in super::super) fn look(window: &Window, cx: &mut App) -> Task<Desktop> {
        let unit = window.scale_factor();
        let main = main_window_handle(cx).and_then(|main| {
            let native = main.update(cx, |_, window, _| native(window)).ok()??;
            Some((main.window_id().as_u64(), native))
        });
        let page = (native(window), frame(window, false));
        // The X server and Hyprland answer over sockets, which the main thread never waits for. The
        // frames are the X server's too: right after a new Display scale, a window's own numbers can
        // still be in the old one.
        cx.background_spawn(async move {
            Desktop {
                screens: usable_areas::screens()
                    .into_iter()
                    .map(|usable| Screen { usable, unit })
                    .collect(),
                main_put_away: main
                    .is_some_and(|(id, native)| usable_areas::window_put_away(id, native as u32)),
                main: main.and_then(|(_, native)| usable_areas::window_frame(native as u32)),
                page: page
                    .0
                    .and_then(|native| usable_areas::window_frame(native as u32))
                    .unwrap_or(page.1),
            }
        })
    }

    pub(in super::super) async fn place(
        frame: Bounds<Pixels>,
        was_maximized: bool,
        light: bool,
        cx: &mut AsyncWindowContext,
    ) {
        if was_maximized {
            let _ = cx.update(|window, _| window.zoom_window());
            cx.background_executor().timer(RESTORING).await;
        }
        let native = cx.update(|window, _| native(window)).ok().flatten();
        if let Some(native) = native {
            let page_top = if light {
                glass::PAGE_TOP_LIGHT
            } else {
                glass::PAGE_TOP_DARK
            };
            cx.background_spawn(async move {
                usable_areas::fill_while_growing(native as u32, Some(page_top));
                if crate::linux_hyprland::running_on_hyprland() {
                    usable_areas::take_active_window_to(native as u32, frame);
                }
            })
            .await;
        }
        let _ = cx.update(|window, cx| {
            // A new Display scale may not have reached the window yet.
            window.bounds_changed(cx);
            let scale = window.scale_factor();
            window.set_x11_frame(frame.map(|side| side / scale));
        });
        cx.background_executor().timer(DRAWN).await;
        if let Some(native) = native {
            cx.background_spawn(async move {
                usable_areas::fill_while_growing(native as u32, None);
            })
            .await;
        }
    }
}
