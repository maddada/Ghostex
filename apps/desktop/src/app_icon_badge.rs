//! App icon unread count badge (Q5427): mirrors the titlebar notification bell's unread count to
//! the OS app icon (macOS Dock badge, Windows taskbar overlay icon, Linux Unity LauncherEntry
//! D-Bus API). Zero clears it, and the `showAppIconUnreadBadge` setting in Settings > Notifications
//! turns it on or off (default on).

use std::sync::{LazyLock, Mutex};

use crate::shared_settings;

// Compiled on every platform so the drawing can be rendered and checked anywhere.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod render;

pub(crate) const SHOW_APP_ICON_UNREAD_BADGE_SETTINGS_KEY: &str = "showAppIconUnreadBadge";

#[derive(Default)]
struct BadgeState {
    /// Latest count reported by the lead window's notification feed (before the setting gate).
    raw_count: usize,
    /// Effective count last sent to the OS (`None` until first applied).
    applied: Option<usize>,
}

static STATE: LazyLock<Mutex<BadgeState>> = LazyLock::new(|| Mutex::new(BadgeState::default()));

/// CDXC:Extensions 2026-12-03 WHY:
/// The badge mirrors the bell's unread count, and only opening the bell's panel marks rows seen.
/// With the bell off (its default since 2026-12-03, packages/settings-catalog defaults.rs) a count
/// on the app icon could never be cleared, so the badge is off whenever the bell is.
pub(crate) fn enabled_in_settings() -> bool {
    shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get(SHOW_APP_ICON_UNREAD_BADGE_SETTINGS_KEY)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
        && crate::notification_feed::notification_bell_enabled_in_settings()
}

/// Updates the OS app icon badge to `count` (or 0 when the setting is off).
pub(crate) fn set_unread_count(count: usize) {
    let effective = if enabled_in_settings() { count } else { 0 };
    let should_apply = {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        state.raw_count = count;
        if state.applied == Some(effective) {
            false
        } else {
            state.applied = Some(effective);
            true
        }
    };
    if should_apply {
        apply_platform_badge(effective);
    }
}

/// Re-evaluates the badge after Settings are saved so toggling `showAppIconUnreadBadge` clears or
/// restores the badge immediately.
pub(crate) fn on_settings_saved() {
    let raw = STATE.lock().unwrap_or_else(|e| e.into_inner()).raw_count;
    set_unread_count(raw);
}

/// Clears the app icon badge (used when the last lead window closes or quits).
pub(crate) fn clear() {
    set_unread_count(0);
}

#[cfg(target_os = "macos")]
fn apply_platform_badge(count: usize) {
    unsafe extern "C" {
        fn GhostexGpuiAppIconSetBadgeLabel(label: *const std::ffi::c_char);
    }
    if count == 0 {
        unsafe { GhostexGpuiAppIconSetBadgeLabel(std::ptr::null()) };
        return;
    }
    let text = crate::notification_feed::notification_feed_badge_label(count);
    if let Ok(label) = std::ffi::CString::new(text) {
        unsafe { GhostexGpuiAppIconSetBadgeLabel(label.as_ptr()) };
    }
}

#[cfg(target_os = "linux")]
fn apply_platform_badge(count: usize) {
    use std::collections::HashMap;
    use std::sync::mpsc;

    static SENDER: LazyLock<mpsc::Sender<usize>> = LazyLock::new(|| {
        let (tx, rx) = mpsc::channel::<usize>();
        let _ = std::thread::Builder::new()
            .name("ghostex-app-icon-badge".to_string())
            .spawn(move || {
                let mut connection: Option<zbus::blocking::Connection> = None;
                while let Ok(mut pending) = rx.recv() {
                    // Coalesce bursts so rapid feed updates emit only the latest count.
                    while let Ok(newer) = rx.try_recv() {
                        pending = newer;
                    }
                    if connection.is_none() {
                        connection = zbus::blocking::Connection::session().ok();
                    }
                    let Some(conn) = connection.as_ref() else {
                        continue;
                    };
                    let mut properties: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
                    properties.insert("count", zbus::zvariant::Value::I64(pending as i64));
                    properties.insert("count-visible", zbus::zvariant::Value::Bool(pending > 0));
                    let result = conn.emit_signal(
                        Option::<zbus::names::BusName<'_>>::None,
                        "/com/canonical/Unity/LauncherEntry/ghostex",
                        "com.canonical.Unity.LauncherEntry",
                        "Update",
                        &("application://ghostex.desktop", properties),
                    );
                    if result.is_err() {
                        connection = None;
                    }
                }
            });
        tx
    });

    let _ = SENDER.send(count);
}

#[cfg(target_os = "windows")]
fn apply_platform_badge(count: usize) {
    windows_badge::apply(count);
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn apply_platform_badge(_count: usize) {}

/// Redraws the Windows taskbar badge when a window that shows it moved to a display with another
/// scale, so the icon keeps matching the taskbar's pixel size there. Cheap when nothing changed:
/// it only reads the DPI of the windows the badge was set on.
#[cfg(target_os = "windows")]
pub(crate) fn refresh_for_display_scale() {
    windows_badge::refresh_for_display_scale();
}

/// Lets a window that can carry the Windows taskbar badge put it back when Explorer recreates
/// its taskbar button (an Explorer restart drops every overlay icon), and gives it the badge now
/// if one is showing and the window does not have it yet. Call it once per main or pop-out
/// window, on the thread that owns the window.
#[cfg(target_os = "windows")]
pub(crate) fn watch_window(window: &gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::Win32(handle) = handle.as_raw() {
        windows_badge::watch_window(handle.hwnd.get() as windows_sys::Win32::Foundation::HWND);
    }
}

/// The count the Windows badge should show right now (after the setting gate), or 0.
#[cfg(target_os = "windows")]
fn applied_count() -> usize {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .applied
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
mod windows_badge {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};

    use super::render::render_badge_bgra;
    use ::windows::Win32::Foundation::HWND;
    use ::windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use ::windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use ::windows::Win32::UI::WindowsAndMessaging::HICON;
    use ::windows::core::PCWSTR;
    use windows_sys::Win32::Foundation::{HWND as SysHWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject, HGDIOBJ,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CreateIconIndirect, DestroyIcon, EnumWindows, GW_OWNER,
        GetWindow, GetWindowThreadProcessId, HICON as SysHICON, ICONINFO, IsWindowVisible,
        MSGFLT_ALLOW, RegisterWindowMessageW, SM_CXSMICON, WM_NCDESTROY,
    };

    /// Deletes a GDI object when dropped, so every return path frees it exactly once.
    struct GdiObject(HGDIOBJ);

    impl Drop for GdiObject {
        fn drop(&mut self) {
            unsafe { DeleteObject(self.0) };
        }
    }

    /// Balances a successful `CoInitializeEx` on this thread (S_OK and S_FALSE both count).
    struct ComApartment(bool);

    impl Drop for ComApartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    const TASKBAR_BUTTON_SUBCLASS_ID: usize = 0x6758_6261_6467; // "gxbadg"

    /// The message Explorer sends a window when it (re)creates the window's taskbar button.
    fn taskbar_button_created_message() -> u32 {
        static MESSAGE: OnceLock<u32> = OnceLock::new();
        *MESSAGE.get_or_init(|| {
            let name: Vec<u16> = "TaskbarButtonCreated".encode_utf16().chain([0]).collect();
            unsafe { RegisterWindowMessageW(name.as_ptr()) }
        })
    }

    /// CDXC:Notifications 2026-11-30 WHY:
    /// GPUI's Windows window lets the app see none of its messages, so the badge listens for
    /// `TaskbarButtonCreated` through a comctl32 subclass, the same way the CEF hosts paint their
    /// background (`cef/windows.rs`). Explorer sends it when it restarts (dropping every overlay)
    /// and when a new window's button appears, so both get the current badge back. The message
    /// filter lets it through when Ghostex runs elevated and Explorer does not.
    pub(super) fn watch_window(hwnd: SysHWND) {
        if hwnd.is_null() {
            return;
        }
        let message = taskbar_button_created_message();
        if message == 0 {
            return;
        }
        unsafe {
            ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, std::ptr::null_mut());
            SetWindowSubclass(
                hwnd,
                Some(taskbar_button_subclass_proc),
                TASKBAR_BUTTON_SUBCLASS_ID,
                0,
            );
        }
        let count = super::applied_count();
        let already_shown = SHOWN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|shown| {
                shown
                    .windows
                    .iter()
                    .any(|&(shown, _)| shown == hwnd as usize)
            });
        if count > 0 && !already_shown {
            apply(count);
        }
    }

    unsafe extern "system" fn taskbar_button_subclass_proc(
        hwnd: SysHWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _subclass_id: usize,
        _data: usize,
    ) -> LRESULT {
        if message == WM_NCDESTROY {
            unsafe {
                RemoveWindowSubclass(
                    hwnd,
                    Some(taskbar_button_subclass_proc),
                    TASKBAR_BUTTON_SUBCLASS_ID,
                );
            }
        } else if message != 0 && message == taskbar_button_created_message() {
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            let count = super::applied_count();
            if count > 0 {
                apply(count);
            }
            return result;
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    /// The count last shown and the DPI each window's badge was drawn for (window handles kept
    /// as integers so the record can live in a static).
    struct Shown {
        count: usize,
        windows: Vec<(usize, u32)>,
    }

    static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

    fn process_top_level_hwnds() -> Vec<SysHWND> {
        unsafe extern "system" fn visit(hwnd: SysHWND, lparam: LPARAM) -> windows_sys::core::BOOL {
            let list = unsafe { &mut *(lparam as *mut Vec<SysHWND>) };
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if pid == std::process::id()
                && unsafe { IsWindowVisible(hwnd) } != 0
                && unsafe { GetWindow(hwnd, GW_OWNER) }.is_null()
            {
                list.push(hwnd);
            }
            1
        }
        let mut list = Vec::new();
        unsafe { EnumWindows(Some(visit), &mut list as *mut Vec<SysHWND> as LPARAM) };
        list
    }

    fn window_dpi(hwnd: SysHWND) -> u32 {
        match unsafe { GetDpiForWindow(hwnd) } {
            0 => 96,
            dpi => dpi,
        }
    }

    /// CDXC:Notifications 2026-11-30 WHY:
    /// `SetOverlayIcon` wants a small icon, 16x16 at 96 DPI, and the taskbar scales whatever it is
    /// given to that size for the display. The icon is drawn at `SM_CXSMICON` for the window's
    /// DPI (20px at 125%, 28px at 175%, 32px at 200%), so Windows shows it pixel for pixel
    /// instead of shrinking a fixed 32px image.
    fn create_badge_hicon(count: usize, dpi: u32) -> Option<SysHICON> {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.clamp(16, 256);
        let label = crate::notification_feed::notification_feed_badge_label(count);
        let bgra = render_badge_bgra(size as u32, &label)?;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color_bitmap = unsafe {
            CreateDIBSection(
                std::ptr::null_mut(),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            )
        };
        if color_bitmap.is_null() {
            return None;
        }
        let color_bitmap = GdiObject(color_bitmap);
        if bits.is_null() {
            return None;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), bgra.len());
        }
        // An icon with an alpha channel takes its shape from the alpha; the AND mask must be all
        // zero (opaque). Monochrome bitmap rows are padded to 16 bits.
        let mask_stride = (size as usize).div_ceil(16) * 2;
        let mask_bits = vec![0u8; mask_stride * size as usize];
        let mask_bitmap = unsafe { CreateBitmap(size, size, 1, 1, mask_bits.as_ptr().cast()) };
        if mask_bitmap.is_null() {
            return None;
        }
        let mask_bitmap = GdiObject(mask_bitmap);
        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bitmap.0,
            hbmColor: color_bitmap.0,
        };
        // CreateIconIndirect copies both bitmaps, so the guards free ours right after.
        let hicon = unsafe { CreateIconIndirect(&icon_info) };
        (!hicon.is_null()).then_some(hicon)
    }

    pub(super) fn apply(count: usize) {
        let hwnds = process_top_level_hwnds();
        let shown = apply_to(count, &hwnds);
        *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = shown;
    }

    pub(super) fn refresh_for_display_scale() {
        let count = {
            let shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
            let Some(shown) = shown.as_ref() else {
                return;
            };
            let moved = shown
                .windows
                .iter()
                .any(|&(hwnd, dpi)| window_dpi(hwnd as SysHWND) != dpi);
            if !moved {
                return;
            }
            shown.count
        };
        apply(count);
    }

    /// Sets (or clears, at zero) the overlay on `hwnds`, one icon per distinct DPI, and returns
    /// what was shown.
    fn apply_to(count: usize, hwnds: &[SysHWND]) -> Option<Shown> {
        if hwnds.is_empty() {
            return None;
        }
        unsafe {
            // Declared before `taskbar` so the COM object is released before the apartment.
            let _apartment = ComApartment(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
            let Ok(taskbar): ::windows::core::Result<ITaskbarList3> =
                CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
            else {
                return None;
            };
            if taskbar.HrInit().is_err() {
                return None;
            }
            if count == 0 {
                for &hwnd in hwnds {
                    let _ = taskbar.SetOverlayIcon(HWND(hwnd), HICON::default(), PCWSTR::null());
                }
                return None;
            }
            let description: Vec<u16> = format!(
                "{count} unread {}",
                if count == 1 {
                    "notification"
                } else {
                    "notifications"
                }
            )
            .encode_utf16()
            .chain([0])
            .collect();
            let mut by_dpi: BTreeMap<u32, Vec<SysHWND>> = BTreeMap::new();
            for &hwnd in hwnds {
                by_dpi.entry(window_dpi(hwnd)).or_default().push(hwnd);
            }
            let mut windows = Vec::with_capacity(hwnds.len());
            for (dpi, group) in by_dpi {
                let Some(hicon) = create_badge_hicon(count, dpi) else {
                    continue;
                };
                for hwnd in group {
                    let _ = taskbar.SetOverlayIcon(
                        HWND(hwnd),
                        HICON(hicon),
                        PCWSTR(description.as_ptr()),
                    );
                    windows.push((hwnd as usize, dpi));
                }
                DestroyIcon(hicon);
            }
            Some(Shown { count, windows })
        }
    }
}
