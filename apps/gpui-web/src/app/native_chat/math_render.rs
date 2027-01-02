//! The browser build's copy of the desktop's `native_chat/math_render.rs`.
//!
//! CDXC:SessionChat 2026-12-03 WHY: the browser build does not compile RaTeX (it is not in this crate's dependencies and was never built for wasm32), so formulas in the page keep showing as they were written.

use gpui::RenderImage;
use std::sync::Arc;

#[allow(dead_code)]
pub(super) struct Formula {
    pub(super) image: Arc<RenderImage>,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) baseline: f32,
}

#[allow(dead_code)]
pub(super) enum Typeset {
    Done(Formula),
    Unreadable,
    Later,
}

pub(super) fn render(
    _latex: &str,
    _display: bool,
    _font_size: f32,
    _dpr: f32,
    _rgb: [u8; 3],
) -> Typeset {
    Typeset::Unreadable
}
