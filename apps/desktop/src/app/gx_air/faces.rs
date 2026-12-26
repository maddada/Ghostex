//! The ghosts: every project's own colour and expression, with the project's icon at its bottom right.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User picked ghosts as the faces of Gx Air's projects, each with the project's icon at the bottom right. Which of the two is the big one is a setting for all projects ("no it's not per the single project that we pick the ghost or icon is big, this is in settings").

use ghostex_gx_air_core::AirProject;
use ghostex_gx_protocol::ProjectIconTile;
use gpui::{
    AnyElement, Hsla, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb, svg,
};
use serde_json::Value;

use crate::app::helpers::workspace_background_color;
use crate::app::native_sidebar::images::sidebar_image;
use crate::app::native_sidebar::project_tile::{glass_tile, project_picture};
use crate::app::screenshot_mode::masked_string;

/// The colours a project's ghost can have, as they were drawn for Gx Air, with their names.
pub(super) const COLORS: [(u32, &str); 8] = [
    (0xdb942f, "Orange"),
    (0x4fae78, "Green"),
    (0xe0559f, "Pink"),
    (0x8767da, "Purple"),
    (0xe2574c, "Red"),
    (0x4c84ea, "Blue"),
    (0x2aa6a0, "Teal"),
    (0x8a8a8a, "Gray"),
];
/// Those a project gets before one is chosen: all but Gray, the last.
pub(super) const COLORS_BY_ITSELF: usize = COLORS.len() - 1;
const EXPRESSIONS: [&str; 6] = ["happy", "wink", "cheek", "specs", "eyes", "sleepy"];
/// The ghost of the chat with Ghostex itself.
pub(super) const GX_AI_COLOR: u32 = 0x4c84ea;
const INK: u32 = 0x161616;
/// The small one of a face's two parts, of the big one's size.
const BADGE: f32 = 0.55;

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

/// `badge` over the bottom right corner of `big`, a little past it.
fn with_badge(big: AnyElement, badge: AnyElement, behind: Hsla, size: f32) -> AnyElement {
    let badge_size = size * BADGE;
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(big)
        .child(
            div()
                .absolute()
                .left(px(size - badge_size * 0.72))
                .top(px(size - badge_size * 0.78))
                .rounded(px(badge_size * 0.3))
                .bg(behind)
                .child(badge),
        )
        .into_any_element()
}

/// A project's face: its ghost and its icon.
pub(super) struct Face<'a> {
    pub(super) color: u32,
    pub(super) expression: &'static str,
    pub(super) title: &'a str,
    pub(super) tile: Option<&'a ProjectIconTile>,
    pub(super) picture: Option<&'a str>,
}

impl<'a> Face<'a> {
    pub(super) fn of(project: &'a AirProject) -> Self {
        Self {
            color: ghost_color(project),
            expression: expression(&project.group_id),
            title: &project.title,
            tile: project.icon_tile.as_ref(),
            picture: project.icon_data_url.as_deref(),
        }
    }

    /// The icon alone.
    pub(super) fn icon(&self, light: bool, size: f32) -> AnyElement {
        let picture = self.picture.filter(|_| self.tile.is_none());
        match picture.and_then(sidebar_image) {
            Some(image) => project_picture(image, light, size),
            None => glass_tile(
                self.tile,
                &masked_string(self.title.to_string()),
                light,
                size,
            ),
        }
    }

    /// `behind` is what the face stands on, which shows through neither of the two.
    pub(super) fn draw(&self, big: BigFace, light: bool, behind: Hsla, size: f32) -> AnyElement {
        let small = size * BADGE;
        match big {
            BigFace::Ghost => with_badge(
                ghost(self.color, self.expression, size).into_any_element(),
                self.icon(light, small),
                behind,
                size,
            ),
            BigFace::Icon => with_badge(
                self.icon(light, size),
                ghost(self.color, self.expression, small).into_any_element(),
                gpui::transparent_black(),
                size,
            ),
        }
    }
}

/// Which of the two is the big one, for every project (`gxAirShowBig`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BigFace {
    #[default]
    Ghost,
    Icon,
}

impl BigFace {
    pub(super) fn read(setting: &Value) -> Self {
        match setting.as_str() {
            Some("icon") => Self::Icon,
            _ => Self::Ghost,
        }
    }
}

fn expression(id: &str) -> &'static str {
    EXPRESSIONS[pick(id, EXPRESSIONS.len())]
}

/// The chosen colour, else the one of the icon chosen in Gx Max, else one of its own.
pub(super) fn ghost_color(project: &AirProject) -> u32 {
    let of_icon = project
        .icon_tile
        .as_ref()
        .and_then(|tile| tile.color.as_deref());
    [project.ghost_color.as_deref(), of_icon]
        .into_iter()
        .flatten()
        .find_map(|color| u32::from_str_radix(color.strip_prefix('#')?, 16).ok())
        .unwrap_or_else(|| COLORS[pick(&project.group_id, COLORS_BY_ITSELF)].0)
}

/// A project's ghost with its icon, in the sidebar.
pub(super) fn project_face(
    project: &AirProject,
    big: BigFace,
    light: bool,
    size: f32,
) -> AnyElement {
    Face::of(project).draw(big, light, workspace_background_color(), size)
}

/// One of a project's other coordinators: the project's colour with an expression of its own.
pub(super) fn coordinator_face(project: &AirProject, row_id: &str, size: f32) -> AnyElement {
    ghost(ghost_color(project), expression(row_id), size).into_any_element()
}

pub(super) fn gx_ai_face(ink: Hsla, behind: Hsla, size: f32) -> AnyElement {
    let badge = size * BADGE;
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
    let ghost = ghost(GX_AI_COLOR, "eyes", size).into_any_element();
    with_badge(ghost, star, behind, size)
}
