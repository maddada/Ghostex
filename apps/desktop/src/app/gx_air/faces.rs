//! The ghosts: every project's own colour and expression, with the project's icon at its bottom right.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User picked ghosts as the faces of Gx Air's projects, each with the project's icon at the bottom right. Which of the two is the big one is a setting for all projects ("no it's not per the single project that we pick the ghost or icon is big, this is in settings").

use ghostex_gx_air_core::AirProject;
use ghostex_gx_protocol::ProjectIconTile;
use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb, svg};

use crate::app::native_sidebar::images::sidebar_image;
use crate::app::native_sidebar::project_tile::{glass_tile, project_picture};

/// The colours as they were drawn for Gx Air.
const COLORS: [u32; 8] = [
    0xdb942f, 0x4fae78, 0xe0559f, 0x8767da, 0xe2574c, 0x4c84ea, 0x36a9b8, 0xb3a13c,
];
const EXPRESSIONS: [&str; 6] = ["happy", "wink", "cheek", "specs", "eyes", "sleepy"];
/// The ghost of the chat with Ghostex itself.
const GX_AI_COLOR: u32 = 0x4c84ea;
const INK: u32 = 0x161616;

/// Which ghost an id has: always the same one, on every computer.
fn pick(id: &str, choices: usize) -> usize {
    let sum = id.bytes().fold(7u32, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(byte.into())
    });
    (sum >> 4) as usize % choices
}

fn ghost(color: u32, expression: &str, size: f32) -> gpui::Div {
    let layer = |path: String, color: u32| {
        svg()
            .absolute()
            .top_0()
            .left_0()
            .size(px(size))
            .path(path)
            .text_color(rgb(color))
    };
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(layer("gbots/ghost.svg".into(), color))
        .child(layer(format!("gbots/face-{expression}.svg"), INK))
}

/// `badge` over the ghost's bottom right corner, a little past it.
fn with_badge(ghost: gpui::Div, badge: AnyElement, size: f32, badge_size: f32) -> AnyElement {
    ghost
        .child(
            div()
                .absolute()
                .left(px(size - badge_size * 0.72))
                .top(px(size - badge_size * 0.78))
                .rounded(px(badge_size * 0.3))
                .bg(crate::app::helpers::workspace_background_color())
                .child(badge),
        )
        .into_any_element()
}

fn icon(
    title: &str,
    tile: Option<&ProjectIconTile>,
    picture: Option<&str>,
    light: bool,
    size: f32,
) -> AnyElement {
    match picture.filter(|_| tile.is_none()).and_then(sidebar_image) {
        Some(image) => project_picture(image, light, size),
        None => glass_tile(tile, title, light, size),
    }
}

/// A project's ghost with its icon.
pub(super) fn project_face(project: &AirProject, light: bool, size: f32) -> AnyElement {
    let id = &project.group_id;
    let badge = size * 0.55;
    let title = crate::app::screenshot_mode::masked_string(project.title.clone());
    with_badge(
        ghost(
            COLORS[pick(id, COLORS.len())],
            EXPRESSIONS[pick(id, EXPRESSIONS.len())],
            size,
        ),
        icon(
            &title,
            project.icon_tile.as_ref(),
            project.icon_data_url.as_deref(),
            light,
            badge,
        ),
        size,
        badge,
    )
}

/// One of a project's other coordinators: the project's colour with an expression of its own.
pub(super) fn coordinator_face(project: &AirProject, row_id: &str, size: f32) -> AnyElement {
    ghost(
        COLORS[pick(&project.group_id, COLORS.len())],
        EXPRESSIONS[pick(row_id, EXPRESSIONS.len())],
        size,
    )
    .into_any_element()
}

pub(super) fn gx_ai_face(ink: gpui::Hsla, size: f32) -> AnyElement {
    let badge = size * 0.55;
    let star = div()
        .size(px(badge))
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .size(px(badge * 0.62))
                .path("titlebar/star-filled.svg")
                .text_color(ink),
        )
        .into_any_element();
    with_badge(ghost(GX_AI_COLOR, "eyes", size), star, size, badge)
}
