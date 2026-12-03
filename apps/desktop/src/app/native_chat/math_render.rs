//! Typesets one formula in an answer with RaTeX, the engine the Docs view's maths uses
//! (`native_docs/blocks.rs`, through `ratex-gpui`).
//!
//! SEE-ALSO: apps/gpui-web/src/app/native_chat/math_render.rs (the browser build) is the other
//! copy of this file.

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use std::sync::Arc;

/// Logical pixels of air RaTeX leaves around a formula, so italic overhangs are not clipped.
const PAD: f32 = 2.0;

/// A typeset formula: its picture, its logical size, and how far its baseline sits below its top.
pub(super) struct Formula {
    pub(super) image: Arc<RenderImage>,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) baseline: f32,
}

/// `latex` typeset at `font_size` logical pixels per em and `dpr` device pixels per logical
/// pixel, in `rgb` on a transparent background; `None` when RaTeX cannot read or lay it out.
/// A formula inside a sentence is set in text style (smaller fractions and limits), one on its
/// own line in display style.
pub(super) fn render(
    latex: &str,
    display: bool,
    font_size: f32,
    dpr: f32,
    rgb: [u8; 3],
) -> Option<Formula> {
    let source = if display {
        latex.to_owned()
    } else {
        format!("\\textstyle {latex}")
    };
    let nodes = ratex_parser::parse(&source).ok()?;
    let laid_out = ratex_layout::layout(&nodes, &ratex_layout::LayoutOptions::default());
    let list = ratex_layout::to_display_list(&laid_out);
    let options = ratex_render::RenderOptions {
        font_size,
        padding: PAD,
        device_pixel_ratio: dpr,
        ..Default::default()
    };
    let png = ratex_render::render_to_png(&list, &options).ok()?;
    let rgba = image::load_from_memory(&png).ok()?.into_rgba8();
    let (width, height) = rgba.dimensions();
    let mut bytes = rgba.into_raw();
    // RaTeX draws black on opaque white; a pixel's darkness becomes the glyph's alpha in `rgb`,
    // straight (not premultiplied) BGRA, the way `ratex_gpui::render` recolours its formulas.
    let [r, g, b] = rgb;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        let alpha = 255 - pixel[0];
        *pixel = [b, g, r, alpha];
    }
    let buffer = RgbaImage::from_raw(width, height, bytes)?;
    Some(Formula {
        image: Arc::new(RenderImage::new(vec![Frame::new(buffer)])),
        width: width as f32 / dpr,
        height: height as f32 / dpr,
        baseline: PAD + laid_out.height as f32 * font_size,
    })
}
