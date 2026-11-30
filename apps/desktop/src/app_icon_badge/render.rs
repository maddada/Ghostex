//! Pixels of the Windows taskbar's unread badge (the overlay icon in app_icon_badge.rs).
//! Compiled on every platform so the drawing can be rendered and checked anywhere; only the
//! Windows taskbar shows it.

use std::sync::{Arc, OnceLock};

use resvg::{tiny_skia, usvg};

/// The badge's red, #e11d48.
const BADGE_RED: (u8, u8, u8) = (0xe1, 0x1d, 0x48);

/// CDXC:Notifications 2026-11-30 WHY:
/// The badge used to be one 32x32 icon with a 5x7 bitmap font doubled in size and no
/// anti-aliasing, so Windows shrank it to its own overlay size (28px at 175%) and the number came
/// out soft and blocky beside Slack's (user: "why does the number on the ghostex icon look not so
/// good vs the one on slack"). It is now drawn as vectors at exactly the size the taskbar shows:
/// an anti-aliased circle and Inter Bold digits whose height is a whole number of pixels and whose
/// top edge sits on a pixel row, so the flat strokes stay sharp at every scale. Do not go back to
/// a bitmap font or a fixed icon size.
///
/// Returns `size`x`size` BGRA rows with straight (not premultiplied) alpha, the layout a 32-bit
/// icon's colour bitmap uses; `None` only when the drawing could not be set up.
pub(crate) fn render_badge_bgra(size: u32, label: &str) -> Option<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let side = size as f32;

    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(BADGE_RED.0, BADGE_RED.1, BADGE_RED.2, 255);
    paint.anti_alias = true;
    let circle = tiny_skia::PathBuilder::from_circle(side * 0.5, side * 0.5, side * 0.5)?;
    pixmap.fill_path(
        &circle,
        &paint,
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );

    if let Some((tree, ink)) = label_tree(label) {
        // Digits are half the badge tall, rounded to whole pixels; a long label ("99+") shrinks
        // to fit the circle's width instead.
        let mut height = (side * 0.5).round().max(1.0);
        let max_width = side
            * if label.chars().count() >= 3 {
                0.8
            } else {
                0.72
            };
        if ink.width() * height / ink.height() > max_width {
            height = (max_width * ink.height() / ink.width()).floor().max(1.0);
        }
        let scale = height / ink.height();
        let left = ((side - ink.width() * scale) * 0.5).round();
        let top = ((side - height) * 0.5).round();
        let transform = tiny_skia::Transform::from_row(
            scale,
            0.0,
            0.0,
            scale,
            left - ink.left() * scale,
            top - ink.top() * scale,
        );
        resvg::render(&tree, transform, &mut pixmap.as_mut());
    }

    let mut out = pixmap.take();
    for pixel in out.chunks_exact_mut(4) {
        let (r, g, b, a) = (pixel[0], pixel[1], pixel[2], pixel[3]);
        let unpremultiply = |channel: u8| -> u8 {
            if a == 0 {
                0
            } else {
                ((channel as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8
            }
        };
        pixel[0] = unpremultiply(b);
        pixel[1] = unpremultiply(g);
        pixel[2] = unpremultiply(r);
        pixel[3] = a;
    }
    Some(out)
}

/// The label as white Inter Bold outlines at 100 units, with the tight bounds of its ink.
fn label_tree(label: &str) -> Option<(usvg::Tree, usvg::Rect)> {
    if label.is_empty() {
        return None;
    }
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><text x="100" y="500" font-family="Inter" font-weight="700" font-size="100" fill="#ffffff">{label}</text></svg>"##
    );
    let options = usvg::Options {
        fontdb: badge_fontdb(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    // A text node's own box is the font's line box; the flattened outlines give the ink.
    let ink = tree.root().children().iter().find_map(|node| match node {
        usvg::Node::Text(text) => text.flattened().abs_bounding_box(),
        _ => None,
    })?;
    (ink.width() > 0.0 && ink.height() > 0.0).then_some((tree, ink))
}

/// Only the bundled Inter Bold, so the digits look the same on every computer and no system
/// font scan runs.
fn badge_fontdb() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_font_source(usvg::fontdb::Source::Binary(Arc::new(
            crate::ui_fonts::INTER_BOLD_TTF,
        )));
        Arc::new(db)
    })
    .clone()
}
