use super::project_tile::{ProjectMark, project_mark_tile};
use crate::app::helpers::gpui_sidebar_command_icon_asset_path;
use crate::data_url_image::sharp_picture;
use gpui::{
    AnyElement, Bounds, Hsla, IntoElement, ParentElement, Pixels, Point, Styled, Window, div, px,
    rgb,
};
use serde_json::{Value, json};

/// Where the row's Spaces stand, before the zoom (selectors.rs, `tab_places` in space_tabs.rs).
#[derive(Clone, Copy)]
pub(crate) struct SpaceTabPlaces {
    /// From one tab's start to the next one's: the tabs spread over their row, so it follows the
    /// sidebar's width.
    pub(crate) pitch: f32,
    /// A tab's own width.
    pub(crate) tab: f32,
    /// From the sidebar's inset to the first Space the user can move.
    pub(crate) leading: f32,
    /// The names the tabs show beside their icons (space_row_fit.rs).
    pub(crate) names: super::space_row_fit::TabNames,
}

impl SpaceTabPlaces {
    /// Where the Space at `index` starts, from the first one's start, and how wide its tab is.
    fn span(&self, index: usize) -> (f32, f32) {
        let start = index as f32 * self.pitch;
        match self.names {
            super::space_row_fit::TabNames::Picked { index: wide, width } => (
                start + if index > wide { width - self.tab } else { 0.0 },
                if index == wide { width } else { self.tab },
            ),
            _ => (start, self.tab),
        }
    }
}

#[derive(Clone)]
pub(crate) struct SpaceDragPreview {
    pub(crate) visible_ids: Vec<String>,
    /// Every Space in the user's order, the ones only the list shows too, so a move in the row
    /// moves the dragged one alone.
    pub(crate) order: Vec<String>,
    pub(crate) places: SpaceTabPlaces,
    pub(crate) icon: String,
    /// The Space's uploaded logo, drawn in place of `icon`.
    pub(crate) logo: Option<String>,
    /// The first project's icon, for a Space that shows it, and whether the sidebar is light.
    pub(crate) project: Option<(ProjectMark, bool)>,
    pub(crate) color: Hsla,
    pub(crate) background: Hsla,
    pub(crate) outline: Hsla,
    pub(crate) pointer_y: Pixels,
}

/// The logo's side in a Space tile, before the zoom: the tile is 28 high, so the logo nearly fills
/// it and still clears the status dot in its corner.
const SPACE_LOGO_SIZE: f32 = 20.0;

/// What a Space tile shows: its uploaded logo in its own colours (CDXC:Spaces 2026-12-07 in
/// gx-protocol side_state.rs `is_space_logo`), a square of the Space's colour for Color only
/// (gx-protocol `SPACE_COLOR_TILE_ICON`), or its icon in the Space's colour.
pub(crate) fn space_tile_mark(
    icon: &str,
    logo: Option<&str>,
    project: Option<&(ProjectMark, bool)>,
    color: Hsla,
    opacity: f32,
    scale: f32,
) -> AnyElement {
    if let Some((mark, light)) = project {
        return div()
            .opacity(opacity)
            .child(project_mark_tile(
                Some(mark),
                "",
                *light,
                SPACE_LOGO_SIZE * scale,
            ))
            .into_any_element();
    }
    if let Some(image) = logo.and_then(super::images::sidebar_image) {
        return div()
            .opacity(opacity)
            .child(sharp_picture(image, 4.0 * scale, |_| 0.0).size(px(SPACE_LOGO_SIZE * scale)))
            .into_any_element();
    }
    if icon == ghostex_gx_protocol::SPACE_COLOR_TILE_ICON {
        return div()
            .size(px(SPACE_LOGO_SIZE * scale))
            .rounded(px(5.0 * scale))
            .bg(color)
            .opacity(opacity)
            .into_any_element();
    }
    gpui::svg()
        .path(gpui_sidebar_command_icon_asset_path(Some(icon)))
        .size(px(16.0 * scale))
        .text_color(color)
        .opacity(opacity)
        .into_any_element()
}

impl SpaceDragPreview {
    pub(crate) fn render(&self, scale: f32, window: &Window) -> AnyElement {
        div()
            .relative()
            .top(self.pointer_y - window.mouse_position().y)
            .size(px(28.0 * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .border_1()
            .border_color(self.outline)
            .bg(self.background)
            .child(space_tile_mark(
                &self.icon,
                self.logo.as_deref(),
                self.project.as_ref(),
                self.color,
                1.0,
                scale,
            ))
            .into_any_element()
    }

    pub(crate) fn drop_command(
        &self,
        source_id: &str,
        target_kind: &str,
        target_id: &str,
        pointer: Point<Pixels>,
        bounds: Bounds<Pixels>,
        scale: f32,
    ) -> Option<Value> {
        let places = self.places;
        let left = if target_kind == "space-row" {
            bounds.left() + px((super::navigation::SIDEBAR_SIDE_INSET + places.leading) * scale)
        } else {
            let index = self
                .visible_ids
                .iter()
                .position(|id| id == target_id)
                .or_else(|| (target_id == "other").then_some(self.visible_ids.len()))?;
            bounds.left() - px(places.span(index).0 * scale)
        };
        let candidate = self.visible_ids.iter().enumerate().find(|(index, _)| {
            let (start, width) = places.span(*index);
            pointer.x < left + px((start + width / 2.0) * scale)
        });
        let (target_index, target_id, after) = match candidate {
            Some((index, id)) => (index, id, false),
            None => (
                self.visible_ids.len().checked_sub(1)?,
                self.visible_ids.last()?,
                true,
            ),
        };
        let source_index = self.visible_ids.iter().position(|id| id == source_id)?;
        let insertion = target_index + usize::from(after);
        if insertion == source_index || insertion == source_index + 1 {
            return None;
        }
        Some(
            json!({"type": "moveSpace", "spaceId": source_id, "targetSpaceId": target_id,
            "visibleSpaceIds": self.order, "position": if after { "after" } else { "before" }}),
        )
    }
}

pub(super) fn insertion_line(position: &str, scale: f32) -> AnyElement {
    let line = div()
        .absolute()
        .top(px(5.0 * scale))
        .bottom(px(5.0 * scale))
        .w(px(2.0 * scale))
        .rounded(px(scale))
        .bg(rgb(0xc8cdd5).opacity(0.72));
    if position == "after" {
        line.right(px(-4.0 * scale))
    } else {
        line.left(px(-4.0 * scale))
    }
    .into_any_element()
}
