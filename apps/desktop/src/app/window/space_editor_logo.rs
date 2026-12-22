//! A Space's uploaded logo: the picture the user picks, pastes or drops in the Space editor, shrunk to a small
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
    "That is not a picture Ghostex can use. Use a PNG, JPEG, WebP, GIF or SVG file.";
pub(crate) const LOGO_TOO_LARGE: &str = "That picture is too large. Use one under 8 MB.";

/// The logo for the picture at `path`, as a PNG data URL, or the sentence to show the user.
pub(crate) fn space_logo_from_path(path: &Path) -> Result<String, &'static str> {
    let file = std::fs::metadata(path).map_err(|_| LOGO_UNREADABLE)?;
    // A folder or a pipe can be dropped too, and reading a pipe would never end.
    if !file.is_file() {
        return Err(LOGO_UNREADABLE);
    }
    if file.len() > MAX_FILE_BYTES {
        return Err(LOGO_TOO_LARGE);
    }
    let bytes = std::fs::read(path).map_err(|_| LOGO_UNREADABLE)?;
    space_logo_from_bytes(&bytes)
}

/// The logo for a picture on the clipboard, held to the same size as a file. A bitmap or TIFF there
/// is the clipboard's own uncompressed copy (every Windows screenshot), so its byte count says
/// nothing about the picture; the decode limits below still hold.
pub(crate) fn space_logo_from_clipboard(image: &gpui::Image) -> Result<String, &'static str> {
    let uncompressed = matches!(
        image.format(),
        gpui::ImageFormat::Bmp | gpui::ImageFormat::Tiff
    );
    if !uncompressed && image.bytes().len() as u64 > MAX_FILE_BYTES {
        return Err(LOGO_TOO_LARGE);
    }
    space_logo_from_bytes(image.bytes())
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Image, ImageFormat};

    fn picture(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            width,
            height,
            image::Rgb([200, 40, 40]),
        ))
        .write_to(&mut bytes, format)
        .expect("encoded");
        bytes.into_inner()
    }

    fn pasted(format: ImageFormat, bytes: Vec<u8>) -> Result<String, &'static str> {
        space_logo_from_clipboard(&Image::from_bytes(format, bytes))
    }

    #[test]
    fn a_pasted_picture_becomes_the_same_logo_as_an_uploaded_one() {
        let png = picture(image::ImageFormat::Png, 640, 360);
        let folder = std::env::temp_dir().join(format!("space-logo-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let file = folder.join("logo.png");
        std::fs::write(&file, &png).expect("file");
        let uploaded = space_logo_from_path(&file);
        let dropped_folder = space_logo_from_path(&folder);
        std::fs::remove_dir_all(&folder).expect("removed");
        assert!(ghostex_gx_protocol::is_space_logo(
            uploaded.as_ref().expect("logo")
        ));
        assert_eq!(pasted(ImageFormat::Png, png), uploaded);
        assert_eq!(dropped_folder, Err(LOGO_UNREADABLE));
    }

    #[test]
    fn a_pasted_picture_is_checked_like_a_file() {
        assert_eq!(
            pasted(ImageFormat::Png, b"not a picture".to_vec()),
            Err(LOGO_UNREADABLE)
        );
        let too_large = vec![0; MAX_FILE_BYTES as usize + 1];
        assert_eq!(pasted(ImageFormat::Png, too_large), Err(LOGO_TOO_LARGE));
        // A 1440p screenshot as Windows puts it on the clipboard: over the limit only because it
        // is not compressed.
        let screenshot = picture(image::ImageFormat::Bmp, 2560, 1440);
        assert!(screenshot.len() as u64 > MAX_FILE_BYTES);
        assert!(pasted(ImageFormat::Bmp, screenshot).is_ok());
    }
}
