//! Why an approval card came, and "Stop asking in this chat".
//!
//! CDXC:Permissions 2026-12-30 DECISION:
//! User: "we need to tell the user why an approval came. we must have clear reason and action to stop recieving the approvals anymore / i was just getting approvals and didn't know why". On the Live page "Why approvals come, and how to stop them" they picked a button on the card (Q3670 A): it allows the one request on the card, then turns on Skip permissions for that one chat. The card names the level that asked and what set it (the chat, its agent, its project or the computer). A card another cause raised (an ask rule, a hook, a flagged removal, a plan, an app) says its own reason and has no button, since the level would not stop it.
//! SEE-ALSO: packages/gx-chat-core/src/questions/approval_why.rs (the words both apps show), server/src/acp/approval/starting_level.rs (`LevelSource`).

mod after_reply;
mod endpoint;
mod why;

#[cfg(test)]
mod tests;

pub(crate) use after_reply::level_was_picked;
pub(crate) use endpoint::handle_stop_asking_in_chat_http;
pub use why::ApprovalWhy;
pub(crate) use why::{why_of, with_why};
