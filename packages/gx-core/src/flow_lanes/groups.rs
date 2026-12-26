//! The sidebar group of a chat's own line (`sidebar_view/placed_chats.rs`).

const LANE_GROUP: &str = "flow-lane:";

/// The sidebar group a lane is listed as.
pub fn flow_lane_group_id(lane: &str) -> String {
    format!("{LANE_GROUP}{lane}")
}

/// The lane a sidebar group is; `None` for a project.
pub fn flow_lane_of_group(group_id: &str) -> Option<&str> {
    group_id.strip_prefix(LANE_GROUP)
}
