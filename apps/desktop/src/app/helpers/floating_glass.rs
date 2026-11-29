//! The backdrop the pieces that float inside a window (menus, tooltips, the chat's floating
//! buttons, the Docs bars) draw behind themselves over an art theme: the theme's artwork, blurred,
//! lined up with the artwork around it, under the piece's own colour. Without an artwork they keep
//! their own solid colour.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, of the menus, tooltips and dialogs drawn as windows of their own to look see-through: "in terms of transparency im fine if we jus show the art blurred in the bg of those modals/tooltips instead of showing them as separte windows". On the floating-windows survey page the user picked "blurred art" (Q228: floating pieces inside the window show the theme's blurred artwork behind them, the solid menu colour without an artwork), "picture" (Q229: a web page a piece covers is hidden behind a recent picture of it) and "inside" (Q230: a menu that does not fit stays inside the window, flipped or shrunk). Phase 1 moves the pieces that were windows only for glass (the sidebar's menus and usage strip, every tooltip, the terminal bar's menu, the board card and Notifications menus, Quick Access's pickers, dropdowns in dialogs, the chat's scroll pill and ↓ button, the Docs bars and note box) into their window on every platform. Supersedes the frosted-window rules of CDXC:Theming 2026-09-25 and 2026-09-27 (window/frosted_host.rs) for those pieces. With window transparency on and no artwork (Desktop and windows, Wallpaper only or Custom image behind the glass) a piece inside the window cannot show what is behind the window through the app's own content, so it takes its solid colour.
//! SEE-ALSO: app/helpers/window_art.rs (`window_art_floating_frost`, `frost_artwork`), app/window/frosted_host.rs (`frosted_hosting_active`), .dependencies/gpui-component/crates/component/src/tooltip.rs (`set_tooltip_backdrop`).

use gpui::{AnyElement, Corners, Hsla, IntoElement as _, ObjectFit, Pixels, Styled as _, Window};

/// How much of the piece's own colour covers the frosted artwork: enough that text on it reads as
/// clearly as on the sidebar's tooltip, while the artwork's colours still show through.
const FLOATING_TINT_DARK: f32 = 0.74;
const FLOATING_TINT_LIGHT: f32 = 0.92;

/// Whether pieces floating inside `window` draw over the frosted artwork now: an art theme shows
/// and `window` is one that paints it (a workspace window and the windows that draw part of one).
pub(crate) fn floating_glass_active(window: &Window) -> bool {
    super::window_art_active() && super::window_glass_active_in(window)
}

/// The backdrop for a piece floating inside a workspace window, rounded by `radii`, under `fill`
/// (the piece's own colour, drawn at [`FLOATING_TINT_DARK`] or [`FLOATING_TINT_LIGHT`]): the
/// frosted artwork placed where the artwork itself is drawn, the window's own dimming of it, then
/// the tint. `None`
/// without an artwork or before it loads; the piece then paints `fill` itself. Put it first in the
/// piece (`relative`) and give the piece no fill of its own while it shows. Pieces inside a dialog's
/// window, which does not paint the artwork, never ask for it.
pub(crate) fn floating_glass_backdrop(
    radii: Corners<Pixels>,
    fill: Hsla,
    light: bool,
) -> Option<AnyElement> {
    let (frost, wash) = super::window_art_floating_frost()?;
    let tint = fill.opacity(if light {
        FLOATING_TINT_LIGHT
    } else {
        FLOATING_TINT_DARK
    });
    Some(
        gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let whole = gpui::Bounds {
                    origin: gpui::point(gpui::px(0.0), gpui::px(0.0)),
                    size: window.viewport_size(),
                };
                let placed = ObjectFit::Cover.get_bounds(whole, frost.image.size(0));
                let _ = window.paint_image(bounds, placed, radii, frost.image.clone(), 0, false);
                for layer in [wash.opacity(frost.dim), tint] {
                    window.paint_quad(gpui::fill(bounds, layer).corner_radii(radii));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

/// Gives every tooltip bubble drawn inside its window the floating backdrop: over an art theme the
/// bubble shows the blurred artwork under the tooltips' own colour (`tooltip_background`).
pub(crate) fn install_tooltip_backdrop(cx: &mut gpui::App) {
    gpui_component::tooltip::set_tooltip_backdrop(
        |radii, window, _| {
            let fill = super::tooltip_background(super::titlebar_popup_menu_background());
            if !floating_glass_active(window) {
                return None;
            }
            floating_glass_backdrop(radii, fill, super::chrome_uses_light_appearance())
        },
        cx,
    );
}
