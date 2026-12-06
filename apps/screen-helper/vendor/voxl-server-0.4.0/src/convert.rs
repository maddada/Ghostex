//! Conversion of captured frames to I420, split across threads by row bands: BGRX via
//! libyuv on Linux and Windows, NV12 (already YUV, from ScreenCaptureKit) on macOS.

#[cfg(all(not(target_os = "macos"), has_libyuv))]
extern "C" {
    fn ARGBToI420(
        src_argb: *const u8,
        src_stride_argb: i32,
        dst_y: *mut u8,
        dst_stride_y: i32,
        dst_u: *mut u8,
        dst_stride_u: i32,
        dst_v: *mut u8,
        dst_stride_v: i32,
        width: i32,
        height: i32,
    ) -> i32;
}

pub struct I420 {
    pub width: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl I420 {
    pub fn new(width: usize, height: usize) -> Self {
        let cw = width.div_ceil(2);
        let ch = height.div_ceil(2);
        I420 {
            width,
            y: vec![16; width * height],
            u: vec![128; cw * ch],
            v: vec![128; cw * ch],
        }
    }
    pub fn stride_uv(&self) -> usize {
        self.width.div_ceil(2)
    }
}

struct SendPtr(*mut u8);
unsafe impl Send for SendPtr {}
unsafe impl Sync for SendPtr {}
impl SendPtr {
    fn get(&self) -> *mut u8 {
        self.0
    }
}

/// Runs `run(a, b)` over row chunks of [y0, y1) on up to `threads` threads; chunk
/// edges stay even for 4:2:0.
fn split_rows(y0: usize, y1: usize, threads: usize, run: impl Fn(usize, usize) + Sync) {
    let rows = y1 - y0;
    if rows == 0 {
        return;
    }
    let n = threads.clamp(1, (rows / 64).max(1));
    if n == 1 {
        run(y0, y1);
        return;
    }
    let chunk = (rows.div_ceil(n) + 1) & !1;
    std::thread::scope(|s| {
        let mut a = y0;
        while a < y1 {
            let b = (a + chunk).min(y1);
            let run = &run;
            if b == y1 {
                run(a, b);
            } else {
                s.spawn(move || run(a, b));
            }
            a = b;
        }
    });
}

/// Convert rows [y0, y1) (even-aligned) of `src` into `dst`.
#[cfg(not(target_os = "macos"))]
pub fn convert_band(
    src: &[u8],
    src_stride: usize,
    dst: &mut I420,
    y0: usize,
    y1: usize,
    threads: usize,
) {
    let rows = y1 - y0;
    if rows == 0 {
        return;
    }
    let w = dst.width;
    let suv = dst.stride_uv();
    let (yp, up, vp) = (
        SendPtr(dst.y.as_mut_ptr()),
        SendPtr(dst.u.as_mut_ptr()),
        SendPtr(dst.v.as_mut_ptr()),
    );
    let src_p = SendPtr(src.as_ptr() as *mut u8);
    #[cfg(has_libyuv)]
    let run = |a: usize, b: usize| unsafe {
        ARGBToI420(
            src_p.get().add(a * src_stride),
            src_stride as i32,
            yp.get().add(a * w),
            w as i32,
            up.get().add((a / 2) * suv),
            suv as i32,
            vp.get().add((a / 2) * suv),
            suv as i32,
            w as i32,
            (b - a) as i32,
        );
    };
    #[cfg(not(has_libyuv))]
    let run = |a: usize, b: usize| unsafe {
        // Pure-Rust BT.601 limited-range BGRX -> I420 matching libyuv ARGBToI420.
        let cw = w / 2;
        let mut r = a;
        while r + 1 < b {
            let s0 = std::slice::from_raw_parts(src_p.get().add(r * src_stride), w * 4);
            let s1 = std::slice::from_raw_parts(src_p.get().add((r + 1) * src_stride), w * 4);
            let y0_row = std::slice::from_raw_parts_mut(yp.get().add(r * w), w);
            let y1_row = std::slice::from_raw_parts_mut(yp.get().add((r + 1) * w), w);
            let u_row = std::slice::from_raw_parts_mut(up.get().add((r / 2) * suv), suv);
            let v_row = std::slice::from_raw_parts_mut(vp.get().add((r / 2) * suv), suv);
            for cx in 0..cw {
                let x0 = cx * 2;
                let o0 = x0 * 4;
                let o1 = o0 + 4;
                let (b00, g00, r00) = (s0[o0] as i32, s0[o0 + 1] as i32, s0[o0 + 2] as i32);
                let (b01, g01, r01) = (s0[o1] as i32, s0[o1 + 1] as i32, s0[o1 + 2] as i32);
                let (b10, g10, r10) = (s1[o0] as i32, s1[o0 + 1] as i32, s1[o0 + 2] as i32);
                let (b11, g11, r11) = (s1[o1] as i32, s1[o1 + 1] as i32, s1[o1 + 2] as i32);
                y0_row[x0] = (((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16) as u8;
                y0_row[x0 + 1] = (((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16) as u8;
                y1_row[x0] = (((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16) as u8;
                y1_row[x0 + 1] = (((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16) as u8;
                let ra = (r00 + r01 + r10 + r11 + 2) >> 2;
                let ga = (g00 + g01 + g10 + g11 + 2) >> 2;
                let ba = (b00 + b01 + b10 + b11 + 2) >> 2;
                u_row[cx] = (((-38 * ra - 74 * ga + 112 * ba + 128) >> 8) + 128) as u8;
                v_row[cx] = (((112 * ra - 94 * ga - 18 * ba + 128) >> 8) + 128) as u8;
            }
            if w & 1 == 1 {
                let x = w - 1;
                let o = x * 4;
                let (b0, g0, r0) = (s0[o] as i32, s0[o + 1] as i32, s0[o + 2] as i32);
                let (b1, g1, r1) = (s1[o] as i32, s1[o + 1] as i32, s1[o + 2] as i32);
                y0_row[x] = (((66 * r0 + 129 * g0 + 25 * b0 + 128) >> 8) + 16) as u8;
                y1_row[x] = (((66 * r1 + 129 * g1 + 25 * b1 + 128) >> 8) + 16) as u8;
                let ra = (r0 + r1 + 1) >> 1;
                let ga = (g0 + g1 + 1) >> 1;
                let ba = (b0 + b1 + 1) >> 1;
                u_row[cw] = (((-38 * ra - 74 * ga + 112 * ba + 128) >> 8) + 128) as u8;
                v_row[cw] = (((112 * ra - 94 * ga - 18 * ba + 128) >> 8) + 128) as u8;
            }
            r += 2;
        }
    };
    split_rows(y0, y1, threads, run);
}

/// Pure-Rust box-filter downscale of a BGRX region `[dy0, dy1)` into `dst` (`dst_w * 4` stride).
#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
pub fn scale_bgrx_rows(
    src: &[u8],
    src_stride: usize,
    src_w: usize,
    src_h: usize,
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    dy0: usize,
    dy1: usize,
) {
    let dst_stride = dst_w * 4;
    for dy in dy0..dy1.min(dst_h) {
        let sy0 = dy * src_h / dst_h;
        let sy1 = (((dy + 1) * src_h).div_ceil(dst_h)).clamp(sy0 + 1, src_h);
        let drow = &mut dst[dy * dst_stride..(dy + 1) * dst_stride];
        for dx in 0..dst_w {
            let sx0 = dx * src_w / dst_w;
            let sx1 = (((dx + 1) * src_w).div_ceil(dst_w)).clamp(sx0 + 1, src_w);
            let mut sb = 0u32;
            let mut sg = 0u32;
            let mut sr = 0u32;
            let mut count = 0u32;
            for sy in sy0..sy1 {
                let srow = &src[sy * src_stride..];
                for sx in sx0..sx1 {
                    let o = sx * 4;
                    sb += srow[o] as u32;
                    sg += srow[o + 1] as u32;
                    sr += srow[o + 2] as u32;
                    count += 1;
                }
            }
            let o = dx * 4;
            drow[o] = (sb / count) as u8;
            drow[o + 1] = (sg / count) as u8;
            drow[o + 2] = (sr / count) as u8;
            drow[o + 3] = 255;
        }
    }
}

/// Copy rows [y0, y1) (even-aligned) of an NV12 frame into `dst`: the luma rows as
/// they are, the interleaved chroma split into U and V.
#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
pub fn convert_nv12_band(
    src_y: *const u8,
    stride_y: usize,
    src_uv: *const u8,
    stride_uv: usize,
    dst: &mut I420,
    y0: usize,
    y1: usize,
    threads: usize,
) {
    let w = dst.width;
    let cw = w.div_ceil(2);
    let suv = dst.stride_uv();
    let (yp, up, vp) = (
        SendPtr(dst.y.as_mut_ptr()),
        SendPtr(dst.u.as_mut_ptr()),
        SendPtr(dst.v.as_mut_ptr()),
    );
    let (sy, suv_src) = (SendPtr(src_y as *mut u8), SendPtr(src_uv as *mut u8));
    split_rows(y0, y1, threads, |a, b| unsafe {
        for r in a..b {
            std::ptr::copy_nonoverlapping(sy.get().add(r * stride_y), yp.get().add(r * w), w);
        }
        for r in a / 2..b / 2 {
            let src = std::slice::from_raw_parts(suv_src.get().add(r * stride_uv), cw * 2);
            let u = std::slice::from_raw_parts_mut(up.get().add(r * suv), cw);
            let v = std::slice::from_raw_parts_mut(vp.get().add(r * suv), cw);
            for ((uv, u), v) in src.chunks_exact(2).zip(u.iter_mut()).zip(v.iter_mut()) {
                *u = uv[0];
                *v = uv[1];
            }
        }
    });
}

/// An NV12 frame (BT.601 limited range, as ScreenCaptureKit delivers it) as packed BGRX.
#[cfg(target_os = "macos")]
pub fn nv12_to_bgrx(
    y: &[u8],
    y_stride: usize,
    uv: &[u8],
    uv_stride: usize,
    w: usize,
    h: usize,
    out: &mut [u8],
) {
    let clamp = |v: i32| (v >> 8).clamp(0, 255) as u8;
    for (row, line) in out.chunks_exact_mut(w * 4).take(h).enumerate() {
        let (yr, cr) = (&y[row * y_stride..][..w], &uv[(row / 2) * uv_stride..]);
        for (x, px) in line.chunks_exact_mut(4).enumerate() {
            let c = 298 * (yr[x] as i32 - 16);
            let d = cr[x / 2 * 2] as i32 - 128;
            let e = cr[x / 2 * 2 + 1] as i32 - 128;
            px[0] = clamp(c + 516 * d + 128);
            px[1] = clamp(c - 100 * d - 208 * e + 128);
            px[2] = clamp(c + 409 * e + 128);
            px[3] = 255;
        }
    }
}
