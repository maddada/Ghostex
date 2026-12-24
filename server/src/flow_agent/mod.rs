//! Flow, the agent that keeps Ghostex Flow's lanes organized. gx-core's `flow_lanes/agent/` holds
//! the rules, the questions and what an answer is worth; here is what runs them on this computer.
//!
//! - `organizer.rs`: the one worker, awake only while something can have changed.
//! - `file.rs`: this computer's new chats go to their lanes. `facts.rs` says which chats those are.
//! - `merge.rs`: the list of lanes that belong together, from one computer for all of them.
//! - `find.rs`: what fits the lane the New lane box is making.
//! - `chat.rs`: the chat with Flow, and what it may not do (`limits.rs`).
//! - `lists.rs`: the lanes as they are now; `store.rs`: what this computer remembers.
//! - `model.rs`: the Background model, the only model any of these jobs asks.

mod chat;
mod endpoint;
mod facts;
mod file;
mod find;
mod limits;
mod lists;
mod merge;
mod model;
mod organizer;
mod store;
mod switch;

pub(crate) use chat::{is_flow_chat, sleep_with_flow_off, FLOW_CHAT_KEY};
pub(crate) use endpoint::{handle_flow_agent_http, FLOW_AGENT_ENDPOINT};
pub(crate) use limits::{is_limited_elsewhere, refused_edit, refused_elsewhere, refused_request};
pub(crate) use organizer::{notice_lanes_read, notice_session, start_with_gxserver};
pub(crate) use store::note_taken_out;

/// What Flow's chat follows, printed by `ghostex lanes guide`.
pub(crate) const FLOW_PLAYBOOK: &str = include_str!("playbook.md");
