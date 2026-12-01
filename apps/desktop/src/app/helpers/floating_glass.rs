//! The backdrop the pieces that float inside a window (menus, tooltips, the chat's floating
//! buttons, the Docs bars) draw behind themselves over an art theme: the theme's artwork, blurred,
//! lined up with the artwork around it, under the piece's own colour. Without an artwork they keep
//! their own solid colour.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, of the menus, tooltips and dialogs drawn as windows of their own to look see-through: "in terms of transparency im fine if we jus show the art blurred in the bg of those modals/tooltips instead of showing them as separte windows". On the floating-windows survey page the user picked "blurred art" (Q228: floating pieces inside the window show the theme's blurred artwork behind them, the solid menu colour without an artwork), "picture" (Q229: a web page a piece covers is hidden behind a recent picture of it) and "inside" (Q230: a menu that does not fit stays inside the window, flipped or shrunk). Phase 1 moves the pieces that were windows only for glass (the sidebar's menus and usage strip, every tooltip, the terminal bar's menu, the board card and Notifications menus, Quick Access's pickers, dropdowns in dialogs, the chat's scroll pill and ↓ button, the Docs bars and note box) into their window on every platform. Supersedes the frosted-window rules of CDXC:Theming 2026-09-25 and 2026-09-27 (window/frosted_host.rs) for those pieces. With window transparency on and no artwork (Desktop and windows, Wallpaper only or Custom image behind the glass) a piece inside the window cannot show what is behind the window through the app's own content, so it takes its solid colour.
//! SEE-ALSO: app/helpers/window_art.rs (`window_art_floating_frost`, `frost_artwork`), app/window/frosted_host.rs (`frosted_hosting_active`), .dependencies/gpui-component/crates/component/src/tooltip.rs (`set_tooltip_backdrop`).

use gpui::{
    AnyElement, Corners, Hsla, IntoElement as _, ObjectFit, Pixels, Rgba, Styled as _, Window,
};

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
    Some(frost_under(
        radii,
        frost.image,
        vec![wash.opacity(frost.dim), tint],
    ))
}

/// The frosted artwork, placed where the artwork itself is drawn in the window, under `layers`
/// (bottom first), filling the piece it is the first child of.
fn frost_under(
    radii: Corners<Pixels>,
    image: std::sync::Arc<gpui::RenderImage>,
    layers: Vec<Hsla>,
) -> AnyElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let whole = gpui::Bounds {
                origin: gpui::point(gpui::px(0.0), gpui::px(0.0)),
                size: window.viewport_size(),
            };
            let placed = ObjectFit::Cover.get_bounds(whole, image.size(0));
            let _ = window.paint_image(bounds, placed, radii, image.clone(), 0, false);
            for layer in &layers {
                window.paint_quad(gpui::fill(bounds, *layer).corner_radii(radii));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// The tint a Live page window lays over an artwork: the artwork's dimming wash (`dim` of black in
/// dark mode, white in light mode) and the work area's tint (`workspace` at `work_alpha`) as one
/// equivalent Source-Over layer. Keeping the dimming in the tint rather than baking it into the
/// picture also lets the reader flip a page's Dark / Light switch to the other appearance cleanly.
/// One definition for the Live page window (window/visual_page_modal/glass.rs) and for the pieces
/// inside the main window that take its look ([`live_page_glass_backdrop`]).
pub(crate) fn live_page_art_tint(workspace: Rgba, work_alpha: f32, dim: f32, light: bool) -> Rgba {
    let w = work_alpha.clamp(0.0, 1.0);
    let d = dim.clamp(0.0, 1.0);
    let alpha = 1.0 - (1.0 - w) * (1.0 - d);
    if alpha <= f32::EPSILON {
        return Rgba {
            r: workspace.r,
            g: workspace.g,
            b: workspace.b,
            a: 0.0,
        };
    }
    let wash = if light { 1.0 } else { 0.0 };
    let dim_weight = (1.0 - w) * d;
    Rgba {
        r: (workspace.r * w + wash * dim_weight) / alpha,
        g: (workspace.g * w + wash * dim_weight) / alpha,
        b: (workspace.b * w + wash * dim_weight) / alpha,
        a: alpha,
    }
}

/// CDXC:SessionChat 2026-11-30 DECISION:
/// User, of the window that shows an Antigravity helper's work (a flat grey panel over the artwork): "I don't like the background here looking like this. Please fix it. It should be like a blurred background, like we have for the live pages exactly. Also, the settings have a better background than this. This one is a very bad-contrast background." A panel inside the main window that should read like a Live page window takes this: the blurred artwork, lined up with the artwork around it, under the tint a Live page window lays over it ([`live_page_art_tint`]: the artwork's dimming and the work area's own tint). `None` without an artwork or before it loads; the panel then keeps its own fill.
/// WHY: the Live page window softens the artwork itself for its own window (a CPU blur of a JPEG, desktop only); a piece inside the window uses the frosted copy every floating piece already draws ([`floating_glass_backdrop`]), which the web build has too, so the two differ only in how soft the picture is.
pub(crate) fn live_page_glass_backdrop(radii: Corners<Pixels>, light: bool) -> Option<AnyElement> {
    let (frost, _) = super::window_art_floating_frost()?;
    let column = super::workspace_column_background();
    let tint = live_page_art_tint(Rgba::from(column.opacity(1.0)), column.a, frost.dim, light);
    Some(frost_under(radii, frost.image, vec![Hsla::from(tint)]))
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
