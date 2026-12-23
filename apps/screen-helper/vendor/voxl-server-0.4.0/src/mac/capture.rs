//! Screen capture with ScreenCaptureKit. Frames arrive as NV12 (converted on the GPU,
//! BT.601 like the Linux path) together with the rectangles that changed, which drive
//! the same damage bookkeeping as XDamage: nothing is converted or encoded while the
//! screen is still, and x264 skips the macroblocks that didn't change.

use super::ffi::*;
use super::stream::{self, OutputType};
use super::windows::{self, WindowDetailedState, WindowInfo, WindowLookupError};
use super::{CaptureTarget, Geometry};
use nix::unistd::{read, write};
use objc2::AnyThread;
use objc2_core_foundation::CFString;
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCStreamErrorCode, SCStreamFrameInfoDirtyRects,
    SCStreamFrameInfoStatus,
};
use parking_lot::Mutex;
use std::ffi::c_void;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub static DAMAGE_EVENTS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub y0: u32,
    pub y1: u32,
}

/// A retained ScreenCaptureKit `CVPixelBuffer` safe to pass across threads into VideoToolbox
/// for zero-copy hardware encoding without CPU pixel locking or NV12->I420 conversion.
pub struct RetainedPixelBuffer(pub CVPixelBufferRef);

// SAFETY: `CVPixelBufferRef` is a reference-counted CoreVideo IOSurface buffer safe to transfer
// and share read-only across threads while retained.
unsafe impl Send for RetainedPixelBuffer {}
unsafe impl Sync for RetainedPixelBuffer {}

impl Clone for RetainedPixelBuffer {
    fn clone(&self) -> Self {
        unsafe { CVPixelBufferRetain(self.0) };
        RetainedPixelBuffer(self.0)
    }
}

impl Drop for RetainedPixelBuffer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CVPixelBufferRelease(self.0) };
        }
    }
}

/// A retained ScreenCaptureKit frame (unlocked by default so Apple VideoToolbox can DMA-read the
/// IOSurface directly; CPU read paths lock/unlock transiently).
struct Frame {
    pb: CVPixelBufferRef,
}
unsafe impl Send for Frame {}

impl Frame {
    fn retain(pb: CVPixelBufferRef) -> Self {
        unsafe { CVPixelBufferRetain(pb) };
        Frame { pb }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            CVPixelBufferRelease(self.pb);
        }
    }
}

/// Handed from the capture queue to the capture thread.
#[derive(Default)]
struct Incoming {
    frame: Option<Frame>,
    /// Changed areas as (x0, y0, x1, y1) in frame pixels.
    rects: Vec<(u32, u32, u32, u32)>,
}

pub struct Capturer {
    pub width: u32,
    pub height: u32,
    geometry: Geometry,
    /// Metadata for the active single window when capturing `CaptureTarget::Window`.
    window_info: Option<WindowInfo>,
    /// Native point->pixel scale of the single-window filter, used to detect resizes.
    window_native_scale: f64,
    /// When set, the shared single window closed or became protected: pixels are cleared to
    /// black, snapshots fail closed, and capture never widens to the desktop.
    window_ended: Option<&'static str>,
    incoming: Arc<Mutex<Incoming>>,
    wake_r: OwnedFd,
    /// The frame conversions read from.
    current: Option<Frame>,
    /// Newest frame, adopted at the next grab.
    next: Option<Frame>,
    pub damaged: bool,
    /// When the first damage since the last take arrived.
    pub damaged_at: Option<Instant>,
    acc: Option<(u32, u32)>,
    mb_dirty: Vec<u8>,
    pub mb_cols: usize,
    /// Areas (x0, y0, x1, y1) changed since the video thread last took them, for `/wait`.
    pub changes: Vec<(u32, u32, u32, u32)>,
    /// `None` once the shared window was gone before a new stream could open.
    stream: Option<stream::Stream>,
    /// Keeps [`Capturer::fd`] quiet while there is no stream to write to it.
    _wake_w: Option<OwnedFd>,
    last_check: Instant,
    rebuild: bool,
}

/// Number from a CFNumber value of a frame-info dictionary.
unsafe fn dict_i64(dict: CFDictionaryRef, key: *const c_void) -> Option<i64> {
    let v = CFDictionaryGetValue(dict, key);
    let mut out = 0i64;
    (!v.is_null() && CFNumberGetValue(v, kCFNumberSInt64Type, &mut out as *mut i64 as *mut c_void))
        .then_some(out)
}

impl Capturer {
    pub fn new(_display: Option<&str>) -> Result<Self, String> {
        let target = super::capture_target();
        let (width, height, geometry, window_info, window_native_scale, window_filter) =
            match target {
                CaptureTarget::Display(display) => {
                    let (width, height) = super::capture_size(display);
                    let geometry = Geometry {
                        display,
                        window: None,
                        window_pid: 0,
                        bounds: unsafe { CGDisplayBounds(display) },
                        width,
                    };
                    super::set_active_display_source(display);
                    (width, height, geometry, None, 1.0, None)
                }
                CaptureTarget::Window(wid) => {
                    let (sc_window, info) = match windows::find_sc_window(wid) {
                        Ok(found) => found,
                        Err(e) => {
                            // The window went while its own capture was set up anew.
                            let reason = match e {
                                WindowLookupError::Closed(_) => Some("closed"),
                                WindowLookupError::Protected(_) => Some("protected"),
                                _ => None,
                            };
                            let last = (*super::GEOMETRY.lock()).filter(|g| g.window == Some(wid));
                            return match (reason, last) {
                                (Some(reason), Some(last)) => Self::ended_at(wid, last, reason),
                                _ => Err(e.message()),
                            };
                        }
                    };
                    let filter = unsafe {
                        SCContentFilter::initWithDesktopIndependentWindow(
                            SCContentFilter::alloc(),
                            &sc_window,
                        )
                    };
                    let rect = unsafe { filter.contentRect() };
                    let native = unsafe { filter.pointPixelScale() } as f64;
                    let native = if native > 0.0 && native.is_finite() {
                        native
                    } else {
                        super::native_scale(info.display_id)
                    };
                    let w_pt = if rect.size.width > 1.0 {
                        rect.size.width
                    } else {
                        info.bounds.width
                    };
                    let h_pt = if rect.size.height > 1.0 {
                        rect.size.height
                    } else {
                        info.bounds.height
                    };
                    let (width, height) = super::window_capture_size(w_pt, h_pt, native);
                    let geometry = Geometry {
                        display: info.display_id,
                        window: Some(wid),
                        window_pid: info.pid,
                        bounds: info.bounds.to_cg(),
                        width,
                    };
                    super::set_active_window_source(
                        &info,
                        if info.on_screen { "live" } else { "minimized" },
                    );
                    (width, height, geometry, Some(info), native, Some(filter))
                }
            };
        *super::GEOMETRY.lock() = Some(geometry);
        super::clear_window_rebuild_request();
        let fps = super::fps();
        let incoming = Arc::new(Mutex::new(Incoming::default()));
        let (wake_r, wake_w) = crate::hub::wake_pipe().map_err(|e| e.to_string())?;
        let debug = std::env::var("VOXL_DEBUG_DAMAGE").is_ok();
        let inc = incoming.clone();
        let (w, h) = (width, height);
        let on_frame = move |sb: CMSampleBufferRef, ty: OutputType| unsafe {
            if ty != OutputType::Screen || !CMSampleBufferIsValid(sb) {
                return;
            }
            let att = CMSampleBufferGetSampleAttachmentsArray(sb, false);
            if att.is_null() || CFArrayGetCount(att) == 0 {
                return;
            }
            let info = CFArrayGetValueAtIndex(att, 0);
            let status_key = SCStreamFrameInfoStatus as *const _ as *const c_void;
            // Only complete frames carry new pixels (idle ones repeat the last).
            if dict_i64(info, status_key) != Some(0) {
                return;
            }
            let pb = CMSampleBufferGetImageBuffer(sb);
            if pb.is_null() {
                return;
            }
            let mut rects = Vec::new();
            let list = CFDictionaryGetValue(info, SCStreamFrameInfoDirtyRects as *const _ as _);
            if list.is_null() {
                rects.push((0, 0, w, h));
            } else {
                for i in 0..CFArrayGetCount(list) {
                    let mut r = CGRect::default();
                    if CGRectMakeWithDictionaryRepresentation(
                        CFArrayGetValueAtIndex(list, i),
                        &mut r,
                    ) {
                        let x0 = r.origin.x.floor().clamp(0.0, w as f64) as u32;
                        let y0 = r.origin.y.floor().clamp(0.0, h as f64) as u32;
                        let x1 = (r.origin.x + r.size.width).ceil().clamp(0.0, w as f64) as u32;
                        let y1 = (r.origin.y + r.size.height).ceil().clamp(0.0, h as f64) as u32;
                        if x1 > x0 && y1 > y0 {
                            rects.push((x0, y0, x1, y1));
                        }
                    }
                }
            }
            if debug {
                log::info!(
                    "frame {}x{} dirty {:?}",
                    CVPixelBufferGetWidth(pb),
                    CVPixelBufferGetHeight(pb),
                    rects
                );
            }
            {
                let mut inc = inc.lock();
                inc.frame = Some(Frame::retain(pb));
                inc.rects.extend(rects);
            }
            let _ = write(&wake_w, &[1u8]);
        };
        let is_single_window = window_filter.is_some();
        let configure = |cfg: &objc2_screen_capture_kit::SCStreamConfiguration| unsafe {
            cfg.setWidth(width as usize);
            cfg.setHeight(height as usize);
            cfg.setMinimumFrameInterval(objc2_core_media::CMTime {
                value: 1,
                timescale: fps as i32,
                flags: objc2_core_media::CMTimeFlags::Valid,
                epoch: 0,
            });
            cfg.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            cfg.setColorMatrix(&*(kCGDisplayStreamYCbCrMatrix_ITU_R_601_4 as *const CFString));
            // Convert to sRGB on the GPU: without this, wide-gamut displays (P3) are
            // captured in their native space and shown desaturated as BT.709/sRGB.
            cfg.setColorSpaceName(&*(kCGColorSpaceSRGB as *const CFString));
            // Clients draw the cursor themselves (see desktop.rs), so pointer motion
            // costs no encode and has no stream latency.
            // If the system cursor can't be read, or --show-cursor is set (e.g. for viewers),
            // it has to be in the video.
            cfg.setShowsCursor(super::show_cursor() || !super::desktop::cursor_readable());
            cfg.setCaptureResolution(SCCaptureResolutionType::Best);
            cfg.setQueueDepth(8);
            if is_single_window {
                cfg.setIgnoreShadowsSingleWindow(true);
                cfg.setIncludeChildWindows(true);
                cfg.setScalesToFit(true);
                cfg.setPreservesAspectRatio(true);
            }
        };
        let stream = match window_filter {
            Some(ref filter) => stream::start_with_filter(
                filter,
                "capture",
                &[OutputType::Screen],
                configure,
                on_frame,
            )?,
            None => stream::start(
                geometry.display,
                "capture",
                &[OutputType::Screen],
                configure,
                on_frame,
            )?,
        };
        let mut me = Capturer {
            width,
            height,
            geometry,
            window_info,
            window_native_scale,
            window_ended: None,
            incoming,
            wake_r,
            current: None,
            next: None,
            damaged: true,
            damaged_at: None,
            acc: None,
            mb_dirty: vec![0; (width as usize).div_ceil(16) * (height as usize).div_ceil(16)],
            mb_cols: (width as usize).div_ceil(16),
            changes: Vec::new(),
            stream: Some(stream),
            _wake_w: None,
            last_check: Instant::now(),
            rebuild: false,
        };
        // The stream opens with a full frame; have it before anything is converted.
        let t = Instant::now();
        while me.next.is_none() && t.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
            me.pump()?;
        }
        if me.next.is_none() {
            let display = me.geometry.display;
            if unsafe { CGDisplayIsAsleep(display) } != 0 {
                return Err(format!("capture display {display} is asleep"));
            }
            log::warn!("no frame from ScreenCaptureKit yet");
        }
        me.grab(me.full())?;
        if let Some(wid) = me.geometry.window {
            log::info!("capturing window {wid} with ScreenCaptureKit at {width}x{height}");
        } else {
            log::info!(
                "capturing display {} with ScreenCaptureKit at {width}x{height}",
                me.geometry.display
            );
        }
        Ok(me)
    }

    /// A capture of a window that is gone, at the size `last` had: black, and the viewers are told, as
    /// when it goes while it is captured. The helper goes on, so they can choose something else.
    fn ended_at(wid: u32, last: Geometry, reason: &'static str) -> Result<Self, String> {
        let (wake_r, wake_w) = crate::hub::wake_pipe().map_err(|e| e.to_string())?;
        let width = last.width.max(2);
        let height = ((last.bounds.size.height * last.scale()).round() as u32 & !1).max(2);
        super::clear_window_rebuild_request();
        let mut me = Capturer {
            width,
            height,
            geometry: last,
            window_info: None,
            window_native_scale: 1.0,
            window_ended: None,
            incoming: Arc::default(),
            wake_r,
            current: None,
            next: None,
            damaged: true,
            damaged_at: None,
            acc: None,
            mb_dirty: vec![0; (width as usize).div_ceil(16) * (height as usize).div_ceil(16)],
            mb_cols: (width as usize).div_ceil(16),
            changes: Vec::new(),
            stream: None,
            _wake_w: Some(wake_w),
            last_check: Instant::now(),
            rebuild: false,
        };
        me.enter_window_ended(wid, reason);
        Ok(me)
    }

    /// The shared window is gone: a new setup would find nothing to capture.
    pub fn ended(&self) -> bool {
        self.window_ended.is_some()
    }

    fn stream_stopped(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(|stream| stream.stopped.load(Ordering::Relaxed))
    }

    /// Transitions a single-window capture into a blanked, fail-closed ended state when the
    /// window closes or becomes protected: drops old pixels immediately, queues one full
    /// black frame, releases held input, and broadcasts `sourceState` to every viewer.
    fn enter_window_ended(&mut self, wid: u32, reason: &'static str) {
        if self.window_ended == Some(reason) {
            return;
        }
        log::info!("single-window capture for window {wid} ended: {reason}");
        self.window_ended = Some(reason);
        self.current = None;
        self.next = None;
        self.incoming.lock().frame = None;
        self.incoming.lock().rects.clear();
        self.mb_dirty.fill(1);
        self.acc = Some((0, self.height));
        self.damaged = true;
        self.damaged_at = Some(Instant::now());
        super::set_source_ended(wid, reason);
        crate::notify_source_state(wid, reason);
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.wake_r.as_fd()
    }

    /// Take frames and changed areas that arrived since the last call.
    pub fn pump(&mut self) -> Result<(), String> {
        let mut drain = [0u8; 64];
        while matches!(read(&self.wake_r, &mut drain), Ok(n) if n > 0) {}
        if self.window_ended.is_some() {
            let mut inc = self.incoming.lock();
            inc.frame = None;
            inc.rects.clear();
            return Ok(());
        }
        let rects = {
            let mut inc = self.incoming.lock();
            if let Some(f) = inc.frame.take() {
                self.next = Some(f);
            }
            std::mem::take(&mut inc.rects)
        };
        for (x0, y0, x1, y1) in rects {
            DAMAGE_EVENTS.fetch_add(1, Ordering::Relaxed);
            let (c0, c1) = (x0 as usize / 16, (x1 as usize).div_ceil(16));
            for row in (y0 as usize / 16)..(y1 as usize).div_ceil(16) {
                self.mb_dirty[row * self.mb_cols + c0..row * self.mb_cols + c1].fill(1);
            }
            self.acc = Some(match self.acc {
                Some((a, b)) => (a.min(y0), b.max(y1)),
                None => (y0, y1),
            });
            self.changes.push((x0, y0, x1, y1));
            self.damaged = true;
            self.damaged_at.get_or_insert_with(Instant::now);
        }
        if let Some(wid) = self.geometry.window {
            let stopped = self.stream_stopped();
            let rebuild_requested = super::has_window_rebuild_request();
            if stopped
                || rebuild_requested
                || self.last_check.elapsed() >= Duration::from_millis(500)
            {
                self.last_check = Instant::now();
                if rebuild_requested {
                    super::clear_window_rebuild_request();
                }
                match windows::probe_window_detailed(wid) {
                    WindowDetailedState::Closed => {
                        self.enter_window_ended(wid, "closed");
                        return Ok(());
                    }
                    WindowDetailedState::Protected => {
                        self.enter_window_ended(wid, "protected");
                        return Ok(());
                    }
                    WindowDetailedState::Live {
                        bounds, on_screen, ..
                    } => {
                        if stopped {
                            let code = self
                                .stream
                                .as_ref()
                                .map_or(0, |stream| stream.stop_error_code.load(Ordering::Relaxed));
                            if code == SCStreamErrorCode::SystemStoppedStream.0
                                || code == SCStreamErrorCode::NoCaptureSource.0
                            {
                                self.enter_window_ended(wid, "closed");
                            } else {
                                // Permission change or temporary SCK drop: let video.rs rebuild
                                // the same window target (or fail closed if permission was revoked).
                                self.rebuild = true;
                            }
                            return Ok(());
                        }
                        let new_size = super::window_capture_size(
                            bounds.width,
                            bounds.height,
                            self.window_native_scale,
                        );
                        if new_size != (self.width, self.height) {
                            log::info!(
                                "window {wid} resized to {}x{} ({}x{} streamed); restarting capture",
                                bounds.width,
                                bounds.height,
                                new_size.0,
                                new_size.1
                            );
                            self.rebuild = true;
                        } else {
                            let cg = bounds.to_cg();
                            // Minimizing and restoring do not change the bounds.
                            let shown = self
                                .window_info
                                .as_ref()
                                .is_some_and(|info| info.on_screen != on_screen);
                            if cg.origin != self.geometry.bounds.origin
                                || cg.size != self.geometry.bounds.size
                                || shown
                            {
                                self.geometry.bounds = cg;
                                self.geometry.display = windows::display_for_bounds(bounds);
                                *super::GEOMETRY.lock() = Some(self.geometry);
                                if let Some(info) = self.window_info.as_mut() {
                                    info.bounds = bounds;
                                    info.display_id = self.geometry.display;
                                    info.on_screen = on_screen;
                                    let state = if on_screen { "live" } else { "minimized" };
                                    super::set_active_window_source(info, state);
                                    if shown {
                                        crate::notify_source_state(wid, state);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if self.last_check.elapsed() >= Duration::from_secs(1) {
            self.last_check = Instant::now();
            // Resolution changed (System Settings, another display arrangement).
            let b = unsafe { CGDisplayBounds(self.geometry.display) };
            if b.size != self.geometry.bounds.size
                || super::capture_size(self.geometry.display) != (self.width, self.height)
            {
                log::info!("display changed; restarting capture");
                self.rebuild = true;
            } else if b.origin != self.geometry.bounds.origin {
                self.geometry.bounds = b;
                *super::GEOMETRY.lock() = Some(self.geometry);
            }
        }
        Ok(())
    }

    /// Take accumulated damage as a row band.
    pub fn take_damage(&mut self) -> Result<Option<Band>, String> {
        self.damaged = false;
        self.damaged_at = None;
        let Some((y0, y1)) = self.acc.take() else {
            return Ok(None);
        };
        Ok(Some(Band {
            y0: y0 & !1,
            y1: ((y1 + 1) & !1).min(self.height),
        }))
    }

    /// Take the dirty-macroblock map accumulated with the current damage.
    pub fn take_mb_map(&mut self) -> Vec<u8> {
        let n = self.mb_dirty.len();
        std::mem::replace(&mut self.mb_dirty, vec![0; n])
    }

    pub fn full(&self) -> Band {
        Band {
            y0: 0,
            y1: self.height,
        }
    }

    /// Make the newest frame the current one. Every ScreenCaptureKit frame is a whole
    /// screen, so the band doesn't matter. Kept unlocked for zero-copy VideoToolbox DMA.
    pub fn grab(&mut self, _band: Band) -> Result<(), String> {
        if let Some(f) = self.next.take() {
            self.current = Some(f);
        }
        Ok(())
    }

    /// Retain the current GPU-resident NV12 `CVPixelBuffer` for zero-copy VideoToolbox encoding.
    /// Returns `None` when a single window has ended (must encode black I420 frame) or sizes differ.
    pub fn retain_pixel_buffer(&self) -> Option<RetainedPixelBuffer> {
        if self.window_ended.is_some() {
            return None;
        }
        let f = self.current.as_ref()?;
        unsafe {
            let pb = f.pb;
            if pb.is_null()
                || CVPixelBufferGetWidth(pb) != self.width as usize
                || CVPixelBufferGetHeight(pb) != self.height as usize
            {
                return None;
            }
            CVPixelBufferRetain(pb);
            Some(RetainedPixelBuffer(pb))
        }
    }

    /// Convert rows [y0, y1) of the current frame into `dst`.
    pub fn convert(&self, dst: &mut crate::convert::I420, y0: usize, y1: usize, threads: usize) {
        let y1 = y1.min(self.height as usize);
        if self.window_ended.is_some() {
            if y0 < y1 {
                let w = dst.width;
                let suv = dst.stride_uv();
                dst.y[y0 * w..y1 * w].fill(16);
                dst.u[(y0 / 2) * suv..y1.div_ceil(2) * suv].fill(128);
                dst.v[(y0 / 2) * suv..y1.div_ceil(2) * suv].fill(128);
            }
            return;
        }
        let Some(f) = &self.current else {
            return;
        };
        unsafe {
            let pb = f.pb;
            if CVPixelBufferGetWidth(pb) != self.width as usize
                || CVPixelBufferGetHeight(pb) != self.height as usize
            {
                return;
            }
            if CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly) != 0 {
                return;
            }
            crate::convert::convert_nv12_band(
                CVPixelBufferGetBaseAddressOfPlane(pb, 0),
                CVPixelBufferGetBytesPerRowOfPlane(pb, 0),
                CVPixelBufferGetBaseAddressOfPlane(pb, 1),
                CVPixelBufferGetBytesPerRowOfPlane(pb, 1),
                dst,
                y0,
                y1,
                threads,
            );
            CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
        }
    }

    /// The current frame as packed BGRX (`width * 4` bytes per row), for screenshots.
    pub fn snapshot(&mut self) -> Result<Vec<u8>, String> {
        // Each frame arrives together with its changed areas, so taking them and then
        // adopting the newest frame leaves `changes` holding the damage for exactly
        // these pixels.
        self.pump()?;
        if let Some(reason) = self.window_ended {
            return Err(format!("window {reason}"));
        }
        self.grab(self.full())?;
        let (w, h) = (self.width as usize, self.height as usize);
        let mut out = vec![0u8; w * h * 4];
        let Some(f) = &self.current else {
            return Ok(out);
        };
        unsafe {
            let pb = f.pb;
            if CVPixelBufferGetWidth(pb) != w || CVPixelBufferGetHeight(pb) != h {
                return Ok(out);
            }
            if CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly) != 0 {
                return Ok(out);
            }
            let (ys, uvs) = (
                CVPixelBufferGetBytesPerRowOfPlane(pb, 0),
                CVPixelBufferGetBytesPerRowOfPlane(pb, 1),
            );
            let y = std::slice::from_raw_parts(CVPixelBufferGetBaseAddressOfPlane(pb, 0), ys * h);
            let uv = std::slice::from_raw_parts(
                CVPixelBufferGetBaseAddressOfPlane(pb, 1),
                uvs * h.div_ceil(2),
            );
            crate::convert::nv12_to_bgrx(y, ys, uv, uvs, w, h, &mut out);
            CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
        }
        Ok(out)
    }

    /// Frames are NV12 here, so the BGRX debug marker probe doesn't apply.
    pub fn bgrx(&self) -> Option<(&[u8], usize)> {
        None
    }

    /// The display changed or the stream ended: capture must be set up again.
    /// For single-window capture, `pump()` inspects `stream.stopped` first so a closed or
    /// protected window transitions cleanly into `window_ended` (black frame + `sourceState`)
    /// instead of rebuilding or falling back to a display.
    pub fn needs_rebuild(&self) -> bool {
        if self.window_ended.is_some() {
            return false;
        }
        if self.geometry.window.is_some() {
            return self.rebuild || super::has_window_rebuild_request();
        }
        self.rebuild || self.stream_stopped()
    }
}
