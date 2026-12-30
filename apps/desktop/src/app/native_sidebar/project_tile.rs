//! A project's icon as the sidebar draws it: its picture, or a small tile of glass with the letter
//! or icon it has instead.
//!
//! CDXC:Icons 2026-12-25 DECISION:
//! User (Q150 A, "Clear glass", on the page "Project icons for the sidebar Classic and Flow share"): a project without a logo shows its first letter on a small tile of clear glass, no colour of its own, in Classic and in Flow. It replaces the flat grey square of CDXC:Icons 2026-09-24. A letter or icon given a colour in Edit Project takes that colour; the glass stays clear.
//! SEE-ALSO: packages/gx-protocol/src/project_icon.rs (what is stored), apps/mobile/app/src/components/sessions/ProjectTile.tsx (the phone's tile).

use super::gbots_rows::GbotLook;
use super::gbots_space::gbot_face;
use crate::app::window::native_modal_kit::modal_icon;
use crate::app::window::space_editor_modal::project_icon_asset;
use crate::data_url_image::sharp_picture;
use ghostex_gx_protocol::{ProjectIconTile, project_letter};
use gpui::{
    AnyElement, BoxShadow, FontWeight, Hsla, IntoElement as _, ParentElement as _, Styled as _,
    div, linear_color_stop, linear_gradient, point, px, rgb,
};
use serde_json::Value;
use std::sync::Arc;

/// The slot of a project's icon in a row, at the sidebar's own size.
pub(super) const ROW_SIZE: f32 = 16.0;

/// What a project shows when it does not show the first letter of its name.
#[derive(Clone, Debug)]
pub(crate) enum ProjectMark {
    Picture(Arc<gpui::Image>),
    /// Chosen in Edit Project.
    Tile(ProjectIconTile),
    /// The project of a GBot shows the bot's face (Q4035 B, CDXC:GBots 2026-12-30 in gx-core sidebar_view/gbots.rs).
    Bot(Arc<GbotLook>),
}

impl ProjectMark {
    /// From a project row's context (gx_store/sidebar_snapshot.rs): the one chosen for the project,
    /// else the logo found in its folder.
    pub(crate) fn of_context(project: Option<&Value>) -> Option<Self> {
        let project = project?;
        if let Some(bot) = project.get("gbot").filter(|bot| !bot.is_null()) {
            return Some(Self::Bot(Arc::new(GbotLook::read(bot))));
        }
        let tile = project.get("iconTile").and_then(ProjectIconTile::from_icon);
        tile.map(Self::Tile).or_else(|| {
            project
                .get("iconDataUrl")
                .or_else(|| project.get("discoveredIconDataUrl"))
                .and_then(Value::as_str)
                .and_then(super::images::sidebar_image)
                .map(Self::Picture)
        })
    }
}

/// `name`'s icon in a row, whose square stands a little out of its slot.
pub(crate) fn project_icon_element(
    mark: Option<&ProjectMark>,
    name: &str,
    light: bool,
    scale: f32,
) -> AnyElement {
    let size = ROW_SIZE * scale;
    row_square(size, |size| project_mark_tile(mark, name, light, size))
}

/// `tile` around a row's slot, `size` wide.
///
/// CDXC:Icons 2026-12-29 WHY:
/// At 100% the border and the picture's margin left 12 pixels of a 16px square, too few for a logo with thin lines. So the square is drawn 1px past the slot on every side (18px): the picture has 14, and rows and names stay where they were.
pub(crate) fn row_square(size: f32, tile: impl FnOnce(f32) -> AnyElement) -> AnyElement {
    let past = size / ROW_SIZE;
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(
            div()
                .absolute()
                .top(px(-past))
                .left(px(-past))
                .child(tile(size + 2.0 * past)),
        )
        .into_any_element()
}

/// What a project shows, `size` wide.
pub(super) fn project_mark_tile(
    mark: Option<&ProjectMark>,
    name: &str,
    light: bool,
    size: f32,
) -> AnyElement {
    match mark {
        Some(ProjectMark::Picture(image)) => project_picture(image.clone(), light, size),
        Some(ProjectMark::Tile(tile)) => glass_tile(Some(tile), name, light, size),
        Some(ProjectMark::Bot(look)) => bot_tile(look, light, size),
        None => glass_tile(None, name, light, size),
    }
}

/// A project's picture, `size` wide.
///
/// CDXC:Icons 2026-12-25 DECISION:
/// User: "i want the generated image icons to always be shown with the same rounded square corners look please". A picture, chosen or found, sits in the letters' own rounded square, whose glass shows through a see-through one. gxserver cuts a wide or tall picture square (server/src/project_icon/pictures.rs).
///
/// CDXC:Icons 2026-12-29 DECISION:
/// User (Q3564, issue #3190): "give the images 1px margin around vs the square around them so they dont touch the borders". 1px in a sidebar row, and grown with the icon; only pictures, not letters and chosen icons.
pub(crate) fn project_picture(image: Arc<gpui::Image>, light: bool, size: f32) -> AnyElement {
    let line = glass_line(size);
    let margin = size / ROW_SIZE;
    let radius = glass_radius(size) * (size - 2.0 * (line + margin)) / size;
    // Whole pixels of their own, so the margin is as wide on every side: the line as gpui rounds it.
    let inset =
        move |scale: f32| (line * scale - 0.5).ceil().max(1.0) + (margin * scale).round().max(1.0);
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(glass(light, size))
        .child(
            sharp_picture(image, radius, inset)
                .absolute()
                .top_0()
                .left_0()
                .size(px(size)),
        )
        .into_any_element()
}

/// A bot's face on the glass, `size` wide.
fn bot_tile(look: &GbotLook, light: bool, size: f32) -> AnyElement {
    let picture = (look.picture.as_deref())
        .filter(|_| look.face == "picture")
        .and_then(super::images::sidebar_image);
    let tile = match (picture, look.face.strip_prefix("emoji:")) {
        (Some(image), _) => project_picture(image, light, size),
        (None, Some(emoji)) => glass(light, size)
            .text_size(px(size * 0.6))
            .line_height(px(size))
            .child(emoji.to_string())
            .into_any_element(),
        (None, None) => glass(light, size)
            .child(gbot_face(look, size * 0.84))
            .into_any_element(),
    };
    // A ghost dims itself.
    let dims = look.paused && (look.face == "picture" || look.face.starts_with("emoji:"));
    match dims {
        true => div().opacity(0.55).child(tile).into_any_element(),
        false => tile,
    }
}

/// The glass tile, `size` wide: `tile`'s letter or icon, else the first letter of `name`.
pub(crate) fn glass_tile(
    tile: Option<&ProjectIconTile>,
    name: &str,
    light: bool,
    size: f32,
) -> AnyElement {
    let ink = ink(tile.and_then(|tile| tile.color.as_deref()), light);
    let icon = tile
        .and_then(|tile| tile.icon.as_deref())
        .and_then(project_icon_asset);
    let unit = size / 18.0;
    let content = match icon {
        Some(asset) => modal_icon(asset, 12.0 * unit, ink.into()).into_any_element(),
        None => tile
            .map_or_else(|| project_letter(name), |tile| tile.letter_for(name))
            .into_any_element(),
    };
    glass(light, size)
        .text_color(ink)
        .text_size(px((11.0 * unit).max(size * 0.66)))
        .line_height(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .child(content)
        .into_any_element()
}

fn glass_radius(size: f32) -> f32 {
    5.0 * size / 18.0
}

fn glass_line(size: f32) -> f32 {
    (0.75 * size / 18.0).max(0.5)
}

/// The rounded square of glass every project's icon stands on.
fn glass(light: bool, size: f32) -> gpui::Div {
    let (top, bottom, edge) = match light {
        true => (0.9, 0.5, black(0.14)),
        false => (0.17, 0.06, white(0.19)),
    };
    let unit = size / 18.0;
    let shine = |color, y: f32, blur: f32, inset| BoxShadow {
        color,
        offset: point(px(0.0), px(y * unit)),
        blur_radius: px(blur * unit),
        spread_radius: px(0.0),
        inset,
    };
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(glass_radius(size)))
        .border(px(glass_line(size)))
        .border_color(edge)
        .bg(linear_gradient(
            180.0,
            linear_color_stop(white(top), 0.0),
            linear_color_stop(white(bottom), 1.0),
        ))
        .shadow(vec![match light {
            true => shine(black(0.08), 1.0, 1.5, false),
            false => shine(white(0.15), 0.75, 0.0, true),
        }])
}

/// The letter's or icon's colour on the glass: the chosen one, moved a little towards the text so
/// a dark blue still reads on a dark sidebar.
fn ink(color: Option<&str>, light: bool) -> Hsla {
    let chosen = color
        .and_then(|color| u32::from_str_radix(color.strip_prefix('#')?, 16).ok())
        .map(|color| Hsla::from(rgb(color)));
    match (chosen, light) {
        (Some(color), true) => color.blend(black(0.12)),
        (Some(color), false) => color.blend(white(0.3)),
        (None, true) => Hsla::from(rgb(0x14141a)).opacity(0.72),
        (None, false) => white(0.86),
    }
}

fn white(alpha: f32) -> Hsla {
    gpui::white().opacity(alpha)
}

fn black(alpha: f32) -> Hsla {
    gpui::black().opacity(alpha)
}
