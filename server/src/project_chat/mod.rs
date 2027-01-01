//! "Ask an agent" in Add Project: a chat that gets the project the user describes onto this
//! computer and then goes on inside it.
//!
//! - [`start`]: `/api/startProjectChat` makes the chat, in No project, with the user's words and
//!   what the agent has to know about it (note.md).
//! - [`name`]: what the chat is called until it has a name of its own.
//! - [`folder`]: where projects go on this computer.
//! - The agent looks with `ghostex projects find` and opens what it found with `ghostex projects
//!   open` (ghostex_cli/projects/), which moves the chat when its turn ends
//!   (no_project/after_turn.rs).
//!
//! CDXC:AddProject 2026-12-25 DECISION:
//! User (Q136 A, "Ask an agent in add project is cool", and "build ittt"): a button "Ask an agent" in Add Project, beside Clone a repo, in Classic and Flow. The user picks the computer and says what they want; the agent looks on their computers first, clones the project if it is not there, adds it to the sidebar and takes them to it. It asks only when it is unsure and never overwrites a folder.
//!
//! CDXC:AddProject 2026-12-25 DECISION:
//! User (Q147, "Yes, computer and phone", on a page that says "The agent finds it and the chat moves into the project. No question."): such a chat goes to the project it was asked for without the question every other move asks (Q2817 in no_project/move_chat.rs). Only these chats, and only out of No project, so once: the agent of any other chat, or of one that is in a project already, can't send it with `afterTurn`.
//!
//! CDXC:AddProject 2026-12-25 WHY:
//! A chat stays on the computer the user picked, also when its project turns out to be on another one: the agent says so and links the project there (`project:` in gx-chat-core's item_references.rs). A first version had an app carry the chat over by itself; an answer that got lost halfway left the chat on both computers, each doing the work.
//!
//! CDXC:AddProject 2026-12-25 WHY:
//! These chats run at the level the user set, like any chat, although the search asks more often then. Starting Codex at Full, as Ghostex AI does, took Full along into the project.

mod folder;
mod name;
mod start;

pub use folder::{is_users, projects_folder};
pub(crate) use name::named_after;
#[cfg(test)]
pub(crate) use start::launch_settings;
pub(crate) use start::{
    is_project_chat, owner_only, start, PROJECT_CHAT_CAPABILITY, PROJECT_CHAT_KEY,
    START_PROJECT_CHAT_ENDPOINT,
};
