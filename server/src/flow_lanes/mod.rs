//! Where the chats are in Ghostex Flow on this computer: the saved document, its read and edit
//! endpoints, and the notice that tells every client to read it again. The rules are gx-core's (`flow_lanes/`); the
//! other computers get the document through settings sync (`settings_sync/flow_bridge.rs`).

mod edit;
mod feature;
mod gone_chats;
mod holds;
mod kept_spaces;
mod sidebars;
mod space;
mod store;

pub(crate) use edit::{read, refuse_while_off, tell_agents, tell_clients, update};
pub(crate) use feature::{flow_on, flow_on_in};
pub(crate) use gone_chats::{drop_gone_chats, follow_chat_to_computer, follow_restored_chat};
pub(crate) use kept_spaces::{keep_spaces_at_startup, KEPT_KEY};
pub use sidebars::{list_from_sidebars, ComputerSidebar};
pub(crate) use space::{
    forget_made_in, is_homeless, space_of_new_session, space_of_session, ChatSpace, MADE_IN_KEY,
    REBUILDS_PARAM,
};
pub(crate) use store::{follow_moved_chats, read_flow_document, write_flow_document};
