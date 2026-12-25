//! Flow, the agent that kept the lanes organized up to 14.2.0: its rules, and what it asks the
//! Background model. gxserver runs the jobs (`server/src/flow_agent/`); nothing here calls a model.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User (Q135, "One strip per project"): "forget about the weird lane = no specific project folder thing and go ahead and just revert the sidebar in flow mode to work exactly like the one in classic mode". With no lanes left to organize nothing starts this agent by itself any more, which supersedes Q14 of 2026-12-23 ("we just need a specific agent that's specialized at keeping everything organized automatically"). The code stays only for what 14.2.0 and older still ask of this computer.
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
