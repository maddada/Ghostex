//! In-app feedback: the issue draft a client shows the user for review, the send that posts
//! the reviewed issue to the Ghostex feedback relay, which files it as a GitHub issue, and the
//! feedback agent that gathers details before it files one, and the steps any agent (that one, or
//! Ask Ghostex AI) follows to file one.

mod agent;
mod agent_choice;
mod attachments;
mod brief;
mod brief_wait;
mod draft;
mod follow_up;
mod http;
mod relay;

pub(crate) use agent::handle_start_feedback_agent_http;
pub(crate) use agent_choice::{
    handle_feedback_agent_options_http, FEEDBACK_AGENT_OPTIONS_ENDPOINT,
};
pub(crate) use brief::{handle_feedback_brief_http, FEEDBACK_BRIEF_ENDPOINT};
pub(crate) use http::{handle_feedback_http, FEEDBACK_COMMENT_ENDPOINT};
