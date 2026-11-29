//! App icon unread count badge (Q5427): mirrors the titlebar notification bell's unread count to
//! the OS app icon (macOS Dock badge, Windows taskbar overlay icon, Linux Unity LauncherEntry
//! D-Bus API). Zero clears it, and the `showAppIconUnreadBadge` setting in Settings > Notifications
//! turns it on or off (default on).

use std::sync::{LazyLock, Mutex};

use crate::shared_settings;

pub(crate) const SHOW_APP_ICON_UNREAD_BADGE_SETTINGS_KEY: &str = "showAppIconUnreadBadge";

#[derive(Default)]
struct BadgeState {
    /// Latest count reported by the lead window's notification feed (before the setting gate).
    raw_count: usize,
    /// Effective count last sent to the OS (`None` until first applied).
    applied: Option<usize>,
}

static STATE: LazyLock<Mutex<BadgeState>> = LazyLock::new(|| Mutex::new(BadgeState::default()));

pub(crate) fn enabled_in_settings() -> bool {
    shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get(SHOW_APP_ICON_UNREAD_BADGE_SETTINGS_KEY)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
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

/// Renders a 32x32 premultiplied BGRA circular badge with white count text (`1`..`99`, `99+`).
/// Compiled on all platforms so the pixel rasterizer is verified on Linux even though only the
/// Windows taskbar overlay icon consumes it.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn render_badge_bgra_32(count: usize) -> Vec<u8> {
    const SIZE: usize = 32;
    let mut pixels = vec![0u8; SIZE * SIZE * 4];
    let center = (SIZE as f32 - 1.0) * 0.5;
    let outer_r = 15.0_f32;
    let rim_r = 13.5_f32;

    // Red badge fill (#e11d48) with a crisp white rim so it reads on light and dark taskbars.
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > outer_r + 0.5 {
                continue;
            }
            let alpha = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            let (r, g, b) = if dist >= rim_r {
                (255.0_f32, 255.0_f32, 255.0_f32)
            } else {
                (225.0_f32, 29.0_f32, 72.0_f32)
            };
            let idx = (y * SIZE + x) * 4;
            pixels[idx] = (b * alpha).round() as u8;
            pixels[idx + 1] = (g * alpha).round() as u8;
            pixels[idx + 2] = (r * alpha).round() as u8;
            pixels[idx + 3] = (255.0 * alpha).round() as u8;
        }
    }

    let label = crate::notification_feed::notification_feed_badge_label(count);
    let chars: Vec<char> = label.chars().collect();
    let scale = if chars.len() >= 3 { 1usize } else { 2usize };
    let glyph_w = 5 * scale;
    let glyph_h = 7 * scale;
    let gap = if scale == 1 { 1 } else { 2 };
    let total_w = chars.len() * glyph_w + chars.len().saturating_sub(1) * gap;
    let start_x = SIZE.saturating_sub(total_w) / 2;
    let start_y = SIZE.saturating_sub(glyph_h) / 2;

    for (index, ch) in chars.iter().enumerate() {
        let bitmap = badge_glyph_5x7(*ch);
        let origin_x = start_x + index * (glyph_w + gap);
        for (row_idx, row_bits) in bitmap.iter().enumerate() {
            for col in 0..5 {
                if (row_bits >> (4 - col)) & 1 == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let px = origin_x + col * scale + sx;
                        let py = start_y + row_idx * scale + sy;
                        if px < SIZE && py < SIZE {
                            let idx = (py * SIZE + px) * 4;
                            pixels[idx] = 255;
                            pixels[idx + 1] = 255;
                            pixels[idx + 2] = 255;
                            pixels[idx + 3] = 255;
                        }
                    }
                }
            }
        }
    }
    pixels
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn badge_glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        _ => [0; 7],
    }
}

#[cfg(target_os = "windows")]
mod windows_badge {
    use super::render_badge_bgra_32;
    use ::windows::Win32::Foundation::HWND;
    use ::windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use ::windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use ::windows::Win32::UI::WindowsAndMessaging::HICON;
    use ::windows::core::PCWSTR;
    use windows_sys::Win32::Foundation::{HWND as SysHWND, LPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, EnumWindows, GW_OWNER, GetWindow,
        GetWindowThreadProcessId, HICON as SysHICON, ICONINFO, IsWindowVisible,
    };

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

    fn create_badge_hicon(count: usize) -> Option<SysHICON> {
        const SIZE: i32 = 32;
        let bgra = render_badge_bgra_32(count);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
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
        if color_bitmap.is_null() || bits.is_null() {
            return None;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), bgra.len());
        }
        let mask_bitmap = unsafe { CreateBitmap(SIZE, SIZE, 1, 1, std::ptr::null()) };
        if mask_bitmap.is_null() {
            unsafe { DeleteObject(color_bitmap) };
            return None;
        }
        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bitmap,
            hbmColor: color_bitmap,
        };
        let hicon = unsafe { CreateIconIndirect(&icon_info) };
        unsafe {
            DeleteObject(color_bitmap);
            DeleteObject(mask_bitmap);
        }
        (!hicon.is_null()).then_some(hicon)
    }

    pub(super) fn apply(count: usize) {
        let hwnds = process_top_level_hwnds();
        if hwnds.is_empty() {
            return;
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let Ok(taskbar): ::windows::core::Result<ITaskbarList3> =
                CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
            else {
                return;
            };
            if taskbar.HrInit().is_err() {
                return;
            }
            if count == 0 {
                for hwnd in hwnds {
                    let _ = taskbar.SetOverlayIcon(HWND(hwnd), HICON::default(), PCWSTR::null());
                }
                return;
            }
            let Some(hicon) = create_badge_hicon(count) else {
                return;
            };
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
            for hwnd in hwnds {
                let _ =
                    taskbar.SetOverlayIcon(HWND(hwnd), HICON(hicon), PCWSTR(description.as_ptr()));
            }
            DestroyIcon(hicon);
        }
    }
}
