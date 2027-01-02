//! What GPUI cannot do for Ghostex Capture's windows, per platform: move an open window, keep it
//! above other apps, read the pointer anywhere on screen, and remember the app the user was in.
//!
//! CDXC:GhostexCapture 2026-09-30 WHY:
//! GPUI's only geometry call on an open window is `Window::resize`, and its pop-ups are owned by
//! (Windows) or transient for (X11) whatever Ghostex window was active, so they would hide with the
//! main window. Each backend here does the one native thing it needs. Wayland lets no client place
//! its own windows or read the pointer, so the floating button is not offered there.
//!
//! SEE-ALSO: apps/desktop/native/macos/GpuiGhostexCapture.m.

use gpui::{Bounds, Pixels, Point, point, px};

/// A native window reference: the NSView on macOS, the HWND on Windows, the X11 window id on Linux.
pub(crate) type NativeWindow = usize;

/// The button's title, for the window manager: nothing shows it.
#[cfg(target_os = "linux")]
pub(crate) const BUTTON_TITLE: &str = "Ghostex Capture";

/// What the windows of an area picture are called, with the screen's number after it.
#[cfg(target_os = "linux")]
pub(crate) const AREA_TITLE: &str = "Ghostex Capture, screen ";

/// The app the user was in before Ghostex Capture was used, to capture as "current app".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrontmostApp {
    /// macOS process id, Windows HWND, or X11 window id; 0 when unknown.
    pub(crate) id: i64,
}

/// Whether this desktop session can host the floating button.
pub(crate) fn supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn GhostexGpuiCapturePrepareFloatingWindow(native_view: *mut std::ffi::c_void, keyable: bool);
    fn GhostexGpuiCaptureSetWindowFrame(
        native_view: *mut std::ffi::c_void,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    );
    fn GhostexGpuiCaptureGlideWindowToFrame(
        native_view: *mut std::ffi::c_void,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> f64;
    fn GhostexGpuiCaptureCoverScreen(
        native_view: *mut std::ffi::c_void,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    );
    fn GhostexGpuiCaptureSetClickAreas(
        native_view: *mut std::ffi::c_void,
        areas: *const f64,
        count: usize,
    );
    fn GhostexGpuiCaptureFocusWindow(native_view: *mut std::ffi::c_void);
    fn GhostexGpuiSetWindowStaysOnTop(native_view: *mut std::ffi::c_void, on_top: bool);
    fn GhostexGpuiCaptureHideWindow(native_view: *mut std::ffi::c_void) -> bool;
    fn GhostexGpuiCaptureShowWindow(native_view: *mut std::ffi::c_void, focus: bool);
    fn GhostexGpuiCaptureMakeResizable(
        native_view: *mut std::ffi::c_void,
        min_width: f64,
        min_height: f64,
    );
    fn GhostexGpuiCaptureWindowFrame(
        native_view: *mut std::ffi::c_void,
        x: *mut f64,
        y: *mut f64,
        width: *mut f64,
        height: *mut f64,
    ) -> bool;
    fn GhostexGpuiCaptureWindowNumber(native_view: *mut std::ffi::c_void) -> u32;
    fn GhostexGpuiCaptureFrontmostPid() -> i32;
    fn GhostexGpuiScreensHaveSeparateSpaces() -> bool;
    fn GhostexGpuiPrimaryMouseButtonDown() -> bool;
    fn GhostexGpuiDetachChildWindow(native_view: *mut std::ffi::c_void);
    fn GhostexGpuiDetachChildWindowWhileDragged(native_view: *mut std::ffi::c_void);
    fn GhostexGpuiWindowHasParent(native_view: *mut std::ffi::c_void) -> bool;
    fn GhostexGpuiWindowMinimized(native_view: *mut std::ffi::c_void) -> bool;
    fn GhostexGpuiRejoinCarryingWindow(native_view: *mut std::ffi::c_void);
    fn GhostexGpuiAttachPageWindowToMainWindow(
        native_view: *mut std::ffi::c_void,
        main_native_view: *mut std::ffi::c_void,
    );
    fn GhostexGpuiPointerScreenLocation(x: *mut f64, y: *mut f64) -> bool;
}

/// Makes a freshly opened window float over other apps and every desktop; `keyable` windows take
/// the keyboard.
pub(crate) fn prepare_floating_window(native: NativeWindow, keyable: bool) {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiCapturePrepareFloatingWindow(native as *mut std::ffi::c_void, keyable)
    };
    #[cfg(target_os = "windows")]
    windows::prepare(native, keyable);
    #[cfg(target_os = "linux")]
    x11::prepare(native, keyable);
}

/// Moves and sizes a window to `frame` in GPUI's global space. `scale` is the window's scale
/// factor (device pixels per point) for the backends that place windows in device pixels.
pub(crate) fn set_window_frame(native: NativeWindow, frame: Bounds<Pixels>, scale: f32) {
    #[cfg(target_os = "macos")]
    {
        let _ = scale;
        unsafe {
            GhostexGpuiCaptureSetWindowFrame(
                native as *mut std::ffi::c_void,
                crate::app::app_zoom::system_points(f32::from(frame.origin.x)),
                crate::app::app_zoom::system_points(f32::from(frame.origin.y)),
                crate::app::app_zoom::system_points(f32::from(frame.size.width)),
                crate::app::app_zoom::system_points(f32::from(frame.size.height)),
            )
        };
    }
    #[cfg(target_os = "windows")]
    windows::set_frame(native, frame, scale);
    #[cfg(target_os = "linux")]
    {
        place_x11_window(native, frame, scale);
        crate::linux_hyprland::usable_areas::see_window_at(
            native as u32,
            frame.map(|side| px((f32::from(side) * scale).round())),
        );
    }
}

/// `set_window_frame` as the X server alone takes it, whatever the desktop makes of it.
#[cfg(target_os = "linux")]
pub(crate) fn place_x11_window(native: NativeWindow, frame: Bounds<Pixels>, scale: f32) {
    x11::set_frame(native, frame, scale);
}

/// `set_window_frame` with the motion macOS fills the screen with. Returns how long the window is on
/// its way.
#[cfg(target_os = "macos")]
pub(crate) fn glide_window_to_frame(
    native: NativeWindow,
    frame: Bounds<Pixels>,
) -> std::time::Duration {
    let points = |side: Pixels| crate::app::app_zoom::system_points(f32::from(side));
    let seconds = unsafe {
        GhostexGpuiCaptureGlideWindowToFrame(
            native as *mut std::ffi::c_void,
            points(frame.origin.x),
            points(frame.origin.y),
            points(frame.size.width),
            points(frame.size.height),
        )
    };
    std::time::Duration::from_secs_f64(seconds)
}

/// Lays a prepared window over the whole of `screen` (GPUI's global space), above the menu bar and
/// the Dock: the area-selection overlay. Elsewhere the window already opened at that frame.
pub(crate) fn cover_screen(native: NativeWindow, screen: Bounds<Pixels>) {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiCaptureCoverScreen(
            native as *mut std::ffi::c_void,
            crate::app::app_zoom::system_points(f32::from(screen.origin.x)),
            crate::app::app_zoom::system_points(f32::from(screen.origin.y)),
            crate::app::app_zoom::system_points(f32::from(screen.size.width)),
            crate::app::app_zoom::system_points(f32::from(screen.size.height)),
        )
    };
    #[cfg(not(target_os = "macos"))]
    let _ = (native, screen);
}

/// The part of a see-through window that takes clicks: what is drawn there has round corners, and a
/// shadow `around` it.
#[derive(Clone, Copy)]
pub(crate) struct Region {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) radius: Pixels,
    pub(crate) around: Pixels,
    /// Whether what is behind the window shows through it (`own_window::see_through_windows`).
    pub(crate) see_through: bool,
}

/// Lets clicks through a see-through window everywhere but in `regions`.
///
/// macOS has no such region, so there the window takes the mouse only while it is over one.
/// Windows cuts the window to them, so there the shadow takes clicks too. So does X11 without
/// a compositing manager, where the rest of the window would be black, and there is no shadow.
pub(crate) fn set_window_regions(native: NativeWindow, regions: &[Region], scale: f32) {
    #[cfg(target_os = "macos")]
    {
        let areas: Vec<f64> = regions
            .iter()
            .flat_map(|region| {
                let bounds = region.bounds;
                [
                    bounds.origin.x,
                    bounds.origin.y,
                    bounds.size.width,
                    bounds.size.height,
                ]
            })
            .map(|value| crate::app::app_zoom::system_points(f32::from(value)))
            .collect();
        // The round corners, the shadow and the scale are the others'.
        let _ = scale;
        for region in regions {
            let _ = (region.radius, region.around, region.see_through);
        }
        unsafe {
            GhostexGpuiCaptureSetClickAreas(
                native as *mut std::ffi::c_void,
                areas.as_ptr(),
                regions.len(),
            )
        };
    }
    #[cfg(target_os = "windows")]
    windows::set_regions(native, regions, scale);
    #[cfg(target_os = "linux")]
    x11::set_regions(native, regions, scale);
}

/// The keyboard goes back to the app the user is in, and the window stays where it is.
pub(crate) fn give_keyboard_back(native: NativeWindow) {
    #[cfg(target_os = "macos")]
    {
        // It says whether the window had the keyboard, and hides it either way.
        hide_window(native);
        show_window(native, false);
    }
    #[cfg(target_os = "windows")]
    {
        let _ = native;
        windows::focus(windows::frontmost().id as usize);
    }
    #[cfg(target_os = "linux")]
    {
        // X11 can still send the card what is typed when Hyprland has another app in front.
        x11::give_keyboard_back(native);
        if crate::linux_hyprland::running_on_hyprland() {
            crate::linux_hyprland::keyboard::give_back();
        }
    }
}

/// The window that has X11's keyboard, for `return_keyboard`: 0 with a Wayland app in front.
#[cfg(target_os = "linux")]
pub(crate) fn keyboard_owner() -> Option<NativeWindow> {
    x11::keyboard_owner()
}

/// Gives the keyboard back to the window that had it before `native`, unless it is elsewhere now.
#[cfg(target_os = "linux")]
pub(crate) fn return_keyboard(native: NativeWindow, before: NativeWindow) {
    x11::return_keyboard(native, before);
    crate::linux_hyprland::keyboard::give_back_after_area();
}

/// Puts a prepared window over the ones `cover_screen` laid on the screens. On macOS its level does
/// that (`Piece` in hey_ghostex/floating.rs).
pub(crate) fn raise_window(native: NativeWindow) {
    #[cfg(target_os = "macos")]
    let _ = native;
    #[cfg(target_os = "windows")]
    windows::set_stays_on_top(native, true);
    #[cfg(target_os = "linux")]
    x11::raise(native);
}

/// Puts one of Ghostex's own windows over its others, without the keyboard and without pinning it
/// over other apps.
pub(crate) fn raise_among_own(native: NativeWindow) {
    if cfg!(target_os = "macos") {
        show_window(native, false);
    }
    #[cfg(target_os = "windows")]
    windows::to_top(native);
    #[cfg(target_os = "linux")]
    {
        x11::raise(native);
        crate::linux_hyprland::usable_areas::raise_own_window(native as u32);
    }
}

/// A window that pictures of the screen are taken without, by the system's number for it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LeftOut(#[cfg_attr(not(target_os = "macos"), allow(dead_code))] pub(crate) u32);

/// Leaves a window that stays on the screen out of the pictures of it (`grab::grab_area_without`),
/// until `back_in_pictures`. `None` where the system can't: Windows before version 2004, and Linux.
pub(crate) fn leave_out_of_pictures(native: NativeWindow) -> Option<LeftOut> {
    #[cfg(target_os = "macos")]
    {
        let number = unsafe { GhostexGpuiCaptureWindowNumber(native as *mut std::ffi::c_void) };
        (number != 0).then_some(LeftOut(number))
    }
    #[cfg(target_os = "windows")]
    {
        windows::set_in_pictures(native, false).then_some(LeftOut(0))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = native;
        None
    }
}

pub(crate) fn back_in_pictures(native: NativeWindow) {
    #[cfg(target_os = "windows")]
    windows::set_in_pictures(native, true);
    #[cfg(not(target_os = "windows"))]
    let _ = native;
}

/// Shows a prepared window that opened hidden at `frame`, right under `over`, which it never covers.
#[cfg(not(target_os = "macos"))]
pub(crate) fn show_window_under(
    native: NativeWindow,
    over: NativeWindow,
    frame: Bounds<Pixels>,
    scale: f32,
) {
    #[cfg(target_os = "windows")]
    windows::show_under(native, over, frame, scale);
    #[cfg(target_os = "linux")]
    x11::show_under(native, over, frame, scale);
}

/// Lets a window be resized from its edges, no smaller than `min`. GPUI gives a window with no
/// title bar no resize edges on macOS, whatever `is_resizable` says; elsewhere that option
/// allows it, and the edges come from the system or, on Linux, from the window manager or the window
/// itself (render/linux_window_edges.rs).
pub(crate) fn make_resizable(native: NativeWindow, min: gpui::Size<Pixels>) {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiCaptureMakeResizable(
            native as *mut std::ffi::c_void,
            crate::app::app_zoom::system_points(f32::from(min.width)),
            crate::app::app_zoom::system_points(f32::from(min.height)),
        )
    };
    #[cfg(not(target_os = "macos"))]
    let _ = (native, min);
}

/// `set_window_frame` for a window whose `frame` leaves out the shadow Linux gives it.
pub(crate) fn set_shown_frame(native: NativeWindow, frame: Bounds<Pixels>, scale: f32) {
    #[cfg(target_os = "linux")]
    x11::set_shown_frame(native, frame, scale);
    #[cfg(not(target_os = "linux"))]
    set_window_frame(native, frame, scale);
}

/// `window_frame` without the shadow Linux gives a window.
pub(crate) fn shown_frame(native: NativeWindow) -> Option<Bounds<Pixels>> {
    #[cfg(target_os = "linux")]
    return x11::shown_frame(native);
    #[cfg(not(target_os = "linux"))]
    window_frame(native)
}

/// Where a window is and how big, in the space `set_window_frame` places it in, read from the OS
/// so it works from inside the window's own event handlers too. `None` where GPUI's own
/// `Window::bounds` is used instead.
pub(crate) fn window_frame(native: NativeWindow) -> Option<Bounds<Pixels>> {
    #[cfg(target_os = "macos")]
    {
        let [mut x, mut y, mut width, mut height] = [0f64; 4];
        unsafe {
            GhostexGpuiCaptureWindowFrame(
                native as *mut std::ffi::c_void,
                &mut x,
                &mut y,
                &mut width,
                &mut height,
            )
        }
        .then(|| {
            Bounds::new(
                point(
                    px(crate::app::app_zoom::from_system_points(x)),
                    px(crate::app::app_zoom::from_system_points(y)),
                ),
                gpui::size(
                    px(crate::app::app_zoom::from_system_points(width)),
                    px(crate::app::app_zoom::from_system_points(height)),
                ),
            )
        })
    }
    #[cfg(target_os = "linux")]
    {
        x11::window_frame(native)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = native;
        None
    }
}

/// Whether the window is minimised, on Windows and macOS; elsewhere this is false. (Only Windows
/// minimises the floating page window on its own: it is a child window everywhere else.)
pub(crate) fn window_minimized(native: NativeWindow) -> bool {
    #[cfg(target_os = "macos")]
    return unsafe { GhostexGpuiWindowMinimized(native as *mut std::ffi::c_void) };
    #[cfg(target_os = "windows")]
    return unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(native as _) } != 0;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = native;
        false
    }
}

/// Whether Windows holds the window at a size of its own, maximized or snapped to a side: the frame
/// it goes back to is then another one. False elsewhere.
pub(crate) fn window_snapped(native: NativeWindow) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowPlacement, GetWindowRect, IsZoomed, WINDOWPLACEMENT,
        };
        let hwnd = native as windows_sys::Win32::Foundation::HWND;
        // SAFETY: both are plain data that Windows fills in, and `hwnd` is a window of this app.
        let (mut placement, mut now): (WINDOWPLACEMENT, RECT) = unsafe { std::mem::zeroed() };
        placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if unsafe { IsZoomed(hwnd) } != 0 {
            return true;
        }
        if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0
            || unsafe { GetWindowRect(hwnd, &mut now) } == 0
        {
            return false;
        }
        let back = placement.rcNormalPosition;
        let size = |rect: RECT| (rect.right - rect.left, rect.bottom - rect.top);
        size(back) != size(now)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = native;
        false
    }
}

/// Whether each display has its own Spaces, where a window that belongs to another (a child
/// window) can only be shown on its owner's display. False where displays share one desktop.
pub(crate) fn screens_have_separate_spaces() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { GhostexGpuiScreensHaveSeparateSpaces() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Whether the primary mouse button is held, so a window drag may still be going. False where it
/// cannot be read.
pub(crate) fn primary_mouse_button_down() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { GhostexGpuiPrimaryMouseButtonDown() }
    }
    #[cfg(target_os = "windows")]
    {
        windows::primary_mouse_button_down()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

/// Takes a child window off the window it belongs to (macOS), so the owner coming to the front
/// never shows it while it is hidden. Elsewhere a hidden window stays hidden on its own.
pub(crate) fn detach_from_parent(native: NativeWindow) {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiDetachChildWindow(native as *mut std::ffi::c_void)
    };
    #[cfg(not(target_os = "macos"))]
    let _ = native;
}

/// After the app moved a page window to another display: puts one that stood on its own there back
/// on the main window when it is on the main window's display now. macOS only.
#[cfg(target_os = "macos")]
pub(crate) fn rejoin_carrying_window(native: NativeWindow) {
    unsafe { GhostexGpuiRejoinCarryingWindow(native as *mut std::ffi::c_void) };
}

/// Takes a child window off its parent for a drag of its own and puts it back once the mouse
/// button is up (CDXC:AppModal 2026-11-25 in GpuiGhostexCapture.m). Nothing for a window without
/// a parent. macOS only, as its one caller (`child_window_drag_region`) is.
#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(crate) fn detach_from_parent_while_dragged(native: NativeWindow) {
    unsafe { GhostexGpuiDetachChildWindowWhileDragged(native as *mut std::ffi::c_void) };
}

/// Whether the window is a child window of another now (macOS). A page window left on a display
/// its parent's child cannot be shown on is not (CDXC:SessionChat 2026-12-01 in
/// GpuiGhostexCapture.m); elsewhere windows are never taken off their owner, so this is true.
pub(crate) fn has_parent(native: NativeWindow) -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { GhostexGpuiWindowHasParent(native as *mut std::ffi::c_void) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = native;
        true
    }
}

/// Shows the page window as the main window's (macOS): its child window, or a window of its own
/// carried by it when it sits on a display a child window cannot be shown on (CDXC:SessionChat
/// 2026-12-01 in GpuiGhostexCapture.m).
#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(crate) fn attach_page_window_to_main_window(
    native: NativeWindow,
    main_native_view: *mut std::ffi::c_void,
) {
    unsafe {
        GhostexGpuiAttachPageWindowToMainWindow(native as *mut std::ffi::c_void, main_native_view)
    };
}

/// Keeps an ordinary window above other apps' windows while `on_top`, or puts it back among them.
/// Unlike `prepare_floating_window` the window keeps its titlebar, its buttons and its place in
/// the taskbar and on its own desktop: a session's own window's Pin (app/session_popup/). Not
/// offered on Wayland (`supported`), which has no such state.
pub(crate) fn set_window_stays_on_top(native: NativeWindow, on_top: bool) {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiSetWindowStaysOnTop(native as *mut std::ffi::c_void, on_top)
    };
    #[cfg(target_os = "windows")]
    windows::set_stays_on_top(native, on_top);
    #[cfg(target_os = "linux")]
    x11::set_stays_on_top(native, on_top);
}

/// Lets a window opened at a fixed size be resized again, no smaller than `min` (device pixels).
/// Linux only: a tiling window manager floats a window whose size is fixed when it maps, and keeps
/// it floating once the limit is lifted; elsewhere the window was never fixed.
pub(crate) fn release_fixed_size(native: NativeWindow, min: (u32, u32)) {
    #[cfg(target_os = "linux")]
    x11::release_fixed_size(native, min);
    #[cfg(not(target_os = "linux"))]
    let _ = (native, min);
}

/// Gives a keyable window the keyboard again.
pub(crate) fn focus_window(native: NativeWindow) {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiCaptureFocusWindow(native as *mut std::ffi::c_void)
    };
    #[cfg(target_os = "windows")]
    windows::focus(native);
    #[cfg(target_os = "linux")]
    let _ = native;
}

/// Hides a window for a capture, so no part of it can show in the picture. Returns whether it had
/// the keyboard, for `show_window` to give it back.
pub(crate) fn hide_window(native: NativeWindow) -> bool {
    #[cfg(target_os = "macos")]
    return unsafe { GhostexGpuiCaptureHideWindow(native as *mut std::ffi::c_void) };
    #[cfg(target_os = "windows")]
    return windows::hide(native);
    #[cfg(target_os = "linux")]
    return x11::hide(native);
}

/// Shows a window `hide_window` hid, giving it the keyboard when `focus`.
pub(crate) fn show_window(native: NativeWindow, focus: bool) {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiCaptureShowWindow(native as *mut std::ffi::c_void, focus)
    };
    #[cfg(target_os = "windows")]
    windows::show(native, focus);
    #[cfg(target_os = "linux")]
    x11::show(native, focus);
}

/// The pointer in GPUI's global space, read from the OS.
pub(crate) fn pointer(scale: f32) -> Option<Point<Pixels>> {
    #[cfg(target_os = "macos")]
    {
        let _ = scale;
        let (mut x, mut y) = (0f64, 0f64);
        unsafe { GhostexGpuiPointerScreenLocation(&mut x, &mut y) }.then(|| {
            point(
                px(crate::app::app_zoom::from_system_points(x)),
                px(crate::app::app_zoom::from_system_points(y)),
            )
        })
    }
    #[cfg(target_os = "windows")]
    {
        windows::pointer(scale)
    }
    #[cfg(target_os = "linux")]
    {
        x11::pointer(scale)
    }
}

/// Whether a mouse button is held over anything but this window.
#[cfg(target_os = "linux")]
pub(crate) fn pressed_beside(native: NativeWindow) -> bool {
    x11::pressed_beside(native)
}

/// The app the user is in right now, unless it is Ghostex itself: then the last other app.
pub(crate) fn frontmost_app() -> FrontmostApp {
    #[cfg(target_os = "macos")]
    {
        FrontmostApp {
            id: i64::from(unsafe { GhostexGpuiCaptureFrontmostPid() }),
        }
    }
    #[cfg(target_os = "windows")]
    {
        windows::frontmost()
    }
    #[cfg(target_os = "linux")]
    {
        x11::frontmost()
    }
}

/// Starts remembering the last app in front that is not Ghostex, where the OS cannot tell it after
/// a click on the floating button activated Ghostex.
pub(crate) fn start_frontmost_tracking() {
    #[cfg(target_os = "windows")]
    windows::start_foreground_tracking();
}

#[cfg(target_os = "windows")]
mod windows {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

    use gpui::{Bounds, Pixels, Point, point, px};
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWLP_HWNDPARENT, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
        HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW,
        SetWindowPos, ShowWindow,
    };

    use super::FrontmostApp;

    static LAST_FOREGROUND: AtomicIsize = AtomicIsize::new(0);
    static TRACKING: AtomicBool = AtomicBool::new(false);

    pub(super) fn prepare(native: usize, _keyable: bool) {
        let hwnd = native as HWND;
        unsafe {
            // GPUI makes a pop-up owned by the Ghostex window that was active when it opened;
            // an owned window hides whenever that window is minimized.
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }

    /// CDXC:PlatformSupport 2026-11-19 WHY:
    /// Moving a window leaves it in its band, as the macOS move does. This always passed `HWND_TOPMOST`, so the floating page window, once a drag ended where it had to be put back (`frame::settle`), and an unpinned session window resized by Expand or Shrink became topmost: they floated over other apps, and the page window's ⋯ menu, a non-topmost pop-up it owns, stacked behind it. A floating capture window is topmost from `prepare` and is still raised to the top of that band here.
    pub(super) fn set_frame(native: usize, frame: Bounds<Pixels>, scale: f32) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, SWP_NOZORDER, WS_EX_TOPMOST,
        };
        let device = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let hwnd = native as HWND;
        let topmost = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0;
        let (after, order) = if topmost {
            (HWND_TOPMOST, 0)
        } else {
            (std::ptr::null_mut(), SWP_NOZORDER)
        };
        unsafe {
            SetWindowPos(
                hwnd,
                after,
                device(frame.origin.x),
                device(frame.origin.y),
                device(frame.size.width),
                device(frame.size.height),
                SWP_NOACTIVATE | SWP_SHOWWINDOW | order,
            );
        }
    }

    /// CDXC:SessionChat 2026-11-26 WHY:
    /// This always answered "not held" on Windows, so a Live page window dragged or resized and then held still for half a second mid-drag was "put back" (`frame::settle`) while the button was still down. `GetAsyncKeyState` reads the physical buttons, so with the buttons swapped in Settings the primary one is the right button.
    pub(super) fn primary_mouse_button_down() -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
        let primary = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        let state = unsafe { GetAsyncKeyState(i32::from(primary)) };
        state as u16 & 0x8000 != 0
    }

    pub(super) fn set_regions(native: usize, regions: &[super::Region], scale: f32) {
        use windows_sys::Win32::Graphics::Gdi::{
            CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, SetWindowRgn,
        };
        let device = |value: Pixels| (f32::from(value) * scale).round() as i32;
        unsafe {
            let cut = CreateRectRgn(0, 0, 0, 0);
            for region in regions {
                let bounds = region.bounds.dilate(region.around);
                let one = CreateRectRgn(
                    device(bounds.left()),
                    device(bounds.top()),
                    device(bounds.right()),
                    device(bounds.bottom()),
                );
                CombineRgn(cut, cut, one, RGN_OR);
                DeleteObject(one);
            }
            // The system owns the region from here on.
            SetWindowRgn(native as HWND, cut, 1);
        }
    }

    pub(super) fn focus(native: usize) {
        unsafe { SetForegroundWindow(native as HWND) };
    }

    pub(super) fn to_top(native: usize) {
        unsafe {
            SetWindowPos(
                native as HWND,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }

    pub(super) fn set_stays_on_top(native: usize, on_top: bool) {
        unsafe {
            SetWindowPos(
                native as HWND,
                if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }

    /// Windows takes a frame to follow. Others can't see the window in a shared screen either
    /// meanwhile, so it is only for the moment of a picture.
    pub(super) fn set_in_pictures(native: usize, shown: bool) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
        };
        let who = if shown {
            WDA_NONE
        } else {
            WDA_EXCLUDEFROMCAPTURE
        };
        unsafe { SetWindowDisplayAffinity(native as HWND, who) != 0 }
    }

    pub(super) fn show_under(native: usize, over: usize, frame: Bounds<Pixels>, scale: f32) {
        let device = |value: Pixels| (f32::from(value) * scale).round() as i32;
        unsafe {
            SetWindowPos(
                native as HWND,
                over as HWND,
                device(frame.origin.x),
                device(frame.origin.y),
                device(frame.size.width),
                device(frame.size.height),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub(super) fn hide(native: usize) -> bool {
        let hwnd = native as HWND;
        let had_focus = unsafe { GetForegroundWindow() } == hwnd;
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        had_focus
    }

    pub(super) fn show(native: usize, focus: bool) {
        let hwnd = native as HWND;
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        if focus {
            unsafe { SetForegroundWindow(hwnd) };
        }
    }

    pub(super) fn pointer(scale: f32) -> Option<Point<Pixels>> {
        let mut position = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut position) } != 0)
            .then(|| point(px(position.x as f32 / scale), px(position.y as f32 / scale)))
    }

    fn is_own(hwnd: HWND) -> bool {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid == unsafe { GetCurrentProcessId() }
    }

    pub(super) fn frontmost() -> FrontmostApp {
        let hwnd = unsafe { GetForegroundWindow() };
        if !hwnd.is_null() && !is_own(hwnd) {
            return FrontmostApp { id: hwnd as i64 };
        }
        FrontmostApp {
            id: LAST_FOREGROUND.load(Ordering::Relaxed) as i64,
        }
    }

    pub(super) fn start_foreground_tracking() {
        if TRACKING.swap(true, Ordering::Relaxed) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("ghostex-capture-foreground".into())
            .spawn(|| {
                loop {
                    let hwnd = unsafe { GetForegroundWindow() };
                    if !hwnd.is_null() && !is_own(hwnd) {
                        LAST_FOREGROUND.store(hwnd as isize, Ordering::Relaxed);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            });
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::sync::OnceLock;

    use gpui::{Bounds, Pixels, Point, point, px};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask, InputFocus,
        KeyButMask,
    };
    use x11rb::rust_connection::RustConnection;

    use super::FrontmostApp;

    fn connection() -> Option<&'static (RustConnection, u32)> {
        static CONNECTION: OnceLock<Option<(RustConnection, u32)>> = OnceLock::new();
        CONNECTION
            .get_or_init(|| {
                let (connection, screen) = x11rb::connect(None).ok()?;
                let root = connection.setup().roots.get(screen)?.root;
                Some((connection, root))
            })
            .as_ref()
    }

    fn atom(connection: &RustConnection, name: &[u8]) -> Option<u32> {
        Some(connection.intern_atom(false, name).ok()?.reply().ok()?.atom)
    }

    pub(super) fn release_fixed_size(native: usize, min: (u32, u32)) {
        use x11rb::wrapper::ConnectionExt as _;
        let Some((connection, _)) = connection() else {
            return;
        };
        let Some(hints) = atom(connection, b"WM_SIZE_HINTS") else {
            return;
        };
        // ICCCM WM_SIZE_HINTS: flags (PMinSize = 16), four padding words, then the minimum size;
        // no maximum, so the window manager lets it grow again.
        let mut value = [0u32; 18];
        value[0] = 16;
        value[5] = min.0;
        value[6] = min.1;
        let _ = connection.change_property32(
            x11rb::protocol::xproto::PropMode::REPLACE,
            native as u32,
            AtomEnum::WM_NORMAL_HINTS,
            hints,
            &value,
        );
        let _ = connection.flush();
    }

    pub(super) fn prepare(native: usize, keyable: bool) {
        // The button is an override-redirect pop-up the window manager leaves alone; keyable
        // windows are managed, so they ask to stay above and on every desktop.
        if !keyable {
            return;
        }
        let Some((connection, root)) = connection() else {
            return;
        };
        let (Some(state), Some(above), Some(sticky), Some(skip_taskbar)) = (
            atom(connection, b"_NET_WM_STATE"),
            atom(connection, b"_NET_WM_STATE_ABOVE"),
            atom(connection, b"_NET_WM_STATE_STICKY"),
            atom(connection, b"_NET_WM_STATE_SKIP_TASKBAR"),
        ) else {
            return;
        };
        for pair in [[above, sticky], [skip_taskbar, 0]] {
            let event =
                ClientMessageEvent::new(32, native as u32, state, [1, pair[0], pair[1], 1, 0]);
            let _ = connection.send_event(
                false,
                *root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            );
        }
        let _ = connection.flush();
    }

    pub(super) fn set_stays_on_top(native: usize, on_top: bool) {
        let Some((connection, root)) = connection() else {
            return;
        };
        let (Some(state), Some(above)) = (
            atom(connection, b"_NET_WM_STATE"),
            atom(connection, b"_NET_WM_STATE_ABOVE"),
        ) else {
            return;
        };
        // `_NET_WM_STATE_ADD` is 1 and `_NET_WM_STATE_REMOVE` 0; the last 1 says a normal app asks.
        let event = ClientMessageEvent::new(
            32,
            native as u32,
            state,
            [u32::from(on_top), above, 0, 1, 0],
        );
        let _ = connection.send_event(
            false,
            *root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        );
        let _ = connection.flush();
    }

    pub(super) fn set_frame(native: usize, frame: Bounds<Pixels>, scale: f32) {
        let Some((connection, _)) = connection() else {
            return;
        };
        let device = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let aux = ConfigureWindowAux::new()
            .x(device(frame.origin.x))
            .y(device(frame.origin.y))
            .width(device(frame.size.width).max(1) as u32)
            .height(device(frame.size.height).max(1) as u32);
        let _ = connection.configure_window(native as u32, &aux);
        let _ = connection.flush();
    }

    /// The pixels of shadow a window has around it: left, right, top and bottom. Hyprland has it
    /// draw none.
    fn shadow(connection: &RustConnection, native: usize) -> [i32; 4] {
        if crate::linux_hyprland::running_on_hyprland() {
            return [0; 4];
        }
        let read = || -> Option<[i32; 4]> {
            let extents = atom(connection, b"_GTK_FRAME_EXTENTS")?;
            let reply = connection
                .get_property(false, native as u32, extents, AtomEnum::CARDINAL, 0, 4)
                .ok()?
                .reply()
                .ok()?;
            let sides: Vec<i32> = reply.value32()?.map(|side| side as i32).collect();
            sides.try_into().ok()
        };
        read().unwrap_or_default()
    }

    /// CDXC:GhostexCapture 2026-12-30 WHY:
    /// KDE holds a window to the fixed size it says it has. The prompt box said the size it opened with, without its shadow, so it could neither get the room for the shadow nor grow with its text.
    pub(super) fn set_shown_frame(native: usize, frame: Bounds<Pixels>, scale: f32) {
        use x11rb::properties::WmSizeHints;
        if crate::linux_hyprland::running_on_hyprland() {
            return set_frame(native, frame, scale);
        }
        let Some((connection, _)) = connection() else {
            return;
        };
        let window = native as u32;
        let [left, right, top, bottom] = shadow(connection, native);
        let device = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let (width, height) = (
            device(frame.size.width).max(1) + left + right,
            device(frame.size.height).max(1) + top + bottom,
        );
        let hints = WmSizeHints::get_normal_hints(connection, window)
            .ok()
            .and_then(|cookie| cookie.reply().ok().flatten());
        if let Some(mut hints) = hints
            && hints.max_size.is_some()
            && hints.min_size == hints.max_size
        {
            hints.min_size = Some((width, height));
            hints.max_size = Some((width, height));
            let _ = hints.set_normal_hints(connection, window);
        }
        let aux = ConfigureWindowAux::new()
            .x(device(frame.origin.x) - left)
            .y(device(frame.origin.y) - top)
            .width(width as u32)
            .height(height as u32);
        let _ = connection.configure_window(window, &aux);
        let _ = connection.flush();
    }

    pub(super) fn set_regions(native: usize, regions: &[super::Region], scale: f32) {
        use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
        use x11rb::protocol::xproto::{ClipOrdering, Rectangle};
        let Some((connection, _)) = connection() else {
            return;
        };
        let device = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let mut rows = Vec::new();
        for region in regions {
            let (left, top) = (device(region.bounds.left()), device(region.bounds.top()));
            let (right, bottom) = (
                device(region.bounds.right()),
                device(region.bounds.bottom()),
            );
            let radius = device(region.radius);
            let row = |y: i32, high: i32, inset: i32| Rectangle {
                x: (left + inset) as i16,
                y: y as i16,
                width: (right - left - 2 * inset).max(1) as u16,
                height: high.max(1) as u16,
            };
            let insets: Vec<i32> = (0..radius)
                .map(|line| {
                    let up = radius as f32 - line as f32 - 0.5;
                    let across = ((radius * radius) as f32 - up * up).max(0.0).sqrt();
                    (radius as f32 - across).round() as i32
                })
                .collect();
            rows.extend(
                (0..)
                    .zip(&insets)
                    .map(|(line, inset)| row(top + line, 1, *inset)),
            );
            rows.push(row(top + radius, bottom - top - 2 * radius, 0));
            rows.extend(
                (bottom - radius..)
                    .zip(insets.iter().rev())
                    .map(|(line, inset)| row(line, 1, *inset)),
            );
        }
        let kind = match regions.first() {
            Some(region) if !region.see_through => SK::BOUNDING,
            _ => SK::INPUT,
        };
        let _ = connection.shape_rectangles(
            SO::SET,
            kind,
            ClipOrdering::UNSORTED,
            native as u32,
            0,
            0,
            &rows,
        );
        let _ = connection.flush();
    }

    pub(super) fn raise(native: usize) {
        use x11rb::protocol::xproto::StackMode;
        let Some((connection, _)) = connection() else {
            return;
        };
        let aux = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        let _ = connection.configure_window(native as u32, &aux);
        let _ = connection.flush();
    }

    pub(super) fn show_under(native: usize, over: usize, frame: Bounds<Pixels>, scale: f32) {
        use x11rb::protocol::xproto::StackMode;
        let Some((connection, _)) = connection() else {
            return;
        };
        set_frame(native, frame, scale);
        let aux = ConfigureWindowAux::new()
            .sibling(over as u32)
            .stack_mode(StackMode::BELOW);
        let _ = connection.configure_window(native as u32, &aux);
        let _ = connection.map_window(native as u32);
        let _ = connection.flush();
    }

    pub(super) fn hide(native: usize) -> bool {
        let Some((connection, _)) = connection() else {
            return false;
        };
        let had_focus = connection
            .get_input_focus()
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.focus == native as u32);
        let _ = connection.unmap_window(native as u32);
        let _ = connection.flush();
        had_focus
    }

    pub(super) fn show(native: usize, focus: bool) {
        let Some((connection, _)) = connection() else {
            return;
        };
        let _ = connection.map_window(native as u32);
        if focus {
            let _ =
                connection.set_input_focus(InputFocus::PARENT, native as u32, x11rb::CURRENT_TIME);
        }
        let _ = connection.flush();
    }

    /// Only on Hyprland, where a window has no shadow of its own around it.
    ///
    /// CDXC:GhostexCapture 2026-12-30 WHY:
    /// A window can't be asked by GPUI while it handles a key, and Escape is how the prompt box and the picture editor are closed. So where they were left was never kept, and they came back on the main window's monitor.
    pub(super) fn window_frame(native: usize) -> Option<Bounds<Pixels>> {
        if !crate::linux_hyprland::running_on_hyprland() {
            return None;
        }
        shown_frame(native)
    }

    pub(super) fn shown_frame(native: usize) -> Option<Bounds<Pixels>> {
        let (connection, root) = connection()?;
        let window = native as u32;
        let [left, right, top, bottom] = shadow(connection, native);
        let size = connection.get_geometry(window).ok()?;
        let corner = connection
            .translate_coordinates(window, *root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let size = size.reply().ok()?;
        let pixels = crate::app::window::screen_points::pixels_in_a_point();
        let ours = |length: f32| px(length / pixels);
        Some(Bounds::new(
            point(
                ours((i32::from(corner.dst_x) + left) as f32),
                ours((i32::from(corner.dst_y) + top) as f32),
            ),
            gpui::size(
                ours((i32::from(size.width) - left - right) as f32),
                ours((i32::from(size.height) - top - bottom) as f32),
            ),
        ))
    }

    pub(super) fn keyboard_owner() -> Option<usize> {
        let (connection, _) = connection()?;
        Some(connection.get_input_focus().ok()?.reply().ok()?.focus as usize)
    }

    /// GPUI types into a small window inside its own, so `native` has the keyboard through that too.
    pub(super) fn return_keyboard(native: usize, before: usize) {
        let Some((connection, _)) = connection() else {
            return;
        };
        let Some(owner) = keyboard_owner().map(|owner| owner as u32) else {
            return;
        };
        let inside = || {
            let tree = connection.query_tree(owner).ok()?.reply().ok()?;
            (tree.parent == native as u32).then_some(())
        };
        if owner == native as u32 || inside().is_some() {
            let give = |to: u32| {
                connection
                    .set_input_focus(InputFocus::PARENT, to, x11rb::CURRENT_TIME)
                    .is_ok_and(|given| given.check().is_ok())
            };
            // That window may have closed meanwhile.
            if !give(before as u32) {
                give(x11rb::NONE);
            }
        }
    }

    /// Only when `native` has it: the user may be somewhere else by now.
    pub(super) fn give_keyboard_back(native: usize) {
        let Some((connection, _)) = connection() else {
            return;
        };
        let has_it = connection
            .get_input_focus()
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.focus == native as u32);
        let app = frontmost().id as u32;
        if has_it && app != 0 {
            let _ = connection.set_input_focus(InputFocus::PARENT, app, x11rb::CURRENT_TIME);
            let _ = connection.flush();
        }
    }

    pub(super) fn pointer(scale: f32) -> Option<Point<Pixels>> {
        if crate::linux_hyprland::running_on_hyprland()
            && let Some((x, y)) = crate::linux_hyprland::usable_areas::pointer()
        {
            return Some(point(px(x / scale), px(y / scale)));
        }
        let (connection, root) = connection()?;
        let reply = connection.query_pointer(*root).ok()?.reply().ok()?;
        Some(point(
            px(reply.root_x as f32 / scale),
            px(reply.root_y as f32 / scale),
        ))
    }

    pub(super) fn pressed_beside(native: usize) -> bool {
        let Some((connection, root)) = connection() else {
            return false;
        };
        let reply = connection.query_pointer(*root).ok();
        reply
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| {
                let held = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
                reply.mask.intersects(held) && reply.child != native as u32
            })
    }

    pub(super) fn frontmost() -> FrontmostApp {
        let Some((connection, root)) = connection() else {
            return FrontmostApp::default();
        };
        let Some(active) = atom(connection, b"_NET_ACTIVE_WINDOW") else {
            return FrontmostApp::default();
        };
        let id = connection
            .get_property(false, *root, active, AtomEnum::WINDOW, 0, 1)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().and_then(|mut values| values.next()))
            .unwrap_or(0);
        FrontmostApp { id: i64::from(id) }
    }
}
