//! Flow, the agent that kept Ghostex Flow's lanes organized up to 14.2.0. Nothing runs by itself any
//! more; this answers what 14.2.0 and older still ask, with the rules of gx-core's
//! `flow_lanes/agent/`.
//!
//! - `find.rs`: what fits the lane the New lane box is making.
//! - `chat.rs`: the chat with Flow, and what it may not do (`limits.rs`).
//! - `lists.rs`: the lanes as they are now; `store.rs`: what this computer remembers.
//! - `model.rs`: the Background model, the only model this asks.

mod chat;
mod endpoint;
mod find;
mod limits;
mod lists;
mod model;
mod store;

pub(crate) use chat::{is_flow_chat, sleep_with_flow_off, FLOW_CHAT_KEY};
pub(crate) use endpoint::{handle_flow_agent_http, FLOW_AGENT_ENDPOINT};
pub(crate) use limits::{is_limited_elsewhere, refused_edit, refused_elsewhere, refused_request};
pub(crate) use store::note_taken_out;

/// What Flow's chat follows, printed by `ghostex lanes guide`.
pub const FLOW_PLAYBOOK: &str = include_str!("playbook.md");
