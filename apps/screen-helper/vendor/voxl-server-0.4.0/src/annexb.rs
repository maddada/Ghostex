//! H.264 Annex-B NAL helpers and I420 -> NV12 packing shared with the Windows Media Foundation
//! hardware encoder (and unit-tested on every OS).

const START_CODE: [u8; 4] = [0, 0, 0, 1];
const NAL_SLICE_MIN: u8 = 1;
const NAL_IDR: u8 = 5;
const NAL_SPS: u8 = 7;
const NAL_PPS: u8 = 8;
const NAL_AUD: u8 = 9;

/// Caches the most recent H.264 SPS and PPS parameter sets and normalizes Annex-B access units
/// so every keyframe starts with `[SPS, PPS]` in order and omits Access Unit Delimiters
/// (WebCodecs-ready).
#[allow(dead_code)]
#[derive(Default)]
pub(crate) struct H264ParamCache {
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl H264ParamCache {
    /// Parses `MF_MT_MPEG_SEQUENCE_HEADER` bytes (either Annex-B start-code framed or ISO/IEC
    /// 14496-15 AVCDecoderConfigurationRecord) to seed cached SPS and PPS before the first frame.
    #[allow(dead_code)]
    pub fn seed_sequence_header(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        // Only treat as Annex-B when it begins with a start code; scanning the full blob would
        // misclassify an `avcC` record that happens to contain `00 00 01` across a field boundary.
        if data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1]) {
            for nal in iter_annexb_nals(data) {
                self.capture_param(nal);
            }
            return;
        }
        // AVCDecoderConfigurationRecord (avcC): version == 1, followed by SPS and PPS lists.
        if data.len() < 7 || data[0] != 1 {
            return;
        }
        let mut off = 5usize;
        let num_sps = (data[off] & 0x1f) as usize;
        off += 1;
        for _ in 0..num_sps {
            if off + 2 > data.len() {
                return;
            }
            let len = u16::from_be_bytes([data[off], data[off + 1]]) as usize;
            off += 2;
            if off + len > data.len() {
                return;
            }
            self.capture_param(&data[off..off + len]);
            off += len;
        }
        if off >= data.len() {
            return;
        }
        let num_pps = data[off] as usize;
        off += 1;
        for _ in 0..num_pps {
            if off + 2 > data.len() {
                return;
            }
            let len = u16::from_be_bytes([data[off], data[off + 1]]) as usize;
            off += 2;
            if off + len > data.len() {
                return;
            }
            self.capture_param(&data[off..off + len]);
            off += len;
        }
    }

    fn capture_param(&mut self, nal: &[u8]) {
        let Some(&first) = nal.first() else {
            return;
        };
        match first & 0x1f {
            NAL_SPS => {
                self.sps.clear();
                self.sps.extend_from_slice(nal);
            }
            NAL_PPS => {
                self.pps.clear();
                self.pps.extend_from_slice(nal);
            }
            _ => {}
        }
    }

    /// Normalizes one Annex-B access unit from Media Foundation into `out`.
    ///
    /// - Updates cached SPS/PPS from any parameter-set NALs present (including parameter-set-only
    ///   samples, which emit zero bytes so callers never send a VCL-less delta frame to WebCodecs).
    /// - Strips Access Unit Delimiters (NAL type 9).
    /// - On an IDR slice (NAL type 5), always emits `[SPS, PPS]` in canonical order before the
    ///   remaining NALs, deduplicating in-band parameter sets.
    /// - Returns `(wrote_vcl, is_decodable_keyframe)` where `is_decodable_keyframe` is true only
    ///   when an IDR slice is present **and** both SPS and PPS were emitted.
    #[allow(dead_code)]
    pub fn write_normalized(&mut self, raw: &[u8], out: &mut Vec<u8>) -> (bool, bool) {
        let mut has_idr = false;
        let mut has_vcl = false;
        let mut any_nal = false;

        for nal in iter_annexb_nals(raw) {
            let Some(&first) = nal.first() else {
                continue;
            };
            any_nal = true;
            let nt = first & 0x1f;
            match nt {
                NAL_SPS | NAL_PPS => self.capture_param(nal),
                NAL_IDR => {
                    has_idr = true;
                    has_vcl = true;
                }
                NAL_SLICE_MIN..=4 => has_vcl = true,
                _ => {}
            }
        }

        if !any_nal || !has_vcl {
            return (false, false);
        }

        let complete_params = !self.sps.is_empty() && !self.pps.is_empty();
        if has_idr && complete_params {
            out.extend_from_slice(&START_CODE);
            out.extend_from_slice(&self.sps);
            out.extend_from_slice(&START_CODE);
            out.extend_from_slice(&self.pps);
        }

        for nal in iter_annexb_nals(raw) {
            let Some(&first) = nal.first() else {
                continue;
            };
            let nt = first & 0x1f;
            if nt == NAL_AUD {
                continue;
            }
            if has_idr && complete_params && (nt == NAL_SPS || nt == NAL_PPS) {
                continue;
            }
            out.extend_from_slice(&START_CODE);
            out.extend_from_slice(nal);
        }

        (true, has_idr && complete_params)
    }
}

/// Finds the next Annex-B start code (`00 00 01` or `00 00 00 01`) at or after `from`, returning
/// `(start_offset, start_code_len)`.
fn find_start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                return Some((i, 3));
            }
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                return Some((i, 4));
            }
        }
        i += 1;
    }
    None
}

/// Iterates NAL payloads (without start codes or trailing zero padding) in an Annex-B stream.
/// Per H.264 clause 7.3.2.11, valid NAL unit RBSPs always end with a non-zero stop bit, so
/// trailing `0x00` alignment bytes at the end of a hardware encoder buffer can be stripped safely.
fn iter_annexb_nals(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut pos = find_start_code(data, 0).map(|(off, len)| off + len);
    std::iter::from_fn(move || {
        let start = pos?;
        if start >= data.len() {
            pos = None;
            return None;
        }
        let next = find_start_code(data, start);
        let mut end = next.map_or(data.len(), |(off, _)| off);
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        pos = next.map(|(off, len)| off + len);
        Some(&data[start..end])
    })
}

/// Packs planar I420 (`y`, `u`, `v`) into semi-planar NV12 (`dst` of at least `dst_stride * height
/// * 3 / 2` bytes, with the interleaved UV plane starting at `dst_stride * height`).
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn pack_i420_to_nv12(
    y: &[u8],
    stride_y: usize,
    u: &[u8],
    v: &[u8],
    stride_uv: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_stride: usize,
) {
    let cw = width / 2;
    let ch = height / 2;
    let uv_base = dst_stride * height;
    debug_assert!(dst_stride >= width);
    debug_assert!(dst.len() >= uv_base + dst_stride * ch);
    for row in 0..height {
        let s = &y[row * stride_y..row * stride_y + width];
        let d = &mut dst[row * dst_stride..row * dst_stride + width];
        d.copy_from_slice(s);
    }
    for row in 0..ch {
        let su = &u[row * stride_uv..row * stride_uv + cw];
        let sv = &v[row * stride_uv..row * stride_uv + cw];
        let duv = &mut dst[uv_base + row * dst_stride..uv_base + row * dst_stride + cw * 2];
        for (i, pair) in duv.chunks_exact_mut(2).enumerate() {
            pair[0] = su[i];
            pair[1] = sv[i];
        }
    }
}

/// Copies planar I420 (`y`, `u`, `v`) into a single contiguous I420/IYUV buffer with stride
/// `dst_stride` for luma and `dst_stride / 2` for chroma.
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn pack_i420_contiguous(
    y: &[u8],
    stride_y: usize,
    u: &[u8],
    v: &[u8],
    stride_uv: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_stride: usize,
) {
    let cw = width / 2;
    let ch = height / 2;
    let dst_uv_stride = dst_stride / 2;
    let u_base = dst_stride * height;
    let v_base = u_base + dst_uv_stride * ch;
    debug_assert!(dst.len() >= v_base + dst_uv_stride * ch);
    for row in 0..height {
        dst[row * dst_stride..row * dst_stride + width]
            .copy_from_slice(&y[row * stride_y..row * stride_y + width]);
    }
    for row in 0..ch {
        dst[u_base + row * dst_uv_stride..u_base + row * dst_uv_stride + cw]
            .copy_from_slice(&u[row * stride_uv..row * stride_uv + cw]);
        dst[v_base + row * dst_uv_stride..v_base + row * dst_uv_stride + cw]
            .copy_from_slice(&v[row * stride_uv..row * stride_uv + cw]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_sps_pps_and_prepends_on_subsequent_idr_without_them() {
        let mut cache = H264ParamCache::default();
        // Frame 0: AUD + 4-byte SPS + 3-byte PPS + 4-byte IDR + trailing zero padding.
        let frame0 = [
            0, 0, 0, 1, 0x09, 0x10, // AUD (stripped)
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, // SPS
            0, 0, 1, 0x68, 0xee, 0x3c, // PPS
            0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x00, // IDR + trailing zero pad
        ];
        let mut out0 = Vec::new();
        assert_eq!(cache.write_normalized(&frame0, &mut out0), (true, true));
        assert_eq!(
            out0,
            vec![
                0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, // SPS
                0, 0, 0, 1, 0x68, 0xee, 0x3c, // PPS
                0, 0, 0, 1, 0x65, 0x88, 0x84, // IDR (trailing zeros stripped)
            ]
        );

        // Frame 1: P-frame (non-IDR) -> no SPS/PPS prepended, keyframe false.
        let frame1 = [0, 0, 0, 1, 0x41, 0x9a, 0x01];
        let mut out1 = Vec::new();
        assert_eq!(cache.write_normalized(&frame1, &mut out1), (true, false));
        assert_eq!(out1, vec![0, 0, 0, 1, 0x41, 0x9a, 0x01]);

        // Frame 2: forced IDR emitted with SPS only (missing PPS) -> canonical [SPS, PPS, IDR].
        let frame2 = [
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x29, // new SPS
            0, 0, 1, 0x65, 0xaa, 0xbb, // IDR
        ];
        let mut out2 = Vec::new();
        assert_eq!(cache.write_normalized(&frame2, &mut out2), (true, true));
        assert_eq!(
            out2,
            vec![
                0, 0, 0, 1, 0x67, 0x64, 0x00, 0x29, // new SPS first
                0, 0, 0, 1, 0x68, 0xee, 0x3c, // cached PPS second
                0, 0, 0, 1, 0x65, 0xaa, 0xbb, // IDR
            ]
        );
    }

    #[test]
    fn parameter_set_only_sample_caches_params_without_emitting_empty_delta() {
        let mut cache = H264ParamCache::default();
        let params_only = [
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, // SPS
            0, 0, 0, 1, 0x68, 0xee, 0x3c, // PPS
        ];
        let mut out = Vec::new();
        assert_eq!(
            cache.write_normalized(&params_only, &mut out),
            (false, false)
        );
        assert!(out.is_empty());

        let idr = [0, 0, 0, 1, 0x65, 0x11];
        assert_eq!(cache.write_normalized(&idr, &mut out), (true, true));
        assert_eq!(
            out,
            vec![
                0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, // SPS
                0, 0, 0, 1, 0x68, 0xee, 0x3c, // PPS
                0, 0, 0, 1, 0x65, 0x11, // IDR
            ]
        );
    }

    #[test]
    fn idr_without_any_sps_pps_is_not_reported_as_keyframe() {
        let mut cache = H264ParamCache::default();
        let idr = [0, 0, 0, 1, 0x65, 0x11];
        let mut out = Vec::new();
        assert_eq!(cache.write_normalized(&idr, &mut out), (true, false));
    }

    #[test]
    fn seeds_from_avcc_sequence_header_even_with_embedded_00_00_01() {
        let mut cache = H264ParamCache::default();
        // avcC where an SPS body contains `00 00 01` across a field boundary (must still parse as avcC).
        let avcc = [
            0x01, 0x64, 0x00, 0x28, 0xff, // header
            0xe1, 0x00, 0x04, 0x67, 0x64, 0x00, 0x01, // 1 SPS
            0x01, 0x00, 0x02, 0x68, 0xee, // 1 PPS
        ];
        cache.seed_sequence_header(&avcc);
        let idr = [0, 0, 0, 1, 0x65, 0x11];
        let mut out = Vec::new();
        assert_eq!(cache.write_normalized(&idr, &mut out), (true, true));
        assert_eq!(
            out,
            vec![
                0, 0, 0, 1, 0x67, 0x64, 0x00, 0x01, // SPS
                0, 0, 0, 1, 0x68, 0xee, // PPS
                0, 0, 0, 1, 0x65, 0x11, // IDR
            ]
        );
    }

    #[test]
    fn pack_i420_to_nv12_respects_padded_strides() {
        let y = [
            1, 2, 3, 4, 99, 99, // row 0 (stride 6, width 4)
            5, 6, 7, 8, 99, 99, // row 1
        ];
        let u = [10, 20, 99]; // stride 3, cw 2
        let v = [30, 40, 99];
        let mut dst = vec![0u8; 8 * 3]; // dst_stride 8, height 2 -> uv_base 16, total 24
        pack_i420_to_nv12(&y, 6, &u, &v, 3, 4, 2, &mut dst, 8);
        assert_eq!(&dst[0..4], &[1, 2, 3, 4]);
        assert_eq!(&dst[8..12], &[5, 6, 7, 8]);
        assert_eq!(&dst[16..20], &[10, 30, 20, 40]);
    }
}
