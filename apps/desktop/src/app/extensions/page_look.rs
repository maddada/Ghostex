//! The look a full-height sidebar page gets from Ghostex (`page.look`, `lookChanged`): the
//! sidebar's colours and text size, which the page's bridge sets as `--ghostex-…` CSS variables
//! (cef/sidebar_bridge_manifest.rs).

use gpui::{Hsla, Rgba};

use crate::app::helpers::theme_roles::theme_accent_rgba;
use crate::app::native_sidebar::appearance::{SIDEBAR_TEXT_SIZE, SidebarAppearance};

/// CDXC:Extensions 2026-12-30 WHY:
/// The page has no background of its own, so whatever the user chose for Ghostex shows through it. Without the sidebar's own colours its text would be unreadable in every theme its maker didn't try.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SidebarPageLook(serde_json::Value);

impl SidebarPageLook {
    pub(super) fn of(appearance: &SidebarAppearance) -> Self {
        Self(serde_json::json!({
            "theme": if appearance.light { "light" } else { "dark" },
            "values": {
                "text": css(appearance.foreground),
                "muted": css(appearance.muted),
                "hover": css(appearance.hover),
                "selected": css(appearance.selected),
                "accent": css(theme_accent_rgba(appearance.light).into()),
                "font-size": format!("{:.2}px", SIDEBAR_TEXT_SIZE * appearance.scale),
            },
        }))
    }

    pub(crate) fn value(&self) -> serde_json::Value {
        self.0.clone()
    }
}

fn css(color: Hsla) -> String {
    format!("#{:08x}", u32::from(Rgba::from(color)))
}
