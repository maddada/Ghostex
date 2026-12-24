//! Ghostex Flow's lanes on this computer: the saved document, its read and edit endpoints, and the
//! notice that tells every client to read it again. The rules are gx-core's (`flow_lanes/`); the
//! other computers get the document through settings sync (`settings_sync/flow_bridge.rs`).

mod edit;
mod feature;
mod gone_chats;
mod holds;
mod new_lane;
mod sidebars;
mod space;
mod store;

pub(crate) use edit::{read, refuse_while_off, tell_agents, tell_clients, update};
pub(crate) use feature::{flow_on, flow_on_in};
pub(crate) use gone_chats::{drop_gone_chats, follow_chat_to_computer, follow_restored_chat};
pub(crate) use new_lane::{
    drop_empty_lane_folders, is_lane_folder, is_users, make_lane_folder, new_lane_chapter,
    projects_folder,
};
pub(crate) use sidebars::{list_from_sidebars, ComputerSidebar};
pub(crate) use space::{
    forget_made_in, space_of_new_session, space_of_session, ChatSpace, MADE_IN_KEY, REBUILDS_PARAM,
};
pub(crate) use store::{follow_moved_chats, read_flow_document, write_flow_document};
