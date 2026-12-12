//! The VP9 encoder (libvpx, through vp9_shim.c).

use std::ffi::c_void;

#[repr(C)]
struct Shim(c_void);

extern "C" {
    fn gx_vp9_open(
        width: u32,
        height: u32,
        threads: u32,
        cq_level: i32,
        cpu_used: i32,
    ) -> *mut Shim;
    fn gx_vp9_encode(
        encoder: *mut Shim,
        y: *const u8,
        y_stride: i32,
        u: *const u8,
        u_stride: i32,
        v: *const u8,
        v_stride: i32,
        pts_ms: i64,
        duration_ms: std::ffi::c_ulong,
        force_keyframe: i32,
    ) -> i32;
    fn gx_vp9_packet(
        encoder: *mut Shim,
        data: *mut *const u8,
        size: *mut usize,
        pts_ms: *mut i64,
        keyframe: *mut i32,
    ) -> i32;
    fn gx_vp9_close(encoder: *mut Shim);
}

/// One compressed frame.
pub(crate) struct Packet {
    pub(crate) data: Vec<u8>,
    pub(crate) pts_ms: i64,
    pub(crate) keyframe: bool,
}

/// An I420 picture: three planes and their strides.
pub struct I420<'a> {
    pub y: &'a [u8],
    pub y_stride: usize,
    pub u: &'a [u8],
    pub u_stride: usize,
    pub v: &'a [u8],
    pub v_stride: usize,
}

pub(crate) struct Vp9Encoder {
    shim: *mut Shim,
    width: u32,
    height: u32,
    /// When the last forced keyframe was shown.
    last_keyframe_ms: Option<i64>,
}

// The encoder is used from one thread at a time.
unsafe impl Send for Vp9Encoder {}

/// ffmpeg's `-crf 34 -b:v 0 -deadline realtime -cpu-used 8 -row-mt 1` (visual_pages/videos/ffmpeg.rs).
const CQ_LEVEL: i32 = 34;
const CPU_USED: i32 = 8;
/// A keyframe at least every 2 seconds, so seeking lands close to where the user clicked.
const KEYFRAME_MS: u32 = 2000;

impl Vp9Encoder {
    pub(crate) fn new(width: u32, height: u32) -> Option<Self> {
        let threads = std::thread::available_parallelism()
            .map(|count| count.get() as u32)
            .unwrap_or(4)
            .clamp(1, 16);
        let shim = unsafe { gx_vp9_open(width, height, threads, CQ_LEVEL, CPU_USED) };
        (!shim.is_null()).then_some(Self {
            shim,
            width,
            height,
            last_keyframe_ms: None,
        })
    }

    /// Encodes one picture shown at `pts_ms` for `duration_ms`, and returns the frames ready.
    pub(crate) fn encode(
        &mut self,
        picture: &I420,
        pts_ms: i64,
        duration_ms: u32,
    ) -> Option<Vec<Packet>> {
        let chroma_rows = self.height.div_ceil(2) as usize;
        let chroma_width = self.width.div_ceil(2) as usize;
        let fits = picture.y.len()
            >= picture.y_stride * (self.height as usize - 1) + self.width as usize
            && picture.u.len() >= picture.u_stride * (chroma_rows - 1) + chroma_width
            && picture.v.len() >= picture.v_stride * (chroma_rows - 1) + chroma_width;
        if !fits {
            return None;
        }
        let force_keyframe = self
            .last_keyframe_ms
            .is_none_or(|last| pts_ms - last >= KEYFRAME_MS as i64);
        if force_keyframe {
            self.last_keyframe_ms = Some(pts_ms);
        }
        let status = unsafe {
            gx_vp9_encode(
                self.shim,
                picture.y.as_ptr(),
                picture.y_stride as i32,
                picture.u.as_ptr(),
                picture.u_stride as i32,
                picture.v.as_ptr(),
                picture.v_stride as i32,
                pts_ms,
                duration_ms.max(1) as std::ffi::c_ulong,
                force_keyframe as i32,
            )
        };
        (status == 0).then(|| self.packets())
    }

    /// Flushes the frames libvpx still holds.
    pub(crate) fn finish(&mut self) -> Vec<Packet> {
        let mut packets = Vec::new();
        loop {
            let status = unsafe {
                gx_vp9_encode(
                    self.shim,
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                )
            };
            let more = self.packets();
            if status != 0 || more.is_empty() {
                break;
            }
            packets.extend(more);
        }
        packets
    }

    fn packets(&mut self) -> Vec<Packet> {
        let mut packets = Vec::new();
        loop {
            let mut data = std::ptr::null();
            let mut size = 0usize;
            let mut pts_ms = 0i64;
            let mut keyframe = 0i32;
            let got = unsafe {
                gx_vp9_packet(self.shim, &mut data, &mut size, &mut pts_ms, &mut keyframe)
            };
            if got == 0 || data.is_null() {
                break;
            }
            let bytes = unsafe { std::slice::from_raw_parts(data, size) }.to_vec();
            packets.push(Packet {
                data: bytes,
                pts_ms,
                keyframe: keyframe != 0,
            });
        }
        packets
    }
}

impl Drop for Vp9Encoder {
    fn drop(&mut self) {
        unsafe { gx_vp9_close(self.shim) };
    }
}
