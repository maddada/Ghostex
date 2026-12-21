//! The selected Space's colour washed into the app's chrome: the sidebar's fill (and the gutter and
//! rail that paint the same fill), the work area header, and the selected rows and Space tile.
//!
//! CDXC:Spaces 2026-12-07 DECISION:
//! User (issue #1351, picked "Tint the whole app" knowingly over the look rule "no coloured borders or tints"): "the Space's colour should tint the whole app, the way Arc and Zen do it: the sidebar, the top bar and the accents take the Space's colour". Keep text readable on every theme including art themes and keep it subtle enough that the app still looks like Ghostex, so only fills take the colour, never text, icons or borders, and each blend is small (`SpaceTintPart`). Settings > Sessions > Spaces > "Tint the app with the Space's colour" (`sidebarSpaceTint`, on by default) turns it off. No tint while Spaces is off, in the star (Active projects), Other, the Bots mode, or a grey Space.
//!
//! CDXC:Spaces 2026-12-07 WHY:
//! The chrome colours are process-wide values the theme writes (`titlebar_background()` and the gradient stops), read by every surface while it draws. The tint follows the same shape: each window's root render stores its own selected Space's colour before anything paints (`sync_space_tint`), so a second window in another Space draws its own colour, since GPUI draws one window at a time on the main thread.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{Hsla, rgb};

/// No tint stored.
const NO_TINT: u32 = u32::MAX;

static SPACE_TINT_RGB: AtomicU32 = AtomicU32::new(NO_TINT);

/// Which surface a tint is for: how much of the Space's colour it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceTintPart {
    /// The sidebar's fill, its gutter and rail.
    Chrome,
    /// The work area header and the fade under it.
    Header,
    /// The selected session row and the selected Space's tile.
    Accent,
}

impl SpaceTintPart {
    fn strength(self, light: bool) -> f32 {
        match (self, light) {
            (SpaceTintPart::Chrome, false) => 0.10,
            (SpaceTintPart::Chrome, true) => 0.07,
            (SpaceTintPart::Header, false) => 0.07,
            (SpaceTintPart::Header, true) => 0.05,
            (SpaceTintPart::Accent, false) => 0.22,
            (SpaceTintPart::Accent, true) => 0.16,
        }
    }
}

/// Stores the colour this window's chrome takes (`None` for no tint), as `0xRRGGBB`.
pub(crate) fn set_space_tint(color: Option<u32>) {
    SPACE_TINT_RGB.store(
        color.map_or(NO_TINT, |color| color & 0x00ff_ffff),
        Ordering::Relaxed,
    );
}

/// The colour the chrome takes now, if any.
pub(crate) fn space_tint() -> Option<Hsla> {
    match SPACE_TINT_RGB.load(Ordering::Relaxed) {
        NO_TINT => None,
        color => Some(rgb(color).into()),
    }
}

/// `base` with the Space's colour blended in for `part`, keeping `base`'s own alpha, so a glass fill
/// stays as see-through as it was; `base` unchanged when there is no tint. A see-through fill takes
/// more of the colour, so it reaches about the same strength on screen as an opaque one (a glass
/// sidebar over an artwork, the dark theme's 12% selected wash).
pub(crate) fn space_tinted(base: Hsla, part: SpaceTintPart) -> Hsla {
    let Some(tint) = space_tint() else {
        return base;
    };
    space_tinted_with(base, tint, part, 1.0)
}

/// [`space_tinted`] with a given Space colour at `amount` (0 to 1) of `part`'s strength, for a
/// preview that fades the tint in and out (Settings > Sidebar).
pub(crate) fn space_tinted_with(base: Hsla, tint: Hsla, part: SpaceTintPart, amount: f32) -> Hsla {
    let light = crate::app::helpers::chrome_uses_light_appearance();
    let alpha = base.a;
    let strength = if alpha >= 0.99 {
        part.strength(light)
    } else {
        (part.strength(light) / alpha.max(0.01)).min(1.0)
    };
    base.opacity(1.0)
        .blend(tint.opacity(strength * amount.clamp(0.0, 1.0)))
        .opacity(alpha)
}

/// The Space's colour alone at `part`'s strength, to paint over a surface that has no fill of its
/// own (the web build's header sits on the page's fill); clear when there is no tint.
#[allow(dead_code)]
pub(crate) fn space_tint_wash(part: SpaceTintPart) -> Hsla {
    let light = crate::app::helpers::chrome_uses_light_appearance();
    space_tint().map_or(gpui::transparent_black(), |tint| {
        tint.opacity(part.strength(light))
    })
}

/// [`space_tinted`] over a packed `0xRRGGBB` chrome colour.
pub(crate) fn space_tinted_rgb(color: u32, part: SpaceTintPart) -> Hsla {
    space_tinted(rgb(color).into(), part)
}

/// The tint a Space colour (`#rrggbb`) gives, or `None` for the grey Space and anything unreadable.
pub(crate) fn space_tint_color(color: &str) -> Option<u32> {
    let hex = color.trim().strip_prefix('#')?;
    if hex.len() != 6 || is_grey_space_color(color) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// The Gray Space's two stored colours (`space_editor_modal::is_space_gray`), and any other grey.
fn is_grey_space_color(color: &str) -> bool {
    let Some(value) = color
        .trim()
        .strip_prefix('#')
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
    else {
        return true;
    };
    let (r, g, b) = ((value >> 16) & 0xff, (value >> 8) & 0xff, value & 0xff);
    r.max(g).max(b) - r.min(g).min(b) < 24
}

/// What Settings > Sidebar's preview paints its sidebar with, as the real sidebar is painted now:
/// the theme's artwork (an element covering its parent) under the sidebar's glass tint, or the
/// sidebar's chrome gradient stops (top, bottom) without an artwork, with the selected Space's
/// colour at `amount` of its strength.
pub(crate) fn sidebar_preview_chrome(
    amount: f32,
    cx: &mut gpui::App,
) -> (Option<gpui::AnyElement>, Hsla, Hsla) {
    let art = crate::app::helpers::window_art_backdrop(cx);
    let (top, bottom) = if art.is_some() {
        let glass = crate::app::helpers::sidebar_glass_base();
        (glass, glass)
    } else {
        crate::app::helpers::sidebar_chrome_gradient_base_stops()
    };
    let tinted = |base: Hsla| match space_tint() {
        Some(tint) => space_tinted_with(base, tint, SpaceTintPart::Chrome, amount),
        None => base,
    };
    (art, tinted(top), tinted(bottom))
}
