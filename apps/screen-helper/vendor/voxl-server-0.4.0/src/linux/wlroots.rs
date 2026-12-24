//! Direct Wayland backend for Hyprland, Sway, River, Wayfire, Labwc and other wlroots
//! compositors:
//! - Capture: `zwlr_screencopy_manager_v1` (v3, with `copy_with_damage` so idle screens use ~0% CPU)
//! - Input: `zwlr_virtual_pointer_manager_v1` + `zwp_virtual_keyboard_manager_v1`
//! - Outputs: `wl_output` + `zxdg_output_manager_v1` (multi-monitor enumeration & display switching)
//! - Clipboard: `zwlr_data_control_manager_v1` (two-way text & PNG clipboard without window focus)

use super::keysym::{keysym_to_evdev, MOD_SHIFT, US_XKB_KEYMAP};
use super::{compute_stream_size, DisplayInfo, SHARED_DISPLAY_GEOM};
use crate::convert::{convert_band, scale_bgrx_rows, I420};
use crate::hub::{wake_pipe, Hub, Out};
use crate::linux::desktop::{ClipContent, ClipboardHandle, ClipboardMode};
use crate::linux::input::InputEvent;
use bytes::Bytes;
use nix::unistd::{read, write};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1, zwlr_data_control_manager_v1, zwlr_data_control_offer_v1,
    zwlr_data_control_source_v1,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1, zwlr_virtual_pointer_v1,
};

pub static DAMAGE_EVENTS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct ProbeResult {
    pub has_screencopy: bool,
    pub has_virtual_pointer: bool,
    pub has_virtual_keyboard: bool,
    pub has_data_control: bool,
    pub outputs: Vec<DisplayInfo>,
}

struct ProbeState {
    has_screencopy: bool,
    has_virtual_pointer: bool,
    has_virtual_keyboard: bool,
    has_data_control: bool,
    xdg_output_mgr: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    outputs: Vec<(u32, wl_output::WlOutput)>,
    names: HashMap<u32, String>,
    sizes: HashMap<u32, (u32, u32)>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for ProbeState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "zwlr_screencopy_manager_v1" => state.has_screencopy = true,
                "zwlr_virtual_pointer_manager_v1" => state.has_virtual_pointer = true,
                "zwp_virtual_keyboard_manager_v1" => state.has_virtual_keyboard = true,
                "zwlr_data_control_manager_v1" => state.has_data_control = true,
                "zxdg_output_manager_v1" => {
                    state.xdg_output_mgr = Some(
                        reg.bind::<zxdg_output_manager_v1::ZxdgOutputManagerV1, _, _>(
                            name,
                            version.min(3),
                            qh,
                            (),
                        ),
                    );
                }
                "wl_output" => {
                    let out = reg.bind::<wl_output::WlOutput, _, _>(name, version.min(4), qh, name);
                    state.outputs.push((name, out));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for ProbeState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Name { name } => {
                state.names.entry(*id).or_insert(name);
            }
            wl_output::Event::Mode {
                flags,
                width,
                height,
                ..
            } => {
                if let WEnum::Value(f) = flags {
                    if f.contains(wl_output::Mode::Current) && width > 0 && height > 0 {
                        state.sizes.insert(*id, (width as u32, height as u32));
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_manager_v1::ZxdgOutputManagerV1, ()> for ProbeState {
    fn event(
        _: &mut Self,
        _: &zxdg_output_manager_v1::ZxdgOutputManagerV1,
        _: zxdg_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, u32> for ProbeState {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_output_v1::Event::Name { name } = event {
            state.names.insert(*id, name);
        }
    }
}

/// Probes the running Wayland compositor for wlroots screencopy/input globals and outputs.
pub fn probe() -> Result<ProbeResult, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("Wayland connect: {e}"))?;
    let mut eq: EventQueue<ProbeState> = conn.new_event_queue();
    let qh = eq.handle();
    let _reg = conn.display().get_registry(&qh, ());
    let mut state = ProbeState {
        has_screencopy: false,
        has_virtual_pointer: false,
        has_virtual_keyboard: false,
        has_data_control: false,
        xdg_output_mgr: None,
        outputs: Vec::new(),
        names: HashMap::new(),
        sizes: HashMap::new(),
    };
    eq.roundtrip(&mut state)
        .map_err(|e| format!("Wayland roundtrip: {e}"))?;
    let mut xdg_outs = Vec::new();
    if let Some(mgr) = &state.xdg_output_mgr {
        for (id, out) in &state.outputs {
            xdg_outs.push(mgr.get_xdg_output(out, &qh, *id));
        }
    }
    eq.roundtrip(&mut state)
        .map_err(|e| format!("Wayland output roundtrip: {e}"))?;
    drop(xdg_outs);
    let outputs = state
        .outputs
        .iter()
        .enumerate()
        .map(|(i, (id, _))| {
            let name = state
                .names
                .get(id)
                .cloned()
                .unwrap_or_else(|| format!("Display {}", i + 1));
            let (width, height) = state.sizes.get(id).copied().unwrap_or((0, 0));
            DisplayInfo {
                id: *id,
                name,
                width,
                height,
            }
        })
        .collect();
    Ok(ProbeResult {
        has_screencopy: state.has_screencopy,
        has_virtual_pointer: state.has_virtual_pointer,
        has_virtual_keyboard: state.has_virtual_keyboard,
        has_data_control: state.has_data_control,
        outputs,
    })
}

// ============================================================================
// Capture (`zwlr_screencopy_manager_v1`)
// ============================================================================

struct MemfdShm {
    _fd: OwnedFd,
    ptr: *mut u8,
    len: usize,
    _pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
    width: u32,
    height: u32,
    stride: u32,
    format: wl_shm::Format,
}

unsafe impl Send for MemfdShm {}

impl Drop for MemfdShm {
    fn drop(&mut self) {
        self.buffer.destroy();
        self._pool.destroy();
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}

fn create_memfd(name: &str, size: usize) -> Result<OwnedFd, String> {
    let cname = CString::new(name).unwrap_or_else(|_| CString::new("voxl").unwrap());
    let raw = unsafe { libc::memfd_create(cname.as_ptr(), libc::MFD_CLOEXEC) };
    if raw < 0 {
        return Err(format!(
            "memfd_create failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    if unsafe { libc::ftruncate(fd.as_raw_fd(), size as libc::off_t) } < 0 {
        return Err(format!(
            "ftruncate failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(fd)
}

impl MemfdShm {
    fn new(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<CapState>,
        width: u32,
        height: u32,
        stride: u32,
        format: wl_shm::Format,
    ) -> Result<Self, String> {
        let len = (stride as usize)
            .checked_mul(height as usize)
            .ok_or("buffer size overflow")?;
        let fd = create_memfd("voxl-wl-cap", len)?;
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(format!("mmap failed: {}", std::io::Error::last_os_error()));
        }
        let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            (),
        );
        Ok(Self {
            _fd: fd,
            ptr: ptr as *mut u8,
            len,
            _pool: pool,
            buffer,
            width,
            height,
            stride,
            format,
        })
    }

    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    fn fits(&self, width: u32, height: u32, stride: u32, format: wl_shm::Format) -> bool {
        (self.width, self.height, self.stride, self.format) == (width, height, stride, format)
    }

    /// Turns what the compositor wrote into BGRX rows from the top, where it isn't already.
    fn make_bgrx(&mut self, y_invert: bool) {
        let (width, height, stride) = (
            self.width as usize,
            self.height as usize,
            self.stride as usize,
        );
        let swap_rb = matches!(
            self.format,
            wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888
        );
        let pixels = self.as_mut_slice();
        if y_invert {
            for y in 0..height / 2 {
                let (top, bottom) = pixels.split_at_mut((height - 1 - y) * stride);
                top[y * stride..][..stride].swap_with_slice(&mut bottom[..stride]);
            }
        }
        if swap_rb {
            for row in pixels.chunks_exact_mut(stride) {
                for pixel in row[..width * 4].chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
            }
        }
    }
}

/// Ghostex: frames are handed over, not copied. The compositor writes the whole screen into the
/// buffer it is given each time (`copy_with_damage` only waits for a change), so three buffers
/// take turns: one it writes, `latest`, and one the video thread reads. Copying a 4K frame twice
/// took about 13 ms and was what held scrolling near 46 frames a second.
struct SharedCapture {
    /// The newest whole frame, until the video thread takes it.
    latest: Option<MemfdShm>,
    /// Buffers the video thread is done with.
    free: Vec<MemfdShm>,
    phys_w: u32,
    phys_h: u32,
    rects: Vec<(u32, u32, u32, u32)>,
    frames: u64,
    rebuild: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FramePhase {
    Idle,
    WaitingBuffer,
    Copying,
    Ready,
    Failed,
}

struct CapState {
    shm: Option<wl_shm::WlShm>,
    screencopy: Option<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1>,
    xdg_output_mgr: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    outputs: Vec<(u32, wl_output::WlOutput)>,
    output_names: HashMap<u32, String>,
    buf_format: Option<(wl_shm::Format, u32, u32, u32)>,
    /// Ghostex: every format this frame was offered in, for the error when none is readable.
    offered: Vec<String>,
    y_invert: bool,
    damage: Vec<(u32, u32, u32, u32)>,
    phase: FramePhase,
}

impl Dispatch<wl_registry::WlRegistry, ()> for CapState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_shm" => {
                    state.shm = Some(reg.bind::<wl_shm::WlShm, _, _>(name, version.min(1), qh, ()));
                }
                "zwlr_screencopy_manager_v1" => {
                    state.screencopy = Some(
                        reg.bind::<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, _, _>(
                            name,
                            version.min(3),
                            qh,
                            (),
                        ),
                    );
                }
                "zxdg_output_manager_v1" => {
                    state.xdg_output_mgr = Some(
                        reg.bind::<zxdg_output_manager_v1::ZxdgOutputManagerV1, _, _>(
                            name,
                            version.min(3),
                            qh,
                            (),
                        ),
                    );
                }
                "wl_output" => {
                    let out = reg.bind::<wl_output::WlOutput, _, _>(name, version.min(4), qh, name);
                    state.outputs.push((name, out));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_shm::WlShm, ()> for CapState {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for CapState {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for CapState {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, u32> for CapState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.output_names.entry(*id).or_insert(name);
        }
    }
}

impl Dispatch<zxdg_output_manager_v1::ZxdgOutputManagerV1, ()> for CapState {
    fn event(
        _: &mut Self,
        _: &zxdg_output_manager_v1::ZxdgOutputManagerV1,
        _: zxdg_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, u32> for CapState {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_output_v1::Event::Name { name } = event {
            state.output_names.insert(*id, name);
        }
    }
}

impl Dispatch<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, ()> for CapState {
    fn event(
        _: &mut Self,
        _: &zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
        _: zwlr_screencopy_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, ()> for CapState {
    fn event(
        state: &mut Self,
        _: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                state.offered.push(match format {
                    WEnum::Value(fmt) => format!("{fmt:?}"),
                    WEnum::Unknown(code) => format!("{code:#010x}"),
                });
                if let WEnum::Value(fmt) = format {
                    // Prefer Xrgb8888 / Argb8888 / Xbgr8888 / Abgr8888 (all 32-bit).
                    let supported = matches!(
                        fmt,
                        wl_shm::Format::Xrgb8888
                            | wl_shm::Format::Argb8888
                            | wl_shm::Format::Xbgr8888
                            | wl_shm::Format::Abgr8888
                    );
                    if supported
                        && (state.buf_format.is_none()
                            || matches!(fmt, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888))
                    {
                        state.buf_format = Some((fmt, width, height, stride));
                    }
                }
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                if state.phase == FramePhase::WaitingBuffer {
                    state.phase = FramePhase::Copying;
                }
            }
            zwlr_screencopy_frame_v1::Event::Flags { flags } => {
                if let WEnum::Value(f) = flags {
                    state.y_invert = f.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
                }
            }
            zwlr_screencopy_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => {
                if width > 0 && height > 0 {
                    state
                        .damage
                        .push((x, y, x.saturating_add(width), y.saturating_add(height)));
                }
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                state.phase = FramePhase::Ready;
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                state.phase = FramePhase::Failed;
            }
            _ => {}
        }
    }
}

pub struct WlrootsCapturer {
    pub width: u32,
    pub height: u32,
    phys_w: u32,
    phys_h: u32,
    shared: Arc<Mutex<SharedCapture>>,
    wake_r: OwnedFd,
    frame: MemfdShm,
    scaled: Option<Vec<u8>>,
    pub damaged: bool,
    pub damaged_at: Option<Instant>,
    acc: Option<(u32, u32)>,
    mb_dirty: Vec<u8>,
    pub mb_cols: usize,
    pub changes: Vec<(u32, u32, u32, u32)>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl WlrootsCapturer {
    pub fn new(
        selected_output_id: Option<u32>,
        selected_output_name: Option<String>,
        max_pixels: Option<u64>,
        fps: u32,
        show_cursor: bool,
    ) -> Result<Self, String> {
        let (wake_r, wake_w) = wake_pipe().map_err(|e| format!("wake pipe: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(u32, u32, u32), String>>(1);

        let shared = Arc::new(Mutex::new(SharedCapture {
            latest: None,
            free: Vec::new(),
            phys_w: 0,
            phys_h: 0,
            rects: Vec::new(),
            frames: 0,
            rebuild: false,
        }));
        let shared_t = shared.clone();
        let stop_t = stop.clone();

        let thread = std::thread::Builder::new()
            .name("wl-capture".into())
            .spawn(move || {
                capture_thread(
                    selected_output_id,
                    selected_output_name,
                    fps,
                    show_cursor,
                    shared_t,
                    wake_w,
                    stop_t,
                    init_tx,
                );
            })
            .map_err(|e| format!("spawn wl-capture: {e}"))?;

        let (output_id, phys_w, phys_h) = init_rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "Wayland capture did not deliver a first frame in time".to_string())??;

        let (width, height) = compute_stream_size(phys_w, phys_h, max_pixels);
        *SHARED_DISPLAY_GEOM.lock() = Some(super::ActiveGeometry {
            output_id,
            phys_w,
            phys_h,
            stream_w: width,
            stream_h: height,
        });

        let frame = shared
            .lock()
            .latest
            .take()
            .ok_or("Wayland capture delivered no first frame")?;
        let scaled = if (width, height) != (phys_w, phys_h) {
            Some(vec![0u8; (width as usize) * (height as usize) * 4])
        } else {
            None
        };
        let mb_cols = (width as usize).div_ceil(16);
        let mb_rows = (height as usize).div_ceil(16);

        let mut cap = WlrootsCapturer {
            width,
            height,
            phys_w,
            phys_h,
            shared,
            wake_r,
            frame,
            scaled,
            damaged: true,
            damaged_at: Some(Instant::now()),
            acc: Some((0, height)),
            mb_dirty: vec![1; mb_cols * mb_rows],
            mb_cols,
            changes: vec![(0, 0, width, height)],
            stop,
            thread: Some(thread),
        };
        cap.pump()?;
        Ok(cap)
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.wake_r.as_fd()
    }

    pub fn pump(&mut self) -> Result<(), String> {
        let mut drain = [0u8; 64];
        while matches!(read(&self.wake_r, &mut drain), Ok(n) if n > 0) {}

        let mut sh = self.shared.lock();
        if sh.rects.is_empty() {
            return Ok(());
        }
        let rects: Vec<(u32, u32, u32, u32)> = sh.rects.drain(..).collect();
        if let Some(latest) = sh.latest.take() {
            let read = std::mem::replace(&mut self.frame, latest);
            sh.free.push(read);
        }
        drop(sh);

        for (px0, py0, px1, py1) in rects {
            let (x0, y0, x1, y1) = if (self.width, self.height) == (self.phys_w, self.phys_h) {
                (
                    px0.min(self.width),
                    py0.min(self.height),
                    px1.min(self.width),
                    py1.min(self.height),
                )
            } else {
                (
                    ((px0 as u64 * self.width as u64) / self.phys_w.max(1) as u64) as u32,
                    ((py0 as u64 * self.height as u64) / self.phys_h.max(1) as u64) as u32,
                    ((px1 as u64 * self.width as u64).div_ceil(self.phys_w.max(1) as u64) as u32)
                        .min(self.width),
                    ((py1 as u64 * self.height as u64).div_ceil(self.phys_h.max(1) as u64) as u32)
                        .min(self.height),
                )
            };
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            DAMAGE_EVENTS.fetch_add(1, Ordering::Relaxed);
            let (mx0, mx1) = (x0 as usize / 16, (x1 as usize).div_ceil(16));
            for row in (y0 as usize / 16)..(y1 as usize).div_ceil(16) {
                let base = row * self.mb_cols;
                self.mb_dirty[base + mx0..base + mx1].fill(1);
            }
            self.changes.push((x0, y0, x1, y1));
            self.acc = Some(match self.acc {
                Some((a, b)) => (a.min(y0), b.max(y1)),
                None => (y0, y1),
            });
            self.damaged = true;
            self.damaged_at.get_or_insert_with(Instant::now);
        }
        Ok(())
    }

    pub fn take_damage(&mut self) -> Result<Option<crate::linux::capture::Band>, String> {
        self.damaged = false;
        self.damaged_at = None;
        let Some((y0, y1)) = self.acc.take() else {
            return Ok(None);
        };
        Ok(Some(crate::linux::capture::Band {
            y0: y0 & !1,
            y1: ((y1 + 1) & !1).min(self.height),
        }))
    }

    pub fn take_mb_map(&mut self) -> Vec<u8> {
        let n = self.mb_dirty.len();
        std::mem::replace(&mut self.mb_dirty, vec![0; n])
    }

    pub fn full(&self) -> crate::linux::capture::Band {
        crate::linux::capture::Band {
            y0: 0,
            y1: self.height,
        }
    }

    pub fn grab(&mut self, band: crate::linux::capture::Band) -> Result<(), String> {
        if let Some(scaled) = &mut self.scaled {
            scale_bgrx_rows(
                self.frame.as_slice(),
                self.frame.stride as usize,
                self.phys_w as usize,
                self.phys_h as usize,
                scaled,
                self.width as usize,
                self.height as usize,
                band.y0 as usize,
                band.y1 as usize,
            );
        }
        Ok(())
    }

    pub fn convert(&self, dst: &mut I420, y0: usize, y1: usize, threads: usize) {
        let (pixels, stride) = self.pixels();
        convert_band(pixels, stride, dst, y0, y1, threads);
    }

    pub fn snapshot(&mut self) -> Result<Vec<u8>, String> {
        self.pump()?;
        self.grab(self.full())?;
        let (pixels, stride) = self.pixels();
        let row = self.width as usize * 4;
        Ok(pixels
            .chunks(stride)
            .take(self.height as usize)
            .flat_map(|line| &line[..row])
            .copied()
            .collect())
    }

    pub fn bgrx(&self) -> Option<(&[u8], usize)> {
        Some(self.pixels())
    }

    pub fn needs_rebuild(&self) -> bool {
        self.shared.lock().rebuild
    }

    pub fn geometry_changed(&self) -> bool {
        self.shared.lock().rebuild
    }

    /// The streamed picture as BGRX and its bytes per row.
    fn pixels(&self) -> (&[u8], usize) {
        match &self.scaled {
            Some(scaled) => (scaled, self.width as usize * 4),
            None => (self.frame.as_slice(), self.frame.stride as usize),
        }
    }
}

impl Drop for WlrootsCapturer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn capture_thread(
    selected_output_id: Option<u32>,
    selected_output_name: Option<String>,
    fps: u32,
    show_cursor: bool,
    shared: Arc<Mutex<SharedCapture>>,
    wake_w: OwnedFd,
    stop: Arc<AtomicBool>,
    init_tx: mpsc::SyncSender<Result<(u32, u32, u32), String>>,
) {
    let setup = || -> Result<
        (
            Connection,
            EventQueue<CapState>,
            CapState,
            u32,
            wl_output::WlOutput,
        ),
        String,
    > {
        let conn = Connection::connect_to_env().map_err(|e| format!("Wayland connect: {e}"))?;
        let mut eq: EventQueue<CapState> = conn.new_event_queue();
        let qh = eq.handle();
        let _reg = conn.display().get_registry(&qh, ());
        let mut state = CapState {
            shm: None,
            screencopy: None,
            xdg_output_mgr: None,
            outputs: Vec::new(),
            output_names: HashMap::new(),
            buf_format: None,
            offered: Vec::new(),
            y_invert: false,
            damage: Vec::new(),
            phase: FramePhase::Idle,
        };
        eq.roundtrip(&mut state)
            .map_err(|e| format!("Wayland roundtrip: {e}"))?;
        let mut xdg_outs = Vec::new();
        if let Some(mgr) = &state.xdg_output_mgr {
            for (id, out) in &state.outputs {
                xdg_outs.push(mgr.get_xdg_output(out, &qh, *id));
            }
        }
        eq.roundtrip(&mut state)
            .map_err(|e| format!("Wayland output roundtrip: {e}"))?;
        drop(xdg_outs);

        if state.shm.is_none() {
            return Err("Wayland compositor missing wl_shm".into());
        }
        if state.screencopy.is_none() {
            return Err("Wayland compositor missing zwlr_screencopy_manager_v1".into());
        }
        if state.outputs.is_empty() {
            return Err("Wayland compositor reported no outputs".into());
        }

        // Pick output by numeric ID, name, index, or default to first.
        let picked = selected_output_id
            .and_then(|want| state.outputs.iter().find(|(id, _)| *id == want).cloned())
            .or_else(|| {
                let want = selected_output_name.as_deref()?;
                state
                    .outputs
                    .iter()
                    .find(|(id, _)| state.output_names.get(id).map(String::as_str) == Some(want))
                    .cloned()
                    .or_else(|| {
                        want.parse::<usize>()
                            .ok()
                            .and_then(|idx| state.outputs.get(idx).cloned())
                    })
            })
            .unwrap_or_else(|| state.outputs[0].clone());

        Ok((conn, eq, state, picked.0, picked.1))
    };

    let (conn, mut eq, mut state, output_id, output) = match setup() {
        Ok(v) => v,
        Err(e) => {
            let _ = init_tx.send(Err(e));
            return;
        }
    };

    let qh = eq.handle();
    let shm = state.shm.clone().unwrap();
    let screencopy = state.screencopy.clone().unwrap();
    let overlay_cursor = i32::from(show_cursor);
    let min_interval = Duration::from_secs_f64(1.0 / fps.clamp(1, 240) as f64);

    let mut mem_buf: Option<MemfdShm> = None;
    let mut sent_init = false;
    let mut first_frame = true;

    while !stop.load(Ordering::Relaxed) {
        let frame_start = Instant::now();
        state.buf_format = None;
        state.offered.clear();
        state.y_invert = false;
        state.damage.clear();
        state.phase = FramePhase::WaitingBuffer;

        let frame = screencopy.capture_output(overlay_cursor, &output, &qh, ());
        if let Err(e) = conn.flush() {
            log::error!("wl-capture flush failed: {e}");
            break;
        }

        // Wait for Buffer + BufferDone (v3) or Buffer (v1/v2).
        while state.phase == FramePhase::WaitingBuffer && !stop.load(Ordering::Relaxed) {
            if let Err(e) = eq.blocking_dispatch(&mut state) {
                log::error!("wl-capture dispatch failed: {e}");
                state.phase = FramePhase::Failed;
                break;
            }
            // Compositors on screencopy v1/v2 emit Buffer without BufferDone.
            if screencopy.version() < 3 && state.buf_format.is_some() {
                state.phase = FramePhase::Copying;
            }
        }
        if stop.load(Ordering::Relaxed) {
            frame.destroy();
            break;
        }
        if state.phase == FramePhase::Failed {
            frame.destroy();
            shared.lock().rebuild = true;
            let _ = write(&wake_w, &[1u8]);
            if !sent_init {
                let _ = init_tx.send(Err("Wayland screencopy failed before first frame".into()));
            }
            break;
        }

        let Some((fmt, w, h, stride)) = state.buf_format else {
            frame.destroy();
            if !sent_init {
                // SEE-ALSO: `picture_format` in server/src/remote_screen/diagnose.rs reads this line.
                let _ = init_tx.send(Err(format!(
                    "Wayland screencopy offered no supported SHM format (offered: {})",
                    state.offered.join(", ")
                )));
            }
            break;
        };

        // Detect resolution change -> trigger pipeline rebuild.
        if sent_init {
            let sh = shared.lock();
            if (sh.phys_w, sh.phys_h) != (w, h) {
                drop(sh);
                frame.destroy();
                shared.lock().rebuild = true;
                let _ = write(&wake_w, &[1u8]);
                break;
            }
        }

        if mem_buf.is_none() {
            let mut sh = shared.lock();
            mem_buf = sh.free.pop();
        }
        if !mem_buf.as_ref().is_some_and(|b| b.fits(w, h, stride, fmt)) {
            match MemfdShm::new(&shm, &qh, w, h, stride, fmt) {
                Ok(b) => mem_buf = Some(b),
                Err(e) => {
                    frame.destroy();
                    if !sent_init {
                        let _ = init_tx.send(Err(e));
                    }
                    break;
                }
            }
        }

        let buf_ref = mem_buf.as_ref().unwrap();
        if !first_frame && screencopy.version() >= 2 {
            frame.copy_with_damage(&buf_ref.buffer);
        } else {
            frame.copy(&buf_ref.buffer);
        }
        if let Err(e) = conn.flush() {
            log::error!("wl-capture copy flush failed: {e}");
            frame.destroy();
            break;
        }

        // Poll the Wayland fd with a 100 ms timeout so `stop` exits promptly even while
        // `copy_with_damage` sleeps on an idle desktop.
        let wl_fd = conn.as_fd().as_raw_fd();
        while state.phase == FramePhase::Copying && !stop.load(Ordering::Relaxed) {
            if let Err(e) = eq.dispatch_pending(&mut state) {
                log::error!("wl-capture dispatch_pending: {e}");
                state.phase = FramePhase::Failed;
                break;
            }
            if state.phase != FramePhase::Copying {
                break;
            }
            if let Some(guard) = eq.prepare_read() {
                let mut pfd = libc::pollfd {
                    fd: wl_fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ret = unsafe { libc::poll(&mut pfd, 1, 100) };
                if ret > 0 {
                    if let Err(e) = guard.read() {
                        log::error!("wl-capture read: {e}");
                        state.phase = FramePhase::Failed;
                        break;
                    }
                } else {
                    drop(guard);
                }
            }
        }
        frame.destroy();

        if stop.load(Ordering::Relaxed) {
            break;
        }
        if state.phase == FramePhase::Failed {
            shared.lock().rebuild = true;
            let _ = write(&wake_w, &[1u8]);
            if !sent_init {
                let _ = init_tx.send(Err("Wayland screencopy frame failed".into()));
            }
            break;
        }
        if state.phase != FramePhase::Ready {
            continue;
        }

        let rects = if first_frame || state.damage.is_empty() {
            vec![(0, 0, w, h)]
        } else {
            std::mem::take(&mut state.damage)
        };
        {
            let mut done = mem_buf
                .take()
                .expect("the buffer this frame was copied into");
            done.make_bgrx(state.y_invert);
            let mut sh = shared.lock();
            sh.phys_w = w;
            sh.phys_h = h;
            // Not taken yet: the next frame goes into it. Its changed areas stay in `rects`.
            mem_buf = sh.latest.replace(done);
            sh.rects.extend_from_slice(&rects);
            sh.frames += 1;
        }
        let _ = write(&wake_w, &[1u8]);

        if !sent_init {
            sent_init = true;
            let _ = init_tx.send(Ok((output_id, w, h)));
        }
        first_frame = false;

        // Ghostex: hold for most of a frame, not all of it. The next copy waits for the
        // compositor's next change anyway, so holding a whole frame often missed one and waited
        // for the change after it. The video thread keeps to the frame rate.
        let hold = min_interval.mul_f64(0.75);
        let elapsed = frame_start.elapsed();
        if elapsed < hold {
            std::thread::sleep(hold - elapsed);
        }
    }
}

// ============================================================================
// Input (`zwlr_virtual_pointer_manager_v1` + `zwp_virtual_keyboard_manager_v1`)
// ============================================================================

struct InputState {
    seat: Option<wl_seat::WlSeat>,
    vptr_mgr: Option<zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1>,
    vkbd_mgr: Option<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>,
    outputs: HashMap<u32, wl_output::WlOutput>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for InputState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat =
                        Some(reg.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), qh, ()));
                }
                "zwlr_virtual_pointer_manager_v1" => {
                    state.vptr_mgr = Some(
                        reg.bind::<zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, _, _>(
                            name,
                            version.min(2),
                            qh,
                            (),
                        ),
                    );
                }
                "zwp_virtual_keyboard_manager_v1" => {
                    state.vkbd_mgr = Some(
                        reg.bind::<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, _, _>(
                            name,
                            version.min(1),
                            qh,
                            (),
                        ),
                    );
                }
                "wl_output" => {
                    let out = reg.bind::<wl_output::WlOutput, _, _>(name, version.min(4), qh, name);
                    state.outputs.insert(name, out);
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for InputState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, u32> for InputState {
    fn event(
        _: &mut Self,
        _: &wl_output::WlOutput,
        _: wl_output::Event,
        _: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, ()> for InputState {
    fn event(
        _: &mut Self,
        _: &zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
        _: zwlr_virtual_pointer_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1, ()> for InputState {
    fn event(
        _: &mut Self,
        _: &zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
        _: zwlr_virtual_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, ()> for InputState {
    fn event(
        _: &mut Self,
        _: &zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        _: zwp_virtual_keyboard_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1, ()> for InputState {
    fn event(
        _: &mut Self,
        _: &zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
        _: zwp_virtual_keyboard_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

pub fn spawn_input(
    clipboard: Option<ClipboardHandle>,
    px_per_notch: f64,
) -> Result<mpsc::Sender<InputEvent>, String> {
    let (tx, rx) = mpsc::channel::<InputEvent>();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);

    std::thread::Builder::new()
        .name("wl-input".into())
        .spawn(move || {
            let conn = match Connection::connect_to_env() {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("Wayland input connect: {e}")));
                    return;
                }
            };
            let mut eq: EventQueue<InputState> = conn.new_event_queue();
            let qh = eq.handle();
            let _reg = conn.display().get_registry(&qh, ());
            let mut state = InputState {
                seat: None,
                vptr_mgr: None,
                vkbd_mgr: None,
                outputs: HashMap::new(),
            };
            if let Err(e) = eq.roundtrip(&mut state) {
                let _ = ready_tx.send(Err(format!("Wayland input roundtrip: {e}")));
                return;
            }
            let seat = state.seat.clone();
            let create_pointer = |state: &InputState,
                                  qh: &QueueHandle<InputState>,
                                  output_id: Option<u32>|
             -> Option<zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1> {
                let mgr = state.vptr_mgr.as_ref()?;
                let out = output_id.and_then(|id| state.outputs.get(&id));
                if mgr.version() >= 2 && out.is_some() {
                    Some(mgr.create_virtual_pointer_with_output(state.seat.as_ref(), out, qh, ()))
                } else {
                    Some(mgr.create_virtual_pointer(state.seat.as_ref(), qh, ()))
                }
            };

            let active_output = SHARED_DISPLAY_GEOM.lock().map(|g| g.output_id);
            let mut vptr = create_pointer(&state, &qh, active_output);
            let mut bound_output = active_output;

            let vkbd = state
                .vkbd_mgr
                .as_ref()
                .zip(seat.as_ref())
                .and_then(|(mgr, seat)| {
                    let kb = mgr.create_virtual_keyboard(seat, &qh, ());
                    let keymap_bytes = US_XKB_KEYMAP.as_bytes();
                    let size = keymap_bytes.len() + 1;
                    let fd = create_memfd("voxl-xkb", size).ok()?;
                    let mut buf = Vec::with_capacity(size);
                    buf.extend_from_slice(keymap_bytes);
                    buf.push(0);
                    let _ = nix::unistd::write(&fd, &buf);
                    unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_SET) };
                    // WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 = 1
                    kb.keymap(1, fd.as_fd(), size as u32);
                    Some(kb)
                });
            let _ = conn.flush();

            if vptr.is_none() && vkbd.is_none() {
                let _ = ready_tx.send(Err(
                    "Wayland compositor lacks zwlr_virtual_pointer_manager_v1 and zwp_virtual_keyboard_manager_v1"
                        .into(),
                ));
                return;
            }
            let _ = ready_tx.send(Ok(()));

            let epoch = Instant::now();
            let now_ms = || epoch.elapsed().as_millis() as u32;
            let mut held_buttons: HashSet<u32> = HashSet::new();
            let mut held_keys: HashSet<u32> = HashSet::new();
            let mut mods_depressed: u32 = 0;

            while let Ok(ev) = rx.recv() {
                // Rebind virtual pointer if active output changed (display switch).
                let current_geom = *SHARED_DISPLAY_GEOM.lock();
                if let Some(geom) = current_geom {
                    if bound_output != Some(geom.output_id) {
                        if let Some(old) = vptr.take() {
                            old.destroy();
                        }
                        vptr = create_pointer(&state, &qh, Some(geom.output_id));
                        bound_output = Some(geom.output_id);
                    }
                }

                match ev {
                    InputEvent::Move { x, y } => {
                        if let Some(vp) = &vptr {
                            let (ew, eh) = current_geom
                                .map(|g| (g.stream_w.max(1), g.stream_h.max(1)))
                                .unwrap_or((1920, 1080));
                            let cx = (x.max(0) as u32).min(ew);
                            let cy = (y.max(0) as u32).min(eh);
                            vp.motion_absolute(now_ms(), cx, cy, ew, eh);
                            vp.frame();
                        }
                    }
                    InputEvent::Button { button, down } => {
                        if let Some(vp) = &vptr {
                            if let Some(code) = x11_button_to_evdev(button) {
                                if down {
                                    held_buttons.insert(code);
                                } else {
                                    held_buttons.remove(&code);
                                }
                                let st = if down {
                                    wl_pointer::ButtonState::Pressed
                                } else {
                                    wl_pointer::ButtonState::Released
                                };
                                vp.button(now_ms(), code, st);
                                vp.frame();
                            }
                        }
                    }
                    InputEvent::Scroll { dx, dy } => {
                        if let Some(vp) = &vptr {
                            let t = now_ms();
                            vp.axis_source(wl_pointer::AxisSource::Wheel);
                            if dy != 0 {
                                vp.axis(t, wl_pointer::Axis::VerticalScroll, dy as f64 * 15.0);
                            }
                            if dx != 0 {
                                vp.axis(t, wl_pointer::Axis::HorizontalScroll, dx as f64 * 15.0);
                            }
                            vp.frame();
                        }
                    }
                    InputEvent::ScrollPx { dx, dy } => {
                        if let Some(vp) = &vptr {
                            let t = now_ms();
                            let scale = (15.0 / px_per_notch.max(1.0)) * 8.0;
                            vp.axis_source(wl_pointer::AxisSource::Continuous);
                            if dy.abs() > 0.01 {
                                vp.axis(t, wl_pointer::Axis::VerticalScroll, dy * scale);
                            }
                            if dx.abs() > 0.01 {
                                vp.axis(t, wl_pointer::Axis::HorizontalScroll, dx * scale);
                            }
                            vp.frame();
                        }
                    }
                    InputEvent::Key { keysym, down } => {
                        if let (Some(kb), Some(map)) = (&vkbd, keysym_to_evdev(keysym)) {
                            let t = now_ms();
                            if map.modifier_bit != 0 {
                                if down {
                                    mods_depressed |= map.modifier_bit;
                                    held_keys.insert(map.evdev);
                                } else {
                                    mods_depressed &= !map.modifier_bit;
                                    held_keys.remove(&map.evdev);
                                }
                                kb.key(t, map.evdev, u32::from(down));
                                kb.modifiers(mods_depressed, 0, 0, 0);
                            } else {
                                let shift_held = (mods_depressed & MOD_SHIFT) != 0;
                                let temp_mods = match (down, map.shift) {
                                    (true, Some(true)) if !shift_held => Some(mods_depressed | MOD_SHIFT),
                                    (true, Some(false)) if shift_held => Some(mods_depressed & !MOD_SHIFT),
                                    _ => None,
                                };
                                if let Some(m) = temp_mods {
                                    kb.modifiers(m, 0, 0, 0);
                                }
                                if down {
                                    held_keys.insert(map.evdev);
                                } else {
                                    held_keys.remove(&map.evdev);
                                }
                                kb.key(t, map.evdev, u32::from(down));
                                if temp_mods.is_some() {
                                    kb.modifiers(mods_depressed, 0, 0, 0);
                                }
                            }
                        }
                    }
                    InputEvent::Clipboard(content) => {
                        if let Some(clip) = &clipboard {
                            clip.set_blocking(content);
                        }
                    }
                    InputEvent::ReleaseAll => {
                        let t = now_ms();
                        if let Some(vp) = &vptr {
                            for code in held_buttons.drain() {
                                vp.button(t, code, wl_pointer::ButtonState::Released);
                            }
                            vp.frame();
                        }
                        if let Some(kb) = &vkbd {
                            for code in held_keys.drain() {
                                kb.key(t, code, 0);
                            }
                            mods_depressed = 0;
                            kb.modifiers(0, 0, 0, 0);
                        }
                    }
                    InputEvent::DisplayBarrier(done) => {
                        let _ = done.send(());
                    }
                    InputEvent::Shutdown => {
                        let t = now_ms();
                        if let Some(vp) = &vptr {
                            for code in held_buttons.drain() {
                                vp.button(t, code, wl_pointer::ButtonState::Released);
                            }
                            vp.frame();
                        }
                        if let Some(kb) = &vkbd {
                            for code in held_keys.drain() {
                                kb.key(t, code, 0);
                            }
                            kb.modifiers(0, 0, 0, 0);
                        }
                        let _ = conn.flush();
                        break;
                    }
                }
                let _ = conn.flush();
            }
        })
        .map_err(|e| format!("spawn wl-input: {e}"))?;

    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "Wayland input init timed out".to_string())??;
    Ok(tx)
}

fn x11_button_to_evdev(button: u8) -> Option<u32> {
    match button {
        1 => Some(0x110), // BTN_LEFT
        2 => Some(0x112), // BTN_MIDDLE
        3 => Some(0x111), // BTN_RIGHT
        8 => Some(0x113), // BTN_SIDE
        9 => Some(0x114), // BTN_EXTRA
        _ => None,
    }
}

// ============================================================================
// Clipboard (`zwlr_data_control_manager_v1`)
// ============================================================================

struct ClipState {
    seat: Option<wl_seat::WlSeat>,
    mgr: Option<zwlr_data_control_manager_v1::ZwlrDataControlManagerV1>,
    device: Option<zwlr_data_control_device_v1::ZwlrDataControlDeviceV1>,
    hub: Arc<Hub>,
    mode: ClipboardMode,
    pending_mimes: HashMap<u32, Vec<String>>,
    own_data: Option<Arc<ClipContent>>,
    own_source_active: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for ClipState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat =
                        Some(reg.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), qh, ()));
                }
                "zwlr_data_control_manager_v1" => {
                    state.mgr = Some(
                        reg.bind::<zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, _, _>(
                            name,
                            version.min(2),
                            qh,
                            (),
                        ),
                    );
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for ClipState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, ()> for ClipState {
    fn event(
        _: &mut Self,
        _: &zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
        _: zwlr_data_control_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_data_control_offer_v1::ZwlrDataControlOfferV1, ()> for ClipState {
    fn event(
        state: &mut Self,
        offer: &zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
        event: zwlr_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event {
            let id = wayland_client::Proxy::id(offer).protocol_id();
            state.pending_mimes.entry(id).or_default().push(mime_type);
        }
    }
}

impl Dispatch<zwlr_data_control_source_v1::ZwlrDataControlSourceV1, ()> for ClipState {
    fn event(
        state: &mut Self,
        source: &zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                if let Some(data) = state.own_data.clone() {
                    std::thread::spawn(move || {
                        let bytes: &[u8] = match data.as_ref() {
                            ClipContent::Text(s) => s.as_bytes(),
                            ClipContent::Image(png) => {
                                if mime_type == "image/png" {
                                    png.as_slice()
                                } else {
                                    &[]
                                }
                            }
                        };
                        let mut written = 0;
                        while written < bytes.len() {
                            match nix::unistd::write(&fd, &bytes[written..]) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => written += n,
                            }
                        }
                    });
                }
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                state.own_source_active = false;
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, ()> for ClipState {
    fn event(
        state: &mut Self,
        _: &zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_device_v1::Event::Selection { id: Some(offer) } => {
                let oid = wayland_client::Proxy::id(&offer).protocol_id();
                let mimes = state.pending_mimes.remove(&oid).unwrap_or_default();
                if !state.mode.to_client || state.own_source_active {
                    offer.destroy();
                    return;
                }
                let want = if mimes.iter().any(|m| m == "text/plain;charset=utf-8") {
                    Some(("text/plain;charset=utf-8", false))
                } else if mimes.iter().any(|m| m == "text/plain") {
                    Some(("text/plain", false))
                } else if mimes.iter().any(|m| m == "image/png") {
                    Some(("image/png", true))
                } else {
                    None
                };
                if let Some((mime, is_png)) = want {
                    if let Ok((r, w)) = nix::unistd::pipe() {
                        offer.receive(mime.to_string(), w.as_fd());
                        let _ = conn.flush();
                        drop(w);
                        let hub = state.hub.clone();
                        std::thread::spawn(move || {
                            let mut buf = Vec::new();
                            let mut chunk = [0u8; 8192];
                            while buf.len() < (15 << 20) {
                                match nix::unistd::read(&r, &mut chunk) {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                                }
                            }
                            if buf.is_empty() {
                                return;
                            }
                            if is_png {
                                let mut out = Vec::with_capacity(1 + buf.len());
                                out.push(0x04);
                                out.extend_from_slice(&buf);
                                let b = Bytes::from(out);
                                hub.broadcast(|| Out::Bin(b.clone()));
                            } else if let Ok(text) = String::from_utf8(buf) {
                                *hub.last_clipboard.lock() = Some(text.clone());
                                let msg = serde_json::json!({ "t": "clip", "d": text }).to_string();
                                hub.broadcast(|| Out::Text(msg.clone()));
                            }
                        });
                    }
                }
                offer.destroy();
            }
            zwlr_data_control_device_v1::Event::Selection { id: None } => {}
            _ => {}
        }
    }

    wayland_client::event_created_child!(ClipState, zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (zwlr_data_control_offer_v1::ZwlrDataControlOfferV1, ()),
    ]);
}

pub fn spawn_desktop(hub: Arc<Hub>, mode: ClipboardMode) -> Result<ClipboardHandle, String> {
    let (tx, rx) = mpsc::channel::<(ClipContent, mpsc::SyncSender<()>)>();
    let (wake_r, wake_w) = wake_pipe().map_err(|e| format!("clip wake pipe: {e}"))?;
    let wake_w = Arc::new(wake_w);

    std::thread::Builder::new()
        .name("wl-clip".into())
        .spawn(move || {
            let Ok(conn) = Connection::connect_to_env() else {
                return;
            };
            let mut eq: EventQueue<ClipState> = conn.new_event_queue();
            let qh = eq.handle();
            let _reg = conn.display().get_registry(&qh, ());
            let mut state = ClipState {
                seat: None,
                mgr: None,
                device: None,
                hub,
                mode,
                pending_mimes: HashMap::new(),
                own_data: None,
                own_source_active: false,
            };
            if eq.roundtrip(&mut state).is_err() {
                return;
            }
            let (Some(mgr), Some(seat)) = (state.mgr.clone(), state.seat.clone()) else {
                return;
            };
            state.device = Some(mgr.get_data_device(&seat, &qh, ()));
            let _ = conn.flush();

            let wl_fd = conn.as_fd().as_raw_fd();
            let wake_fd = wake_r.as_raw_fd();
            loop {
                while let Ok((content, done)) = rx.try_recv() {
                    if state.mode.to_server {
                        let source = mgr.create_data_source(&qh, ());
                        match &content {
                            ClipContent::Text(_) => {
                                source.offer("text/plain;charset=utf-8".into());
                                source.offer("text/plain".into());
                            }
                            ClipContent::Image(_) => {
                                source.offer("image/png".into());
                            }
                        }
                        state.own_data = Some(Arc::new(content));
                        state.own_source_active = true;
                        if let Some(dev) = &state.device {
                            dev.set_selection(Some(&source));
                        }
                        let _ = conn.flush();
                    }
                    let _ = done.send(());
                }
                let mut drain = [0u8; 32];
                while matches!(read(&wake_r, &mut drain), Ok(n) if n > 0) {}

                let _ = eq.dispatch_pending(&mut state);
                if let Some(guard) = eq.prepare_read() {
                    let mut pfds = [
                        libc::pollfd {
                            fd: wl_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: wake_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ];
                    let ret = unsafe { libc::poll(pfds.as_mut_ptr(), 2, 200) };
                    if ret > 0 && (pfds[0].revents & libc::POLLIN) != 0 {
                        if guard.read().is_err() {
                            break;
                        }
                    } else {
                        drop(guard);
                    }
                }
            }
        })
        .map_err(|e| format!("spawn wl-clip: {e}"))?;

    Ok(ClipboardHandle::new(tx, wake_w))
}
