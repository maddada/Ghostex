//! One or two letters drawn over a logo: an account's letters on its agent's logo, a computer's on
//! its icon. Every place that shows either draws it here.
//!
//! CDXC:RemoteMachines 2026-12-24 DECISION:
//! User, of the two Macs in the Workers list: "wish we can add 2 characters to indicate each one like we do for accounts (exactly same look as that but for machine icons this time)". The logo grows to 19.2px and fades to 30%, the letters are centred on it, 11px semibold in a monospace font. A computer's icon and letters take the colour its icon has in that place (red while it is offline). A computer's icon is as large with letters as without (gx-core computer_icons.rs, 2026-12-24).
//!
//! CDXC:RemoteMachines 2026-12-25 DECISION:
//! User, after every computer's icon had grown to the accounts' 19.2px: "the sizes of machine icons everywhere are massive now are u joking please fix". A computer's icon is as large as the other icons of its place, and its letters, which never go under 11px, don't make it larger: they stand on a smaller logo. Only the accounts' logos keep the 19.2px.
//!
//! CDXC:RemoteMachines 2026-12-26 DECISION:
//! User, of the Mac's icon beside the Windows and Linux ones: "mac icon seems smaller height than the other 2 100%. i want all 3 same height please". The apple in computers/brand-apple.svg is drawn larger than the Tabler original, under a short leaf, so its body and not only the leaf fills the height: every one of the three spans y 2 to 22 of 24. The phone's computerIconPaths.ts holds the same drawing.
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
const LETTERED_LOGO_OPACITY: f32 = 0.3;
/// The smallest a computer's icon is drawn, before the zoom: the logo still shows around two
/// letters.
pub(crate) const COMPUTER_ICON_MIN: f32 = 14.0;

/// `letters` over `logo`, which must fill `LETTERED_MARK_SIZE` times `scale`.
pub(crate) fn lettered_mark(
    logo: impl IntoElement,
    letters: impl Into<SharedString>,
    color: Hsla,
    font: &'static str,
    scale: f32,
) -> Div {
    lettered_computer(
        logo,
        letters,
        color,
        font,
        LETTERED_MARK_SIZE * scale,
        scale,
    )
}

/// [`lettered_mark`] at a computer's own size: `logo` must fill `side` (with the zoom in it).
pub(crate) fn lettered_computer(
    logo: impl IntoElement,
    letters: impl Into<SharedString>,
    color: Hsla,
    font: &'static str,
    side: f32,
    scale: f32,
) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .size(px(side))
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

    /// How wide the icon is where the others are `size` wide (`size` with the zoom in it).
    pub(crate) fn width(&self, size: f32, scale: f32) -> f32 {
        if self.is_computer() {
            size.max(COMPUTER_ICON_MIN * scale)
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

    /// The icon in `color`, [`Self::width`] wide. It takes no more height than `size`, so no row it
    /// stands in grows.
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
        lettered_computer(icon, self.letters, color, font, width, scale)
            .debug_selector(|| "computer-letters".to_string())
            .my(px((size - width) / 2.0))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_icon_is_as_large_as_its_place_with_or_without_letters() {
        let plain = ComputerGlyph::new("titlebar/computers/brand-apple.svg", None);
        assert_eq!(
            plain,
            ComputerGlyph::bare("titlebar/computers/brand-apple.svg")
        );
        let lettered = ComputerGlyph::new("titlebar/computers/brand-apple.svg", Some(" 14 "));
        assert_eq!(lettered.letters, "14");
        for icon in [plain, lettered] {
            assert_eq!(icon.width(14.0, 1.0), 14.0);
            assert_eq!(icon.width(28.0, 2.0), 28.0);
            assert_eq!(icon.width(10.0, 1.0), COMPUTER_ICON_MIN);
        }
        assert_eq!(
            ComputerGlyph::bare("titlebar/box.svg").width(10.0, 1.0),
            10.0
        );
    }

    #[test]
    fn the_same_letters_are_the_same_glyph() {
        let one = ComputerGlyph::new("titlebar/computers/brand-apple.svg", Some("16"));
        let two = ComputerGlyph::new("titlebar/computers/brand-apple.svg", Some("16x"));
        assert_eq!(one, two);
        assert!(std::ptr::eq(one.letters, two.letters));
    }
}
