//! Cuts a part of the screen out of its picture, with what was drawn on it.

use std::fmt::Write as _;

use gpui::{Bounds, Pixels, Point};
use image::RgbaImage;

use super::drawing::{Shape, Tool};
use crate::app::ghostex_capture::editor::export::{arrow_head, draw_svg};

/// The pen, in points.
pub(super) const PEN: f32 = 4.0;
pub(super) const ARROW_HEAD: f32 = 20.0;
pub(super) const CORNER: f32 = 4.0;
pub(super) const INK: u32 = 0xff3b30;
/// A mark's number, in points.
pub(super) const NUMBER: f32 = 22.0;
pub(super) const NUMBER_TEXT: f32 = 13.0;

/// `part` of `shot`, a picture of `shot_of`, all in points of the same screen.
fn crop(shot: &RgbaImage, shot_of: Bounds<Pixels>, part: Bounds<Pixels>) -> RgbaImage {
    let scale = shot.width() as f32 / f32::from(shot_of.size.width).max(1.0);
    let device = |value: Pixels| (f32::from(value) * scale).round().max(0.0) as u32;
    let at = part.origin - shot_of.origin;
    image::imageops::crop_imm(
        shot,
        device(at.x),
        device(at.y),
        device(part.size.width).max(1),
        device(part.size.height).max(1),
    )
    .to_image()
}

/// `part` as an agent gets it: with `marks`, and their numbers.
pub(super) fn cut(
    shot: &RgbaImage,
    shot_of: Bounds<Pixels>,
    part: Bounds<Pixels>,
    marks: &[(u32, Shape)],
) -> RgbaImage {
    let mut picture = crop(shot, shot_of, part);
    draw(&mut picture, part, marks, PEN, true);
    picture
}

/// The same for the card: at most `most` big, and with lines that can still be seen.
pub(super) fn small(
    shot: &RgbaImage,
    shot_of: Bounds<Pixels>,
    part: Bounds<Pixels>,
    marks: &[(u32, Shape)],
    most: (f32, f32),
    scale: f32,
) -> RgbaImage {
    let mut picture = shrink(&crop(shot, shot_of, part), most, scale);
    let shrunk = f32::from(part.size.width) * scale / picture.width() as f32;
    draw(&mut picture, part, marks, (1.8 * shrunk).max(PEN), false);
    picture
}

/// `picture` in its own shape, at most `most` points big.
pub(super) fn shrink(picture: &RgbaImage, most: (f32, f32), scale: f32) -> RgbaImage {
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let share = (most.0 * scale / width).min(most.1 * scale / height);
    let extent = |value: f32| ((value * share).round() as u32).max(1);
    image::imageops::thumbnail(picture, extent(width), extent(height))
}

/// Draws `marks` on `picture`, which shows `part`, `pen` points thick.
fn draw(
    picture: &mut RgbaImage,
    part: Bounds<Pixels>,
    marks: &[(u32, Shape)],
    pen: f32,
    numbers: bool,
) {
    if marks.is_empty() {
        return;
    }
    let (width, height) = picture.dimensions();
    let scale = width as f32 / f32::from(part.size.width).max(1.0);
    let at = |place: Point<Pixels>| {
        let place = place - part.origin;
        (f32::from(place.x) * scale, f32::from(place.y) * scale)
    };
    let (stroke, ink) = (pen * scale, format!("#{INK:06x}"));
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">"#
    );
    for (_, shape) in marks {
        let (from, to) = (at(shape.from), at(shape.to));
        let line = |svg: &mut String, to: (f32, f32)| {
            let _ = write!(
                svg,
                r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{ink}" stroke-width="{stroke}" stroke-linecap="round"/>"#,
                from.0, from.1, to.0, to.1
            );
        };
        match shape.tool {
            Tool::Arrow => {
                let (head, end) = arrow_head(from, to, ARROW_HEAD * stroke / PEN);
                line(&mut svg, end);
                let [a, b, c] = head;
                let _ = write!(
                    svg,
                    r#"<polygon points="{},{} {},{} {},{}" fill="{ink}"/>"#,
                    a.0, a.1, b.0, b.1, c.0, c.1
                );
            }
            Tool::Line => line(&mut svg, to),
            Tool::Box | Tool::Area => {
                let _ = write!(
                    svg,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="none" stroke="{ink}" stroke-width="{stroke}"/>"#,
                    from.0.min(to.0),
                    from.1.min(to.1),
                    (to.0 - from.0).abs(),
                    (to.1 - from.1).abs(),
                    CORNER * scale
                );
            }
        }
    }
    for (number, shape) in marks.iter().filter(|_| numbers) {
        let high = NUMBER * scale;
        let wide = if *number > 9 { high * 1.3 } else { high };
        let (x, y) = at(shape.number_at());
        // The whole number is on the picture.
        let x = x.clamp(wide / 2.0, (width as f32 - wide / 2.0).max(wide / 2.0));
        let y = y.clamp(high / 2.0, (height as f32 - high / 2.0).max(high / 2.0));
        let _ = write!(
            svg,
            r##"<rect x="{}" y="{}" width="{wide}" height="{high}" rx="{}" fill="{ink}"/><text x="{x}" y="{}" text-anchor="middle" font-family="Inter, Helvetica Neue, Segoe UI, Arial, sans-serif" font-weight="700" font-size="{}" fill="#ffffff">{number}</text>"##,
            x - wide / 2.0,
            y - high / 2.0,
            high / 2.0,
            y + NUMBER_TEXT * scale * 0.36,
            NUMBER_TEXT * scale,
        );
    }
    svg.push_str("</svg>");
    draw_svg(picture, &svg);
}
