//! macOS backend: the same modules as the X11 one (capture, desktop, input, audio,
//! screen) on Apple's APIs, so the rest of voxl (encoder, flow control, server, web
//! client) runs unchanged.
//!
//! - capture: ScreenCaptureKit, NV12 frames with dirty rectangles
//! - input: CGEvent (pixel scrolling, keys resolved against the current layout)
//! - desktop: cursor images from NSCursor, clipboard sync through NSPasteboard
//! - audio: system audio from ScreenCaptureKit
//! - screen: dynamic resolution by switching display modes
//! - mic: browser microphone played into a loopback output device

pub mod audio;
pub mod capture;
pub mod desktop;
pub mod ffi;
pub mod input;
pub mod mic;
pub mod screen;
pub mod stream;
pub mod windows;

use ffi::*;
use parking_lot::Mutex;
use std::collections::HashMap;

/// What ScreenCaptureKit is currently capturing: a whole display or a single window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTarget {
    Display(u32),
    Window(u32),
}

/// The captured display or window and how its points map to the desktop pixels voxl streams.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub display: u32,
    /// Present when capturing a single desktop-independent window.
    pub window: Option<u32>,
    /// Owning PID of the captured single window (used to detect recycled window IDs).
    pub window_pid: u32,
    /// Display or window bounds in global points.
    pub bounds: CGRect,
    /// Streamed width in pixels.
    pub width: u32,
}

impl Geometry {
    /// Desktop pixels per point.
    pub fn scale(&self) -> f64 {
        self.width as f64 / self.bounds.size.width.max(1.0)
    }
}

/// Set by the capturer whenever it (re)starts; read by input to map coordinates.
pub static GEOMETRY: Mutex<Option<Geometry>> = Mutex::new(None);

/// Set when single-window input preflight detects a window size change so the capture loop
/// rebuilds the ScreenCaptureKit stream immediately instead of waiting for the 500 ms poll.
static WINDOW_REBUILD_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn request_window_rebuild() {
    WINDOW_REBUILD_REQUESTED.store(true, std::sync::atomic::Ordering::Release);
    crate::wake_hub();
}

pub(crate) fn has_window_rebuild_request() -> bool {
    WINDOW_REBUILD_REQUESTED.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn clear_window_rebuild_request() {
    WINDOW_REBUILD_REQUESTED.store(false, std::sync::atomic::Ordering::Release);
}

struct Settings {
    display: u32,
    target: CaptureTarget,
    /// When `Some(wid)`, the helper is scope-locked to that single window and refuses
    /// display switches or requests for other windows until explicitly upgraded.
    locked_window_id: Option<u32>,
    /// Queued next target for `video.rs::switch_display` (consumed in `select_display`).
    pending_target: Option<CaptureTarget>,
    /// Target active before an attempted switch so a failed switch never widens scope.
    previous_target: Option<CaptureTarget>,
    /// Live metadata advertised in `hello.source` and `GET /windows`.
    source_info: Option<serde_json::Value>,
    /// True when the helper was started with `--read-only=true`.
    read_only: bool,
    /// Latest confined single-window input refusal state (cleared on next accepted input).
    last_input_refusal: Option<serde_json::Value>,
    /// Fixed pixels per point (--capture-scale), or None for automatic.
    scale: Option<f64>,
    explicit_scale: bool,
    resize_scale: Option<f64>,
    max_pixels: f64,
    initial_max_pixels: f64,
    fps: u32,
    show_cursor: bool,
}

static SETTINGS: Mutex<Settings> = Mutex::new(Settings {
    display: 0,
    target: CaptureTarget::Display(0),
    locked_window_id: None,
    pending_target: None,
    previous_target: None,
    source_info: None,
    read_only: false,
    last_input_refusal: None,
    scale: None,
    explicit_scale: false,
    resize_scale: None,
    max_pixels: 2560.0 * 1600.0,
    initial_max_pixels: 2560.0 * 1600.0,
    fps: 60,
    show_cursor: false,
});

/// How long one question to another app through Accessibility may take (seconds). The system lets it
/// be about 6 s, and every click and key in one window asks several: a hung app then froze all
/// remote input, also after switching to the whole display to force-quit it.
const AX_ANSWER_TIME: f32 = 0.25;

/// Reads the macOS options and checks the privacy permissions voxl needs.
pub fn init(a: &HashMap<String, String>) {
    let display = pick_display(a.get("display").map(|s| s.as_str()));
    let window_arg = read_options(a, display);
    let scope_locked = window_scope_locked();
    unsafe {
        let system = AXUIElementCreateSystemWide();
        if !system.is_null() {
            AXUIElementSetMessagingTimeout(system, AX_ANSWER_TIME);
            CFRelease(system);
        }
        if !CGPreflightScreenCaptureAccess() {
            CGRequestScreenCaptureAccess();
            log::error!(
                "Screen Recording permission is missing: allow voxl (or the terminal running it) \
                 in System Settings > Privacy & Security > Screen Recording, then restart it"
            );
        }
        if !AXIsProcessTrusted() {
            // The host shows the floating drag guide. A second modal prompt would cover it.
            if std::env::var_os("GHOSTEX_SCREEN_GUIDED").is_none() {
                prompt_accessibility();
            }
            log::warn!(
                "Accessibility permission is missing, so input is ignored: allow voxl (or the \
                 terminal running it) in System Settings > Privacy & Security > Accessibility"
            );
        }
    }
    {
        let b = unsafe { CGDisplayBounds(display) };
        let mut s = SETTINGS.lock();
        if s.scale.is_none() {
            s.scale = Some(auto_scale(
                b.size.width,
                b.size.height,
                native_scale(display),
                s.max_pixels,
            ));
        }
    }
    if let Some(wid) = window_arg {
        log::info!(
            "single-window capture requested for window {wid} (scopeLocked={})",
            scope_locked
        );
    } else {
        let (w, h) = capture_size(display);
        log::info!(
            "display {display}: {}x{} points, streaming {w}x{h}",
            unsafe { CGDisplayBounds(display) }.size.width,
            unsafe { CGDisplayBounds(display) }.size.height
        );
    }
}

/// The options alone, without asking the system for anything. Returns the window asked for.
fn read_options(a: &HashMap<String, String>, display: u32) -> Option<u32> {
    let window_arg = a.get("window").and_then(|s| s.trim().parse::<u32>().ok());
    let allow_display_switch = crate::truthy(a.get("allow-display-switch"), window_arg.is_none());
    let read_only = crate::truthy(a.get("read-only"), false);
    let show_cursor = crate::truthy(a.get("show-cursor"), read_only);
    {
        let mut s = SETTINGS.lock();
        s.display = display;
        s.target = match window_arg {
            Some(wid) => CaptureTarget::Window(wid),
            None => CaptureTarget::Display(display),
        };
        s.locked_window_id = match (window_arg, allow_display_switch) {
            (Some(wid), false) => Some(wid),
            _ => None,
        };
        s.pending_target = None;
        s.previous_target = None;
        s.source_info = None;
        s.read_only = read_only;
        s.last_input_refusal = None;
        s.show_cursor = show_cursor;
        s.scale = a
            .get("capture-scale")
            .and_then(|v| v.parse().ok())
            .filter(|&v: &f64| v > 0.0);
        s.explicit_scale = s.scale.is_some();
        s.resize_scale = a
            .get("resize-scale")
            .and_then(|v| v.rsplit('-').next()?.trim().parse().ok());
        if let Some(px) = a.get("max-capture-pixels").and_then(|v| v.parse().ok()) {
            s.max_pixels = px;
            s.initial_max_pixels = px;
        } else {
            s.initial_max_pixels = s.max_pixels;
        }
        // Selkies-style ranges ("60-60"): the upper bound.
        if let Some(f) = a
            .get("framerate")
            .and_then(|v| v.rsplit('-').next()?.trim().parse::<f64>().ok())
        {
            s.fps = (f as u32).clamp(1, 240);
        }
    }
    window_arg
}

/// `--display` as an index into the active displays (0 = main) or a display ID.
fn pick_display(arg: Option<&str>) -> u32 {
    let ids = active_displays();
    for (i, id) in ids.iter().enumerate() {
        let b = unsafe { CGDisplayBounds(*id) };
        log::info!(
            "display {i}: id {id}, {}x{} points{}",
            b.size.width,
            b.size.height,
            if unsafe { CGDisplayIsMain(*id) } != 0 {
                " (main)"
            } else {
                ""
            }
        );
    }
    requested_display(arg, &ids, unsafe { CGMainDisplayID() })
}

/// `--display`: `id:<n>` names a display by its id; a bare number is an index into `ids` first and
/// an id otherwise (as published voxl reads it). A display that is gone gives the main one.
/// Ghostex change: a viewer's id 1 read as an index opened the second display (GHOSTEX-CHANGES.md).
fn requested_display(arg: Option<&str>, ids: &[u32], main: u32) -> u32 {
    let Some(arg) = arg else {
        return main;
    };
    if let Some(id) = arg.strip_prefix("id:") {
        return match id.trim().parse::<u32>() {
            Ok(n) if ids.contains(&n) => n,
            _ => {
                log::warn!("no display with id {id}; using the main display");
                main
            }
        };
    }
    match arg.trim_start_matches(':').parse::<u32>().ok() {
        Some(n) if (n as usize) < ids.len() => ids[n as usize],
        Some(n) if ids.contains(&n) => n,
        Some(n) => {
            log::warn!("no display {n}; using the main display");
            main
        }
        None => main,
    }
}

pub fn active_displays() -> Vec<u32> {
    let mut ids = [0u32; 16];
    let mut n = 0u32;
    unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) };
    let mut v = ids[..n as usize].to_vec();
    // Main display first, so index 0 is the main one.
    let main = unsafe { CGMainDisplayID() };
    v.sort_by_key(|&id| id != main);
    v
}

pub fn display() -> u32 {
    SETTINGS.lock().display
}

pub fn capture_target() -> CaptureTarget {
    SETTINGS.lock().target
}

pub fn locked_window_id() -> Option<u32> {
    SETTINGS.lock().locked_window_id
}

pub fn window_scope_locked() -> bool {
    SETTINGS.lock().locked_window_id.is_some()
}

pub fn capture_source_info() -> Option<serde_json::Value> {
    let s = SETTINGS.lock();
    let mut base = if let Some(info) = &s.source_info {
        info.clone()
    } else {
        match s.target {
            CaptureTarget::Display(id) => serde_json::json!({
                "kind": "display",
                "displayId": id,
                "state": "live",
                "inputAllowed": !s.read_only,
                "inputConfined": true,
                "scopeLocked": false,
            }),
            CaptureTarget::Window(wid) => serde_json::json!({
                "kind": "window",
                "windowId": wid,
                "displayId": s.display,
                "state": "live",
                "inputAllowed": !s.read_only && unsafe { AXIsProcessTrusted() },
                "inputConfined": true,
                "scopeLocked": s.locked_window_id.is_some(),
            }),
        }
    };
    if let Some(refusal) = &s.last_input_refusal {
        if let Some(obj) = base.as_object_mut() {
            obj.insert("inputRefusal".into(), refusal.clone());
        }
    }
    Some(base)
}

pub(crate) fn set_input_refusal(refusal: Option<serde_json::Value>) {
    SETTINGS.lock().last_input_refusal = refusal;
}

/// Forgets a noted refusal; whether there was one.
pub(crate) fn clear_input_refusal() -> bool {
    SETTINGS.lock().last_input_refusal.take().is_some()
}

/// The switch succeeded: nothing goes back to the source before it any more.
pub(crate) fn commit_target() {
    SETTINGS.lock().previous_target = None;
}

pub(crate) fn set_active_display_source(display_id: u32) {
    let mut s = SETTINGS.lock();
    s.last_input_refusal = None;
    let input_allowed = !s.read_only;
    s.source_info = Some(serde_json::json!({
        "kind": "display",
        "displayId": display_id,
        "state": "live",
        "inputAllowed": input_allowed,
        "inputConfined": true,
        "scopeLocked": false,
    }));
}

pub(crate) fn set_active_window_source(info: &windows::WindowInfo, state: &str) {
    let mut s = SETTINGS.lock();
    s.display = info.display_id;
    let locked = s.locked_window_id.is_some();
    let input_allowed = !s.read_only && state == "live" && unsafe { AXIsProcessTrusted() };
    s.source_info = Some(serde_json::json!({
        "kind": "window",
        "windowId": info.id,
        "displayId": info.display_id,
        "appName": info.app_name,
        "bundleId": info.bundle_id,
        "title": info.title,
        "pid": info.pid,
        "bounds": info.bounds,
        "onScreen": info.on_screen,
        "state": state,
        "inputAllowed": input_allowed,
        "inputConfined": true,
        "scopeLocked": locked,
    }));
}

pub(crate) fn set_source_ended(window_id: u32, reason: &str) {
    let mut s = SETTINGS.lock();
    let locked = s.locked_window_id.is_some();
    let display_id = s.display;
    if let Some(obj) = s
        .source_info
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        obj.insert("state".into(), serde_json::json!(reason));
        obj.insert("inputAllowed".into(), serde_json::json!(false));
        obj.insert("onScreen".into(), serde_json::json!(false));
    } else {
        s.source_info = Some(serde_json::json!({
            "kind": "window",
            "windowId": window_id,
            "displayId": display_id,
            "state": reason,
            "inputAllowed": false,
            "scopeLocked": locked,
        }));
    }
}

pub struct DisplayRequest {
    pub id: u32,
    pub sender: std::sync::mpsc::Sender<input::InputEvent>,
    pub ready: std::sync::mpsc::Receiver<()>,
}

pub fn request_display(hub: &crate::hub::Hub, id: u32, client: u64) -> Result<bool, String> {
    if window_scope_locked() {
        return Err("scope upgrade required to switch from a single window to a display".into());
    }
    if !active_displays().contains(&id) {
        return Err("display is no longer connected".into());
    }
    if capture_target() == CaptureTarget::Display(id) {
        return Ok(false);
    }
    let mut pending = hub.display_req.lock();
    let request = hub
        .pause_display_input(id, client)
        .ok_or("source switch already in progress")?;
    SETTINGS.lock().pending_target = Some(CaptureTarget::Display(id));
    *pending = Some(request);
    hub.wake();
    Ok(true)
}

pub fn request_window(hub: &crate::hub::Hub, id: u32, client: u64) -> Result<bool, String> {
    if let Some(locked) = locked_window_id() {
        if locked != id {
            return Err("window scope is locked to another window".into());
        }
    }
    windows::find_window_info(id).map_err(|e| e.message())?;
    let already_live = capture_target() == CaptureTarget::Window(id)
        && capture_source_info()
            .as_ref()
            .and_then(|v| v.get("state"))
            .and_then(|v| v.as_str())
            == Some("live");
    if already_live {
        return Ok(false);
    }
    let mut pending = hub.display_req.lock();
    let request = hub
        .pause_display_input(id, client)
        .ok_or("source switch already in progress")?;
    SETTINGS.lock().pending_target = Some(CaptureTarget::Window(id));
    *pending = Some(request);
    hub.wake();
    Ok(true)
}

pub fn select_display(id: u32) -> Result<(), String> {
    let target = {
        let mut s = SETTINGS.lock();
        match s.pending_target.take() {
            Some(next) => {
                s.previous_target = Some(s.target);
                next
            }
            // Rollback path from `video.rs::switch_display` after a failed switch: restore
            // the exact previous target so a failed window switch never widens to a display. A
            // window stays the source also when none is remembered.
            None => match (s.previous_target.take(), s.target) {
                (Some(prev), _) => prev,
                (None, window @ CaptureTarget::Window(_)) => window,
                (None, CaptureTarget::Display(_)) => CaptureTarget::Display(id),
            },
        }
    };
    match target {
        CaptureTarget::Window(wid) => {
            let info = windows::find_window_info(wid).map_err(|e| e.message())?;
            let mut s = SETTINGS.lock();
            s.target = CaptureTarget::Window(wid);
            s.display = info.display_id;
            Ok(())
        }
        CaptureTarget::Display(did) => {
            if window_scope_locked() {
                return Err(
                    "scope upgrade required to switch from a single window to a display".into(),
                );
            }
            if !active_displays().contains(&did) {
                return Err("display is no longer connected".into());
            }
            let bounds = unsafe { CGDisplayBounds(did) };
            let mut s = SETTINGS.lock();
            s.target = CaptureTarget::Display(did);
            s.display = did;
            if !s.explicit_scale {
                s.scale = Some(auto_scale(
                    bounds.size.width,
                    bounds.size.height,
                    native_scale(did),
                    s.max_pixels,
                ));
            }
            Ok(())
        }
    }
}

pub fn display_info() -> serde_json::Value {
    if window_scope_locked() {
        return serde_json::json!({
            "selected": display(),
            "available": [],
            "scopeLocked": true,
        });
    }
    let displays: Vec<_> = active_displays()
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let suffix = if unsafe { CGDisplayIsMain(id) } != 0 {
                " · Main"
            } else {
                ""
            };
            serde_json::json!({ "id": id, "name": format!("Display {}{suffix}", i + 1) })
        })
        .collect();
    serde_json::json!({ "selected": display(), "available": displays })
}

pub fn fps() -> u32 {
    SETTINGS.lock().fps
}

pub fn show_cursor() -> bool {
    SETTINGS.lock().show_cursor
}

/// Pixels per point for a `w`x`h`-point desktop whose panel has `native` pixels per
/// point: native, reduced so a frame stays within --max-capture-pixels (x264's cost
/// grows with area).
fn auto_scale(w: f64, h: f64, native: f64, max_pixels: f64) -> f64 {
    let native = if native > 0.0 { native } else { 1.0 };
    native.min((max_pixels / (w * h).max(1.0)).sqrt()).max(0.25)
}

/// Desktop pixels per point, fixed at startup (--capture-scale or automatic) so every
/// display mode streams at the same scale and the viewer's window maps to points.
fn scale() -> f64 {
    SETTINGS.lock().scale.unwrap_or(1.0)
}

/// Most pixels a frame should have (--max-capture-pixels).
pub fn max_pixels() -> f64 {
    SETTINGS.lock().max_pixels
}

/// Lowers (or restores when `None`) the streamed capture pixel cap for slow-decoding viewers,
/// clamped to `[307_200, initial_max_pixels]`. Returns true when the effective cap changed.
pub fn set_max_pixels_cap(requested: Option<u64>) -> bool {
    const MIN_CLIENT_MAX_PIXELS: f64 = 640.0 * 480.0;
    let mut s = SETTINGS.lock();
    let ceiling = s.initial_max_pixels.max(MIN_CLIENT_MAX_PIXELS);
    let next = match requested {
        Some(px) if px > 0 => (px as f64).clamp(MIN_CLIENT_MAX_PIXELS, ceiling),
        _ => ceiling,
    };
    if (next - s.max_pixels).abs() <= s.max_pixels * 0.02 {
        return false;
    }
    s.max_pixels = next;
    let did = s.display;
    if !s.explicit_scale && did != 0 {
        let bounds = unsafe { CGDisplayBounds(did) };
        if bounds.size.width > 0.0 && bounds.size.height > 0.0 {
            s.scale = Some(auto_scale(
                bounds.size.width,
                bounds.size.height,
                native_scale(did),
                s.max_pixels,
            ));
        }
    }
    log::info!("capture pixel cap updated to {:.0} px", s.max_pixels);
    true
}

/// Streamed size (even, for 4:2:0) of a desktop of `w`x`h` points.
pub fn size_for(w: f64, h: f64) -> (u32, u32) {
    let k = scale();
    (((w * k).round() as u32) & !1, ((h * k).round() as u32) & !1)
}

/// Streamed size (even, for 4:2:0) of a single window of `w`x`h` points at `native` scale.
pub fn window_capture_size(w: f64, h: f64, native: f64) -> (u32, u32) {
    windows::bounded_capture_size(w, h, native, max_pixels())
}

pub(crate) fn native_scale(display: u32) -> f64 {
    unsafe {
        let m = CGDisplayCopyDisplayMode(display);
        if m.is_null() {
            return 1.0;
        }
        let k = CGDisplayModeGetPixelWidth(m) as f64 / CGDisplayModeGetWidth(m).max(1) as f64;
        CGDisplayModeRelease(m);
        k
    }
}

/// Desktop pixels per point as streamed.
pub fn capture_scale() -> f64 {
    scale()
}

pub fn resize_scale() -> f64 {
    let s = SETTINGS.lock();
    s.resize_scale.or(s.scale).unwrap_or(1.0)
}

/// Streamed size of `display`.
pub fn capture_size(display: u32) -> (u32, u32) {
    let b = unsafe { CGDisplayBounds(display) };
    size_for(b.size.width, b.size.height)
}

fn prompt_accessibility() {
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
    unsafe {
        let key = CFString::from_static_str("AXTrustedCheckOptionPrompt");
        let opts = CFDictionary::from_slices(&[&*key], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(&*opts as *const _ as *const std::ffi::c_void);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes tests that mutate the process-wide `SETTINGS`.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn requested_display_reads_id_prefixed_values_as_ids() {
        // The user's Mac: four displays, the built-in one (id 1) is the main display.
        let ids = [1, 5, 6, 302];
        assert_eq!(requested_display(Some("id:1"), &ids, 1), 1);
        assert_eq!(requested_display(Some("id:5"), &ids, 1), 5);
        assert_eq!(requested_display(Some("id:302"), &ids, 1), 302);
        // A display that is gone opens the main one.
        assert_eq!(requested_display(Some("id:7"), &ids, 1), 1);
        // A bare number keeps its old meaning: an index first, then an id.
        assert_eq!(requested_display(Some("1"), &ids, 1), 5);
        assert_eq!(requested_display(Some("302"), &ids, 1), 302);
        assert_eq!(requested_display(None, &ids, 1), 1);
    }

    #[test]
    fn show_cursor_default_and_flags() {
        let _guard = TEST_LOCK.lock();
        let mut a = HashMap::new();
        read_options(&a, 1);
        assert!(!show_cursor());

        a.insert("show-cursor".into(), "true".into());
        read_options(&a, 1);
        assert!(show_cursor());

        a.clear();
        a.insert("read-only".into(), "true".into());
        read_options(&a, 1);
        assert!(show_cursor());

        a.insert("show-cursor".into(), "false".into());
        read_options(&a, 1);
        assert!(!show_cursor());
    }

    #[test]
    fn window_flag_locks_scope_by_default_and_blocks_display_escalation() {
        let _guard = TEST_LOCK.lock();
        let mut a = HashMap::new();
        a.insert("window".into(), "777".into());
        read_options(&a, 1);
        assert_eq!(capture_target(), CaptureTarget::Window(777));
        assert_eq!(locked_window_id(), Some(777));
        assert!(window_scope_locked());

        let info = display_info();
        assert_eq!(info["scopeLocked"], true);
        assert_eq!(info["available"].as_array().unwrap().len(), 0);

        let hub = crate::hub::Hub::new();
        let err = request_display(&hub, display(), 1).unwrap_err();
        assert!(err.contains("scope upgrade"), "unexpected error: {err}");

        let err = request_window(&hub, 888, 1).unwrap_err();
        assert!(err.contains("locked"), "unexpected error: {err}");

        // Explicit opt-out unlocks display switching (for unlocked multi-source sessions).
        a.insert("allow-display-switch".into(), "true".into());
        read_options(&a, 1);
        assert_eq!(capture_target(), CaptureTarget::Window(777));
        assert!(!window_scope_locked());

        // Reset to display target for sibling tests.
        read_options(&HashMap::new(), 1);
        assert!(!window_scope_locked());
    }
}
