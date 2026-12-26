use std::sync::atomic::Ordering;

use gpui::{App, Hsla, px, rgb};
use gpui_component::{Theme, ThemeMode};

use crate::app::consts::*;
use crate::app::helpers::space_tint::*;
use crate::app::helpers::theme_roles::*;
use crate::app::helpers::window_glass::*;
use crate::cef;

pub(crate) static CHROME_LIGHT_APPEARANCE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

static SYSTEM_LIGHT_APPEARANCE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// While Settings shows the setup Auto is not using, the light or dark mode Ghostex draws in
/// instead of the computer's: 0 none, 1 dark, 2 light.
///
/// CDXC:Theming 2026-12-03 DECISION:
/// Q5956 "Show it while you edit it": in Auto, flipping Settings > Themes to the other setup shows that setup live, everywhere Auto follows the computer, until you flip back or leave Themes (`SettingsModalCommand::PreviewAppearance`). Only Auto's reading of the computer changes; Dark and Light never preview.
static APPEARANCE_PREVIEW: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Shows the `Some(light)` setup in place of the computer's mode while Auto is on, or stops.
pub(crate) fn set_appearance_preview(light: Option<bool>) {
    APPEARANCE_PREVIEW.store(
        match light {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        Ordering::Relaxed,
    );
}

fn appearance_preview() -> Option<bool> {
    match APPEARANCE_PREVIEW.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// Re-reads the computer's light or dark mode; returns the mode Auto draws in (a Settings preview
/// wins over the computer's).
pub(crate) fn refresh_gpui_system_appearance(cx: &App) -> bool {
    let light = cef::system_page_color_scheme()
        .map(|scheme| scheme == "light")
        .unwrap_or(matches!(
            cx.window_appearance(),
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        ));
    SYSTEM_LIGHT_APPEARANCE.store(light, Ordering::Relaxed);
    appearance_preview().unwrap_or(light)
}

/// The mode Auto draws in: the computer's, or the setup Settings is previewing.
pub(crate) fn gpui_system_uses_light_appearance() -> bool {
    appearance_preview().unwrap_or_else(real_system_uses_light_appearance)
}

/// The computer's own light or dark mode, whatever Settings previews.
pub(crate) fn real_system_uses_light_appearance() -> bool {
    cef::system_page_color_scheme()
        .map(|scheme| scheme == "light")
        .unwrap_or_else(|| SYSTEM_LIGHT_APPEARANCE.load(Ordering::Relaxed))
}

pub(crate) fn sidebar_uses_light_theme(
    object: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    match object
        .get("sidebarTheme")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            ghostex_settings_catalog::default_value("sidebarTheme")
                .and_then(ghostex_settings_catalog::J::as_str)
        }) {
        Some("plain-light") => true,
        Some("system") | None => gpui_system_uses_light_appearance(),
        _ => false,
    }
}

fn titlebar_uses_light_theme() -> bool {
    CHROME_LIGHT_APPEARANCE.load(Ordering::Relaxed)
}

/// The theme's accent in the header's own appearance: the Update button's colour while a Ghostex
/// release waits, so it stands apart from the quiet count routine agent and tool updates show.
pub(crate) fn titlebar_ghostex_update_accent() -> Hsla {
    crate::app::helpers::theme_accent_rgba(titlebar_uses_light_theme()).into()
}

fn titlebar_overlay_base() -> gpui::Rgba {
    rgb(if titlebar_uses_light_theme() {
        0x000000
    } else {
        0xffffff
    })
}

pub(crate) fn titlebar_background() -> Hsla {
    rgb(GPUI_TITLEBAR_BACKGROUND_RGB.load(Ordering::Relaxed) as u32).into()
}

/*
CDXC:Theming 2026-07-22:
The sidebar paints its shared gradient stops (darker top stop, lighter bottom stop) so the chrome
reads as one continuous surface. Solid consumers (popup borders, modal host fills) keep
`titlebar_background()`. The horizontal variant the titlebar strip painted went with the strip; the
workarea header that replaced it paints the workspace background so it has no edge against content.
*/
pub(crate) fn sidebar_chrome_gradient_fill(angle: f32) -> gpui::Background {
    gpui::linear_gradient(
        angle,
        gpui::linear_color_stop(sidebar_chrome_gradient_top_color(), 0.),
        gpui::linear_color_stop(sidebar_chrome_gradient_bottom_color(), 1.),
    )
}

/// The colour the sidebar's chrome gradient starts from at its top edge, for the machine tabs' fade.
/// Both stops take the selected Space's colour (helpers/space_tint.rs), so every fade matches the fill.
pub(crate) fn sidebar_chrome_gradient_top_color() -> Hsla {
    space_tinted_rgb(
        GPUI_TITLEBAR_GRADIENT_LEFT_RGB.load(Ordering::Relaxed) as u32,
        SpaceTintPart::Chrome,
    )
}

/// The colour the sidebar's chrome gradient reaches at its bottom edge, for the list's fade ramp,
/// which has to fade into the sidebar there rather than sit on a flat fill.
pub(crate) fn sidebar_chrome_gradient_bottom_color() -> Hsla {
    space_tinted_rgb(
        GPUI_TITLEBAR_GRADIENT_RIGHT_RGB.load(Ordering::Relaxed) as u32,
        SpaceTintPart::Chrome,
    )
}

/// The sidebar's chrome gradient stops (top, bottom) before the selected Space's colour.
pub(crate) fn sidebar_chrome_gradient_base_stops() -> (Hsla, Hsla) {
    (
        rgb(GPUI_TITLEBAR_GRADIENT_LEFT_RGB.load(Ordering::Relaxed) as u32).into(),
        rgb(GPUI_TITLEBAR_GRADIENT_RIGHT_RGB.load(Ordering::Relaxed) as u32).into(),
    )
}

/// The line that shows where a dragged view-strip tab would land (see `view_strip_drop_line`).
pub(crate) fn view_strip_drop_line_color() -> Hsla {
    rgb(if titlebar_uses_light_theme() {
        0xb9d8fa
    } else {
        0xffffff
    })
    .into()
}

/// The Linux client frame's resize edges (render/root.rs).
/// The Dividers theme role replaces it when set (helpers/theme_roles.rs).
#[cfg(target_os = "linux")]
pub(crate) fn titlebar_button_border_color() -> Hsla {
    let light = titlebar_uses_light_theme();
    theme_role_or(
        "divider",
        light,
        rgb(if light { 0xd4d4d4 } else { 0x252525 }).into(),
    )
}

/// The Hover theme role replaces it when set (helpers/theme_roles.rs).
pub(crate) fn titlebar_button_hover_color() -> Hsla {
    theme_role_or(
        "hover",
        titlebar_uses_light_theme(),
        titlebar_overlay_base()
            .opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA)
            .into(),
    )
}

pub(crate) fn titlebar_active_segment_color() -> Hsla {
    titlebar_overlay_base().opacity(0.11).into()
}

/// The popup menu fill for the current appearance, derived from the resolved chrome background by
/// `refresh_gpui_visual_settings` (see `sidebar_titlebar_menu_background_for_chrome`).
pub(crate) static GPUI_MENU_BACKGROUND_RGB: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x171717);

/// The Menus theme role is laid over it when set (helpers/theme_roles.rs), so a see-through role
/// value still gives an opaque menu; window glass frosts the result as before.
pub(crate) fn titlebar_popup_menu_background() -> Hsla {
    let derived: Hsla = rgb(GPUI_MENU_BACKGROUND_RGB.load(Ordering::Relaxed)).into();
    theme_role_rgba("menu", titlebar_uses_light_theme())
        .map_or(derived, |menu| derived.blend(Hsla::from(menu)))
}

/// The surface of a menu in a window of its own: the sidebar's dropdown menus' fill, frosted under
/// window glass (`popup_window_surface`).
///
/// CDXC:SessionChat 2026-11-02 DECISION:
/// User, of the chat box's pill strip: "these panels in the pills bar above the composer are darker than this menu. please make those pill panels have same bg as the dropdown menu in the sidebar". The sidebar's menus and every menu the strip opens (Resources, Workers, Tasks, Subagents, Background and Links) take this one surface. Supersedes the 2026-10-29 decision that put the strip's menus on the Links list's chrome-coloured fill.
pub(crate) fn popup_menu_surface() -> Hsla {
    popup_window_surface(titlebar_popup_menu_background())
}

/// The corner radius of a header dropdown's panel and of the window that blurs behind it.
pub(crate) const POPUP_MENU_RADIUS: f32 = crate::app::window::native_modal_kit::UI_RADIUS_PANEL;

/// The whole frame of a header dropdown: [`popup_menu_surface`], the menus' hairline
/// ([`titlebar_popup_menu_border_color`]) and [`POPUP_MENU_RADIUS`]. The Commit dropdown and every
/// other titlebar menu draw on it (`titlebar_popup_menu_with_scroll_behavior`), and the Share and
/// Jobs popovers take it whole (CDXC:Collab 2026-11-11 in window/share_popover_view.rs).
pub(crate) fn popup_menu_frame() -> crate::app::window::share_popover_view::PopupSurface {
    crate::app::window::share_popover_view::PopupSurface {
        fill: popup_menu_surface(),
        border: titlebar_popup_menu_border_color(),
        radius: POPUP_MENU_RADIUS,
    }
}

pub(crate) fn titlebar_popup_menu_foreground() -> Hsla {
    rgb(if titlebar_uses_light_theme() {
        0x292929
    } else {
        0xfcfcfc
    })
    .into()
}

/// A menu's destructive red: the native modals' `destructive` colour (`ModalPalette`) for the
/// menu's light or dark theme.
pub(crate) fn titlebar_popup_menu_destructive() -> Hsla {
    rgb(if titlebar_uses_light_theme() {
        0xb91c1c
    } else {
        0xf87171
    })
    .into()
}

/// CDXC:Theming 2026-09-23 DECISION:
/// User: the hovered row of a menu read as a flat grey slab on the tinted menus ("hovered menu item color is ugly"). It is a wash of the menu's own ink instead, so it carries the theme's tint and works on frosted menus too.
/// CDXC:DesignSystem 2026-12-09 DECISION: User picked "Hover: one 4% wash everywhere?" on the UI
/// consistency page, so menus, header buttons and tabs hover with the UI scale's one wash (menus
/// were 6 to 8%, buttons and tabs 8%).
/// The Hover theme role replaces it when set (helpers/theme_roles.rs).
pub(crate) fn titlebar_popup_menu_hover_color() -> Hsla {
    let light = titlebar_uses_light_theme();
    theme_role_or(
        "hover",
        light,
        titlebar_overlay_base()
            .opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA)
            .into(),
    )
}

/// A menu's or tooltip's outline: a faint ink line, fainter still on the frosted menus of window
/// glass, where it only has to catch the edge of the blur.
/// The Borders theme role replaces it when set (helpers/theme_roles.rs).
pub(crate) fn titlebar_popup_menu_border_color() -> Hsla {
    theme_role_or(
        "border",
        titlebar_uses_light_theme(),
        titlebar_overlay_base()
            .opacity(if window_glass_active() { 0.10 } else { 0.12 })
            .into(),
    )
}

pub(crate) fn apply_gpui_component_theme(cx: &mut App) {
    let mode = if titlebar_uses_light_theme() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }
    let theme = Theme::global_mut(cx);
    theme.popover = titlebar_popup_menu_background();
    // CDXC:Theming 2026-09-23 DECISION: User: tooltips "dont fit the glass look". gpui-component's
    // tooltip paints `tokens.popover`, which kept the stock near-black, so it now takes the same
    // tinted menu colour as the app's menus.
    // CDXC:Tooltips 2026-12-01 DECISION:
    // User, of the Settings > Extensions info-mark tooltip with the row text reading straight
    // through it: "tooltip is not readable, too transparent :( please fix for this page and all
    // other pages that have similar tooltips". Every tooltip bubble is solid: the tooltip colour
    // (`tooltip_background`: the menus' colour, darkened in dark mode) at full alpha, with glass
    // on or off. Under glass this token used to be the frosted menus' 60% / 75% fill
    // (`frosted_tooltip_fill(..).opacity(1.0)`, and `opacity` multiplies, so it stayed
    // see-through), meant for the frosted tooltip window's own blur; since tooltips draw inside
    // their window (CDXC:Theming 2026-11-29 in helpers/floating_glass.rs) nothing blurs under
    // them, so the page's text read through the bubble. Over an art theme the bubble keeps the
    // blurred artwork under it (Q228, `install_tooltip_backdrop`), which never shows the page.
    // Supersedes the glass half of CDXC:Tooltips 2026-10-15 for bubbles drawn in their window.
    // SEE-ALSO: bin/native_modal_demo/updates_menu_app.rs (`apply_gpui_component_theme`, the
    // preview's copy of these colours).
    theme.tokens.popover = tooltip_background(titlebar_popup_menu_background())
        .alpha(1.0)
        .into();
    theme.popover_foreground = titlebar_popup_menu_foreground();
    theme.border = titlebar_popup_menu_border_color();
    gpui_component::tooltip::set_frosted_tooltip_alpha(frosted_tooltip_alpha());
    theme.radius = px(2.0);
    theme.scrollbar = gpui::transparent_black();
    theme.scrollbar_mode = gpui_component::scroll::ScrollbarMode::Hover;
    // CDXC:DesignSystem 2026-09-16 SEE-ALSO:
    // Exact app scrollbar colors are shared with packages/components/ui/scrollbar-theme.css.
    let thumb: Hsla = gpui::rgb(if titlebar_uses_light_theme() {
        0xbcbcbd
    } else {
        0x424346
    })
    .into();
    theme.tokens.scrollbar_thumb = thumb.into();
    theme.tokens.scrollbar_thumb_hover = thumb.into();
    crate::app::window::native_modal_kit::set_app_scrollbar_light(titlebar_uses_light_theme());
    crate::app::native_docs::data_table::apply_table_theme(theme, titlebar_uses_light_theme());
}

pub(crate) fn titlebar_popup_menu_disabled_text_color() -> Hsla {
    titlebar_overlay_base().opacity(0.42).into()
}

pub(crate) fn titlebar_popup_menu_preview_text_color() -> Hsla {
    titlebar_overlay_base().opacity(0.48).into()
}

pub(crate) fn titlebar_popup_git_section_label_color() -> Hsla {
    titlebar_overlay_base().opacity(0.55).into()
}

pub(crate) fn titlebar_popup_git_disabled_icon_color() -> Hsla {
    titlebar_overlay_base().opacity(0.42).into()
}

pub(crate) fn titlebar_popup_git_additions_color() -> Hsla {
    rgb(0x4ade80).into()
}

pub(crate) fn titlebar_popup_git_deletions_color() -> Hsla {
    rgb(0xf87171).into()
}

pub(crate) fn titlebar_text_color() -> Hsla {
    rgb(GPUI_TITLEBAR_FOREGROUND_RGB.load(Ordering::Relaxed) as u32)
        .opacity(0.84)
        .into()
}

pub(crate) fn titlebar_project_text_color() -> Hsla {
    rgb(GPUI_TITLEBAR_FOREGROUND_RGB.load(Ordering::Relaxed) as u32)
        .opacity(0.92)
        .into()
}

pub(crate) fn titlebar_active_text_color() -> Hsla {
    rgb(GPUI_TITLEBAR_FOREGROUND_RGB.load(Ordering::Relaxed) as u32).into()
}

pub(crate) fn titlebar_inactive_text_color() -> Hsla {
    rgb(GPUI_TITLEBAR_FOREGROUND_RGB.load(Ordering::Relaxed) as u32)
        .opacity(0.68)
        .into()
}

pub(crate) fn titlebar_disabled_text_color() -> Hsla {
    rgb(GPUI_TITLEBAR_FOREGROUND_RGB.load(Ordering::Relaxed) as u32)
        .opacity(0.30)
        .into()
}

pub(crate) fn titlebar_icon_color() -> Hsla {
    rgb(GPUI_TITLEBAR_FOREGROUND_RGB.load(Ordering::Relaxed) as u32)
        .opacity(0.84)
        .into()
}

pub(crate) fn titlebar_icon_hover_color() -> Hsla {
    rgb(GPUI_TITLEBAR_FOREGROUND_RGB.load(Ordering::Relaxed) as u32).into()
}

pub(crate) fn command_pane_titlebar_separator_color() -> Hsla {
    /*
    CDXC:CommandPane 2026-06-25-13:19:
    Native command titlebar separators use `calibratedWhite:0.54 alpha:0.24`, which is lighter and more translucent than the inactive command pane outline.
    */
    rgb(0x8a8a8a).opacity(0.24).into()
}
