//! macOS window enumeration, live-state probing, and single-window/display snapshots.
//!
//! CDXC:RemoteScreen 2026-12-21 WHY: Protected or closed windows fail closed rather than falling
//! back to the desktop.

use super::ffi::*;
use base64::Engine as _;
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_core_foundation::CFString;
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCDisplay, SCScreenshotManager, SCShareableContent,
    SCStreamConfiguration, SCWindow,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Bundles whose windows represent lock screens, password prompts, or authentication
/// sheets and must never be captured or exposed as normal shareable windows.
const PROTECTED_BUNDLES: &[&str] = &[
    "com.apple.loginwindow",
    "com.apple.SecurityAgent",
    "com.apple.LocalAuthentication.UIAgent",
    "com.apple.ScreenSaver.Engine",
];

/// System chrome bundles excluded from the normal window picker list (an explicit lookup
/// by window ID still resolves them if shareable and not protected).
const EXCLUDED_PICKER_BUNDLES: &[&str] = &[
    "com.apple.dock",
    "com.apple.WindowManager",
    "com.apple.controlcenter",
    "com.apple.notificationcenterui",
    "com.apple.Spotlight",
];

/// Minimum window dimensions (in points) to appear in the user-facing window picker.
const MIN_PICKER_WIDTH: f64 = 64.0;
const MIN_PICKER_HEIGHT: f64 = 48.0;
/// Maximum window layer included in the picker (covers normal windows, floating palettes
/// and modal panels/sheets while excluding menu bar, dock and screensaver layers).
const MAX_PICKER_LAYER: isize = 10;

/// Smallest allowed `--max-capture-pixels` for snapshots (640x360).
const MIN_SNAPSHOT_MAX_PIXELS: u64 = 640 * 360;
/// Default snapshot pixel ceiling when the caller does not specify one (~1080p).
const DEFAULT_SNAPSHOT_MAX_PIXELS: u64 = 1920 * 1080;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowBounds {
    pub fn from_cg(rect: CGRect) -> Self {
        Self {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }

    pub fn from_objc_cf(rect: objc2_core_foundation::CGRect) -> Self {
        Self {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }

    pub fn to_cg(self) -> CGRect {
        CGRect {
            origin: CGPoint {
                x: self.x,
                y: self.y,
            },
            size: CGSize {
                width: self.width,
                height: self.height,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub id: u32,
    pub display_id: u32,
    pub app_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    pub title: String,
    pub pid: u32,
    pub bounds: WindowBounds,
    pub on_screen: bool,
    pub active: bool,
    pub protected: bool,
    #[serde(default)]
    pub layer: isize,
}

/// Structured reason why a single-window input event was refused instead of reaching
/// another window or a stale position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRefusal {
    /// Machine-readable state: `"covered"`, `"moved"`, `"closed"`, `"protected"`,
    /// `"minimized"`, `"needsAccessibility"`, `"notFocused"`, or `"outOfBounds"`.
    pub reason: &'static str,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered_by: Option<String>,
}

impl InputRefusal {
    pub fn simple(reason: &'static str, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
            covered_by: None,
        }
    }

    /// The app hangs, or is too busy to say what is under the pointer or has the keyboard.
    pub fn not_answering() -> Self {
        Self::simple("notFocused", NOT_ANSWERING)
    }

    pub fn covered(by: Option<String>) -> Self {
        let detail = match &by {
            Some(app) if !app.trim().is_empty() => format!("Target window is covered by {app}."),
            _ => "Target window is covered by another window.".to_string(),
        };
        Self {
            reason: "covered",
            detail,
            covered_by: by,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!(self)
    }
}

/// Detailed live state of a single window queried from WindowServer in one fast call.
#[derive(Clone, Debug)]
pub enum WindowDetailedState {
    Live {
        bounds: WindowBounds,
        pid: u32,
        layer: isize,
        on_screen: bool,
    },
    Closed,
    Protected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowLookupError {
    Closed(u32),
    Protected(u32),
    PermissionDenied(String),
    Failed(String),
}

impl WindowLookupError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Closed(_) => "windowClosed",
            Self::Protected(_) => "windowProtected",
            Self::PermissionDenied(_) => "needsScreenRecording",
            Self::Failed(_) => "failed",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Closed(id) => format!("window {id} is closed"),
            Self::Protected(id) => format!("window {id} is protected and cannot be shared"),
            Self::PermissionDenied(msg) => msg.clone(),
            Self::Failed(msg) => msg.clone(),
        }
    }
}

impl std::fmt::Display for WindowLookupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

pub struct SnapshotOutput {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub captured_at_ms: u64,
    pub scope: &'static str,
    pub display_id: u32,
    pub display_bounds: WindowBounds,
    pub window: Option<WindowInfo>,
}

struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

struct OwnedPixelBuffer(CVPixelBufferRef);
unsafe impl Send for OwnedPixelBuffer {}

impl Drop for OwnedPixelBuffer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CVPixelBufferRelease(self.0) };
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn is_protected_bundle(bundle_id: Option<&str>) -> bool {
    bundle_id.is_some_and(|b| PROTECTED_BUNDLES.iter().any(|p| p.eq_ignore_ascii_case(b)))
}

fn is_excluded_picker_bundle(bundle_id: Option<&str>) -> bool {
    bundle_id.is_some_and(|b| {
        EXCLUDED_PICKER_BUNDLES
            .iter()
            .any(|p| p.eq_ignore_ascii_case(b))
    })
}

unsafe fn dict_i64(dict: CFDictionaryRef, key: CFStringRef) -> Option<i64> {
    let v = CFDictionaryGetValue(dict, key as *const c_void);
    let mut out = 0i64;
    (!v.is_null() && CFNumberGetValue(v, kCFNumberSInt64Type, &mut out as *mut i64 as *mut c_void))
        .then_some(out)
}

/// Reads `window_id -> (kCGWindowSharingState, front_to_back_z_index)` for all non-desktop
/// windows in one WindowServer call. CoreGraphics returns the array in strict front-to-back order.
fn all_window_sharing_and_z_order() -> (HashMap<u32, i64>, HashMap<u32, usize>) {
    let mut sharing_map = HashMap::new();
    let mut z_map = HashMap::new();
    unsafe {
        let list = CGWindowListCopyWindowInfo(
            kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
            0,
        );
        if list.is_null() {
            return (sharing_map, z_map);
        }
        let count = CFArrayGetCount(list);
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(list, i) as CFDictionaryRef;
            if dict.is_null() {
                continue;
            }
            if let Some(wid) = dict_i64(dict, kCGWindowNumber).filter(|&w| w > 0) {
                let wid = wid as u32;
                z_map.entry(wid).or_insert(i as usize);
                if let Some(sharing) = dict_i64(dict, kCGWindowSharingState) {
                    sharing_map.insert(wid, sharing);
                }
            }
        }
        CFRelease(list as CFTypeRef);
    }
    (sharing_map, z_map)
}

fn all_window_sharing_states() -> HashMap<u32, i64> {
    all_window_sharing_and_z_order().0
}

unsafe fn dict_f64(dict: CFDictionaryRef, key: CFStringRef) -> Option<f64> {
    let v = CFDictionaryGetValue(dict, key as *const c_void);
    let mut out = 0.0f64;
    (!v.is_null() && CFNumberGetValue(v, kCFNumberDoubleType, &mut out as *mut f64 as *mut c_void))
        .then_some(out)
}

unsafe fn cf_static_str(s: &std::ffi::CStr) -> CFStringRef {
    CFStringCreateWithCString(std::ptr::null(), s.as_ptr(), kCFStringEncodingUTF8)
}

unsafe fn detailed_state_from_dict(dict: CFDictionaryRef) -> WindowDetailedState {
    if dict_i64(dict, kCGWindowSharingState) == Some(kCGWindowSharingNone) {
        return WindowDetailedState::Protected;
    }
    let mut rect = CGRect::default();
    let bounds_ref = CFDictionaryGetValue(dict, kCGWindowBounds as *const c_void);
    if !bounds_ref.is_null() {
        CGRectMakeWithDictionaryRepresentation(bounds_ref, &mut rect);
    }
    let pid = dict_i64(dict, kCGWindowOwnerPID).unwrap_or(0).max(0) as u32;
    let layer = dict_i64(dict, kCGWindowLayer).unwrap_or(0) as isize;
    let on_screen_ref = CFDictionaryGetValue(dict, kCGWindowIsOnscreen as *const c_void);
    let on_screen = !on_screen_ref.is_null() && CFBooleanGetValue(on_screen_ref);
    WindowDetailedState::Live {
        bounds: WindowBounds::from_cg(rect),
        pid,
        layer,
        on_screen,
    }
}

/// Fast CoreGraphics check for a single window ID returning bounds, PID, layer, title,
/// and on-screen status; distinguishes live, closed, and protected (`kCGWindowSharingNone`).
/// Falls back to `kCGWindowListOptionAll` when `kCGWindowListOptionIncludingWindow` omits a
/// live window that is 100% occluded behind a same-size sibling window or minimized.
pub fn probe_window_detailed(window_id: u32) -> WindowDetailedState {
    unsafe {
        let list = CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, window_id);
        if !list.is_null() {
            let count = CFArrayGetCount(list);
            if count > 0 {
                let dict = CFArrayGetValueAtIndex(list, 0) as CFDictionaryRef;
                if !dict.is_null() {
                    let state = detailed_state_from_dict(dict);
                    CFRelease(list as CFTypeRef);
                    return state;
                }
            }
            CFRelease(list as CFTypeRef);
        }

        let all = CGWindowListCopyWindowInfo(
            kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
            0,
        );
        if all.is_null() {
            return WindowDetailedState::Closed;
        }
        let count = CFArrayGetCount(all);
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(all, i) as CFDictionaryRef;
            if dict.is_null() {
                continue;
            }
            if dict_i64(dict, kCGWindowNumber) == Some(window_id as i64) {
                let state = detailed_state_from_dict(dict);
                CFRelease(all as CFTypeRef);
                return state;
            }
        }
        CFRelease(all as CFTypeRef);
        WindowDetailedState::Closed
    }
}

/// Maximum point drift allowed between the viewer's streamed window geometry and the live
/// WindowServer window bounds before refusing input as `"moved"`.
const BOUNDS_DRIFT_TOLERANCE_PT: f64 = 2.5;

fn origin_match(a: WindowBounds, b: WindowBounds, tol: f64) -> bool {
    (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol
}

fn size_match(a: WindowBounds, b: WindowBounds, tol: f64) -> bool {
    (a.width - b.width).abs() <= tol && (a.height - b.height).abs() <= tol
}

/// Non-activating macOS system launcher / authentication panels whose visible floating windows
/// can steal keyboard focus even while the underlying application still reports `AXFrontmost`.
/// Deliberately excludes background system daemons (`UserNotificationCenter`, `CoreServicesUIAgent`)
/// that keep persistent off-corner windows alive; those still block if they overlap the target
/// window or take system-wide `AXFocusedApplication` / `AXFocusedUIElement`.
fn is_system_overlay_owner(owner: &str) -> bool {
    matches!(
        owner.trim(),
        "Spotlight" | "Raycast" | "Alfred" | "SecurityAgent"
    )
}

/// What [`InputRefusal::not_answering`] says.
pub(super) const NOT_ANSWERING: &str = "The app in this window does not answer right now.";

/// An Accessibility value this side owns.
struct Owned(CFTypeRef);

impl Owned {
    fn new(value: CFTypeRef) -> Option<Self> {
        (!value.is_null()).then_some(Owned(value))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: made from a value a Copy or Create function returned, released once.
        unsafe { CFRelease(self.0) };
    }
}

/// The element's app did not answer in time (`super::AX_ANSWER_TIME`).
struct Silent;

impl From<Silent> for InputRefusal {
    fn from(_: Silent) -> Self {
        InputRefusal::not_answering()
    }
}

/// An attribute of an Accessibility element, `None` when it has none.
unsafe fn ax_copy(elem: AXUIElementRef, name: &std::ffi::CStr) -> Result<Option<Owned>, Silent> {
    let Some(key) = Owned::new(cf_static_str(name)) else {
        return Ok(None);
    };
    let mut value: CFTypeRef = std::ptr::null();
    let answer = AXUIElementCopyAttributeValue(elem, key.0, &mut value);
    if answer == kAXErrorCannotComplete {
        return Err(Silent);
    }
    Ok(Owned::new(value).filter(|_| answer == kAXErrorSuccess))
}

unsafe fn ax_pid(elem: AXUIElementRef) -> Option<u32> {
    let mut pid: i32 = 0;
    (AXUIElementGetPid(elem, &mut pid) == kAXErrorSuccess && pid > 0).then_some(pid as u32)
}

/// The window an Accessibility element is in, and whether that is `window_id` or a sheet, panel or
/// popover attached to it. `None` when no window can be read, and callers then fail closed.
///
/// CDXC:RemoteScreen 2026-12-23 WHY: a Save, Open or "Do you want to save?" sheet is a window of its own at its parent's own level, so by window id and level alone it counted as a stranger covering the window: the person saw a dialog and could neither answer nor dismiss it. Accessibility names a sheet's window as its parent. Windows are asked before process ids because Safari's page and the Open panel of sandboxed apps are drawn by other processes.
unsafe fn window_of_element(
    elem: AXUIElementRef,
    window_id: u32,
) -> Result<Option<(u32, bool)>, Silent> {
    let mut seen = ax_ui_element_window_id(elem);
    if seen == Some(window_id) {
        return Ok(Some((window_id, true)));
    }
    if let Some(window) = ax_copy(elem, c"AXWindow")? {
        let id = ax_ui_element_window_id(window.0);
        if id == Some(window_id) {
            return Ok(Some((seen.unwrap_or(window_id), true)));
        }
        seen = seen.or(id);
    }
    // From the sheet, panel or popover itself up to the window it belongs to.
    let mut above = match ax_copy(elem, c"AXTopLevelUIElement")? {
        Some(top) => Some(top),
        None => ax_copy(elem, c"AXParent")?,
    };
    for _ in 0..4 {
        let Some(parent) = above else {
            break;
        };
        if ax_ui_element_window_id(parent.0) == Some(window_id) {
            return Ok(Some((seen.unwrap_or(window_id), true)));
        }
        above = ax_copy(parent.0, c"AXParent")?;
    }
    Ok(seen.map(|id| (id, false)))
}

/// Returns the CoreGraphics window layer of `window_id` if it is currently live.
fn probe_window_layer(window_id: u32) -> Option<isize> {
    match probe_window_detailed(window_id) {
        WindowDetailedState::Live { layer, .. } => Some(layer),
        _ => None,
    }
}

/// Checks by exact `CGWindowID` (never bounds/title), a sheet or panel attached to the window
/// counting as the window ([`window_of_element`]), that:
/// 1. System-wide keyboard focus (`AXFocusedApplication` and `AXFocusedUIElement`) belongs to
///    `pid` and (when resolvable) to `window_id` — blocking Spotlight, Raycast, and
///    non-activating system overlays even when the underlying app still reports `AXFrontmost`.
/// 2. The owning application is frontmost (`AXFrontmost == true`) and its `AXFocusedWindow` is
///    `window_id`.
///
/// `Err` when the app itself does not answer.
fn is_window_focused(window_id: u32, pid: u32) -> Result<bool, Silent> {
    if window_id == 0 || pid == 0 || !unsafe { AXIsProcessTrusted() } {
        return Ok(false);
    }
    unsafe {
        // 1. System-wide focus verification (catches non-activating panels & Spotlight).
        let Some(system) = Owned::new(AXUIElementCreateSystemWide()) else {
            return Ok(false);
        };
        // Another app may be the one that does not answer here; raising the window then helps.
        let Ok(Some(focused_app)) = ax_copy(system.0, c"AXFocusedApplication") else {
            return Ok(false);
        };
        if ax_pid(focused_app.0) != Some(pid) {
            return Ok(false);
        }
        if let Some(focused) = ax_copy(system.0, c"AXFocusedUIElement")? {
            let ours = match window_of_element(focused.0, window_id)? {
                Some((_, ours)) => ours,
                // Some leaf controls (e.g. web views) don't expose their window; the app-level
                // AXFocusedWindow check below still enforces window identity.
                None => ax_pid(focused.0) == Some(pid),
            };
            if !ours {
                return Ok(false);
            }
        }

        // 2. App-level frontmost + AXFocusedWindow CGWindowID check.
        let Some(app) = Owned::new(AXUIElementCreateApplication(pid as i32)) else {
            return Ok(false);
        };
        if !ax_copy(app.0, c"AXFrontmost")?.is_some_and(|front| CFBooleanGetValue(front.0)) {
            return Ok(false);
        }
        let Some(window) = ax_copy(app.0, c"AXFocusedWindow")? else {
            return Ok(false);
        };
        Ok(window_of_element(window.0, window_id)?.is_some_and(|(_, ours)| ours))
    }
}

/// How long a window that was minimized or on another Space may take to come on screen.
const COMES_ON_SCREEN: Duration = Duration::from_secs(1);

/// Raises and focuses the exact target window by matching its `CGWindowID` via
/// `_AXUIElementGetWindow` (never by bounds or title), out of the Dock too when it was not
/// `on_screen`, then verifies that it is on screen and focus settled on that exact window ID.
fn raise_and_focus_window(window_id: u32, pid: u32, on_screen: bool) -> Result<(), InputRefusal> {
    if !unsafe { AXIsProcessTrusted() } {
        return Err(InputRefusal::simple(
            "needsAccessibility",
            "Accessibility permission is required to control this window.",
        ));
    }
    if window_id == 0 || pid == 0 {
        return Err(InputRefusal::simple(
            "notFocused",
            "Target window has no valid window or process identity.",
        ));
    }
    if on_screen && is_window_focused(window_id, pid)? {
        return Ok(());
    }
    unsafe {
        let Some(app) = Owned::new(AXUIElementCreateApplication(pid as i32)) else {
            return Err(InputRefusal::simple(
                "notFocused",
                "Could not open Accessibility handle for target application.",
            ));
        };
        let Some(windows) = ax_copy(app.0, c"AXWindows")? else {
            return Err(InputRefusal::simple(
                "notFocused",
                "Could not inspect target application windows via Accessibility.",
            ));
        };
        let target = (0..CFArrayGetCount(windows.0))
            .map(|i| CFArrayGetValueAtIndex(windows.0, i))
            .find(|&window| {
                !window.is_null() && ax_ui_element_window_id(window) == Some(window_id)
            });
        // Borrowed from `windows`, which lives until the end of this block.
        let Some(target) = target else {
            return Err(InputRefusal::simple(
                "notFocused",
                "Target window ID could not be matched in Accessibility.",
            ));
        };
        let set = |elem: AXUIElementRef, name: &std::ffi::CStr, value: CFTypeRef| {
            if let Some(key) = Owned::new(cf_static_str(name)) {
                AXUIElementSetAttributeValue(elem, key.0, value);
            }
        };
        let raise = || match Owned::new(cf_static_str(c"AXRaise")) {
            Some(key) if AXUIElementPerformAction(target, key.0) == kAXErrorCannotComplete => {
                Err(Silent)
            }
            _ => Ok(()),
        };
        if !on_screen {
            set(target, c"AXMinimized", kCFBooleanFalse);
        }
        raise()?;
        set(target, c"AXMain", kCFBooleanTrue);
        set(app.0, c"AXFrontmost", kCFBooleanTrue);
        raise()?;
    }
    // Wait briefly for both AppKit focus (`AXFocusedWindow == window_id`) AND WindowServer
    // z-order (`AXRaise` moving `window_id` above any same-app sibling) to settle, and longer for a
    // window that first has to come out of the Dock or from another Space.
    let target_layer = probe_window_layer(window_id).unwrap_or(0);
    let shown = || {
        on_screen
            || matches!(
                probe_window_detailed(window_id),
                WindowDetailedState::Live {
                    on_screen: true,
                    ..
                }
            )
    };
    let patience = if on_screen {
        Duration::from_millis(180)
    } else {
        COMES_ON_SCREEN
    };
    let deadline = std::time::Instant::now() + patience;
    while std::time::Instant::now() < deadline {
        if shown()
            && is_window_focused(window_id, pid)?
            && !has_same_app_same_layer_above(window_id, pid, target_layer)
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    if !shown() {
        Err(InputRefusal::simple(
            "minimized",
            "Target window is minimized or off-screen.",
        ))
    } else if is_window_focused(window_id, pid)? {
        Ok(())
    } else {
        Err(InputRefusal::simple(
            "notFocused",
            "Target window did not accept focus (another window or system prompt may hold focus).",
        ))
    }
}

fn has_same_app_same_layer_above(window_id: u32, target_pid: u32, target_layer: isize) -> bool {
    unsafe {
        let above = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenAboveWindow | kCGWindowListExcludeDesktopElements,
            window_id,
        );
        if above.is_null() {
            return false;
        }
        let count = CFArrayGetCount(above);
        let mut found = false;
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(above, i) as CFDictionaryRef;
            if dict.is_null() {
                continue;
            }
            let alpha = dict_f64(dict, kCGWindowAlpha).unwrap_or(1.0);
            if alpha <= 0.01 {
                continue;
            }
            let mut rect = CGRect::default();
            let bounds_ref = CFDictionaryGetValue(dict, kCGWindowBounds as *const c_void);
            if bounds_ref.is_null()
                || !CGRectMakeWithDictionaryRepresentation(bounds_ref, &mut rect)
                || rect.size.width <= 1.0
                || rect.size.height <= 1.0
            {
                continue;
            }
            let above_pid = dict_i64(dict, kCGWindowOwnerPID).unwrap_or(0).max(0) as u32;
            let above_layer = dict_i64(dict, kCGWindowLayer).unwrap_or(0) as isize;
            // Ignore tiny internal AppKit/IME chrome child windows (e.g. macOS 66x20 text-input
            // indicator overlays at layer 0 owned by the focused app).
            if above_pid == target_pid
                && above_layer == target_layer
                && rect.size.width >= MIN_PICKER_WIDTH
                && rect.size.height >= MIN_PICKER_HEIGHT
            {
                found = true;
                break;
            }
        }
        CFRelease(above as CFTypeRef);
        found
    }
}

/// Checks via WindowServer z-order (`kCGWindowListOptionOnScreenAboveWindow`) that no active
/// non-activating launcher/auth panel sits above the focused `window_id` before keyboard input is
/// injected. Other windows are not rejected, of the same app or not: macOS keeps invisible
/// full-display system windows above normal windows on the main display, a sheet lies above its own
/// window, and keys go where the focus is, which `is_window_focused` enforces.
fn verify_window_keyboard_clear(window_id: u32, target_pid: u32) -> Result<(), InputRefusal> {
    unsafe {
        let above = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenAboveWindow | kCGWindowListExcludeDesktopElements,
            window_id,
        );
        if above.is_null() {
            return Ok(());
        }
        let count = CFArrayGetCount(above);
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(above, i) as CFDictionaryRef;
            if dict.is_null() {
                continue;
            }
            let alpha = dict_f64(dict, kCGWindowAlpha).unwrap_or(1.0);
            if alpha <= 0.01 {
                continue;
            }
            let mut rect = CGRect::default();
            let bounds_ref = CFDictionaryGetValue(dict, kCGWindowBounds as *const c_void);
            if bounds_ref.is_null()
                || !CGRectMakeWithDictionaryRepresentation(bounds_ref, &mut rect)
            {
                continue;
            }
            if rect.size.width <= 1.0 || rect.size.height <= 1.0 {
                continue;
            }
            let above_pid = dict_i64(dict, kCGWindowOwnerPID).unwrap_or(0).max(0) as u32;
            let above_layer = dict_i64(dict, kCGWindowLayer).unwrap_or(0) as isize;
            let owner_ref = CFDictionaryGetValue(dict, kCGWindowOwnerName as *const c_void);
            let owner = cf_string(owner_ref);
            if owner == "Window Server" && above_layer >= 1000 {
                continue;
            }
            // Refuse if an active non-activating launcher / auth panel is open above the target.
            if above_pid != target_pid
                && is_system_overlay_owner(&owner)
                && rect.size.width >= 100.0
                && rect.size.height >= 40.0
            {
                CFRelease(above as CFTypeRef);
                return Err(InputRefusal::covered(
                    (!owner.trim().is_empty()).then_some(owner),
                ));
            }
        }
        CFRelease(above as CFTypeRef);
    }
    Ok(())
}

/// Checks via WindowServer z-order for same-app windows and Accessibility hit-testing
/// (`AXUIElementCopyElementAtPosition`) for other apps that global point `(gx, gy)` hits
/// `window_id` cleanly without being covered by another window.
///
/// Both are decided by Accessibility rather than `CGWindowListCopyWindowInfo` alone: macOS keeps
/// invisible click-through system windows above normal windows on the main display, and a sheet is a
/// window of its own above the one it belongs to ([`window_of_element`]).
fn verify_point_hits_window(
    window_id: u32,
    target_pid: u32,
    target_layer: isize,
    gx: f64,
    gy: f64,
) -> Result<(), InputRefusal> {
    let mut foreign_owners_at_point: Vec<(u32, String)> = Vec::new();
    let mut foreign_fallback_cover: Option<String> = None;
    let mut sibling_cover: Option<String> = None;

    // 1. WindowServer z-order check for same-app windows strictly above `window_id`.
    //    What covers `(gx, gy)` is only recorded: Accessibility says below whether it is hit, and
    //    whether a same-app window there is a sheet of the target (the record decides when it can't).
    unsafe {
        let above = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenAboveWindow | kCGWindowListExcludeDesktopElements,
            window_id,
        );
        if !above.is_null() {
            let count = CFArrayGetCount(above);
            for i in 0..count {
                let dict = CFArrayGetValueAtIndex(above, i) as CFDictionaryRef;
                if dict.is_null() {
                    continue;
                }
                let alpha = dict_f64(dict, kCGWindowAlpha).unwrap_or(1.0);
                if alpha <= 0.01 {
                    continue;
                }
                let mut rect = CGRect::default();
                let bounds_ref = CFDictionaryGetValue(dict, kCGWindowBounds as *const c_void);
                if bounds_ref.is_null()
                    || !CGRectMakeWithDictionaryRepresentation(bounds_ref, &mut rect)
                {
                    continue;
                }
                if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
                    continue;
                }
                let inside = gx >= rect.origin.x
                    && gx < rect.origin.x + rect.size.width
                    && gy >= rect.origin.y
                    && gy < rect.origin.y + rect.size.height;
                if !inside {
                    continue;
                }
                let above_pid = dict_i64(dict, kCGWindowOwnerPID).unwrap_or(0).max(0) as u32;
                let above_layer = dict_i64(dict, kCGWindowLayer).unwrap_or(0) as isize;
                let owner_ref = CFDictionaryGetValue(dict, kCGWindowOwnerName as *const c_void);
                let owner = cf_string(owner_ref);
                if owner == "Window Server" && above_layer >= 1000 {
                    continue;
                }
                if above_pid == target_pid {
                    // A higher-layer child sheet/popover/menu owned by the same process is part
                    // of the single-window capture (`setIncludeChildWindows(true)`). Ignore tiny
                    // AppKit/IME chrome overlays (e.g. 66x20 text-input indicator). Any other
                    // same-app sibling window at the same layer occludes the target point.
                    let is_own_child_overlay = above_layer > target_layer;
                    let is_tiny_chrome =
                        rect.size.width < MIN_PICKER_WIDTH || rect.size.height < MIN_PICKER_HEIGHT;
                    if !is_own_child_overlay && !is_tiny_chrome && sibling_cover.is_none() {
                        sibling_cover = Some(owner);
                    }
                } else {
                    if !foreign_owners_at_point.iter().any(|(p, _)| *p == above_pid) {
                        foreign_owners_at_point.push((above_pid, owner.clone()));
                    }
                    if foreign_fallback_cover.is_none()
                        && ((above_layer == 0
                            && rect.size.width >= MIN_PICKER_WIDTH
                            && rect.size.height >= MIN_PICKER_HEIGHT)
                            || (is_system_overlay_owner(&owner)
                                && rect.size.width >= 100.0
                                && rect.size.height >= 40.0))
                    {
                        foreign_fallback_cover = Some(owner);
                    }
                }
            }
            CFRelease(above as CFTypeRef);
        }
    }

    // 2. Accessibility point hit-test: the window under `(gx, gy)` (passing through invisible
    //    click-through system windows) must be `window_id`, one attached to it, or a higher-layer
    //    overlay of the same app.
    if unsafe { AXIsProcessTrusted() } {
        unsafe {
            if let Some(system) = Owned::new(AXUIElementCreateSystemWide()) {
                let mut elem: AXUIElementRef = std::ptr::null();
                let found =
                    AXUIElementCopyElementAtPosition(system.0, gx as f32, gy as f32, &mut elem);
                if found == kAXErrorCannotComplete {
                    return Err(InputRefusal::not_answering());
                }
                if let Some(elem) = Owned::new(elem).filter(|_| found == kAXErrorSuccess) {
                    let hit_pid = ax_pid(elem.0);
                    let owner_at_point = |pid: Option<u32>| {
                        foreign_owners_at_point
                            .iter()
                            .find(|(p, _)| Some(*p) == pid)
                            .map(|(_, owner)| owner.clone())
                    };
                    match window_of_element(elem.0, window_id)? {
                        Some((_, true)) => return Ok(()),
                        Some((hit, false)) => {
                            let is_child_overlay = matches!(
                                probe_window_detailed(hit),
                                WindowDetailedState::Live { pid, layer, .. }
                                    if pid == target_pid && layer > target_layer
                            );
                            if is_child_overlay {
                                return Ok(());
                            }
                            let owner = owner_at_point(hit_pid).or(sibling_cover);
                            return Err(InputRefusal::covered(
                                owner.filter(|owner| !owner.trim().is_empty()),
                            ));
                        }
                        // No window to be read: another process's part of the target (a web page)
                        // unless that process has a window of its own there.
                        None if hit_pid != Some(target_pid) => {
                            if let Some(owner) = owner_at_point(hit_pid) {
                                return Err(InputRefusal::covered(
                                    (!owner.trim().is_empty()).then_some(owner),
                                ));
                            }
                        }
                        None => {}
                    }
                    if sibling_cover.is_none() {
                        return Ok(());
                    }
                }
            }
        }
    }

    if let Some(owner) = sibling_cover {
        return Err(InputRefusal::covered(
            (!owner.trim().is_empty()).then_some(owner),
        ));
    }
    if let Some(owner) = foreign_fallback_cover {
        return Err(InputRefusal::covered(
            (!owner.trim().is_empty()).then_some(owner),
        ));
    }
    Ok(())
}

/// Validates live single-window geometry, maps streamed pixel `(x, y)` to global macOS points,
/// optionally raises & focuses the target window by exact `CGWindowID`, and confirms by hit-test
/// that `(gx, gy)` belongs to that window before any pointer/click/scroll `CGEvent` is posted.
/// `button_held`: the person drags something.
pub fn preflight_window_pointer(
    geom: super::Geometry,
    x: i32,
    y: i32,
    raise: bool,
    button_held: bool,
) -> Result<(f64, f64), InputRefusal> {
    let Some(wid) = geom.window else {
        let k = 1.0 / geom.scale();
        return Ok((
            geom.bounds.origin.x + (x as f64 + 0.5) * k,
            geom.bounds.origin.y + (y as f64 + 0.5) * k,
        ));
    };
    if !unsafe { AXIsProcessTrusted() } {
        return Err(InputRefusal::simple(
            "needsAccessibility",
            "Accessibility permission is required to control this window.",
        ));
    }
    let expected = WindowBounds::from_cg(geom.bounds);
    let (live, pid, layer, on_screen) = match probe_window_detailed(wid) {
        WindowDetailedState::Closed => {
            return Err(InputRefusal::simple("closed", "Target window is closed."));
        }
        WindowDetailedState::Protected => {
            return Err(InputRefusal::simple(
                "protected",
                "Target window is protected and cannot receive input.",
            ));
        }
        WindowDetailedState::Live {
            bounds,
            pid,
            layer,
            on_screen,
            ..
        } => (bounds, pid, layer, on_screen),
    };
    if geom.window_pid != 0 && pid != geom.window_pid {
        return Err(InputRefusal::simple(
            "closed",
            "Target window no longer belongs to the original application.",
        ));
    }
    if !on_screen && !raise {
        return Err(InputRefusal::simple(
            "minimized",
            "Target window is minimized or off-screen.",
        ));
    }
    if !size_match(live, expected, BOUNDS_DRIFT_TOLERANCE_PT) {
        // Do NOT overwrite `GEOMETRY.bounds.size` while `geom.width` still reflects the old
        // capture size (doing so would corrupt `geom.scale()` and shift subsequent clicks).
        // Wake the capturer to rebuild immediately and keep refusing until the new frame lands.
        super::request_window_rebuild();
        return Err(InputRefusal::simple(
            "moved",
            "Target window resized; waiting for stream geometry to update.",
        ));
    }
    if !origin_match(live, expected, BOUNDS_DRIFT_TOLERANCE_PT) {
        // The viewer points at a place in the window, so it is right wherever the window went. Only
        // while a button is held it is not followed: a dragged title bar would run from itself.
        note_window_moved(geom, live);
        if button_held {
            return Err(InputRefusal::simple(
                "moved",
                "Target window moved; refresh before clicking again.",
            ));
        }
    }
    let scale = geom.scale();
    let gx = live.x + (x as f64 + 0.5) / scale;
    let gy = live.y + (y as f64 + 0.5) / scale;
    if x < 0
        || y < 0
        || gx < live.x
        || gx >= live.x + live.width
        || gy < live.y
        || gy >= live.y + live.height
    {
        return Err(InputRefusal::simple(
            "outOfBounds",
            "Pointer position lies outside the target window.",
        ));
    }
    if raise {
        raise_and_focus_window(wid, pid, on_screen)?;
    }
    verify_point_hits_window(wid, pid, layer, gx, gy)?;
    Ok((gx, gy))
}

/// Whether the window is still there and may be shared, without raising it.
pub fn check_window_open(window_id: u32) -> Result<(), InputRefusal> {
    match probe_window_detailed(window_id) {
        WindowDetailedState::Closed => {
            Err(InputRefusal::simple("closed", "Target window is closed."))
        }
        WindowDetailedState::Protected => Err(InputRefusal::simple(
            "protected",
            "Target window is protected and cannot receive input.",
        )),
        WindowDetailedState::Live { .. } => Ok(()),
    }
}

/// The window moved without changing size: input maps to where it is now. Only the origin changes, and
/// only while the same window is still captured at the same size, so nothing newer is written over.
fn note_window_moved(geom: super::Geometry, live: WindowBounds) {
    if let Some(now) = super::GEOMETRY.lock().as_mut() {
        if now.window == geom.window && now.width == geom.width {
            now.bounds.origin = CGPoint {
                x: live.x,
                y: live.y,
            };
        }
    }
}

/// Validates live single-window state, ensures the exact target `CGWindowID` is raised & focused
/// (including system-wide focus checks), and verifies no launcher or password panel sits above it
/// before any key is posted.
pub fn preflight_window_keyboard(geom: super::Geometry, raise: bool) -> Result<(), InputRefusal> {
    let Some(wid) = geom.window else {
        return Ok(());
    };
    if !unsafe { AXIsProcessTrusted() } {
        return Err(InputRefusal::simple(
            "needsAccessibility",
            "Accessibility permission is required to control this window.",
        ));
    }
    let expected = WindowBounds::from_cg(geom.bounds);
    let (live, pid, on_screen) = match probe_window_detailed(wid) {
        WindowDetailedState::Closed => {
            return Err(InputRefusal::simple("closed", "Target window is closed."));
        }
        WindowDetailedState::Protected => {
            return Err(InputRefusal::simple(
                "protected",
                "Target window is protected and cannot receive input.",
            ));
        }
        WindowDetailedState::Live {
            bounds,
            pid,
            on_screen,
            ..
        } => (bounds, pid, on_screen),
    };
    if geom.window_pid != 0 && pid != geom.window_pid {
        return Err(InputRefusal::simple(
            "closed",
            "Target window no longer belongs to the original application.",
        ));
    }
    if !on_screen && !raise {
        return Err(InputRefusal::simple(
            "minimized",
            "Target window is minimized or off-screen.",
        ));
    }
    if !size_match(live, expected, BOUNDS_DRIFT_TOLERANCE_PT) {
        super::request_window_rebuild();
        return Err(InputRefusal::simple(
            "moved",
            "Target window resized; waiting for stream geometry to update.",
        ));
    }
    if !origin_match(live, expected, BOUNDS_DRIFT_TOLERANCE_PT) {
        note_window_moved(geom, live);
    }
    if raise {
        raise_and_focus_window(wid, pid, on_screen)?;
    } else if !is_window_focused(wid, pid)? {
        return Err(InputRefusal::simple(
            "notFocused",
            "Target window is not focused.",
        ));
    }
    verify_window_keyboard_clear(wid, pid)
}

/// Chooses the active display containing the largest overlap with `bounds` (falling back
/// to nearest display center or the main display).
pub fn display_for_bounds(bounds: WindowBounds) -> u32 {
    let displays = super::active_displays();
    let main = unsafe { CGMainDisplayID() };
    if displays.is_empty() {
        return main;
    }
    let wx0 = bounds.x;
    let wy0 = bounds.y;
    let wx1 = bounds.x + bounds.width.max(0.0);
    let wy1 = bounds.y + bounds.height.max(0.0);
    let wcx = (wx0 + wx1) * 0.5;
    let wcy = (wy0 + wy1) * 0.5;

    let mut best_overlap = (0.0f64, main);
    let mut best_dist = (f64::INFINITY, main);
    for id in displays {
        let d = unsafe { CGDisplayBounds(id) };
        let dx0 = d.origin.x;
        let dy0 = d.origin.y;
        let dx1 = dx0 + d.size.width;
        let dy1 = dy0 + d.size.height;
        let ow = (wx1.min(dx1) - wx0.max(dx0)).max(0.0);
        let oh = (wy1.min(dy1) - wy0.max(dy0)).max(0.0);
        let area = ow * oh;
        if area > best_overlap.0 {
            best_overlap = (area, id);
        }
        let dcx = (dx0 + dx1) * 0.5;
        let dcy = (dy0 + dy1) * 0.5;
        let dist = (wcx - dcx).powi(2) + (wcy - dcy).powi(2);
        if dist < best_dist.0 {
            best_dist = (dist, id);
        }
    }
    if best_overlap.0 > 0.0 {
        best_overlap.1
    } else {
        best_dist.1
    }
}

fn fetch_shareable_content() -> Result<Retained<SCShareableContent>, WindowLookupError> {
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        return Err(WindowLookupError::PermissionDenied(
            "Screen Recording permission is off for GhostexScreen.".into(),
        ));
    }
    let (tx, rx) = mpsc::channel::<Result<SendBox<Retained<SCShareableContent>>, String>>();
    let block = block2::RcBlock::new(move |content: *mut SCShareableContent, err: *mut NSError| {
        let result = match unsafe { Retained::retain(content) } {
            Some(c) => Ok(SendBox(c)),
            None => Err(unsafe { err.as_ref() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "no shareable content".into())),
        };
        let _ = tx.send(result);
    });
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true,
            false,
            &block,
        );
    }
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(boxed)) => Ok(boxed.0),
        Ok(Err(err)) => {
            if err.contains("declined") || err.contains("TCC") || err.contains("permission") {
                Err(WindowLookupError::PermissionDenied(err))
            } else {
                Err(WindowLookupError::Failed(err))
            }
        }
        Err(_) => Err(WindowLookupError::Failed(
            "timed out listing macOS windows".into(),
        )),
    }
}

fn window_info_from_sc(w: &SCWindow, sharing_states: &HashMap<u32, i64>) -> WindowInfo {
    let id = unsafe { w.windowID() };
    let bounds = WindowBounds::from_objc_cf(unsafe { w.frame() });
    let title = unsafe { w.title() }
        .map(|s| s.to_string().trim().to_string())
        .unwrap_or_default();
    let app = unsafe { w.owningApplication() };
    let (app_name, bundle_id, pid) = match app {
        Some(a) => {
            let name = unsafe { a.applicationName() }.to_string();
            let bundle = unsafe { a.bundleIdentifier() }.to_string();
            let pid = unsafe { a.processID() }.max(0) as u32;
            (name, (!bundle.trim().is_empty()).then_some(bundle), pid)
        }
        None => (String::new(), None, 0),
    };
    let on_screen = unsafe { w.isOnScreen() };
    let active = unsafe { w.isActive() };
    let layer = unsafe { w.windowLayer() };
    let protected = is_protected_bundle(bundle_id.as_deref())
        || sharing_states.get(&id).copied() == Some(kCGWindowSharingNone);
    let display_id = display_for_bounds(bounds);
    WindowInfo {
        id,
        display_id,
        app_name,
        bundle_id,
        title,
        pid,
        bounds,
        on_screen,
        active,
        protected,
        layer,
    }
}

/// Enumerates user-facing windows available on this Mac. Protected windows are marked
/// `protected: true` and excluded from the picker list by default (or exposed with
/// `protected: true` when requested).
pub fn list_windows() -> Result<Vec<WindowInfo>, WindowLookupError> {
    let content = fetch_shareable_content()?;
    let (sharing_states, z_order) = all_window_sharing_and_z_order();
    let windows = unsafe { content.windows() };
    let mut out = Vec::new();
    for w in windows.iter() {
        let layer = unsafe { w.windowLayer() };
        if !(0..=MAX_PICKER_LAYER).contains(&layer) {
            continue;
        }
        let info = window_info_from_sc(&w, &sharing_states);
        if info.bounds.width < MIN_PICKER_WIDTH || info.bounds.height < MIN_PICKER_HEIGHT {
            continue;
        }
        if is_excluded_picker_bundle(info.bundle_id.as_deref()) {
            continue;
        }
        if info.app_name.is_empty() && info.title.is_empty() {
            continue;
        }
        out.push(info);
    }
    // Preserve WindowServer front-to-back z-order (most recently used on-screen windows first,
    // minimized/off-screen windows after) rather than sorting alphabetically.
    out.sort_by(|a, b| {
        let za = z_order.get(&a.id).copied().unwrap_or(usize::MAX);
        let zb = z_order.get(&b.id).copied().unwrap_or(usize::MAX);
        b.on_screen
            .cmp(&a.on_screen)
            .then_with(|| za.cmp(&zb))
            .then_with(|| b.active.cmp(&a.active))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(out)
}

/// Lists windows for the HTTP `/windows` route: if the helper is locked to a single
/// window scope (`--allow-display-switch=false`), returns only that window so other apps
/// stay hidden.
pub fn list_windows_for_viewer() -> Result<Vec<WindowInfo>, WindowLookupError> {
    if let Some(locked_id) = super::locked_window_id() {
        return match find_window_info(locked_id) {
            Ok(info) => Ok(vec![info]),
            Err(WindowLookupError::Closed(_)) => Ok(Vec::new()),
            Err(WindowLookupError::Protected(_)) => Ok(Vec::new()),
            Err(err) => Err(err),
        };
    }
    list_windows()
}

/// Looks up one exact `SCWindow` by its `CGWindowID`, failing closed on closed or
/// protected windows.
pub fn find_sc_window(
    window_id: u32,
) -> Result<(Retained<SCWindow>, WindowInfo), WindowLookupError> {
    let content = fetch_shareable_content()?;
    let sharing_states = all_window_sharing_states();
    let windows = unsafe { content.windows() };
    for w in windows.iter() {
        if unsafe { w.windowID() } == window_id {
            let info = window_info_from_sc(&w, &sharing_states);
            if info.protected {
                return Err(WindowLookupError::Protected(window_id));
            }
            return Ok((w, info));
        }
    }
    // Distinguish protected windows (omitted by ScreenCaptureKit but present in WindowServer
    // with `kCGWindowSharingNone`) from closed windows.
    match probe_window_detailed(window_id) {
        WindowDetailedState::Protected => Err(WindowLookupError::Protected(window_id)),
        _ => Err(WindowLookupError::Closed(window_id)),
    }
}

pub fn find_window_info(window_id: u32) -> Result<WindowInfo, WindowLookupError> {
    find_sc_window(window_id).map(|(_, info)| info)
}

fn find_sc_display(display_id: u32) -> Result<Retained<SCDisplay>, WindowLookupError> {
    let content = fetch_shareable_content()?;
    let displays = unsafe { content.displays() };
    displays
        .iter()
        .find(|d| unsafe { d.displayID() } == display_id)
        .ok_or_else(|| WindowLookupError::Failed(format!("display {display_id} is not available")))
}

/// Computes even capture dimensions for a content rectangle and native scale, bounded by
/// `max_pixels` (never upscaling past `native_scale`).
pub fn bounded_capture_size(
    width_pt: f64,
    height_pt: f64,
    native_scale: f64,
    max_pixels: f64,
) -> (u32, u32) {
    let w = width_pt.max(2.0);
    let h = height_pt.max(2.0);
    let native = if native_scale > 0.0 && native_scale.is_finite() {
        native_scale
    } else {
        1.0
    };
    let max_px = max_pixels.max(MIN_SNAPSHOT_MAX_PIXELS as f64);
    let scale = native.min((max_px / (w * h).max(1.0)).sqrt()).max(0.25);
    let pw = (((w * scale).round() as u32) & !1).max(2);
    let ph = (((h * scale).round() as u32) & !1).max(2);
    (pw, ph)
}

fn capture_pixel_buffer(
    filter: &SCContentFilter,
    width: u32,
    height: u32,
    single_window: bool,
) -> Result<OwnedPixelBuffer, WindowLookupError> {
    let cfg = unsafe { SCStreamConfiguration::new() };
    unsafe {
        cfg.setWidth(width as usize);
        cfg.setHeight(height as usize);
        cfg.setPixelFormat(kCVPixelFormatType_32BGRA);
        cfg.setShowsCursor(false);
        cfg.setCaptureResolution(SCCaptureResolutionType::Best);
        cfg.setColorSpaceName(&*(kCGColorSpaceSRGB as *const CFString));
        cfg.setScalesToFit(true);
        cfg.setPreservesAspectRatio(true);
        if single_window {
            cfg.setIgnoreShadowsSingleWindow(true);
            cfg.setIncludeChildWindows(true);
        }
    }
    let (tx, rx) = mpsc::channel::<Result<OwnedPixelBuffer, String>>();
    let block = block2::RcBlock::new(move |sample: *mut CMSampleBuffer, err: *mut NSError| {
        let result = if !sample.is_null() {
            let pb = unsafe { CMSampleBufferGetImageBuffer(sample as CMSampleBufferRef) };
            if !pb.is_null() {
                unsafe { CVPixelBufferRetain(pb) };
                Ok(OwnedPixelBuffer(pb))
            } else {
                Err("screenshot sample buffer carried no image buffer".into())
            }
        } else {
            Err(unsafe { err.as_ref() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "screenshot capture returned no sample".into()))
        };
        let _ = tx.send(result);
    });
    unsafe {
        SCScreenshotManager::captureSampleBufferWithFilter_configuration_completionHandler(
            filter,
            &cfg,
            Some(&block),
        );
    }
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(pb)) => Ok(pb),
        Ok(Err(err)) => {
            if err.contains("declined") || err.contains("TCC") || err.contains("permission") {
                Err(WindowLookupError::PermissionDenied(err))
            } else {
                Err(WindowLookupError::Failed(err))
            }
        }
        Err(_) => Err(WindowLookupError::Failed(
            "timed out capturing ScreenCaptureKit snapshot".into(),
        )),
    }
}

/// Encodes a 32-bit BGRA `CVPixelBuffer` to an uncached PNG (straight RGBA for single windows
/// so rounded corners composite cleanly, or opaque RGB for full displays).
fn encode_pixel_buffer_png(
    pb: &OwnedPixelBuffer,
    preserve_alpha: bool,
) -> Result<(Vec<u8>, u32, u32), String> {
    unsafe {
        if CVPixelBufferLockBaseAddress(pb.0, kCVPixelBufferLock_ReadOnly) != 0 {
            return Err("CVPixelBufferLockBaseAddress failed".into());
        }
    }
    struct Unlock(CVPixelBufferRef);
    impl Drop for Unlock {
        fn drop(&mut self) {
            unsafe {
                CVPixelBufferUnlockBaseAddress(self.0, kCVPixelBufferLock_ReadOnly);
            }
        }
    }
    let _unlock = Unlock(pb.0);

    let w = unsafe { CVPixelBufferGetWidth(pb.0) };
    let h = unsafe { CVPixelBufferGetHeight(pb.0) };
    let stride = unsafe { CVPixelBufferGetBytesPerRow(pb.0) };
    let base = unsafe { CVPixelBufferGetBaseAddress(pb.0) };
    if w == 0 || h == 0 || base.is_null() || stride < w * 4 {
        return Err("captured pixel buffer has invalid dimensions".into());
    }
    let src = unsafe { std::slice::from_raw_parts(base, stride * h) };

    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    if preserve_alpha {
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            let row_src = &src[y * stride..y * stride + w * 4];
            let row_dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
            for (d, s) in row_dst.chunks_exact_mut(4).zip(row_src.chunks_exact(4)) {
                let (b, g, r, a) = (s[0], s[1], s[2], s[3]);
                if a > 0 && a < 255 {
                    let a16 = a as u16;
                    d[0] = (((r as u16) * 255 + a16 / 2) / a16).min(255) as u8;
                    d[1] = (((g as u16) * 255 + a16 / 2) / a16).min(255) as u8;
                    d[2] = (((b as u16) * 255 + a16 / 2) / a16).min(255) as u8;
                    d[3] = a;
                } else {
                    d[0] = r;
                    d[1] = g;
                    d[2] = b;
                    d[3] = a;
                }
            }
        }
        enc.set_color(png::ColorType::Rgba);
        enc.write_header()
            .and_then(|mut writer| writer.write_image_data(&rgba))
            .map_err(|e| format!("encode PNG: {e}"))?;
    } else {
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            let row_src = &src[y * stride..y * stride + w * 4];
            let row_dst = &mut rgb[y * w * 3..(y + 1) * w * 3];
            for (d, s) in row_dst.chunks_exact_mut(3).zip(row_src.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
            }
        }
        enc.set_color(png::ColorType::Rgb);
        enc.write_header()
            .and_then(|mut writer| writer.write_image_data(&rgb))
            .map_err(|e| format!("encode PNG: {e}"))?;
    }
    Ok((out, w as u32, h as u32))
}

/// Captures a fresh, uncached PNG snapshot of one single window using
/// `SCContentFilter::initWithDesktopIndependentWindow` + `SCScreenshotManager`.
/// Never falls back to capturing the whole desktop.
pub fn capture_window_snapshot(
    window_id: u32,
    max_pixels: Option<u64>,
) -> Result<SnapshotOutput, WindowLookupError> {
    let (sc_window, info) = find_sc_window(window_id)?;
    let filter = unsafe {
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &sc_window)
    };
    let rect = unsafe { filter.contentRect() };
    let scale = unsafe { filter.pointPixelScale() } as f64;
    let width_pt = if rect.size.width > 1.0 {
        rect.size.width
    } else {
        info.bounds.width
    };
    let height_pt = if rect.size.height > 1.0 {
        rect.size.height
    } else {
        info.bounds.height
    };
    let max_px = max_pixels
        .unwrap_or(DEFAULT_SNAPSHOT_MAX_PIXELS)
        .max(MIN_SNAPSHOT_MAX_PIXELS) as f64;
    let (tw, th) = bounded_capture_size(width_pt, height_pt, scale, max_px);
    let pb = capture_pixel_buffer(&filter, tw, th, true)?;
    let (png, width, height) =
        encode_pixel_buffer_png(&pb, true).map_err(WindowLookupError::Failed)?;
    let display_bounds = WindowBounds::from_cg(unsafe { CGDisplayBounds(info.display_id) });
    Ok(SnapshotOutput {
        png,
        width,
        height,
        captured_at_ms: now_ms(),
        scope: "window",
        display_id: info.display_id,
        display_bounds,
        window: Some(info),
    })
}

/// Captures a fresh, uncached PNG snapshot of one display (`display_id`, or the main
/// display when `None`).
pub fn capture_display_snapshot(
    display_id: Option<u32>,
    max_pixels: Option<u64>,
) -> Result<SnapshotOutput, WindowLookupError> {
    let display_id = display_id.unwrap_or_else(|| unsafe { CGMainDisplayID() });
    let sc_display = find_sc_display(display_id)?;
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &sc_display,
            &NSArray::new(),
        )
    };
    let bounds = WindowBounds::from_cg(unsafe { CGDisplayBounds(display_id) });
    let scale = unsafe { filter.pointPixelScale() } as f64;
    let max_px = max_pixels
        .unwrap_or(DEFAULT_SNAPSHOT_MAX_PIXELS)
        .max(MIN_SNAPSHOT_MAX_PIXELS) as f64;
    let (tw, th) = bounded_capture_size(bounds.width, bounds.height, scale, max_px);
    let pb = capture_pixel_buffer(&filter, tw, th, false)?;
    let (png, width, height) =
        encode_pixel_buffer_png(&pb, false).map_err(WindowLookupError::Failed)?;
    Ok(SnapshotOutput {
        png,
        width,
        height,
        captured_at_ms: now_ms(),
        scope: "display",
        display_id,
        display_bounds: bounds,
        window: None,
    })
}

/// Handles one-shot CLI invocations (`--list-windows`, `--snapshot-window=<id>`,
/// `--snapshot-display=<id>`) so gxserver can query windows and capture fresh uncached
/// snapshots inside GhostexScreen.app's TCC identity without starting a live video server.
/// Returns `true` if a one-shot mode was requested (and exits the process).
pub fn maybe_run_cli_oneshot(args: &HashMap<String, String>) -> bool {
    let list = args.contains_key("list-windows");
    let snap_win = args.get("snapshot-window").cloned();
    let snap_disp = args.get("snapshot-display").cloned();
    if !list && snap_win.is_none() && snap_disp.is_none() {
        return false;
    }
    let max_pixels = args
        .get("max-capture-pixels")
        .and_then(|v| v.parse::<u64>().ok());
    std::thread::spawn(move || {
        let (code, payload) = if list {
            match list_windows() {
                Ok(windows) => (
                    0,
                    serde_json::json!({
                        "ok": true,
                        "windowCaptureSupported": true,
                        "windows": windows,
                        "displays": super::display_info(),
                    }),
                ),
                Err(err) => (
                    1,
                    serde_json::json!({
                        "ok": false,
                        "error": err.code(),
                        "message": err.message(),
                    }),
                ),
            }
        } else if let Some(raw_wid) = snap_win {
            match raw_wid.trim().parse::<u32>() {
                Ok(wid) => match capture_window_snapshot(wid, max_pixels) {
                    Ok(shot) => (0, snapshot_cli_json(shot)),
                    Err(err) => (
                        1,
                        serde_json::json!({
                            "ok": false,
                            "error": err.code(),
                            "message": err.message(),
                            "windowId": wid,
                        }),
                    ),
                },
                Err(_) => (
                    2,
                    serde_json::json!({
                        "ok": false,
                        "error": "badRequest",
                        "message": "invalid --snapshot-window id",
                    }),
                ),
            }
        } else {
            let raw = snap_disp.unwrap_or_default();
            let parsed_id = match raw.trim() {
                "" | "true" | "main" => Ok(None),
                other => other.parse::<u32>().map(Some),
            };
            match parsed_id {
                Ok(did) => match capture_display_snapshot(did, max_pixels) {
                    Ok(shot) => (0, snapshot_cli_json(shot)),
                    Err(err) => (
                        1,
                        serde_json::json!({
                            "ok": false,
                            "error": err.code(),
                            "message": err.message(),
                        }),
                    ),
                },
                Err(_) => (
                    2,
                    serde_json::json!({
                        "ok": false,
                        "error": "badRequest",
                        "message": "invalid --snapshot-display id",
                    }),
                ),
            }
        };
        println!("{payload}");
        std::process::exit(code);
    });
    dispatch2::dispatch_main();
}

fn snapshot_cli_json(shot: SnapshotOutput) -> serde_json::Value {
    let b64 = base64::engine::general_purpose::STANDARD.encode(&shot.png);
    serde_json::json!({
        "ok": true,
        "scope": shot.scope,
        "width": shot.width,
        "height": shot.height,
        "bytes": shot.png.len(),
        "capturedAtMs": shot.captured_at_ms,
        "displayId": shot.display_id,
        "displayBounds": shot.display_bounds,
        "window": shot.window,
        "pngBase64": b64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_capture_size_stays_even_and_within_budget() {
        // Retina 1440x900 @ 2x = 2880x1800 (5.18M px) -> downscaled to <= 1920x1080
        let (w, h) = bounded_capture_size(1440.0, 900.0, 2.0, (1920 * 1080) as f64);
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);
        assert!((w as u64) * (h as u64) <= 1920 * 1080 + 4000);
        assert!(w > 1600 && h > 1000);

        // Small dialog 400x300 @ 2x -> 800x600 (never upscaled past native 2x)
        assert_eq!(
            bounded_capture_size(400.0, 300.0, 2.0, (1920 * 1080) as f64),
            (800, 600)
        );
    }

    #[test]
    fn protected_bundles_fail_closed() {
        assert!(is_protected_bundle(Some("com.apple.SecurityAgent")));
        assert!(is_protected_bundle(Some("com.apple.loginwindow")));
        assert!(is_protected_bundle(Some(
            "com.apple.LocalAuthentication.UIAgent"
        )));
        assert!(!is_protected_bundle(Some("com.apple.finder")));
        assert!(!is_protected_bundle(None));
    }

    #[test]
    fn size_and_origin_match_distinguish_translation_from_resize() {
        let a = WindowBounds {
            x: 100.0,
            y: 100.0,
            width: 640.0,
            height: 440.0,
        };
        let moved = WindowBounds {
            x: 240.0,
            y: 180.0,
            width: 640.0,
            height: 440.0,
        };
        let resized = WindowBounds {
            x: 100.0,
            y: 100.0,
            width: 420.0,
            height: 300.0,
        };
        assert!(size_match(a, moved, BOUNDS_DRIFT_TOLERANCE_PT));
        assert!(!origin_match(a, moved, BOUNDS_DRIFT_TOLERANCE_PT));
        assert!(!size_match(a, resized, BOUNDS_DRIFT_TOLERANCE_PT));
        assert!(origin_match(a, resized, BOUNDS_DRIFT_TOLERANCE_PT));
        assert!(is_system_overlay_owner("Spotlight"));
        assert!(is_system_overlay_owner("Raycast"));
        assert!(is_system_overlay_owner("SecurityAgent"));
        assert!(!is_system_overlay_owner("TextEdit"));
    }
}
