pub(super) use gxserver_core::ghostex_cli::agents::{identity, outbound, visibility};
mod arguments;
mod command;
pub(super) mod delivery;
mod leads;
mod lifecycle;
mod main_coordinator;
mod role;
mod stop;
mod wait_reply;

pub(super) use command::run;
pub(super) use delivery::{chat_shows, confirm_coordinator_delivery, TranscriptRows};
pub(super) use identity::{caller, inventory_flags, resolve_names, summary, text};
pub(super) use visibility::{require_launchable_agent, require_startable_agent};
