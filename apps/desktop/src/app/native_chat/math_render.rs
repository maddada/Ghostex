//! Typesets one formula in an answer (drawings.rs, as the Docs view's maths).
//!
//! SEE-ALSO: apps/gpui-web/src/app/native_chat/math_render.rs (the browser build) is the other
//! copy of this file.

use crate::app::drawings::{NoDrawing, formula_now};
use gpui::RenderImage;
use std::sync::Arc;

/// Logical pixels of air left around a formula, so italic overhangs are not clipped.
const PAD: f32 = 2.0;

/// A typeset formula: its picture, its logical size, and how far its baseline sits below its top.
pub(super) struct Formula {
    pub(super) image: Arc<RenderImage>,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) baseline: f32,
}

/// What typesetting a formula came to.
pub(super) enum Typeset {
    Done(Formula),
    /// It can't be read or laid out: it shows as it was written.
    Unreadable,
    /// What typesets it is still being downloaded: it shows as it was written until then.
    Later,
}

/// `latex` typeset at `font_size` logical pixels per em and `dpr` device pixels per logical
/// pixel, in `rgb` on a transparent background. A formula inside a sentence is set in text style
/// (smaller fractions and limits), one on its own line in display style.
pub(super) fn render(
    latex: &str,
    display: bool,
    font_size: f32,
    dpr: f32,
    rgb: [u8; 3],
) -> Typeset {
    let source = if display {
        latex.to_owned()
    } else {
        format!("\\textstyle {latex}")
    };
    let mask = match formula_now(&source, font_size, PAD, dpr) {
        Ok(mask) => mask,
        Err(NoDrawing::Waiting) => return Typeset::Later,
        Err(NoDrawing::Refused(_)) => return Typeset::Unreadable,
    };
    let (width, height, baseline) = (mask.width as f32, mask.height as f32, mask.baseline);
    match mask.painted(rgb) {
        Some(image) => Typeset::Done(Formula {
            image,
            width: width / dpr,
            height: height / dpr,
            baseline,
        }),
        None => Typeset::Unreadable,
    }
}
