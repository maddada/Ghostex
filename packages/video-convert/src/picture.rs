//! Decoded pictures from the platform decoders, turned into upright I420 for the encoder and
//! into JPEG thumbnails.

use crate::vp9::I420;

/// An upright I420 picture with tightly packed planes.
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

/// How far clockwise a picture must turn to stand upright: 0, 90, 180 or 270.
pub(crate) fn rotation_from_degrees(degrees: f64) -> u32 {
    (((degrees / 90.0).round() as i64).rem_euclid(4) * 90) as u32
}

impl Picture {
    /// From NV12 (a Y plane and an interleaved UV plane, as AVFoundation's `420v` and Media
    /// Foundation's NV12 hand them out), turned `rotation` degrees clockwise.
    pub(crate) fn from_nv12(
        width: u32,
        height: u32,
        y: &[u8],
        y_stride: usize,
        uv: &[u8],
        uv_stride: usize,
        rotation: u32,
    ) -> Option<Self> {
        let (w, h) = ((width / 2 * 2) as usize, (height / 2 * 2) as usize);
        if w == 0
            || h == 0
            || y.len() < y_stride * (h - 1) + w
            || uv.len() < uv_stride * (h / 2 - 1) + w
        {
            return None;
        }
        let (cw, ch) = (w / 2, h / 2);
        let (out_w, out_h) = if rotation % 180 == 90 { (h, w) } else { (w, h) };
        let mut picture = Self {
            width: out_w as u32,
            height: out_h as u32,
            y: vec![0; out_w * out_h],
            u: vec![0; (out_w / 2) * (out_h / 2)],
            v: vec![0; (out_w / 2) * (out_h / 2)],
        };
        for row in 0..h {
            let line = &y[row * y_stride..row * y_stride + w];
            for (column, value) in line.iter().enumerate() {
                let (x, y) = turn(column, row, w, h, rotation);
                picture.y[y * out_w + x] = *value;
            }
        }
        let out_cw = out_w / 2;
        for row in 0..ch {
            let line = &uv[row * uv_stride..row * uv_stride + cw * 2];
            for column in 0..cw {
                let (x, y) = turn(column, row, cw, ch, rotation);
                picture.u[y * out_cw + x] = line[column * 2];
                picture.v[y * out_cw + x] = line[column * 2 + 1];
            }
        }
        Some(picture)
    }

    pub(crate) fn planes(&self) -> I420<'_> {
        let chroma = (self.width / 2) as usize;
        I420 {
            y: &self.y,
            y_stride: self.width as usize,
            u: &self.u,
            u_stride: chroma,
            v: &self.v,
            v_stride: chroma,
        }
    }

    /// The picture as a JPEG at most 960 pixels wide (BT.601 limited range, what phone and screen
    /// recordings use).
    pub(crate) fn jpeg(&self) -> Option<Vec<u8>> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for row in 0..h {
            for column in 0..w {
                let luma = (self.y[row * w + column] as f32 - 16.0) * 1.164;
                let chroma = (row / 2) * (w / 2) + (column / 2).min(w / 2 - 1);
                let cb = self.u[chroma] as f32 - 128.0;
                let cr = self.v[chroma] as f32 - 128.0;
                rgb.push((luma + 1.596 * cr).clamp(0.0, 255.0) as u8);
                rgb.push((luma - 0.392 * cb - 0.813 * cr).clamp(0.0, 255.0) as u8);
                rgb.push((luma + 2.017 * cb).clamp(0.0, 255.0) as u8);
            }
        }
        let mut image = image::RgbImage::from_raw(self.width, self.height, rgb)?;
        if self.width > 960 {
            let height = (self.height as u64 * 960 / self.width as u64).max(1) as u32;
            image =
                image::imageops::resize(&image, 960, height, image::imageops::FilterType::Triangle);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 82)
            .encode_image(&image)
            .ok()?;
        Some(jpeg)
    }
}

/// Where pixel (`x`, `y`) of a `w` × `h` plane lands once the plane turns `rotation` degrees
/// clockwise.
fn turn(x: usize, y: usize, w: usize, h: usize, rotation: u32) -> (usize, usize) {
    match rotation {
        90 => (h - 1 - y, x),
        180 => (w - 1 - x, h - 1 - y),
        270 => (y, w - 1 - x),
        _ => (x, y),
    }
}
