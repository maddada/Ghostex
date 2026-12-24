//! Everything a key or a click can ask of the lanes.

use crate::model::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    FocusLeft,
    FocusRight,
    /// Within a stack, then the lane above or below.
    FocusUp,
    FocusDown,
    /// Carries the focused island. An island with several tabs lets go of the active one instead,
    /// an island in a stack leaves the stack.
    MoveLeft,
    MoveRight,
    /// Within its stack, or, alone in its column, over or under its left neighbour.
    MoveUp,
    MoveDown,
    /// Puts the focused island into its left neighbour as tabs.
    Merge,
    NextTab,
    PrevTab,
    SelectTab(TileId, usize),
    CloseTab(TileId, usize),
    /// Closes the focused island's active tab, and the island with its last one.
    Close,
    CloseTile(TileId),
    /// The focused column takes the whole view, or goes back to its own width.
    ToggleFill,
    FocusTile(TileId),
    /// Zooms out to every lane, or back into the one in view.
    ToggleOverview,
    LaneNext,
    LanePrev,
    /// By its place from the top.
    Lane(usize),
    LaneById(LaneId),
}
