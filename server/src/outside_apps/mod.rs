//! Apps outside Ghostex (Grok Bot, Claude, ChatGPT and others) that may use it over MCP.
//!
//! `service.rs` opens the door and gives it its address, `http.rs` answers the owner's calls,
//! `door.rs` answers the apps, `mcp.rs` and `tools.rs` say what they may do once they are in.
#![allow(dead_code)]

mod act;
mod apps;
mod door;
mod elsewhere;
mod events;
mod funnel;
mod http;
mod label;
mod look;
mod mcp;
mod oauth;
mod page;
mod reach;
mod send;
mod service;
mod sign_in;
mod store;
mod tools;
mod visits;

pub(crate) use door::is_door_port;
pub(crate) use events::{chat_failed, observe_activity};
pub(crate) use http::{handle_outside_apps_http, OUTSIDE_APPS_ENDPOINT};
pub(crate) use send::{
    approved, denied, is_moot, left_in_box, may_go_on, native_takes, terminal_takes,
};
pub(crate) use service::{Service, CHANGED_EVENT_TYPE};
pub(crate) use visits::{handle_outside_app_call_http, OUTSIDE_APP_CALL_ENDPOINT};
