//! What the Spaces row (selectors.rs) shows when its icons, at their usual width, need more room
//! than the sidebar has: large text, a narrow sidebar, or the workspace and computer tiles beside
//! them.
//!
//! CDXC:Spaces 2026-12-26 DECISION:
//! User, on the page "The three dots after your Spaces get cut off", picked "The icons make room": the icons get a little narrower, and if that is not enough the Other icon and then the Active projects star move into the dots' menu; Home and the dots always stay. A sideways strip, a second line and a row without dots were the other choices. This supersedes "the star never folds into More" for a row this tight, in Classic and Flow alike.

use serde_json::{Value, json};

use super::model::NativeSidebarSpace;

/// How narrow a tile gets before one of them moves into the menu, before the zoom: its 16pt icon
/// and 2pt on either side.
const TIGHT_TILE: f32 = 20.0;
/// How narrow it gets before the picked Space moves too: the icon itself.
const ICON_TILE: f32 = 16.0;
/// The gap between two tiles, before the zoom.
const GAP: f32 = 4.0;
/// Create space as its plus alone, which keeps its width, and its gap.
const PLUS_ROOM: f32 = 28.0 + GAP;

/// The tiles of the row after the computers and the workspace tile. Home is always there.
#[derive(Clone, Copy, Debug)]
pub(super) struct SpaceRowTiles {
    pub(super) star: bool,
    /// The user's own Spaces with a tile, the picked one among them.
    pub(super) spaces: usize,
    /// Create space with its label, which shrinks to its plus.
    pub(super) create: bool,
    /// Create space as its plus alone.
    pub(super) plus: bool,
    pub(super) other: bool,
    /// The dots.
    pub(super) more: bool,
}

impl SpaceRowTiles {
    /// How many tiles share the row's width evenly.
    pub(super) fn stretched(&self) -> usize {
        1 + usize::from(self.star) + self.spaces + usize::from(self.other) + usize::from(self.more)
    }

    fn tile_width(&self, room: f32) -> f32 {
        let plus = if self.plus { PLUS_ROOM } else { 0.0 };
        let tiles = self.stretched() + usize::from(self.create);
        (room - plus + GAP) / tiles as f32 - GAP
    }

    /// The tiles that fit in `room` and how narrow each may get. They stay as they are at
    /// `tile_min` while that fits. The picked Space moves into the menu last: there its row has a
    /// tick.
    pub(super) fn fit(mut self, room: f32, tile_min: f32, picked: Option<&str>) -> (Self, f32) {
        loop {
            let width = self.tile_width(room).min(tile_min);
            let star_folds = self.star && picked != Some(ghostex_gx_core::ACTIVE_SPACE_ID);
            if width >= TIGHT_TILE {
                return (self, width);
            }
            if self.plus && self.more {
                // The dots' menu has New Space.
                self.plus = false;
            } else if self.other
                && picked != Some("other")
                && (self.more || star_folds || self.create)
            {
                // Alone it would only trade places with the dots; Create space folds after it.
                self.other = false;
                self.more = true;
            } else if star_folds {
                self.star = false;
                self.more = true;
            } else if self.create && self.more {
                self.create = false;
            } else if self.spaces > 0 && width < ICON_TILE {
                self.spaces = 0;
                self.more = true;
            } else {
                return (self, width.max(0.0));
            }
        }
    }
}

/// A Space's row in the dots' menu.
pub(super) fn more_menu_row(space: &NativeSidebarSpace, light: bool) -> Value {
    let mut item = json!({"label": space.name, "icon": space.icon, "iconColor": crate::app::window::space_editor_modal::space_display_color(&space.color, light), "checked": space.selected, "current": space.selected, "command": {"type": "selectSpace", "spaceId": space.id}});
    // CDXC:Spaces 2026-12-14 DECISION: User: "I have logos for all of my spaces here but they are not seen in the dropdown. Create a PR to replace these default space icons in the dropdown as well, not only the sidebar." A Space with an uploaded logo shows it in place of its icon on its More row, from the same data URL and decoder its tile uses (`space_tile_mark`, space_drag.rs), with the tile's rounded corners; a Space without one keeps its icon in its colour.
    if let Some(logo) = space
        .logo
        .as_deref()
        .filter(|logo| super::images::sidebar_image(logo).is_some())
    {
        item["imageDataUrl"] = json!(logo);
        item["imageRounded"] = json!(true);
        if let Some(item) = item.as_object_mut() {
            item.remove("icon");
        }
    }
    item
}
