//! A Space's uploaded logo: the picture the user picks in the Space editor, shrunk to a small
//! square PNG data URL, the one shape gxserver stores and every client draws (gx-protocol
//! `is_space_logo`, CDXC:Spaces 2026-12-07 DECISION there).
//!
//! The Space editor includes this file by path (`space_editor_modal.rs`), so the native-modal
//! demo, which compiles the editor on its own, builds it too.

use base64::Engine as _;
use std::io::Cursor;
use std::path::Path;

/// The side of the stored square, in pixels: four times the tile's 20pt logo, so it stays sharp at
/// a 2x display and the sidebar's zoom.
const LOGO_SIDE: u32 = 128;
/// Smaller sides tried when a busy picture still encodes past the size gxserver accepts.
const FALLBACK_SIDES: [u32; 2] = [96, 64];
/// The largest file the editor reads.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// What a decoded picture may take, so a huge image cannot exhaust memory.
const MAX_DECODE_SIDE: u32 = 8192;
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;

/// What the editor tells the user when a file cannot become a logo.
pub(crate) const LOGO_UNREADABLE: &str =
    "That file is not a picture Ghostex can use. Pick a PNG, JPEG, WebP, GIF or SVG file.";
pub(crate) const LOGO_TOO_LARGE: &str = "That file is too large. Pick a picture under 8 MB.";

/// The logo for the picture at `path`, as a PNG data URL, or the sentence to show the user.
pub(crate) fn space_logo_from_path(path: &Path) -> Result<String, &'static str> {
    let size = std::fs::metadata(path).map_err(|_| LOGO_UNREADABLE)?.len();
    if size > MAX_FILE_BYTES {
        return Err(LOGO_TOO_LARGE);
    }
    let bytes = std::fs::read(path).map_err(|_| LOGO_UNREADABLE)?;
    space_logo_from_bytes(&bytes)
}

/// The logo for a picture's bytes (PNG, JPEG, WebP, GIF, BMP, TIFF or SVG).
pub(crate) fn space_logo_from_bytes(bytes: &[u8]) -> Result<String, &'static str> {
    let picture = if looks_like_svg(bytes) {
        svg_picture(bytes)
    } else {
        raster_picture(bytes)
    }
    .ok_or(LOGO_UNREADABLE)?;
    for side in std::iter::once(LOGO_SIDE).chain(FALLBACK_SIDES) {
        let png = square_png(&picture, side).ok_or(LOGO_UNREADABLE)?;
        let url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        );
        if ghostex_gx_protocol::is_space_logo(&url) {
            return Ok(url);
        }
    }
    Err(LOGO_UNREADABLE)
}

/// The PNG bytes inside a logo data URL, for the editor's preview.
pub(crate) fn space_logo_png(url: &str) -> Option<Vec<u8>> {
    let payload = url.strip_prefix("data:image/png;base64,")?;
    base64::engine::general_purpose::STANDARD
        .decode(payload)
        .ok()
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    head.contains("<svg")
}

fn raster_picture(bytes: &[u8]) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    Some(reader.decode().ok()?.to_rgba8())
}

/// An SVG drawn at the stored side, its longer edge filling it.
fn svg_picture(bytes: &[u8]) -> Option<image::RgbaImage> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).ok()?;
    let natural = tree.size();
    let scale = LOGO_SIDE as f32 / natural.width().max(natural.height()).max(1.0);
    let width = (natural.width() * scale).round().max(1.0) as u32;
    let height = (natural.height() * scale).round().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for pixel in pixmap.pixels() {
        let color = pixel.demultiply();
        rgba.extend_from_slice(&[color.red(), color.green(), color.blue(), color.alpha()]);
    }
    image::RgbaImage::from_raw(width, height, rgba)
}

/// `picture` fitted inside a transparent `side` square, centred, as PNG bytes.
fn square_png(picture: &image::RgbaImage, side: u32) -> Option<Vec<u8>> {
    let (width, height) = picture.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let scale = side as f32 / width.max(height) as f32;
    let fitted_width = ((width as f32 * scale).round() as u32).clamp(1, side);
    let fitted_height = ((height as f32 * scale).round() as u32).clamp(1, side);
    let fitted = image::imageops::resize(
        picture,
        fitted_width,
        fitted_height,
        image::imageops::FilterType::Lanczos3,
    );
    let mut canvas = image::RgbaImage::new(side, side);
    image::imageops::overlay(
        &mut canvas,
        &fitted,
        i64::from((side - fitted_width) / 2),
        i64::from((side - fitted_height) / 2),
    );
    let mut png = Vec::new();
    canvas
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}
