//! The widths and text sizes a page is opened at.

/// The narrowest phone width pages are checked at: small Android phones, the bottom of the 360–430px
/// range phones have.
pub(crate) const PHONE_WIDTH: u32 = 360;
/// A large phone held sideways, a small tablet, or the Ghostex window narrowed on a computer.
pub(crate) const SMALL_TABLET_WIDTH: u32 = 600;
/// A foldable phone opened, or a tablet: wide enough for two columns that may not fit.
pub(crate) const FOLDABLE_WIDTH: u32 = 900;
pub(crate) const DESKTOP_WIDTH: u32 = 1280;
/// Android's large font size setting (and iOS's larger text) scales text, not boxes; 130% is a
/// common large setting.
pub(crate) const LARGE_TEXT_SCALE: f64 = 1.3;
/// What `ghostex visual check page.html` and `ghostex show` open a page at: each width at the
/// normal text size, then the phone and the foldable with large text.
pub(crate) const DEFAULT_CHECKS: [(u32, f64); 6] = [
    (PHONE_WIDTH, 1.0),
    (SMALL_TABLET_WIDTH, 1.0),
    (FOLDABLE_WIDTH, 1.0),
    (DESKTOP_WIDTH, 1.0),
    (PHONE_WIDTH, LARGE_TEXT_SCALE),
    (FOLDABLE_WIDTH, LARGE_TEXT_SCALE),
];
/// Widths at or below this are emulated as a phone or tablet (meta viewport, touch, a dense screen).
pub(super) const MOBILE_MAX_WIDTH: u32 = 1024;

/// "Phone, 360px wide", "Foldable or tablet, 900px wide, text at 130%".
pub(crate) fn screen_label(width: u32, text_scale: f64) -> String {
    let kind = if width <= 480 {
        "Phone"
    } else if width <= 700 {
        "Large phone or small tablet"
    } else if width <= MOBILE_MAX_WIDTH {
        "Foldable or tablet"
    } else {
        "Computer"
    };
    let text = if is_large_text(text_scale) {
        format!(", text at {:.0}%", text_scale * 100.0)
    } else {
        String::new()
    };
    format!("{kind}, {width}px wide{text}")
}

pub(super) fn is_large_text(text_scale: f64) -> bool {
    (text_scale - 1.0).abs() > 0.001
}
