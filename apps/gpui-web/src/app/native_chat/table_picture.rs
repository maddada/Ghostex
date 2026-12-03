//! The browser build's copy of the desktop's `native_chat/table_picture.rs`.
//!
//! CDXC:SessionChat 2026-12-03 WHY: the page has no resvg or system fonts to draw a table with, and a browser page cannot put an image on the clipboard from here, so the table menu offers no Copy as picture in the browser; For chat apps still works.

use gpui::Hsla;

pub(super) const HAS_PICTURE: bool = false;

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(super) struct PictureColors {
    pub(super) background: Hsla,
    pub(super) text: Hsla,
    pub(super) head: Hsla,
    pub(super) rule: Hsla,
}

pub(super) fn table_png(_source: &str, _colors: PictureColors, _font: &str) -> Option<Vec<u8>> {
    None
}
