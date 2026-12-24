//! The square in front of a lane: two letters of its name on a colour of its own.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User, of the crown a lane's row had: "we shouldn't show gold crown for the lane's main coordinator just show one of the project icons from below it if possible [...] at minimum we put 2 letts for the project and rounded square icon with different colors for each". This is that minimum, for every lane, also one no coordinator leads and one that is a chat's own. Ghostex Classic keeps its crowns.
//!
//! Nothing is saved: letters and colours follow from the lanes of the Space alone, so every computer
//! that lists the same lanes shows the same ones.

use std::collections::{BTreeMap, BTreeSet};

use crate::sidebar_view::narrow_column::two_letters;

use super::list::FlowLane;

/// White letters are readable on each of them, in a light and in a dark window. Neighbours are far
/// apart, since two lanes that want the same one get neighbours.
const COLORS: [u32; 16] = [
    0x2563eb, 0xc2410c, 0x0f766e, 0xdb2777, 0x4d7c0f, 0x7c3aed, 0xa16207, 0x0e7490, 0xdc2626,
    0x4338ca, 0x15803d, 0xa21caf, 0x7c4a2d, 0x0369a1, 0x9f1239, 0x475569,
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneTile {
    pub letters: String,
    /// `0xrrggbb`; the letters are white.
    pub color: u32,
}

/// The tiles of the lanes of one Space, by lane. No two of them have the same letters while a name
/// has others left, nor the same colour until all are taken. The hidden ones choose last, and before them the chats'
/// own lanes: those come and go, and must not recolour the others.
pub(super) fn lane_tiles(lanes: &[FlowLane]) -> BTreeMap<&str, LaneTile> {
    let mut tiles: BTreeMap<&str, LaneTile> = BTreeMap::new();
    let mut taken = BTreeSet::new();
    let mut by_turn: Vec<&FlowLane> = lanes.iter().collect();
    by_turn.sort_by_key(|lane| (lane.hidden, lane.own));
    for lane in &by_turn {
        let letters = two_letters(&lane.name, &taken);
        taken.insert(letters.clone());
        let tile = LaneTile { letters, color: 0 };
        tiles.insert(&lane.id, tile);
    }
    // By id, so moving a lane up or down the list recolours nothing.
    by_turn.sort_by_key(|lane| (lane.hidden, lane.own, &lane.id));
    let mut free = [true; COLORS.len()];
    for lane in by_turn {
        if !free.contains(&true) {
            free = [true; COLORS.len()];
        }
        let own = own_color(&lane.id);
        let places = (0..COLORS.len()).map(|step| (own + step) % COLORS.len());
        let at = places.into_iter().find(|at| free[*at]).unwrap_or(own);
        free[at] = false;
        if let Some(tile) = tiles.get_mut(lane.id.as_str()) {
            tile.color = COLORS[at];
        }
    }
    tiles
}

/// The colour an id asks for (FNV-1a: the same in every version and on every computer, which the
/// standard library's hash does not promise).
fn own_color(id: &str) -> usize {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    ((hash >> 32) % COLORS.len() as u64) as usize
}
