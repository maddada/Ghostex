//! Settings > Connectors' map: which services every agent account reaches and how, and what the
//! agents' own MCP settings hold. Split by concern; re-exported here.

mod agent_settings;
mod build;
mod services;

pub(crate) use build::read_connectors_map;
pub(crate) use services::{server_service, service_key};
