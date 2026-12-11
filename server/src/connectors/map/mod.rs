//! Settings > Connectors > Map: which services every agent account reaches and how, the services
//! reached two ways, what the agents' own MCP settings hold, and the rule that a Claude login's own
//! claude.ai connector wins over the hub's copy. Split by concern; re-exported here.

mod agent_settings;
mod build;
mod own_wins;
mod services;

pub(crate) use build::read_connectors_map;
pub(crate) use own_wins::{description_note, left_out_message, session_own_services};
pub(crate) use services::{server_service, service_key};
