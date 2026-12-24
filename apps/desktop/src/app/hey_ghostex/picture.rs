//! One circled part of the screen as a picture, with the circle drawn on it.

use gpui::{Bounds, Pixels, Point, point, px, size};
use image::RgbaImage;

/// The pen, in points.
pub(super) const PEN: f32 = 4.0;
pub(super) const INK: u32 = 0xff3b30;
/// Kept around a circle, so it is clear where on the screen it was.
const AROUND: f32 = 56.0;
/// The least of the screen a picture shows.
const LEAST: (f32, f32) = (480.0, 320.0);

/// The box around `strokes`.
pub(super) fn around(strokes: &[Vec<Point<Pixels>>]) -> Option<Bounds<Pixels>> {
    let mut points = strokes.iter().flatten();
    let first = *points.next()?;
    let (from, to) = points.fold((first, first), |(from, to), at| {
        (
            point(from.x.min(at.x), from.y.min(at.y)),
            point(to.x.max(at.x), to.y.max(at.y)),
        )
    });
    Some(Bounds::from_corners(from, to))
}

/// The part of a screen of `screen` points to show for `circle`: at least `least`, `margin` around
/// it, and inside the screen.
fn part(
    circle: Bounds<Pixels>,
    screen: gpui::Size<Pixels>,
    margin: f32,
    least: (f32, f32),
) -> Bounds<Pixels> {
    let width = (circle.size.width + px(2.0 * margin))
        .max(px(least.0))
        .min(screen.width);
    let height = (circle.size.height + px(2.0 * margin))
        .max(px(least.1))
        .min(screen.height);
    let center = circle.center();
    let x = (center.x - width / 2.0).clamp(px(0.0), screen.width - width);
    let y = (center.y - height / 2.0).clamp(px(0.0), screen.height - height);
    Bounds::new(point(x, y), size(width, height))
}

/// Cuts the circled part out of `shot`, a picture of a screen of `screen` points.
pub(super) fn cut(
    shot: &RgbaImage,
    screen: gpui::Size<Pixels>,
    strokes: &[Vec<Point<Pixels>>],
) -> Option<RgbaImage> {
    let part = part(around(strokes)?, screen, AROUND, LEAST);
    Some(cut_part(shot, screen, strokes, part, PEN))
}

/// The small picture on the card, in its shape.
pub(super) fn preview(
    shot: &RgbaImage,
    screen: gpui::Size<Pixels>,
    strokes: &[Vec<Point<Pixels>>],
    shape: (f32, f32),
    scale: f32,
) -> Option<RgbaImage> {
    let circle = around(strokes)?;
    let mut width = f32::from(circle.size.width + px(70.0)).max(170.0);
    let mut height = width * shape.1 / shape.0;
    let least = f32::from(circle.size.height + px(50.0));
    if height < least {
        height = least;
        width = height * shape.0 / shape.1;
    }
    let part = part(circle, screen, 0.0, (width, height));
    // Drawn thicker: the picture is shrunk.
    let shrunk = f32::from(part.size.width) / shape.0;
    let picture = cut_part(shot, screen, strokes, part, (1.6 * shrunk).max(PEN));
    Some(image::imageops::resize(
        &picture,
        (shape.0 * scale).round() as u32,
        (shape.1 * scale).round() as u32,
        image::imageops::FilterType::Triangle,
    ))
}

/// `picture`, a whole circled part, as small as the card shows it: its middle, in the card's shape.
pub(super) fn small(picture: &RgbaImage, shape: (f32, f32), scale: f32) -> RgbaImage {
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let share = (width / shape.0).min(height / shape.1);
    let (wide, high) = (shape.0 * share, shape.1 * share);
    let part = image::imageops::crop_imm(
        picture,
        ((width - wide) / 2.0) as u32,
        ((height - high) / 2.0) as u32,
        (wide as u32).max(1),
        (high as u32).max(1),
    )
    .to_image();
    image::imageops::resize(
        &part,
        (shape.0 * scale).round() as u32,
        (shape.1 * scale).round() as u32,
        image::imageops::FilterType::Triangle,
    )
}

fn cut_part(
    shot: &RgbaImage,
    screen: gpui::Size<Pixels>,
    strokes: &[Vec<Point<Pixels>>],
    part: Bounds<Pixels>,
    pen: f32,
) -> RgbaImage {
    let scale = shot.width() as f32 / f32::from(screen.width);
    let device = |value: Pixels| (f32::from(value) * scale).round() as u32;
    let mut picture = image::imageops::crop_imm(
        shot,
        device(part.left()),
        device(part.top()),
        device(part.size.width).max(1),
        device(part.size.height).max(1),
    )
    .to_image();
    for stroke in strokes {
        let points: Vec<(f32, f32)> = stroke
            .iter()
            .map(|at| {
                (
                    f32::from(at.x - part.left()) * scale,
                    f32::from(at.y - part.top()) * scale,
                )
            })
            .collect();
        draw(&mut picture, &points, pen * scale / 2.0);
    }
    picture
}

/// Draws a line `radius` thick to each side through `points`, with smooth edges.
fn draw(picture: &mut RgbaImage, points: &[(f32, f32)], radius: f32) {
    let ink = [(INK >> 16) as u8, (INK >> 8) as u8, INK as u8];
    let (width, height) = picture.dimensions();
    // How much of each pixel the line covers: drawn at once, so where it crosses itself is no darker.
    let mut covered = vec![0u8; width as usize * height as usize];
    for pair in points.windows(2) {
        let [(ax, ay), (bx, by)] = [pair[0], pair[1]];
        let reach = radius + 1.0;
        let from = |a: f32, b: f32| (a.min(b) - reach).max(0.0) as u32;
        let to = |a: f32, b: f32, end: u32| ((a.max(b) + reach).max(0.0) as u32 + 1).min(end);
        let (dx, dy) = (bx - ax, by - ay);
        let length = (dx * dx + dy * dy).max(f32::EPSILON);
        for y in from(ay, by)..to(ay, by, height) {
            for x in from(ax, bx)..to(ax, bx, width) {
                let (px, py) = (x as f32 + 0.5 - ax, y as f32 + 0.5 - ay);
                let along = ((px * dx + py * dy) / length).clamp(0.0, 1.0);
                let away = (px - along * dx).hypot(py - along * dy);
                let cover = ((radius + 0.5 - away).clamp(0.0, 1.0) * 255.0) as u8;
                let at = &mut covered[(y * width + x) as usize];
                *at = (*at).max(cover);
            }
        }
    }
    for (pixel, cover) in picture.pixels_mut().zip(covered) {
        if cover > 0 {
            let cover = f32::from(cover) / 255.0;
            for (channel, ink) in pixel.0.iter_mut().zip(ink) {
                *channel =
                    (f32::from(*channel) * (1.0 - cover) + f32::from(ink) * cover).round() as u8;
            }
        }
    }
}
