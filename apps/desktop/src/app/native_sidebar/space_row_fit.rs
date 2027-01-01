//! What the Spaces row (selectors.rs) shows when its icons, at their usual width, need more room
//! than the sidebar has: large text, a narrow sidebar, or the workspace and computer tiles beside
//! them.
//!
//! CDXC:Spaces 2026-12-26 DECISION:
//! User, on the page "The three dots after your Spaces get cut off", picked "The icons make room": the icons get a little narrower, and if that is not enough the Other icon and then the Active projects star move into the dots' menu; Home and the dots always stay. A sideways strip, a second line and a row without dots were the other choices. This supersedes "the star never folds into More" for a row this tight, in Classic and Flow alike.

//!
//! CDXC:Spaces 2026-12-28 DECISION:
//! User, about finding one Space among many: "A + C, allow me to adjust the order in the list too", then "Yes, and the list shows only my order" (Q3464). When the Spaces don't all fit, the row keeps the ones used last, the one you are in among them, in the user's order; the dots open a list of every Space in that order, with a field on top (type, Enter opens the first match), where a row dragged up or down sets the order. While they all fit nothing changes. This supersedes the row keeping the first Spaces of the order and the menu listing only the rest (2026-09-20, 2026-12-09); New Space stays last there, under a line. The phone's: apps/mobile/app/src/components/sessions/SpacesTitle.tsx.

use serde_json::{Value, json};

use super::model::NativeSidebarSpace;
use super::space_tabs::TAB_WIDTH;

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

/// The room a tab's icon takes in front of its name, and the room after the name, before the zoom.
pub(super) const NAME_START: f32 = 25.0;
const NAME_END: f32 = 7.0;
/// What a tab needs beside its name to show all of it.
pub(super) const NAME_ROOM: f32 = NAME_START + NAME_END;
/// The widest a tab with a name gets, and the narrowest one whose name is still worth cutting.
const NAMED_TAB_MAX: f32 = 140.0;
const NAMED_TAB_MIN: f32 = 60.0;

/// Which Spaces show their name beside their icon. People who started with Spaces in the sidebar
/// see names (space_start/); everyone else sees icons, as before.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum TabNames {
    #[default]
    None,
    /// Every one, each `width` wide.
    All { width: f32 },
    /// Only the picked one, at `index`, where all of them don't fit.
    Picked { index: usize, width: f32 },
}

impl TabNames {
    /// The names that fit in `room`, where the Spaces stand with their gaps. `names` is how wide
    /// each name is, `picked` the Space the user is in.
    pub(super) fn fit(names: &[f32], picked: Option<usize>, room: f32) -> Self {
        let need = |name: f32| (name + NAME_ROOM).clamp(TAB_WIDTH, NAMED_TAB_MAX);
        let widest = names.iter().map(|name| need(*name)).fold(0.0, f32::max);
        let count = names.len() as f32;
        if names.is_empty() {
            return Self::None;
        }
        if count * (widest + GAP) - GAP <= room {
            return Self::All { width: widest };
        }
        let Some(index) = picked.filter(|index| *index < names.len()) else {
            return Self::None;
        };
        let left = room - (count - 1.0) * (TAB_WIDTH + GAP);
        let width = need(names[index]).min(left);
        if width < NAMED_TAB_MIN.min(need(names[index])) {
            return Self::None;
        }
        Self::Picked { index, width }
    }

    /// How wide the tab at `index` is with its name, `None` when it shows its icon alone.
    pub(super) fn width(self, index: usize) -> Option<f32> {
        match self {
            Self::None => None,
            Self::All { width } => Some(width),
            Self::Picked {
                index: picked,
                width,
            } => (index == picked).then_some(width),
        }
    }
}

/// The `room` Spaces used last, in the user's order, filled up with the first of the order.
/// `recent` is newest first; the picked one always counts as the newest.
pub(super) fn last_used_spaces<'a>(
    spaces: &[&'a NativeSidebarSpace],
    recent: &[String],
    room: usize,
) -> Vec<&'a NativeSidebarSpace> {
    let mut ranked: Vec<usize> = (0..spaces.len()).collect();
    ranked.sort_by_key(|index| {
        let space = spaces[*index];
        let last = recent.iter().position(|id| *id == space.id);
        (!space.selected, last.unwrap_or(usize::MAX), *index)
    });
    ranked.truncate(room);
    ranked.sort_unstable();
    ranked.into_iter().map(|index| spaces[index]).collect()
}

/// The dots' menu: every Space in the user's order, the star first and Other last when the row has
/// no room for them, and New Space below, always in sight.
pub(super) fn spaces_menu(
    star: Option<&NativeSidebarSpace>,
    spaces: &[&NativeSidebarSpace],
    other: Option<&NativeSidebarSpace>,
    light: bool,
) -> Vec<Value> {
    let mut rows: Vec<Value> = star
        .map(|space| more_menu_row(space, light))
        .into_iter()
        .collect();
    rows.extend(spaces.iter().map(|space| {
        let mut row = more_menu_row(space, light);
        row[super::menus::space_rows::DRAG_SPACE] = json!(space.id);
        row
    }));
    rows.extend(other.map(|space| more_menu_row(space, light)));
    if let Some(first) = rows.first_mut() {
        first["search"] = json!({"placeholder": "Find a Space", "startsFirst": true});
        rows.push(json!({"separator": true, "foot": true}));
    }
    rows.push(json!({"label": "New Space", "icon": "plus", "foot": true, "command": {"type": "editSpace"}}));
    rows
}

/// A Space's row in the dots' menu.
fn more_menu_row(space: &NativeSidebarSpace, light: bool) -> Value {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn space(id: &str, selected: bool) -> NativeSidebarSpace {
        serde_json::from_value(
            json!({"id": id, "name": id, "icon": "home", "color": "#fff",
            "selected": selected, "containsActiveSession": false, "workingCount": 0,
            "attentionCount": 0}),
        )
        .unwrap()
    }

    #[test]
    fn the_tabs_show_every_name_or_only_the_picked_one() {
        // Two short names beside each other, both as wide as the wider one.
        assert_eq!(
            TabNames::fit(&[30.0, 40.0], Some(0), 150.0),
            TabNames::All { width: 72.0 }
        );
        // Too narrow for both: the Space the user is in keeps its name.
        let narrow = TabNames::fit(&[30.0, 40.0], Some(1), 120.0);
        assert_eq!(
            narrow,
            TabNames::Picked {
                index: 1,
                width: 72.0
            }
        );
        assert_eq!(narrow.width(0), None);
        assert_eq!(narrow.width(1), Some(72.0));
        // In Home or Other, no Space of the user's is picked.
        assert_eq!(TabNames::fit(&[30.0, 40.0], None, 120.0), TabNames::None);
        // A long name is cut, but never to a stub.
        assert_eq!(
            TabNames::fit(&[300.0], Some(0), 100.0),
            TabNames::Picked {
                index: 0,
                width: 100.0
            }
        );
        assert_eq!(TabNames::fit(&[300.0], Some(0), 40.0), TabNames::None);
        assert_eq!(TabNames::fit(&[], None, 100.0), TabNames::None);
    }

    #[test]
    fn the_row_keeps_the_last_used_spaces_in_the_users_order() {
        let all: Vec<_> = ["a", "b", "c", "d", "e"]
            .map(|id| space(id, id == "e"))
            .into();
        let all: Vec<&NativeSidebarSpace> = all.iter().collect();
        let shown = |recent: &[&str], room| {
            let recent: Vec<String> = recent.iter().map(|id| id.to_string()).collect();
            let row = last_used_spaces(&all, &recent, room);
            row.iter().map(|space| space.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(shown(&["e", "d", "b", "a"], 3), ["b", "d", "e"]);
        // Nothing remembered yet: the first ones, and the one you are in.
        assert_eq!(shown(&[], 3), ["a", "b", "e"]);
        assert_eq!(shown(&["gone", "c"], 3), ["a", "c", "e"]);
    }
}
