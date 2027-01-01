//! Why an approval card came, and "Stop asking in this chat".
//!
//! CDXC:Permissions 2026-12-30 DECISION:
//! User: "we need to tell the user why an approval came. we must have clear reason and action to stop recieving the approvals anymore / i was just getting approvals and didn't know why". On the Live page "Why approvals come, and how to stop them" they picked a button on the card (Q3670 A): it allows the one request on the card, then turns on Skip permissions for that one chat. The card names the level that asked and what set it (the chat, its agent, its project or the computer). A card another cause raised (an ask rule, a hook, a flagged removal, a plan, an app) says its own reason and has no button, since the level would not stop it.
//! User, on the button (Q3809): "Make the button a dropdown that says "Stop asking..." "In this chat" "In all chats" <separator line> "Configure"". "In all chats" is the computer's level: the app raises it as its Settings do, after the system's own prompt, every time; gxserver only checks that it counts and brings the running chats that follow the computer along (everywhere.rs).
//! SEE-ALSO: packages/gx-chat-core/src/questions/approval_why.rs (the words both apps show), server/src/acp/approval/starting_level.rs (`LevelSource`).

mod after_reply;
mod endpoint;
mod everywhere;
mod left_waiting;
mod why;

#[cfg(test)]
mod tests;

pub(crate) use after_reply::level_was_picked;
pub(crate) use endpoint::handle_stop_asking_in_chat_http;
pub(crate) use left_waiting::{
    activity_changed, is_marked as left_waiting, mark_before_raise, settle_after_raise,
};
pub use why::ApprovalWhy;
pub(crate) use why::{project_of, why_of, with_why};
