//! The strip's measures, in points.

/// Between islands.
pub const GAP: f32 = 10.0;
/// How much of an off screen neighbour stays in view, so it can be clicked.
pub const PEEK: f32 = 56.0;
pub const RADIUS: f32 = 14.0;
/// An island's bar: its tabs, its name and its buttons.
pub const HEADER_H: f32 = 38.0;
/// The slot that opens for something being dragged in.
pub const SLOT: f32 = 150.0;
/// Between two lanes, stacked vertically.
pub const LANE_GAP: f32 = 28.0;
/// The band above a lane in the overview, with its name.
pub const OVERVIEW_LABEL: f32 = 30.0;
/// Under a lane in the overview.
pub const OVERVIEW_ROW: f32 = 18.0;
/// Extra room between islands when zoomed out, in unscaled points: the normal gap would shrink to
/// a hairline there.
pub const OVERVIEW_GAP: f32 = 30.0;
pub const OVERVIEW_PAD: f32 = 28.0;
/// The button for one more lane, under the lanes the user made in the overview.
pub const NEW_LANE_H: f32 = 28.0;
/// Between two ungrouped chats beside each other in the overview.
pub const OVERVIEW_CELL_GAP: f32 = 16.0;
