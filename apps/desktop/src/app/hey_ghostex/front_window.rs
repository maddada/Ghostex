//! What the user is looking at when they say the name: the app in front and its window's title, for
//! picking the project their words are about and for the coordinator to read.

/// "Chrome — Ghostex website", or nothing when the system doesn't say. Blocking, a few
/// milliseconds.
pub(super) fn describe() -> String {
    let text = read().unwrap_or_default();
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect()
}

/// Whether a key was pressed a moment ago, where the system tells it without being asked to follow
/// the keyboard.
pub(super) fn typing_now() -> bool {
    #[cfg(target_os = "macos")]
    {
        const MOMENT: f64 = 2.0;
        const COMBINED_SESSION: i32 = 0;
        const KEY_DOWN: u32 = 10;
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
        }
        // SAFETY: takes and gives plain numbers.
        unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION, KEY_DOWN) < MOMENT }
    }
    #[cfg(not(target_os = "macos"))]
    false
}

pub(super) fn joined(app: &str, title: &str) -> Option<String> {
    let (app, title) = (app.trim(), title.trim());
    match (app.is_empty(), title.is_empty()) {
        (true, true) => None,
        (true, false) => Some(title.to_string()),
        (false, true) => Some(app.to_string()),
        (false, false) => Some(format!("{app} \u{2014} {title}")),
    }
}

#[cfg(target_os = "macos")]
fn read() -> Option<String> {
    unsafe extern "C" {
        fn GhostexGpuiFrontWindowDescription(text: *mut std::ffi::c_char, capacity: usize) -> bool;
    }
    let mut text = [0 as std::ffi::c_char; 1024];
    // SAFETY: the shim writes at most `text.len()` bytes and ends them with a zero.
    let read = unsafe { GhostexGpuiFrontWindowDescription(text.as_mut_ptr(), text.len()) };
    let text = unsafe { std::ffi::CStr::from_ptr(text.as_ptr()) }.to_string_lossy();
    read.then(|| joined(&text, "")).flatten()
}

#[cfg(target_os = "windows")]
fn read() -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    let mut title = [0u16; 512];
    // SAFETY: the call writes at most `title.len()` characters.
    let length = unsafe {
        GetWindowTextW(
            GetForegroundWindow(),
            title.as_mut_ptr(),
            title.len() as i32,
        )
    };
    // Windows titles end in the app's own name.
    joined(
        "",
        &String::from_utf16_lossy(&title[..length.max(0) as usize]),
    )
}

#[cfg(target_os = "linux")]
fn read() -> Option<String> {
    if crate::linux_inherited_wayland_display().is_some() {
        return hyprland().or_else(sway);
    }
    x11()
}

#[cfg(target_os = "linux")]
pub(super) fn answer(program: &str, arguments: &[&str]) -> Option<serde_json::Value> {
    let output = std::process::Command::new(program)
        .args(arguments)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| serde_json::from_slice(&output.stdout).ok())
        .flatten()
}

#[cfg(target_os = "linux")]
fn hyprland() -> Option<String> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let window = answer("hyprctl", &["activewindow", "-j"])?;
    joined(
        window["class"].as_str()?,
        window["title"].as_str().unwrap_or_default(),
    )
}

#[cfg(target_os = "linux")]
fn sway() -> Option<String> {
    use serde_json::Value;
    fn focused(node: &Value) -> Option<&Value> {
        if node["focused"] == true && node["pid"].is_number() {
            return Some(node);
        }
        ["nodes", "floating_nodes"]
            .iter()
            .filter_map(|list| node[list].as_array())
            .flatten()
            .find_map(focused)
    }
    std::env::var_os("SWAYSOCK")?;
    let tree = answer("swaymsg", &["-t", "get_tree"])?;
    let window = focused(&tree)?;
    let app = window["app_id"]
        .as_str()
        .or_else(|| window["window_properties"]["class"].as_str());
    joined(
        app.unwrap_or_default(),
        window["name"].as_str().unwrap_or_default(),
    )
}

#[cfg(target_os = "linux")]
fn x11() -> Option<String> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let atom = |name: &str| {
        Some(
            connection
                .intern_atom(false, name.as_bytes())
                .ok()?
                .reply()
                .ok()?
                .atom,
        )
    };
    let read = |window: u32, property: u32| {
        connection
            .get_property(false, window, property, AtomEnum::ANY, 0, 512)
            .ok()?
            .reply()
            .ok()
    };
    let active = read(root, atom("_NET_ACTIVE_WINDOW")?)?.value32()?.next()?;
    let title = read(active, atom("_NET_WM_NAME")?)
        .map(|title| title.value)
        .unwrap_or_default();
    // WM_CLASS is "instance\0Class\0".
    let class = read(active, AtomEnum::WM_CLASS.into())
        .map(|class| class.value)
        .unwrap_or_default();
    let class = String::from_utf8_lossy(&class).into_owned();
    let app = class
        .trim_end_matches('\0')
        .rsplit('\0')
        .next()
        .unwrap_or_default()
        .to_string();
    joined(&app, &String::from_utf8_lossy(&title))
}
