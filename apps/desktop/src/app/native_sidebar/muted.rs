//! How a muted project and a muted Space look in the sidebar: no dots, a crossed bell where the
//! dots stand, and dimmed.

use gpui::{Hsla, Styled as _, prelude::*, px};

/// ROUGH (W1304): the looks on the options page, `?muteLook=a|b|c` in the web build.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct MuteLook {
    pub(crate) dim: bool,
    pub(crate) bell: bool,
}

pub(crate) fn mute_look() -> MuteLook {
    #[cfg(ghostex_web)]
    {
        let search = web_sys::window()
            .and_then(|window| window.location().search().ok())
            .unwrap_or_default();
        if search.contains("muteLook=b") {
            return MuteLook {
                dim: false,
                bell: true,
            };
        }
        if search.contains("muteLook=c") {
            return MuteLook {
                dim: true,
                bell: false,
            };
        }
    }
    MuteLook {
        dim: true,
        bell: true,
    }
}

pub(crate) const MUTED_OPACITY: f32 = 0.5;

pub(crate) fn crossed_bell(size: f32, color: Hsla) -> gpui::Svg {
    gpui::svg()
        .path("titlebar/bell-off.svg")
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}
