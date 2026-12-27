//! Linux runtime backend dispatcher for voxl:
//! - `wayland_wlroots`: Hyprland, Sway, River, Wayfire, Labwc (`zwlr_screencopy_manager_v1` +
//!   `zwlr_virtual_pointer_manager_v1` + `zwp_virtual_keyboard_manager_v1` + `zwlr_data_control`)
//! - `wayland_portal`: GNOME, KDE Plasma, COSMIC (`org.freedesktop.portal.RemoteDesktop` +
//!   `org.freedesktop.portal.ScreenCast` + PipeWire + persisted `restore_token`)
//! - `x11`: existing voxl X11 backend (`capture.rs`, `input.rs`, `desktop.rs`, `screen.rs`)

pub mod clipboard;
pub mod keysym;
pub mod pipewire_ffi;
pub mod portal;
pub mod portal_clipboard;
pub mod wlroots;

use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    WaylandWlroots,
    WaylandPortal,
    X11,
}

#[derive(Clone, Debug)]
pub struct DisplayInfo {
    pub id: u32,
    pub name: String,
    #[allow(dead_code)]
    pub width: u32,
    #[allow(dead_code)]
    pub height: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct ActiveGeometry {
    pub output_id: u32,
    pub phys_w: u32,
    pub phys_h: u32,
    pub stream_w: u32,
    pub stream_h: u32,
}

pub static SHARED_DISPLAY_GEOM: Mutex<Option<ActiveGeometry>> = Mutex::new(None);

struct LinuxSettings {
    backend: BackendKind,
    display_arg: Option<String>,
    selected_display_id: Option<u32>,
    max_pixels: Option<u64>,
    initial_max_pixels: Option<u64>,
    fps: u32,
    show_cursor: bool,
    portal_token_file: Option<PathBuf>,
}

static SETTINGS: Mutex<LinuxSettings> = Mutex::new(LinuxSettings {
    backend: BackendKind::X11,
    display_arg: None,
    selected_display_id: None,
    max_pixels: None,
    initial_max_pixels: None,
    fps: 60,
    show_cursor: false,
    portal_token_file: None,
});

/// Selects the Linux display backend from CLI flags and environment (`WAYLAND_DISPLAY`, `DISPLAY`).
pub fn init(a: &HashMap<String, String>) {
    let forced = a
        .get("backend")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "auto".into());
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
        || a.get("display").is_some_and(|d| d.starts_with(':'));

    let backend = match forced.as_str() {
        "wlroots" | "hyprland" | "sway" => BackendKind::WaylandWlroots,
        "portal" | "pipewire" => BackendKind::WaylandPortal,
        "x11" => BackendKind::X11,
        _ => {
            if has_wayland {
                match wlroots::probe() {
                    Ok(probe) if probe.has_screencopy => {
                        log::info!(
                            "Wayland wlroots backend selected ({} output(s), pointer={}, keyboard={}, clipboard={})",
                            probe.outputs.len(),
                            probe.has_virtual_pointer,
                            probe.has_virtual_keyboard,
                            probe.has_data_control
                        );
                        BackendKind::WaylandWlroots
                    }
                    Ok(_) => {
                        log::info!("Wayland compositor lacks wlroots screencopy; selecting xdg-desktop-portal backend");
                        BackendKind::WaylandPortal
                    }
                    Err(e) => {
                        log::warn!("Wayland probe failed ({e}); falling back to portal/X11");
                        if has_x11 {
                            BackendKind::X11
                        } else {
                            BackendKind::WaylandPortal
                        }
                    }
                }
            } else if has_x11 {
                BackendKind::X11
            } else {
                log::warn!("Neither WAYLAND_DISPLAY nor DISPLAY is set; defaulting to X11");
                BackendKind::X11
            }
        }
    };

    let read_only = crate::truthy(a.get("read-only"), false);
    let show_cursor = crate::truthy(a.get("show-cursor"), true);
    let max_pixels = a
        .get("max-capture-pixels")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|&v| v > 0.0)
        .map(|v| v as u64);
    let fps = crate::range_max(a.get("framerate"), 60.0).clamp(1.0, 240.0) as u32;
    let portal_token_file = a
        .get("portal-token-file")
        .cloned()
        .or_else(|| std::env::var("GHOSTEX_SCREEN_PORTAL_TOKEN_FILE").ok())
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let display_arg = a.get("display").cloned();

    let mut s = SETTINGS.lock();
    s.backend = backend;
    s.display_arg = display_arg;
    s.selected_display_id = None;
    s.max_pixels = max_pixels;
    s.initial_max_pixels = max_pixels;
    s.fps = fps;
    s.show_cursor = if read_only { true } else { show_cursor };
    s.portal_token_file = portal_token_file;
    log::info!("Linux screen backend: {backend:?}");
}

/// Waits until the desktop allows sharing its screen, where it asks (the portal's dialog on GNOME
/// and KDE). Call it before capture and input start.
pub async fn connect() -> Result<(), String> {
    let (backend, token_file) = {
        let s = SETTINGS.lock();
        (s.backend, s.portal_token_file.clone())
    };
    match backend {
        BackendKind::WaylandPortal => portal::connect(token_file).await,
        BackendKind::WaylandWlroots | BackendKind::X11 => Ok(()),
    }
}

pub fn backend() -> BackendKind {
    SETTINGS.lock().backend
}

/// Lowers (or restores when `None`) the streamed capture pixel cap for slow-decoding viewers.
pub fn set_max_pixels_cap(requested: Option<u64>) -> bool {
    const MIN_CLIENT_MAX_PIXELS: u64 = 640 * 480;
    let mut s = SETTINGS.lock();
    // The X11 capture has one size, the screen's: a restart would change nothing.
    if s.backend == BackendKind::X11 {
        return false;
    }
    let next = match requested {
        Some(px) if px > 0 => {
            let clamped = px.max(MIN_CLIENT_MAX_PIXELS);
            Some(match s.initial_max_pixels {
                Some(init) => clamped.min(init.max(MIN_CLIENT_MAX_PIXELS)),
                None => clamped,
            })
        }
        _ => s.initial_max_pixels,
    };
    if next == s.max_pixels {
        return false;
    }
    s.max_pixels = next;
    log::info!("capture pixel cap updated to {:?}", s.max_pixels);
    true
}

/// Computes streamed dimensions (even for 4:2:0) respecting optional `--max-capture-pixels`.
pub fn compute_stream_size(phys_w: u32, phys_h: u32, max_pixels: Option<u64>) -> (u32, u32) {
    let pw = (phys_w & !1).max(2);
    let ph = (phys_h & !1).max(2);
    let Some(cap) = max_pixels else {
        return (pw, ph);
    };
    let area = pw as u64 * ph as u64;
    if area <= cap || cap < 64 * 64 {
        return (pw, ph);
    }
    let scale = (cap as f64 / area as f64).sqrt();
    let sw = (((pw as f64 * scale).floor() as u32) & !1).clamp(2, pw);
    let sh = (((ph as f64 * scale).floor() as u32) & !1).clamp(2, ph);
    (sw, sh)
}

pub struct DisplayRequest {
    pub id: u32,
    pub sender: mpsc::Sender<input::InputEvent>,
    pub ready: mpsc::Receiver<()>,
}

pub fn available_displays() -> Vec<DisplayInfo> {
    match backend() {
        BackendKind::WaylandWlroots => wlroots::probe().map(|p| p.outputs).unwrap_or_default(),
        BackendKind::WaylandPortal => portal::list_displays(),
        BackendKind::X11 => Vec::new(),
    }
}

pub fn current_display_id() -> u32 {
    if let Some(geom) = *SHARED_DISPLAY_GEOM.lock() {
        return geom.output_id;
    }
    SETTINGS.lock().selected_display_id.unwrap_or(0)
}

pub fn display_info() -> Option<serde_json::Value> {
    let list = available_displays();
    if list.is_empty() {
        return None;
    }
    let selected = current_display_id();
    let available: Vec<_> = list
        .iter()
        .map(|d| serde_json::json!({ "id": d.id, "name": d.name }))
        .collect();
    Some(serde_json::json!({ "selected": selected, "available": available }))
}

pub fn select_display(id: u32) -> Result<(), String> {
    let list = available_displays();
    if !list.iter().any(|d| d.id == id) {
        return Err("display is no longer connected".into());
    }
    SETTINGS.lock().selected_display_id = Some(id);
    Ok(())
}

pub fn request_display(hub: &crate::hub::Hub, id: u32, client: u64) -> Result<bool, String> {
    let list = available_displays();
    if !list.iter().any(|d| d.id == id) {
        return Err("display is no longer connected".into());
    }
    if id == current_display_id() {
        return Ok(false);
    }
    let mut pending = hub.display_req.lock();
    let request = hub
        .pause_display_input(id, client)
        .ok_or("display switch already in progress")?;
    *pending = Some(request);
    hub.wake();
    Ok(true)
}

// ============================================================================
// Unified Linux `capture` module
// ============================================================================

pub mod capture {
    use super::{portal, wlroots, BackendKind, SETTINGS};
    use crate::convert::I420;
    use std::os::fd::BorrowedFd;
    use std::sync::atomic::AtomicU64;
    use std::time::Instant;

    pub static DAMAGE_EVENTS: AtomicU64 = AtomicU64::new(0);

    #[derive(Clone, Copy, Debug)]
    pub struct Band {
        pub y0: u32,
        pub y1: u32,
    }

    enum Inner {
        Wlroots(wlroots::WlrootsCapturer),
        Portal(portal::PortalCapturer),
        X11(crate::x11_capture::Capturer),
    }

    pub struct Capturer {
        inner: Inner,
        pub width: u32,
        pub height: u32,
        pub damaged: bool,
        pub damaged_at: Option<Instant>,
        #[allow(dead_code)]
        pub mb_cols: usize,
        pub changes: Vec<(u32, u32, u32, u32)>,
    }

    impl Capturer {
        pub fn new(display: Option<&str>) -> Result<Self, String> {
            let s = SETTINGS.lock();
            let kind = s.backend;
            let selected_id = s.selected_display_id;
            let display_arg = s.display_arg.clone();
            let max_pixels = s.max_pixels;
            let fps = s.fps;
            let show_cursor = s.show_cursor;
            drop(s);

            match kind {
                BackendKind::WaylandWlroots => {
                    let c = wlroots::WlrootsCapturer::new(
                        selected_id,
                        display_arg,
                        max_pixels,
                        fps,
                        show_cursor,
                    )?;
                    let mut cap = Self {
                        width: c.width,
                        height: c.height,
                        damaged: c.damaged,
                        damaged_at: c.damaged_at,
                        mb_cols: c.mb_cols,
                        changes: Vec::new(),
                        inner: Inner::Wlroots(c),
                    };
                    cap.sync_fields();
                    Ok(cap)
                }
                BackendKind::WaylandPortal => {
                    let c = portal::PortalCapturer::new(selected_id, max_pixels)?;
                    let mut cap = Self {
                        width: c.width,
                        height: c.height,
                        damaged: c.damaged,
                        damaged_at: c.damaged_at,
                        mb_cols: c.mb_cols,
                        changes: Vec::new(),
                        inner: Inner::Portal(c),
                    };
                    cap.sync_fields();
                    Ok(cap)
                }
                BackendKind::X11 => {
                    let c = crate::x11_capture::Capturer::new(display)?;
                    let mut cap = Self {
                        width: c.width,
                        height: c.height,
                        damaged: c.damaged,
                        damaged_at: c.damaged_at,
                        mb_cols: c.mb_cols,
                        changes: Vec::new(),
                        inner: Inner::X11(c),
                    };
                    cap.sync_fields();
                    Ok(cap)
                }
            }
        }

        fn sync_fields(&mut self) {
            match &mut self.inner {
                Inner::Wlroots(c) => {
                    self.damaged = c.damaged;
                    self.damaged_at = c.damaged_at;
                    self.changes.append(&mut c.changes);
                }
                Inner::Portal(c) => {
                    self.damaged = c.damaged;
                    self.damaged_at = c.damaged_at;
                    self.changes.append(&mut c.changes);
                }
                Inner::X11(c) => {
                    self.damaged = c.damaged;
                    self.damaged_at = c.damaged_at;
                    self.changes.append(&mut c.changes);
                }
            }
        }

        pub fn fd(&self) -> BorrowedFd<'_> {
            match &self.inner {
                Inner::Wlroots(c) => c.fd(),
                Inner::Portal(c) => c.fd(),
                Inner::X11(c) => c.fd(),
            }
        }

        pub fn pump(&mut self) -> Result<(), String> {
            let res = match &mut self.inner {
                Inner::Wlroots(c) => c.pump(),
                Inner::Portal(c) => c.pump(),
                Inner::X11(c) => c.pump(),
            };
            self.sync_fields();
            let total = wlroots::DAMAGE_EVENTS.load(std::sync::atomic::Ordering::Relaxed)
                + portal::DAMAGE_EVENTS.load(std::sync::atomic::Ordering::Relaxed)
                + crate::x11_capture::DAMAGE_EVENTS.load(std::sync::atomic::Ordering::Relaxed);
            DAMAGE_EVENTS.store(total, std::sync::atomic::Ordering::Relaxed);
            res
        }

        pub fn take_damage(&mut self) -> Result<Option<Band>, String> {
            let res = match &mut self.inner {
                Inner::Wlroots(c) => c.take_damage(),
                Inner::Portal(c) => c.take_damage(),
                Inner::X11(c) => c
                    .take_damage()
                    .map(|b| b.map(|b| Band { y0: b.y0, y1: b.y1 })),
            };
            self.sync_fields();
            res
        }

        pub fn take_mb_map(&mut self) -> Vec<u8> {
            match &mut self.inner {
                Inner::Wlroots(c) => c.take_mb_map(),
                Inner::Portal(c) => c.take_mb_map(),
                Inner::X11(c) => c.take_mb_map(),
            }
        }

        pub fn full(&self) -> Band {
            Band {
                y0: 0,
                y1: self.height,
            }
        }

        pub fn grab(&mut self, band: Band) -> Result<(), String> {
            match &mut self.inner {
                Inner::Wlroots(c) => c.grab(band),
                Inner::Portal(c) => c.grab(band),
                Inner::X11(c) => c.grab(crate::x11_capture::Band {
                    y0: band.y0,
                    y1: band.y1,
                }),
            }
        }

        pub fn convert(&self, dst: &mut I420, y0: usize, y1: usize, threads: usize) {
            match &self.inner {
                Inner::Wlroots(c) => c.convert(dst, y0, y1, threads),
                Inner::Portal(c) => c.convert(dst, y0, y1, threads),
                Inner::X11(c) => c.convert(dst, y0, y1, threads),
            }
        }

        pub fn snapshot(&mut self) -> Result<Vec<u8>, String> {
            let res = match &mut self.inner {
                Inner::Wlroots(c) => c.snapshot(),
                Inner::Portal(c) => c.snapshot(),
                Inner::X11(c) => c.snapshot(),
            };
            self.sync_fields();
            res
        }

        pub fn bgrx(&self) -> Option<(&[u8], usize)> {
            match &self.inner {
                Inner::Wlroots(c) => c.bgrx(),
                Inner::Portal(c) => c.bgrx(),
                Inner::X11(c) => c.bgrx(),
            }
        }

        pub fn needs_rebuild(&self) -> bool {
            match &self.inner {
                Inner::Wlroots(c) => c.needs_rebuild(),
                Inner::Portal(c) => c.needs_rebuild(),
                Inner::X11(c) => c.needs_rebuild(),
            }
        }

        pub fn geometry_changed(&self) -> bool {
            match &self.inner {
                Inner::Wlroots(c) => c.geometry_changed(),
                Inner::Portal(c) => c.geometry_changed(),
                Inner::X11(c) => c.geometry_changed(),
            }
        }
    }
}

// ============================================================================
// Unified Linux `desktop` (clipboard + cursor) module
// ============================================================================

pub mod desktop {
    use super::{backend, clipboard, portal, BackendKind};
    use crate::hub::Hub;
    use nix::unistd::write;
    use std::os::fd::OwnedFd;
    use std::sync::{mpsc, Arc};

    pub use crate::x11_desktop::{ClipContent, ClipboardMode};

    #[derive(Clone)]
    pub enum ClipboardHandle {
        X11(crate::x11_desktop::ClipboardHandle),
        Wayland {
            tx: mpsc::Sender<(ClipContent, mpsc::SyncSender<()>)>,
            wake_w: Arc<OwnedFd>,
        },
        /// Ghostex: GNOME.
        Portal(super::portal_clipboard::PortalClipboard),
        Noop,
    }

    impl ClipboardHandle {
        pub(crate) fn new(
            tx: mpsc::Sender<(ClipContent, mpsc::SyncSender<()>)>,
            wake_w: Arc<OwnedFd>,
        ) -> Self {
            ClipboardHandle::Wayland { tx, wake_w }
        }

        pub fn set_blocking(&self, content: ClipContent) {
            match self {
                ClipboardHandle::X11(h) => h.set_blocking(content),
                ClipboardHandle::Wayland { tx, wake_w } => {
                    let (done_tx, done_rx) = mpsc::sync_channel(1);
                    if tx.send((content, done_tx)).is_ok() {
                        let _ = write(&**wake_w, &[1u8]);
                        let _ = done_rx.recv_timeout(std::time::Duration::from_millis(300));
                    }
                }
                ClipboardHandle::Portal(clipboard) => clipboard.set(content),
                ClipboardHandle::Noop => {}
            }
        }
    }

    pub fn spawn(
        display: Option<String>,
        hub: Arc<Hub>,
        mode: ClipboardMode,
    ) -> Result<ClipboardHandle, String> {
        match backend() {
            // Ghostex: KDE shares its screen through the portal, but offers its clipboard directly.
            BackendKind::WaylandWlroots | BackendKind::WaylandPortal => {
                if let Some(clipboard) = clipboard::spawn(&hub, mode) {
                    return Ok(clipboard);
                }
                Ok(portal::spawn_clipboard(hub, mode).unwrap_or(ClipboardHandle::Noop))
            }
            BackendKind::X11 => {
                crate::x11_desktop::spawn(display, hub, mode).map(ClipboardHandle::X11)
            }
        }
    }
}

// ============================================================================
// Unified Linux `input` module
// ============================================================================

pub mod input {
    use super::{backend, portal, wlroots, BackendKind};
    use crate::linux::desktop::{ClipContent, ClipboardHandle};
    use std::sync::mpsc;

    pub enum InputEvent {
        Move { x: i32, y: i32 },
        Button { button: u8, down: bool },
        Scroll { dx: i32, dy: i32 },
        ScrollPx { dx: f64, dy: f64 },
        Key { keysym: u32, down: bool },
        Clipboard(ClipContent),
        ReleaseAll,
        DisplayBarrier(mpsc::Sender<()>),
        Shutdown,
    }

    pub fn spawn(
        display: Option<String>,
        clipboard: Option<ClipboardHandle>,
        px_per_notch: f64,
    ) -> Result<mpsc::Sender<InputEvent>, String> {
        match backend() {
            BackendKind::WaylandWlroots => wlroots::spawn_input(clipboard, px_per_notch),
            BackendKind::WaylandPortal => portal::spawn_input(clipboard, px_per_notch),
            BackendKind::X11 => {
                let x11_tx = crate::x11_input::spawn(display, clipboard, px_per_notch)?;
                let (tx, rx) = mpsc::channel::<InputEvent>();
                std::thread::Builder::new()
                    .name("x11-input-bridge".into())
                    .spawn(move || {
                        while let Ok(ev) = rx.recv() {
                            let mapped = match ev {
                                InputEvent::Move { x, y } => {
                                    crate::x11_input::InputEvent::Move { x, y }
                                }
                                InputEvent::Button { button, down } => {
                                    crate::x11_input::InputEvent::Button { button, down }
                                }
                                InputEvent::Scroll { dx, dy } => {
                                    crate::x11_input::InputEvent::Scroll { dx, dy }
                                }
                                InputEvent::ScrollPx { dx, dy } => {
                                    crate::x11_input::InputEvent::ScrollPx { dx, dy }
                                }
                                InputEvent::Key { keysym, down } => {
                                    crate::x11_input::InputEvent::Key { keysym, down }
                                }
                                InputEvent::Clipboard(c) => {
                                    crate::x11_input::InputEvent::Clipboard(c)
                                }
                                InputEvent::ReleaseAll => crate::x11_input::InputEvent::ReleaseAll,
                                InputEvent::DisplayBarrier(done) => {
                                    let _ = x11_tx.send(crate::x11_input::InputEvent::ReleaseAll);
                                    let _ = done.send(());
                                    continue;
                                }
                                InputEvent::Shutdown => {
                                    let _ = x11_tx.send(crate::x11_input::InputEvent::Shutdown);
                                    break;
                                }
                            };
                            if x11_tx.send(mapped).is_err() {
                                break;
                            }
                        }
                    })
                    .map_err(|e| format!("spawn x11-input-bridge: {e}"))?;
                Ok(tx)
            }
        }
    }
}

// ============================================================================
// Unified Linux `screen` (dynamic resolution) module
// ============================================================================

pub mod screen {
    use super::{backend, BackendKind};

    pub fn fit(w: u32, h: u32, max: (u32, u32)) -> (u32, u32) {
        crate::x11_screen::fit(w, h, max)
    }

    pub struct Screen(crate::x11_screen::Screen);

    impl Screen {
        pub fn open(display: Option<&str>) -> Result<Self, String> {
            match backend() {
                BackendKind::X11 => crate::x11_screen::Screen::open(display).map(Screen),
                BackendKind::WaylandWlroots | BackendKind::WaylandPortal => {
                    Err("dynamic resolution is not supported on Wayland".into())
                }
            }
        }

        pub fn max(&self) -> (u32, u32) {
            self.0.max()
        }

        pub fn resize(&mut self, w: u32, h: u32) -> Result<(), String> {
            self.0.resize(w, h)
        }
    }
}
