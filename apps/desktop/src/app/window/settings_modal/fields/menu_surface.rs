//! The one surface every Settings dropdown, picker and ⋯ menu opens on: the sidebar's right-click
//! menu (`native_sidebar/menus.rs`), its fill, hairline, 10px radius and 6px padding, drawn solid,
//! with the theme's blurred artwork under its colour on an art theme (helpers/floating_glass.rs).
//!
//! CDXC:Settings 2026-12-10 DECISION:
//! User, on the Settings dropdowns page: picked "Sidebar menu surface" (Q1226) and "One dropdown for all of Settings" (Q1227), and of the search row "when it's such a short menu please don't show search". Every Settings popup draws through [`settings_menu_panel`], one chevron-down trigger icon ([`SELECT_CHEVRON`]), and a list shows its search line only from [`MENU_SEARCH_MIN_ROWS`] rows.
//! SEE-ALSO: window/settings_modal/palette.rs (`with_sidebar_menu_popups`), app/native_sidebar/menus.rs.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use gpui::prelude::FluentBuilder;
use gpui::{BoxShadow, ParentElement, Styled, point, px};

/// A list shorter than this opens without a search line.
pub(crate) const MENU_SEARCH_MIN_ROWS: usize = 9;

/// The trigger's icon on every Settings dropdown.
pub(crate) const SELECT_CHEVRON: &str = super::icon::CHEVRON_DOWN;

/// Whether a list of `rows` rows shows its search line.
pub(crate) fn menu_shows_search(rows: usize) -> bool {
    rows >= MENU_SEARCH_MIN_ROWS
}

/// Lays the sidebar menu's surface on `panel`: rounded, hairline, a soft shadow and the menu fill,
/// or over an art theme the blurred artwork under that fill (put it on the panel before its
/// children, so the backdrop is drawn first).
pub(crate) fn settings_menu_panel<E: Styled + ParentElement + FluentBuilder>(
    p: impl std::borrow::Borrow<SettingsPalette>,
    panel: E,
) -> E {
    let p = p.borrow();
    let radius = px(UI_RADIUS_PANEL);
    let backdrop = crate::app::helpers::floating_glass_backdrop(
        gpui::Corners::all(radius),
        gpui::Hsla::from(p.popup_background),
        p.light,
    );
    let fill = if backdrop.is_some() {
        gpui::transparent_black()
    } else {
        gpui::Hsla::from(p.popup_background)
    };
    let shadow_alpha = if p.light { 0.14 } else { 0.45 };
    panel
        .relative()
        .rounded(radius)
        .border_1()
        .border_color(gpui::Hsla::from(p.popup_border))
        .bg(fill)
        .shadow(vec![BoxShadow {
            color: gpui::Hsla::from(modal_rgba(0x000000, shadow_alpha)),
            offset: point(px(0.0), px(12.0)),
            blur_radius: px(28.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .when_some(backdrop, |this, backdrop| this.child(backdrop))
}
