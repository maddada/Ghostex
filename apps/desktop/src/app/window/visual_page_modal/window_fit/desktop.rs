//! The screens and window frames `window_fit.rs` places the page window with, in the system's own
//! units: points on macOS, device pixels on Windows and Linux.
//!
//! CDXC:SessionChat 2026-12-27 WHY:
//! GPUI's own bounds can't be compared across windows and screens here. On Windows each is divided by the scale of the screen it is on, so with two screens of different scaling the main window's points are not the page window's, and on Linux the X display spans every monitor and knows nothing of panels.

use gpui::{App, AsyncWindowContext, Bounds, Pixels, Task, Window};

use crate::app::ghostex_capture::platform;
use crate::app::helpers::{cef_parent_native_view, main_window_handle};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Screen {
    /// The screen without its menu bar, Dock, taskbar or panels.
    pub(super) usable: Bounds<Pixels>,
    /// The system's units in one point.
    pub(super) unit: f32,
}

impl Screen {
    /// Free of the app's zoom, to keep: a screen is the same one at another zoom.
    pub(super) fn kept(self) -> Self {
        self.scaled(crate::app::app_zoom::app_zoom())
    }

    /// A `kept` one at the zoom the app has now.
    pub(super) fn now(self) -> Self {
        self.scaled(1.0 / crate::app::app_zoom::app_zoom())
    }

    fn scaled(self, zoom: f32) -> Self {
        // Points grow with the zoom; device pixels don't, but there are more of them in a point.
        if cfg!(target_os = "macos") {
            Self {
                usable: self.usable.map(|side| side * zoom),
                ..self
            }
        } else {
            Self {
                unit: self.unit / zoom,
                ..self
            }
        }
    }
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

/// The desktop before a page window opens, for one that would stand at `page` (in points, in the
/// space all displays share) over the main window `main_native` at `main`. `last` is the screen the last page window was on.
pub(super) fn before_opening(
    main_native: usize,
    main: Bounds<Pixels>,
    page: Bounds<Pixels>,
    last: Screen,
    cx: &App,
) -> Desktop {
    os::before_opening(main_native, main, page, last, cx)
}

#[cfg(target_os = "linux")]
pub(super) use os::{ask_again, shown_on_screen};
pub(super) use os::{look, place};
#[cfg(target_os = "linux")]
pub(crate) use os::{stand_on_its_screen, stand_where_left};

#[cfg(target_os = "macos")]
mod os {
    use super::*;

    pub(in super::super) fn frame(window: &Window, _: bool) -> Bounds<Pixels> {
        super::super::frame::shared_frame(window)
    }

    fn screens(cx: &App) -> Vec<Screen> {
        cx.displays()
            .into_iter()
            .map(|display| Screen {
                usable: crate::app::window::popup_frame::global_display_frames(&*display).1,
                unit: 1.0,
            })
            .collect()
    }

    pub(super) fn before_opening(
        main_native: usize,
        main: Bounds<Pixels>,
        page: Bounds<Pixels>,
        _: Screen,
        cx: &App,
    ) -> Desktop {
        Desktop {
            screens: screens(cx),
            main_put_away: platform::window_minimized(main_native),
            main: Some(main),
            page,
        }
    }

    pub(in super::super) fn look(window: &Window, cx: &mut App) -> Task<Desktop> {
        let (main, page) = (main_frame(cx), super::frame(window));
        let screens = screens(cx);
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
        pressed: bool,
        cx: &mut AsyncWindowContext,
    ) {
        let Ok(Some(native)) = cx.update(|window, _| native(window)) else {
            return;
        };
        // Outside any update, as `frame::keep_moved_frame` moves it: AppKit reports the frame at once.
        let on_its_way = if pressed {
            platform::glide_window_to_frame(native, frame)
        } else {
            platform::set_window_frame(native, frame, 1.0);
            std::time::Duration::ZERO
        };
        cx.background_executor()
            .timer(on_its_way + std::time::Duration::from_millis(30))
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
        native(window).map_or(bounds(NOWHERE), |native| native_frame(native, drawn))
    }

    fn native_frame(native: usize, drawn: bool) -> Bounds<Pixels> {
        let (mut rect, hwnd) = (NOWHERE, native as HWND);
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
                unit: across as f32 / USER_DEFAULT_SCREEN_DPI as f32
                    * crate::app::app_zoom::app_zoom(),
            });
        }
        1
    }

    fn screens() -> Vec<Screen> {
        let mut screens: Vec<Screen> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(add_screen),
                &mut screens as *mut Vec<Screen> as LPARAM,
            )
        };
        screens
    }

    pub(super) fn before_opening(
        main_native: usize,
        _: Bounds<Pixels>,
        page: Bounds<Pixels>,
        last: Screen,
        _: &App,
    ) -> Desktop {
        Desktop {
            screens: screens(),
            main_put_away: platform::window_minimized(main_native),
            main: Some(native_frame(main_native, true)),
            page: page.map(|side| side * last.unit),
        }
    }

    pub(in super::super) fn look(window: &Window, cx: &mut App) -> Task<Desktop> {
        let (main, page) = (main_frame(cx), super::frame(window));
        let screens = screens();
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
    use crate::app::ghostex_capture::grab_wayland::monitors;
    use crate::app::window::visual_page_modal::{frame as kept, glass};
    use crate::linux_hyprland::usable_areas;
    use gpui::AppContext as _;

    /// Hyprland, and any window manager after a restore, takes a moment to let go of the maximized
    /// size; a frame asked for before that is dropped.
    const RESTORING: std::time::Duration = std::time::Duration::from_millis(150);
    /// The page has drawn itself at its new size by then.
    const DRAWN: std::time::Duration = std::time::Duration::from_millis(700);

    /// How long a window may take to show on a busy computer.
    const SHOWS_WITHIN: std::time::Duration = std::time::Duration::from_secs(8);
    const LOOKS_EVERY: std::time::Duration = std::time::Duration::from_millis(60);
    /// How many looks a window that shows may take to become the active one.
    const ACTIVE_WITHIN: usize = 15;

    pub(in super::super) fn frame(window: &Window, _: bool) -> Bounds<Pixels> {
        let scale = window.scale_factor();
        window
            .bounds()
            .map(|side| gpui::px((f32::from(side) * scale).round()))
    }

    /// The screens as last read, for a page window about to open: reading them takes a moment the
    /// main thread doesn't have.
    static LAST_READ: std::sync::Mutex<Vec<Screen>> = std::sync::Mutex::new(Vec::new());

    pub(super) fn before_opening(
        _: usize,
        main: Bounds<Pixels>,
        page: Bounds<Pixels>,
        last: Screen,
        _: &App,
    ) -> Desktop {
        let mut screens = LAST_READ
            .lock()
            .map_or_else(|_| Vec::new(), |read| read.clone());
        if screens.is_empty() {
            screens.push(last);
        }
        // The scale follows the screen the app is on, so it may be another one than back then.
        let unit = crate::linux_x11_scale::detected_scale()
            .and_then(|scale| scale.fixed.or(scale.automatic))
            .map(|scale| scale * crate::app::app_zoom::app_zoom())
            .unwrap_or(screens[0].unit);
        for screen in &mut screens {
            screen.unit = unit;
        }
        Desktop {
            screens,
            main_put_away: false,
            main: Some(main.map(|side| side * unit)),
            page: page.map(|side| side * unit),
        }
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
            let screens: Vec<Screen> = usable_areas::screens()
                .into_iter()
                .map(|usable| Screen { usable, unit })
                .collect();
            if let Ok(mut read) = LAST_READ.lock() {
                read.clone_from(&screens);
            }
            Desktop {
                screens,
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

    /// Asks for the frame the window should already have.
    pub(in super::super) async fn ask_again(frame: Bounds<Pixels>, cx: &mut AsyncWindowContext) {
        let Ok(Some(native)) = cx.update(|window, _| native(window)) else {
            return;
        };
        cx.background_spawn(async move {
            if crate::linux_hyprland::running_on_hyprland() {
                usable_areas::take_active_window_to(native as u32, frame);
            }
            platform::set_window_frame(native, frame, 1.0);
        })
        .await;
    }

    /// Puts a window that opens or comes back where the reader left it on the screens there are now:
    /// GPUI knows them only as they were when the app started, and Hyprland may show the window
    /// somewhere else than it was asked to (CDXC:PlatformSupport 2026-12-29 on
    /// `usable_areas::take_active_window_to`). Other desktops place it as asked.
    pub(crate) fn stand_where_left(window: &mut Window, cx: &mut App) {
        if !crate::linux_hyprland::running_on_hyprland() {
            return;
        }
        let (unit, left) = (window.scale_factor(), frame(window, false));
        let Some(native) = native(window) else {
            return;
        };
        window
            .spawn(cx, async move |cx| {
                shown_on_screen(cx).await;
                // Not before: the main window can't be asked while it opens this one.
                let Ok(main) = cx.update(|_, cx| main_frame(cx)) else {
                    return;
                };
                let settled = cx.background_spawn(async move {
                    let points = |frame: Bounds<Pixels>| frame.map(|side| side / unit);
                    let screens = screens_now().into_iter().map(points).collect::<Vec<_>>();
                    // Without an answer from the X server, or a main window to go over, it stays.
                    let main = points(main.filter(|_| !screens.is_empty())?);
                    let screens = kept::Screens::of(main, screens);
                    let pixels = |frame: Bounds<Pixels>| frame.map(|side| side * unit);
                    let left = points(left);
                    Some((
                        kept::settle(main, left, &screens).map(pixels),
                        pixels(screens.over_main(main, left.size)),
                    ))
                });
                let (settled, over_main) = settled.await.unzip();
                let settled = settled.flatten();
                if let Some(settled) = settled {
                    platform::set_window_frame(native, settled, 1.0);
                }
                stand_on_its_screen(native, settled.unwrap_or(left), over_main, cx).await;
            })
            .detach();
    }

    /// The whole of every screen there is now, in the X server's pixels.
    fn screens_now() -> Vec<Bounds<Pixels>> {
        let side = |side: f32| gpui::px(side);
        monitors()
            .into_iter()
            .map(|screen| {
                Bounds::new(
                    gpui::point(side(screen.x as f32), side(screen.y as f32)),
                    gpui::size(side(screen.width as f32), side(screen.height as f32)),
                )
            })
            .collect()
    }

    /// Has Hyprland show the window at `frame`, or else at `over_main`, as soon as it is the active
    /// one (`usable_areas::keep_active_window_at`).
    pub(crate) async fn stand_on_its_screen(
        native: usize,
        frame: Bounds<Pixels>,
        over_main: Option<Bounds<Pixels>>,
        cx: &mut AsyncWindowContext,
    ) {
        if !crate::linux_hyprland::running_on_hyprland() {
            return;
        }
        for _ in 0..ACTIVE_WITHIN {
            let done = cx.background_spawn(async move {
                usable_areas::keep_active_window_at(native as u32, frame, over_main)
            });
            // Closed meanwhile, its view is gone.
            if done.await || cx.update(|_, _| ()).is_err() {
                return;
            }
            cx.background_executor().timer(LOOKS_EVERY).await;
        }
    }

    /// Waits until the window is on screen, or can't be expected to be any more.
    pub(in super::super) async fn shown_on_screen(cx: &mut AsyncWindowContext) {
        let Ok(Some(native)) = cx.update(|window, _| native(window)) else {
            return;
        };
        let start = std::time::Instant::now();
        while start.elapsed() < SHOWS_WITHIN {
            let shows =
                cx.background_spawn(async move { usable_areas::window_shows(native as u32) });
            if shows.await {
                return;
            }
            cx.background_executor().timer(LOOKS_EVERY).await;
        }
    }

    pub(in super::super) async fn place(
        frame: Bounds<Pixels>,
        was_maximized: bool,
        light: bool,
        _: bool,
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
