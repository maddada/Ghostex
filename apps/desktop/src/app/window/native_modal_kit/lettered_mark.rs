//! One or two letters drawn over a logo: an account's letters on its agent's logo, a computer's on
//! its icon. Every place that shows either draws it here.
//!
//! CDXC:RemoteMachines 2026-12-24 DECISION:
//! User, of the two Macs in the Workers list: "wish we can add 2 characters to indicate each one like we do for accounts (exactly same look as that but for machine icons this time)". The logo grows to 19.2px and fades to 30%, the letters are centred on it, 11px semibold in a monospace font. A computer's icon and letters take the colour its icon has in that place (red while it is offline). Without letters the icon keeps that size, so every computer's icon is as large as the next one (gx-core computer_icons.rs, 2026-12-24).
//! SEE-ALSO: packages/gx-core/src/computer_letters.rs (which letters fit), `InlineLinkMark::LetteredIcon` and `InlineReplacementMark::LetteredIcon` in .dependencies/gpui-component (the same drawing inside a line of text), apps/mobile/app/src/components/common/LetteredMark.tsx (the phone).

use std::collections::BTreeSet;
use std::sync::Mutex;

use gpui::{
    AnyElement, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Styled, div, px, svg,
};

use super::MODAL_MONO_FONT;

/// The mark's side, the letters' line height and how strong the logo stays under them, before the
/// zoom.
pub(crate) const LETTERED_MARK_SIZE: f32 = 19.2;
const LETTERS_LINE_HEIGHT: f32 = 9.9;
pub(crate) const LETTERED_LOGO_OPACITY: f32 = 0.3;

/// `letters` over `logo`, which must fill `LETTERED_MARK_SIZE` times `scale`.
pub(crate) fn lettered_mark(
    logo: impl IntoElement,
    letters: impl Into<SharedString>,
    color: Hsla,
    font: &'static str,
    scale: f32,
) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .size(px(LETTERED_MARK_SIZE * scale))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .absolute()
                .inset_0()
                .opacity(LETTERED_LOGO_OPACITY)
                .child(logo),
        )
        .child(
            div()
                .relative()
                .whitespace_nowrap()
                .font_family(font)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(super::UI_TEXT_MARK * scale))
                .line_height(px(LETTERS_LINE_HEIGHT * scale))
                .text_color(color)
                .child(letters.into()),
        )
}

/// Whether `asset` is one of the drawings computers wear (gx-core computer_icons.rs).
pub(crate) fn is_computer_asset(asset: &str) -> bool {
    asset.starts_with("titlebar/computers/")
}

/// How a computer's icon looks: its drawing and the letters set on it, empty when none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ComputerGlyph {
    pub(crate) asset: &'static str,
    pub(crate) letters: &'static str,
}

impl ComputerGlyph {
    /// A computer nothing is known of.
    pub(crate) const PLAIN: Self = Self::bare("titlebar/computers/device-desktop.svg");

    /// A drawing without letters.
    pub(crate) const fn bare(asset: &'static str) -> Self {
        Self { asset, letters: "" }
    }

    /// `letters` are kept for the app's life, once each: a handful of short texts.
    pub(crate) fn new(asset: &'static str, letters: Option<&str>) -> Self {
        static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
        let letters =
            ghostex_gx_core::computer_letters::clean_computer_letters(letters.unwrap_or_default());
        if letters.is_empty() {
            return Self::bare(asset);
        }
        let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let letters = match kept.get(letters.as_str()) {
            Some(letters) => letters,
            None => {
                let letters: &'static str = Box::leak(letters.into_boxed_str());
                kept.insert(letters);
                letters
            }
        };
        Self { asset, letters }
    }

    /// A computer's icon, which is drawn as large without letters as with them. A box, a folder or
    /// a branch in the same place is not one.
    fn is_computer(&self) -> bool {
        !self.letters.is_empty() || is_computer_asset(self.asset)
    }

    /// The zoom a computer's icon is drawn at where a plain one is `size` wide: the mark's own size
    /// at that place's `scale`, or the plain icon's where that is larger.
    fn mark_scale(&self, size: f32, scale: f32) -> f32 {
        scale.max(size / LETTERED_MARK_SIZE)
    }

    /// How wide the icon is where one that is no computer's is `size` wide (`size` with the zoom in it).
    pub(crate) fn width(&self, size: f32, scale: f32) -> f32 {
        if self.is_computer() {
            LETTERED_MARK_SIZE * self.mark_scale(size, scale)
        } else {
            size
        }
    }

    /// The letters as a mark inside a line of text draws them (gpui-component's `MarkLetters`),
    /// `None` without any.
    pub(crate) fn inline_letters(
        &self,
        scale: f32,
        font: &'static str,
    ) -> Option<gpui_component::mark_letters::MarkLetters> {
        (!self.letters.is_empty()).then(|| gpui_component::mark_letters::MarkLetters {
            text: self.letters.into(),
            font_family: font.into(),
            font_size: px(super::UI_TEXT_MARK * scale),
            font_weight: FontWeight::SEMIBOLD,
            icon_opacity: LETTERED_LOGO_OPACITY,
        })
    }

    /// The icon in `color`, `size` wide when it is no computer's. A computer's is wider, but takes
    /// no more height than that, so no row it stands in grows.
    pub(crate) fn element(self, size: f32, scale: f32, color: Hsla) -> AnyElement {
        self.element_in(size, scale, color, MODAL_MONO_FONT)
    }

    /// [`Self::element`] with the letters in `font`.
    pub(crate) fn element_in(
        self,
        size: f32,
        scale: f32,
        color: Hsla,
        font: &'static str,
    ) -> AnyElement {
        let width = self.width(size, scale);
        let icon = svg()
            .path(self.asset)
            .size(px(width))
            .flex_shrink_0()
            .text_color(color);
        if self.letters.is_empty() {
            return icon.my(px((size - width) / 2.0)).into_any_element();
        }
        lettered_mark(
            icon,
            self.letters,
            color,
            font,
            self.mark_scale(size, scale),
        )
        .debug_selector(|| "computer-letters".to_string())
        .my(px((size - width) / 2.0))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_computer_icon_is_as_large_as_the_next() {
        let plain = ComputerGlyph::new("titlebar/computers/brand-apple.svg", None);
        assert_eq!(
            plain,
            ComputerGlyph::bare("titlebar/computers/brand-apple.svg")
        );
        assert_eq!(plain.width(12.0, 1.0), LETTERED_MARK_SIZE);
        assert_eq!(
            ComputerGlyph::bare("titlebar/box.svg").width(12.0, 1.0),
            12.0
        );
        let lettered = ComputerGlyph::new("titlebar/computers/brand-apple.svg", Some(" 14 "));
        assert_eq!(lettered.letters, "14");
        assert_eq!(lettered.width(12.0, 1.0), LETTERED_MARK_SIZE);
        assert_eq!(lettered.width(24.0, 2.0), LETTERED_MARK_SIZE * 2.0);
        // A place whose plain icon is larger than the mark keeps its size.
        assert!((lettered.width(24.0, 1.0) - 24.0).abs() < 0.01);
    }

    #[test]
    fn the_same_letters_are_the_same_glyph() {
        let one = ComputerGlyph::new("titlebar/computers/brand-apple.svg", Some("16"));
        let two = ComputerGlyph::new("titlebar/computers/brand-apple.svg", Some("16x"));
        assert_eq!(one, two);
        assert!(std::ptr::eq(one.letters, two.letters));
    }
}
