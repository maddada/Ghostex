//! The scrim a dialog nested in Settings lays over the page behind it: a dark dim, lighter in a
//! light theme, so the page stays in view but recedes (CDXC:Settings 2026-12-08 on
//! `SettingsPalette::dialog_surface`).
use super::super::super::native_modal_kit::*;
use gpui::{Rgba, Window};

/// How much of the black scrim a light theme keeps, so a light page dims instead of turning dark
/// grey.
const LIGHT_SCRIM_SHARE: f32 = 0.55;

/// A nested dialog's backdrop: black at `alpha` (less in a light theme). A backdrop that dims
/// nothing (`alpha` 0) stays clear.
pub(crate) fn nested_backdrop(_window: &Window, alpha: f32) -> Rgba {
    let alpha = if crate::app::helpers::chrome_uses_light_appearance() {
        alpha * LIGHT_SCRIM_SHARE
    } else {
        alpha
    };
    modal_rgba(0x000000, alpha)
}
