//! Drag and drop: the moves that write an order rather than call the daemon.
//!
//! Per-concern files: `inventory` is the list a move is computed against, which is the
//! PROJECTION's membership and not the drawn list; `session_move` is the `moveSession` payload,
//! which decides the set and the order and posts one of two messages; `order_write` is what those
//! messages do, which is either an edit of the workspace session groups document (under the
//! pending-push guard in `crate::workspace_groups`) or the daemon's own `/api/updateSessionOrder`.
//!
//! `added_project` is the one placement that is not a gesture: the project the Add Project dialog
//! just added joining the open Space and moving to the top of it.
//!
//! The PROJECT moves are `project_inventory` (the group order they are computed against),
//! `project_move` (`moveGroup`, `moveToSpace`, `moveToCollection`, `moveCollection`, `moveSpace`,
//! `projectMembership` and `spaceMembership`) and `project_order_write` (what the `syncGroupOrder`
//! those post writes into the workspace session groups document). They are one piece because
//! `moveGroup` calls `updateNativeProjectDropMembership`: a project dragged into the middle of a
//! collection JOINS that collection in the same gesture, so a port that wrote only the project
//! order would reorder the row and silently drop it out of its folder.

mod added_project;
mod inventory;
#[cfg(test)]
mod manual_order_tests;
mod manual_seed;
mod merged_project_move;
mod order_write;
mod pinned_order;
mod project_drop;
pub(crate) mod project_inventory;
mod project_move;
mod project_order_write;
mod selection_drop;
mod session_drop;
mod session_move;
mod session_place;

pub use added_project::{
    plan_added_project_placement, plan_added_project_space_membership, plan_new_project_placement,
    plan_new_project_space_membership, AddedProjectPlacement, NewProjectPlaceChoice,
    NewProjectPlacement,
};
pub use inventory::sidebar_group_membership;
pub use manual_seed::plan_manual_order_seed;
pub use merged_project_move::plan_merged_project_move;
pub use order_write::{
    owns_order_write_message, plan_order_write, OrderWrite, OrderWritePlan,
    ORDER_WRITE_MESSAGE_TYPES,
};
pub use pinned_order::{plan_pinned_reorder, PinnedReorder};
pub use project_drop::{
    project_body_drop_command, project_drop_command, project_drop_landing,
    project_list_end_drop_command,
};
pub use project_inventory::{sidebar_project_group_order, sidebar_project_order};
pub use project_move::{
    owns_project_move_command, plan_project_move, ProjectMovePlan, ProjectWrite,
    PROJECT_MOVE_COMMAND_TYPES,
};
pub use project_order_write::{
    owns_project_order_message, plan_merged_project_order_write, plan_project_order_write,
    PROJECT_ORDER_MESSAGE_TYPE,
};
pub use selection_drop::{plan_selection_drop, SelectionDrop, SelectionStay};
pub use session_drop::{
    owns_session_drop_command, plan_section_move, plan_session_drop, SessionDrop,
};
pub use session_move::{owns_session_move_command, plan_session_move, SessionMovePlan};
pub use session_place::{
    check_session_place, plan_session_home, plan_session_under, session_place_back_to,
    SessionPlace, SessionPlaceCheck, SessionPlaceLands, SESSION_DROP_ZONE_ABOVE,
    SESSION_DROP_ZONE_BELOW, SESSION_DROP_ZONE_LIST_END,
};
