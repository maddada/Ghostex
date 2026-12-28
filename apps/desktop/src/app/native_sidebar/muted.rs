//! How a muted project and a muted Space look in the sidebar: no dots, a crossed bell where the
//! dots stand, and dimmed.
//!
//! CDXC:Mute 2026-12-28 DECISION:
//! The user picked, of three looks on the page "Mute projects and spaces", dimmed with a crossed bell (not the bell alone, not dimming alone). It stays in its place, and how many of its chats wait is said only on its hover card. The phone draws the same (apps/mobile/app/src/components/sessions/ProjectList.tsx, SpaceTabs.tsx).

use gpui::{Hsla, Styled as _, prelude::*, px};

pub(crate) const MUTED_OPACITY: f32 = 0.5;

pub(crate) fn crossed_bell(size: f32, color: Hsla) -> gpui::Svg {
    gpui::svg()
        .path("titlebar/bell-off.svg")
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}
