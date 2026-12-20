//! Draws the tray icon: the Ghostex flower in one colour, and on Windows and the Linux tray a
//! badge in its corner holding the number of working agents.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

/// The seven-petal flower of `apps/desktop/assets/titlebar/ghostex.svg` (24 by 24), the same
/// drawing as the phone's status bar icon.
const FLOWER: &str = "M12.37,2.03L11.63,2.03L11.21,2.16L10.60,2.51L10.15,2.93L9.80,3.41L9.51,3.99L9.35,4.47L9.18,5.28L9.22,6.63L9.35,7.27L9.60,8.07L10.44,9.75L11.37,11.16L11.69,11.55L11.82,11.29L12.37,9.49L12.98,8.11L13.79,6.79L14.82,5.66L14.78,5.05L14.59,4.25L14.40,3.76L14.08,3.22L13.40,2.51L12.79,2.16zM3.84,5.95L3.59,6.37L3.43,6.92L3.39,7.62L3.46,8.04L3.72,8.81L3.94,9.23L4.36,9.81L4.94,10.39L5.87,11.03L6.61,11.39L7.45,11.68L9.18,12.00L10.73,12.13L11.15,12.10L10.18,10.68L9.35,9.17L8.77,7.62L8.61,6.88L8.54,6.08L8.44,5.95L7.99,5.66L7.19,5.28L6.16,5.05L5.61,5.05L4.97,5.18L4.33,5.50zM20.25,6.08L19.80,5.60L19.58,5.44L18.93,5.15L18.39,5.05L17.55,5.08L17.00,5.21L16.23,5.53L15.56,5.95L15.04,6.37L14.53,6.92L13.79,8.01L13.05,9.68L12.47,11.61L12.63,11.61L13.43,11.26L14.62,10.84L16.07,10.49L17.49,10.33L18.51,10.36L18.77,10.42L19.09,10.36L19.87,9.52L20.19,9.01L20.48,8.30L20.61,7.62L20.61,7.14L20.54,6.76zM12.92,12.29L13.05,12.42L14.49,13.22L15.72,14.09L17.04,15.35L17.42,15.83L17.87,16.60L18.06,16.70L18.61,16.76L19.51,16.73L20.48,16.47L21.09,16.15L21.70,15.60L21.93,15.28L22.12,14.80L22.18,14.48L22.15,13.80L21.99,13.29L21.60,12.64L21.22,12.23L20.64,11.77L19.99,11.42L19.09,11.10L18.29,10.97L17.23,10.97L16.49,11.07L15.75,11.23L14.62,11.58zM1.85,14.67L1.98,15.09L2.30,15.60L2.91,16.15L3.52,16.47L4.13,16.67L4.84,16.76L5.39,16.76L6.13,16.67L7.19,16.31L7.99,15.89L8.57,15.51L9.99,14.28L11.02,13.19L11.24,12.87L11.12,12.80L10.05,12.77L8.86,12.64L7.35,12.32L6.03,11.87L5.20,11.42L4.87,11.16L4.68,11.16L4.01,11.42L3.36,11.77L2.81,12.19L2.40,12.64L2.14,13.03L1.88,13.67L1.82,14.03zM12.63,13.06L12.88,14.83L12.95,16.83L12.82,18.18L12.66,18.88L12.40,19.56L12.40,19.75L12.98,20.62L13.50,21.14L14.04,21.52L14.72,21.84L15.27,21.97L15.84,21.97L16.33,21.84L16.81,21.59L17.29,21.14L17.45,20.91L17.74,20.27L17.87,19.69L17.90,18.98L17.81,18.24L17.49,17.24L17.26,16.79L16.81,16.12L15.91,15.15L14.40,14.03L12.92,13.16zM11.89,13.32L10.15,15.12L9.35,15.80L8.19,16.57L7.38,16.95L6.61,17.18L6.51,17.28L6.32,17.76L6.13,18.63L6.10,19.34L6.16,19.88L6.29,20.36L6.55,20.91L6.71,21.14L7.29,21.65L7.83,21.91L8.16,21.97L8.96,21.94L9.44,21.78L9.96,21.52L10.50,21.14L11.15,20.46L11.63,19.72L11.89,19.14L12.14,18.27L12.31,16.95L12.21,15.06L11.98,13.54z";

/// Bold digits of JetBrains Mono (SIL OFL 1.1), the subset the app already ships.
const DIGITS_FONT: &[u8] = include_bytes!("../assets/JetBrainsMonoNerdFont-Bold-Digits.ttf");

/// A drawn icon: straight (not premultiplied) RGBA, row by row.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The text a badge shows for `count` working agents: two digits at most, which is all a 16 pixel
/// icon has room for (the bundled font has digits only).
pub fn count_label(count: u32) -> String {
    count.min(99).to_string()
}

fn flower_path(size: f32) -> Option<tiny_skia::Path> {
    let scale = size / 24.0;
    let mut builder = PathBuilder::new();
    let mut command = 'M';
    let mut numbers = Vec::with_capacity(2);
    let mut token = String::new();
    let flush = |token: &mut String, numbers: &mut Vec<f32>| {
        if !token.is_empty() {
            numbers.push(token.parse::<f32>().unwrap_or(0.0));
            token.clear();
        }
    };
    let emit = |numbers: &mut Vec<f32>, command: &mut char, builder: &mut PathBuilder| {
        if numbers.len() == 2 {
            let (x, y) = (numbers[0] * scale, numbers[1] * scale);
            if *command == 'M' {
                builder.move_to(x, y);
                *command = 'L';
            } else {
                builder.line_to(x, y);
            }
            numbers.clear();
        }
    };
    for ch in FLOWER.chars() {
        match ch {
            'M' | 'L' | 'z' | 'Z' => {
                flush(&mut token, &mut numbers);
                emit(&mut numbers, &mut command, &mut builder);
                if ch == 'z' || ch == 'Z' {
                    builder.close();
                } else {
                    command = ch;
                }
            }
            ',' => {
                flush(&mut token, &mut numbers);
                emit(&mut numbers, &mut command, &mut builder);
            }
            _ => token.push(ch),
        }
    }
    flush(&mut token, &mut numbers);
    emit(&mut numbers, &mut command, &mut builder);
    builder.finish()
}

fn pill(x: f32, y: f32, w: f32, h: f32) -> Option<tiny_skia::Path> {
    let r = h / 2.0;
    let mut b = PathBuilder::new();
    if w <= h {
        b.push_circle(x + w / 2.0, y + r, r);
        return b.finish();
    }
    b.move_to(x + r, y);
    b.line_to(x + w - r, y);
    b.quad_to(x + w, y, x + w, y + r);
    b.quad_to(x + w, y + h, x + w - r, y + h);
    b.line_to(x + r, y + h);
    b.quad_to(x, y + h, x, y + r);
    b.quad_to(x, y, x + r, y);
    b.close();
    b.finish()
}

fn paint(rgb: [u8; 3]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
    paint.anti_alias = true;
    paint
}

fn clear_paint() -> Paint<'static> {
    let mut paint = Paint::default();
    paint.blend_mode = tiny_skia::BlendMode::Clear;
    paint.anti_alias = true;
    paint
}

/// The flower alone, `size` pixels square (macOS shows the count as text beside it).
#[cfg(target_os = "macos")]
pub fn flower(size: u32, rgb: [u8; 3]) -> Rgba {
    draw(size, rgb, None)
}

/// The flower with `count` in a badge at its bottom right; no badge while nothing is working.
pub fn flower_with_badge(size: u32, rgb: [u8; 3], count: u32) -> Rgba {
    draw(size, rgb, (count > 0).then(|| count_label(count)))
}

fn draw(size: u32, rgb: [u8; 3], badge: Option<String>) -> Rgba {
    let mut pixmap = Pixmap::new(size, size).expect("icon size is not zero");
    let s = size as f32;
    if let Some(path) = flower_path(s) {
        pixmap.fill_path(
            &path,
            &paint(rgb),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    if let Some(text) = badge {
        draw_badge(&mut pixmap, s, rgb, &text);
    }
    to_straight(pixmap)
}

fn draw_badge(pixmap: &mut Pixmap, s: f32, rgb: [u8; 3], text: &str) {
    let font = FontRef::try_from_slice(DIGITS_FONT).expect("bundled font parses");
    let bh = (s * 0.56).round().max(7.0);
    let mut px = bh * 0.86;
    let text_width = |px: f32| {
        let scaled = font.as_scaled(PxScale::from(px));
        text.chars()
            .map(|ch| scaled.h_advance(font.glyph_id(ch)))
            .sum::<f32>()
    };
    let bw = s.min(bh.max((text_width(px) + bh * 0.42).ceil()));
    // Three digits squeeze into the widest badge the icon has room for.
    while text_width(px) > bw - bh * 0.2 && px > 4.0 {
        px -= 0.5;
    }
    let (bx, by) = (s - bw, s - bh);
    let ring = (s / 16.0).max(1.0);
    if let Some(path) = pill(bx - ring, by - ring, bw + 2.0 * ring, bh + 2.0 * ring) {
        pixmap.fill_path(
            &path,
            &clear_paint(),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    if let Some(path) = pill(bx, by, bw, bh) {
        pixmap.fill_path(
            &path,
            &paint(rgb),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    // The digits are cut out of the badge, so the bar shows through them.
    let scaled = font.as_scaled(PxScale::from(px));
    let width = text_width(px);
    let ascent = scaled.ascent();
    let descent = scaled.descent();
    let mut pen = bx + (bw - width) / 2.0;
    // Digits sit on the baseline and reach about 0.73 of the font size up.
    let digit_height = px * 0.73;
    let baseline = by + (bh + digit_height) / 2.0;
    let _ = (ascent, descent);
    let stride = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    let data = pixmap.data_mut();
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        let glyph = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(pen, baseline));
        pen += scaled.h_advance(id);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                let x = bounds.min.x as i32 + gx as i32;
                let y = bounds.min.y as i32 + gy as i32;
                if x < 0 || y < 0 || x >= stride || y >= height {
                    return;
                }
                let keep = 1.0 - coverage.clamp(0.0, 1.0);
                let index = ((y * stride + x) * 4) as usize;
                for channel in &mut data[index..index + 4] {
                    *channel = (*channel as f32 * keep).round() as u8;
                }
            });
        }
    }
}

fn to_straight(pixmap: Pixmap) -> Rgba {
    let (width, height) = (pixmap.width(), pixmap.height());
    let mut pixels = pixmap.take();
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = pixel[3];
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel =
                    ((*channel as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8;
            }
        }
    }
    Rgba {
        width,
        height,
        pixels,
    }
}

/// `icon` with Broadcast mode's red dot in its top left corner, the same red as the app's
/// Broadcasting pill.
pub fn with_broadcast_dot(mut icon: Rgba) -> Rgba {
    let size = icon.width.min(icon.height) as f32;
    let radius = (size * 0.2).max(2.5);
    let centre = radius;
    for y in 0..icon.height {
        for x in 0..icon.width {
            let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
            if dx * dx + dy * dy <= radius * radius {
                let at = ((y * icon.width + x) * 4) as usize;
                icon.pixels[at..at + 4].copy_from_slice(&[0xef, 0x44, 0x44, 0xff]);
            }
        }
    }
    icon
}

/// The icon as a PNG file (the Linux tray and the screenshots use it).
pub fn png(icon: &Rgba) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, icon.width, icon.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(&icon.pixels);
        }
    }
    out
}
