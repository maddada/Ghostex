//! What the tiles of the Space row say in Ghostex Flow: a lane can be in another Space than its
//! projects are in Classic, so the dots and the open chat are counted by lane.

use crate::presentation_store::PresentationStore;
use crate::sidebar_view::{
    MachineSummary, SidebarInputs, ACTIVE_SPACE_ID, HOME_SPACE_ID, OTHER_SPACE_ID,
};
use crate::unified_sidebar::{picked_space_scope, space_row_spaces};

use super::list::{FlowChat, FlowList};
use super::sidebar::{tile_of, FlowMark};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowTile {
    /// The Space's id in the row.
    pub id: String,
    pub counts: MachineSummary,
    /// The open chat is in one of its lanes, or the web page the user is on.
    pub holds_focus: bool,
}

/// The tiles that have lanes, and the Active projects star, which counts every lane. The chats
/// without a lane are Home's.
pub fn flow_tiles(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    list: &FlowList,
    mark: Option<&FlowMark>,
) -> Vec<FlowTile> {
    let Some(scope) = picked_space_scope(store, list_inputs) else {
        return Vec::new();
    };
    let row = space_row_spaces(store, list_inputs, &scope.machine).unwrap_or_default();
    let mut star = FlowTile::default();
    let mut tiles: Vec<FlowTile> = Vec::new();
    let mut marked = None;
    for space in &list.spaces {
        let id = tile_of(&row, &space.space).map_or(OTHER_SPACE_ID, String::as_str);
        let known = tiles.iter().position(|tile| tile.id == id);
        let at = known.unwrap_or_else(|| {
            tiles.push(FlowTile {
                id: id.to_string(),
                ..FlowTile::default()
            });
            tiles.len() - 1
        });
        for lane in &space.lanes {
            // A hidden lane adds nothing until Show Hidden lists it, as Classic's hidden projects
            // (CDXC:Sidebar 2026-11-17 on `counts_toward_dots`).
            if lane.hidden && !list_inputs.ui.show_hidden {
                continue;
            }
            if matches!(mark, Some(FlowMark::Lane(id)) if *id == lane.id) {
                marked = Some(at);
            }
            for chat in lane.coordinator.iter().chain(&lane.chats) {
                count(&mut tiles[at], chat);
                count(&mut star, chat);
            }
        }
    }
    let mut home = FlowTile {
        id: HOME_SPACE_ID.to_string(),
        ..FlowTile::default()
    };
    let loose = list.flow.iter().chain(&list.ghostex_ai);
    for chat in loose.chain(&list.recent).chain(&list.more) {
        count(&mut home, chat);
        count(&mut star, chat);
    }
    tiles.push(home);
    if matches!(mark, Some(FlowMark::Page | FlowMark::Chat(_))) {
        marked = Some(tiles.len() - 1);
    }
    if mark.is_some() {
        for (at, tile) in tiles.iter_mut().enumerate() {
            tile.holds_focus = marked == Some(at);
        }
    }
    star.id = ACTIVE_SPACE_ID.to_string();
    // It is nobody's home, so it never says that the open chat is in it.
    star.holds_focus = false;
    tiles.push(star);
    tiles
}

fn count(tile: &mut FlowTile, chat: &FlowChat) {
    tile.holds_focus |= chat.focused;
    if let Some(row) = chat.row.as_deref().filter(|_| !chat.resting) {
        tile.counts.count(row.counted_tile_status());
    }
    for thread in &chat.threads {
        count(tile, thread);
    }
}
