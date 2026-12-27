//! Flow, the agent that kept the lanes organized up to 14.2.0: its rules, and what it asks the
//! Background model. gxserver runs the jobs (`server/src/flow_agent/`); nothing here calls a model.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User (Q135, "One strip per project"): "forget about the weird lane = no specific project folder thing and go ahead and just revert the sidebar in flow mode to work exactly like the one in classic mode". With no lanes left to organize nothing starts this agent by itself any more, which supersedes Q14 of 2026-12-23 ("we just need a specific agent that's specialized at keeping everything organized automatically"). The code stays only for what 14.2.0 and older still ask of this computer.
//!
//! - `brief.rs`: how a question names things, so that its answer can only name real ones.
//! - `memory.rs`: what one computer remembers of its own chats.
//! - `finding.rs`: what fits a lane somebody is about to make.
//! - `merging.rs`: the suggested merges, the list the user ticks, and what they said.
//! - `chat.rs`: which chat is Flow's own.

mod brief;
mod chat;
mod finding;
mod memory;
mod merging;

pub use finding::{FlowFind, FlowFindAsk};
pub use memory::FlowMemory;
pub use merging::{FlowSuggestedLane, FlowSuggestion};
