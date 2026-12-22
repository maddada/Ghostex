//! Thin safe wrapper around libx264 tuned for low-latency desktop streaming (via `x264_shim.c`,
//! avoiding libclang/bindgen and keeping ABI compatibility across x264 builds).

use std::ffi::{c_char, c_int, CString};
use std::ptr;

#[repr(C)]
struct VoxlX264 {
    _private: [u8; 0],
}

const X264_LOG_WARNING: c_int = 1;
const X264_LOG_INFO: c_int = 2;
const X264_LOG_DEBUG: c_int = 3;

extern "C" {
    fn voxl_x264_open(
        width: c_int,
        height: c_int,
        fps: u32,
        preset: *const c_char,
        threads: c_int,
        crf: f32,
        max_kbps: u32,
        vbv_buf_kbit: u32,
        log_level: c_int,
        use_mb_info: c_int,
    ) -> *mut VoxlX264;
    fn voxl_x264_set_rate_buf(enc: *mut VoxlX264, crf: f32, max_kbps: u32, buf_kbit: u32);
    fn voxl_x264_encode(
        enc: *mut VoxlX264,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        stride_y: c_int,
        stride_uv: c_int,
        ts_ms: i64,
        force_idr: c_int,
        qpplus1: c_int,
        mb_info: *mut u8,
        out_payload: *mut *const u8,
        out_keyframe: *mut c_int,
        out_qpplus1: *mut c_int,
        out_crf_avg: *mut f64,
        out_delayed: *mut c_int,
        out_pts: *mut i64,
    ) -> c_int;
    fn voxl_x264_close(enc: *mut VoxlX264);
}

/// Ghostex: the NVIDIA encoder (nvenc/nvenc_shim.c), with x264's place in [`Encoder`].
///
/// CDXC:RemoteScreen 2026-12-22 WHY: x264 stays behind it for every way the card can say no: other
/// programs (agents' browsers, a game) can fill its memory, and then NVENC refuses to open or stops
/// in the middle of a share. Compressing a 4K frame takes it 10 ms at any load, x264 15 to 35 ms and
/// more when a build has the processor busy.
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod nvenc {
    use super::*;

    #[repr(C)]
    pub struct VoxlNvenc {
        _private: [u8; 0],
    }

    extern "C" {
        pub fn voxl_nvenc_open(
            width: c_int,
            height: c_int,
            fps: u32,
            crf: f32,
            max_kbps: u32,
            buf_kbit: u32,
            why: *mut c_char,
            why_len: c_int,
        ) -> *mut VoxlNvenc;
        pub fn voxl_nvenc_set_rate(
            enc: *mut VoxlNvenc,
            crf: f32,
            max_kbps: u32,
            buf_kbit: u32,
        ) -> c_int;
        pub fn voxl_nvenc_encode(
            enc: *mut VoxlNvenc,
            y: *const u8,
            u: *const u8,
            v: *const u8,
            stride_y: c_int,
            stride_uv: c_int,
            ts_ms: i64,
            force_idr: c_int,
            payload: *mut *const u8,
            keyframe: *mut c_int,
        ) -> c_int;
        pub fn voxl_nvenc_close(enc: *mut VoxlNvenc);
    }

    /// The card's encoder, or why it can't be used.
    pub fn open(cfg: &EncoderConfig) -> Result<*mut VoxlNvenc, String> {
        let mut why = [0 as c_char; 160];
        let h = unsafe {
            voxl_nvenc_open(
                cfg.width as c_int,
                cfg.height as c_int,
                cfg.fps,
                cfg.crf,
                cfg.max_kbps.max(1),
                vbv_buffer_kbit(cfg.max_kbps, cfg.fps).max(1),
                why.as_mut_ptr(),
                why.len() as c_int,
            )
        };
        if !h.is_null() {
            return Ok(h);
        }
        let why = unsafe { std::ffi::CStr::from_ptr(why.as_ptr()) };
        Err(why.to_string_lossy().into_owned())
    }
}

/// Ghostex: what does the encoding.
#[derive(Clone, Copy)]
enum Backend {
    X264(*mut VoxlX264),
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    Nvenc(*mut nvenc::VoxlNvenc),
}

#[derive(Clone)]
pub struct EncoderConfig {
    /// Ghostex: use the graphics card when it can (an NVIDIA one on Linux or Windows), else x264.
    pub hardware: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub preset: String,
    pub threads: u32,
    pub crf: f32,
    /// VBV cap in kbit/s (0 = uncapped).
    pub max_kbps: u32,
}

pub struct Encoder {
    h: Backend,
    fps: u32,
    #[allow(dead_code)]
    pub width: u32,
    #[allow(dead_code)]
    pub height: u32,
}

unsafe impl Send for Encoder {}

pub struct Planes<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub stride_y: usize,
    pub stride_uv: usize,
}

impl Encoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if cfg.hardware {
            match nvenc::open(cfg) {
                Ok(h) => {
                    log::info!("encoding on the NVIDIA card");
                    return Ok(Encoder {
                        h: Backend::Nvenc(h),
                        fps: cfg.fps,
                        width: cfg.width,
                        height: cfg.height,
                    });
                }
                Err(why) => log::info!("encoding on the processor: {why}"),
            }
        }
        let preset = CString::new(cfg.preset.as_str()).map_err(|_| "bad x264 preset")?;
        let log_level = if std::env::var("VOXL_X264_INFO").as_deref() == Ok("debug") {
            X264_LOG_DEBUG
        } else if std::env::var("VOXL_X264_INFO").is_ok() {
            X264_LOG_INFO
        } else {
            X264_LOG_WARNING
        };
        let use_mb_info = c_int::from(std::env::var("VOXL_NO_MBINFO").is_err());
        let vbv_buf = if cfg.max_kbps > 0 {
            vbv_buffer_kbit(cfg.max_kbps, cfg.fps)
        } else {
            0
        };
        let h = unsafe {
            voxl_x264_open(
                cfg.width as c_int,
                cfg.height as c_int,
                cfg.fps,
                preset.as_ptr(),
                cfg.threads as c_int,
                cfg.crf,
                cfg.max_kbps,
                vbv_buf,
                log_level,
                use_mb_info,
            )
        };
        if h.is_null() {
            return Err(format!("x264_encoder_open failed (preset {})", cfg.preset));
        }
        Ok(Encoder {
            h: Backend::X264(h),
            fps: cfg.fps,
            width: cfg.width,
            height: cfg.height,
        })
    }

    /// Reconfigure rate control on the fly (buffer of ~1.25 frames at `max_kbps`).
    pub fn set_rate(&mut self, crf: f32, max_kbps: u32) {
        self.set_rate_buf(crf, max_kbps, vbv_buffer_kbit(max_kbps, self.fps));
    }

    /// Reconfigure rate control with an explicit VBV buffer (kbit).
    pub fn set_rate_buf(&mut self, crf: f32, max_kbps: u32, buf_kbit: u32) {
        match self.h {
            Backend::X264(h) => unsafe {
                voxl_x264_set_rate_buf(h, crf, max_kbps, buf_kbit.max(1))
            },
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            Backend::Nvenc(h) => {
                let r =
                    unsafe { nvenc::voxl_nvenc_set_rate(h, crf, max_kbps.max(1), buf_kbit.max(1)) };
                if r != 0 {
                    log::warn!("the NVIDIA card refused a new bitrate ({r})");
                }
            }
        }
    }

    /// Ghostex: whether the graphics card encodes. Then `encode` can fail for good (the card's
    /// memory ran out, the driver restarted) and the caller goes on with x264.
    pub fn on_card(&self) -> bool {
        !matches!(self.h, Backend::X264(_))
    }

    /// Encode one picture. `force_idr` requests a keyframe, `qp` (if set) forces the frame QP.
    /// Appends Annex-B output to `out`.
    pub fn encode(
        &mut self,
        p: &Planes,
        ts_ms: i64,
        force_idr: bool,
        qp: Option<i32>,
        mb_info: Option<&mut [u8]>,
        out: &mut Vec<u8>,
    ) -> Result<Encoded, String> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Backend::Nvenc(h) = self.h {
            let mut payload: *const u8 = ptr::null();
            let mut keyframe: c_int = 0;
            let size = unsafe {
                nvenc::voxl_nvenc_encode(
                    h,
                    p.y.as_ptr(),
                    p.u.as_ptr(),
                    p.v.as_ptr(),
                    p.stride_y as c_int,
                    p.stride_uv as c_int,
                    ts_ms,
                    c_int::from(force_idr),
                    &mut payload,
                    &mut keyframe,
                )
            };
            if size < 0 {
                return Err(format!("the NVIDIA card stopped encoding ({})", -size));
            }
            if size > 0 && !payload.is_null() {
                out.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(payload, size as usize)
                });
            }
            // No QP: MotionQuality corrects x264's own rate control only.
            return Ok(Encoded {
                keyframe: keyframe != 0,
                qp: None,
                crf_avg: 0.0,
            });
        }
        #[allow(irrefutable_let_patterns)]
        let Backend::X264(h) = self.h
        else {
            return Err("no encoder".into());
        };
        unsafe {
            let mut payload: *const u8 = ptr::null();
            let mut keyframe: c_int = 0;
            let mut qpplus1_out: c_int = 0;
            let mut crf_avg: f64 = 0.0;
            let mut delayed: c_int = 0;
            let mut pts_out: i64 = 0;
            let size = voxl_x264_encode(
                h,
                p.y.as_ptr(),
                p.u.as_ptr(),
                p.v.as_ptr(),
                p.stride_y as c_int,
                p.stride_uv as c_int,
                ts_ms,
                c_int::from(force_idr),
                qp.map(|q| q + 1).unwrap_or(0) as c_int,
                mb_info.map(|m| m.as_mut_ptr()).unwrap_or(ptr::null_mut()),
                &mut payload,
                &mut keyframe,
                &mut qpplus1_out,
                &mut crf_avg,
                &mut delayed,
                &mut pts_out,
            );
            if size < 0 {
                return Err("x264_encoder_encode failed".into());
            }
            if size > 0 && !payload.is_null() {
                out.extend_from_slice(std::slice::from_raw_parts(payload, size as usize));
            }
            if std::env::var("VOXL_DEBUG_MARKER").is_ok() {
                log::info!(
                    "x264 out {} bytes, delayed {}, pts out {}",
                    size,
                    delayed,
                    pts_out
                );
            }
            Ok(Encoded {
                keyframe: keyframe != 0,
                qp: (qpplus1_out > 0).then(|| (qpplus1_out - 1) as f32),
                crf_avg: crf_avg as f32,
            })
        }
    }
}

/// A VBV buffer of 1.25 frames at `max_kbps`, rounded up.
fn vbv_buffer_kbit(max_kbps: u32, fps: u32) -> u32 {
    (max_kbps * 5).div_ceil(4 * fps.max(1))
}

/// What x264 made of one picture.
pub struct Encoded {
    pub keyframe: bool,
    pub qp: Option<f32>,
    pub crf_avg: f32,
}

impl Drop for Encoder {
    fn drop(&mut self) {
        match self.h {
            Backend::X264(h) => unsafe { voxl_x264_close(h) },
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            Backend::Nvenc(h) => unsafe { nvenc::voxl_nvenc_close(h) },
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// cargo test --release encode_cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn encode_cost() {
        let (w, h) = (2560usize, 1600usize);
        let mbs = (w / 16) * (h / 16);
        let threads: u32 = std::env::var("T")
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or(1);
        #[cfg(unix)]
        let cpu = || unsafe {
            let mut r: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_SELF, &mut r);
            (r.ru_utime.tv_sec + r.ru_stime.tv_sec) as f64 * 1e3
                + (r.ru_utime.tv_usec + r.ru_stime.tv_usec) as f64 / 1e3
        };
        // Process CPU time isn't wired up on Windows; wall times still print.
        #[cfg(windows)]
        let cpu = || 0.0;
        for (label, hint) in [("no hints", false), ("hints", true)] {
            let mut enc = Encoder::new(&EncoderConfig {
                hardware: false,
                width: w as u32,
                height: h as u32,
                fps: 60,
                preset: "ultrafast".into(),
                threads,
                crf: 24.0,
                max_kbps: 30000,
            })
            .unwrap();
            let mut y = vec![0u8; w * h];
            let (u, v) = (vec![128u8; w * h / 4], vec![128u8; w * h / 4]);
            for (i, p) in y.iter_mut().enumerate() {
                *p = ((i % w) ^ (i / w)) as u8;
            }
            let mut out = Vec::new();
            let mut total = std::time::Duration::ZERO;
            let mut cpu_ms = 0.0;
            for f in 0..120 {
                // A 640x360 region changes every frame; the rest stays still.
                for row in 0..360 {
                    for x in 0..640 {
                        y[row * w + x] = (x + row + f * 7) as u8;
                    }
                }
                let mut info: Vec<u8> = (0..mbs)
                    .map(|i| ((i % (w / 16)) >= 40 || (i / (w / 16)) >= 23) as u8)
                    .collect();
                let planes = Planes {
                    y: &y,
                    u: &u,
                    v: &v,
                    stride_y: w,
                    stride_uv: w / 2,
                };
                out.clear();
                let t = std::time::Instant::now();
                let c0 = cpu();
                enc.encode(
                    &planes,
                    f as i64 * 16,
                    f == 0,
                    None,
                    if hint { Some(&mut info) } else { None },
                    &mut out,
                )
                .unwrap();
                if f >= 20 {
                    total += t.elapsed();
                    cpu_ms += cpu() - c0;
                }
            }
            println!(
                "{threads}t {label}: {:.2} ms/frame wall, {:.2} ms CPU, {} bytes last",
                total.as_secs_f64() * 1000.0 / 100.0,
                cpu_ms / 100.0,
                out.len()
            );
        }
    }
}
