//! Flow, the agent that keeps the lanes organized: its rules, and what it asks the Background
//! model. gxserver runs the jobs (`server/src/flow_agent/`); nothing here calls a model.
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! User (Q14): "we just need a specific agent that's specialized at keeping everything organized automatically / with a ui like what you show in A / Call this agent Flow actually / also it has to be cross machine like we have for projects now". So Flow files new chats by itself, finds what fits a new lane, suggests which lanes belong together, and has a chat of its own.
//!
//! - `brief.rs`: the lanes as the model reads them, numbered, so its answer can only name real ones.
//! - `filing.rs`: which chats Flow may put in a lane, the question about them and its answer.
//! - `memory.rs`: what one computer remembers of its own chats: the ones filed, looked at, and
//!   taken out by the user.
//! - `finding.rs`: what fits a lane somebody is about to make.
//! - `merging.rs`: which lanes to suggest merging, the list the user ticks, and what they said.
//! - `suggester.rs`: the one computer that works those suggestions out.
//! - `chat.rs`: which chat is Flow's own.

mod brief;
mod chat;
mod filing;
mod finding;
mod memory;
mod merging;
mod suggester;

pub use filing::{FlowFiled, FlowFiling, FlowFilingAsk, FlowNewcomer};
pub use finding::{FlowFind, FlowFindAsk};
pub use memory::{FlowMemory, FLOW_LOOKS};
pub use merging::{FlowMergeAsk, FlowSuggestedLane, FlowSuggestion};
pub use suggester::FlowSuggester;
