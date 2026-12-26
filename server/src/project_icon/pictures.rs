//! Making a small PNG out of a picture too big to publish: a project's large logo, or its app icon.

use std::io::Cursor;

/// The side of the PNG, the one a Space's uploaded logo is stored at.
const SIDE: u32 = 128;
/// The side of a photo, which as a PNG of [`SIDE`] would weigh on every list it travels with.
const PHOTO_SIDE: u32 = 72;
const LARGE_PNG_BYTES: usize = 24 * 1024;
/// What a decoded picture may measure and take, so a hostile file cannot exhaust memory.
const MAX_DECODE_SIDE: u32 = 4096;
const MAX_DECODE_ALLOC: u64 = 96 * 1024 * 1024;

/// `bytes` (PNG, JPEG, WebP or GIF) fitted whole inside a square PNG.
pub(super) fn small_png(bytes: &[u8]) -> Option<Vec<u8>> {
    shrunk(&reader(bytes)?.decode().ok()?.into_rgba8())
}

/// The same for a picture the user chose: a photo fills the square, cut at its longer ends
/// (CDXC:Icons 2026-12-25 in apps/desktop/src/app/native_sidebar/project_tile.rs). A see-through
/// picture is fitted whole.
pub(super) fn small_chosen_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut picture = reader(bytes)?.decode().ok()?.into_rgba8();
    if picture.pixels().all(|pixel| pixel.0[3] == u8::MAX) {
        let (width, height) = picture.dimensions();
        let side = width.min(height);
        let (left, top) = ((width - side) / 2, (height - side) / 2);
        picture = image::imageops::crop_imm(&picture, left, top, side, side).to_image();
    }
    shrunk(&picture)
}

fn shrunk(picture: &image::RgbaImage) -> Option<Vec<u8>> {
    let png = square_png(picture, SIDE)?;
    match png.len() > LARGE_PNG_BYTES {
        true => square_png(picture, PHOTO_SIDE),
        false => Some(png),
    }
}

fn square_png(picture: &image::RgbaImage, side: u32) -> Option<Vec<u8>> {
    let (width, height) = picture.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let scale = side as f32 / width.max(height) as f32;
    let fit = |length: u32| ((length as f32 * scale).round() as u32).clamp(1, side);
    let (wide, high) = (fit(width), fit(height));
    let small = image::imageops::resize(picture, wide, high, image::imageops::FilterType::Lanczos3);
    let mut square = image::RgbaImage::new(side, side);
    image::imageops::overlay(
        &mut square,
        &small,
        i64::from((side - wide) / 2),
        i64::from((side - high) / 2),
    );
    let mut png = Vec::new();
    square
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

/// Whether `bytes` is a square picture that can be read to its end.
pub(super) fn is_whole_square(bytes: &[u8]) -> bool {
    reader(bytes)
        .and_then(|reader| reader.decode().ok())
        .is_some_and(|picture| picture.width() == picture.height())
}

/// The width a picture claims, read from its header.
pub(super) fn width(bytes: &[u8]) -> Option<u32> {
    dimensions(bytes).map(|(width, _)| width)
}

/// The width and height a picture claims.
pub(super) fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    reader(bytes)?.into_dimensions().ok()
}

fn reader(bytes: &[u8]) -> Option<image::ImageReader<Cursor<&[u8]>>> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    Some(reader)
}

/// The PNG inside a macOS `.icns` file that is the smallest of at least [`SIDE`] pixels, else its
/// largest. An `.icns` is a list of pictures, each with a four letter type and its length; the ones
/// that are not PNGs (JPEG 2000, the old run-length ones) are passed over.
pub(super) fn icns_png(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.get(..4)? != b"icns" {
        return None;
    }
    let mut pictures = Vec::new();
    let mut at = 8usize;
    while let Some(head) = bytes.get(at..at + 8) {
        let length = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let Some(picture) = at
            .checked_add(length)
            .and_then(|end| bytes.get(at + 8..end))
        else {
            break;
        };
        if picture.starts_with(b"\x89PNG\r\n\x1a\n") {
            if let Some(width) = width(picture) {
                pictures.push((width, picture));
            }
        }
        at += length;
    }
    best_size(pictures)
}

/// Of pictures with their widths, the smallest that is sharp enough, else the largest.
pub(super) fn best_size<T>(mut pictures: Vec<(u32, T)>) -> Option<T> {
    pictures.sort_by_key(|(width, _)| *width);
    let at = pictures
        .iter()
        .position(|(width, _)| *width >= SIDE)
        .or_else(|| pictures.len().checked_sub(1))?;
    Some(pictures.swap_remove(at).1)
}
