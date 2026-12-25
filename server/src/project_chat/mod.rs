//! "Ask an agent" in Add Project: a chat that gets the project the user describes onto this
//! computer and then goes on inside it.
//!
//! - [`start`]: `/api/startProjectChat` makes the chat, in No project, with the user's words and
//!   what the agent has to know about it (note.md).
//! - [`folder`]: where projects go on this computer.
//! - The agent looks with `ghostex projects find` and opens what it found with `ghostex projects
//!   open` (ghostex_cli/projects/), which moves the chat when its turn ends
//!   (no_project/after_turn.rs).
//!
//! CDXC:AddProject 2026-12-25 DECISION:
//! User (Q136 A, "Ask an agent in add project is cool", and "build ittt"): a button "Ask an agent" in Add Project, beside Clone a repo, in Classic and Flow. The user picks the computer and says what they want; the agent looks on their computers first, clones the project if it is not there, adds it to the sidebar and takes them to it. It asks only when it is unsure and never overwrites a folder.

mod folder;
mod start;

pub use folder::{is_users, projects_folder};
pub(crate) use start::{
    is_project_chat, start, PROJECT_CHAT_CAPABILITY, START_PROJECT_CHAT_ENDPOINT,
};
