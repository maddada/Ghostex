//! Creating and opening things from the sidebar and its hosts, performed in Rust instead of the
//! old app runtime (the F4 family of docs/2026-09-25/app-runtime-port/PLAN.md).
//!
//! `claim` holds the three doors these commands arrive through (the sidebar dispatch, the host
//! message allowlist and the app modal host's `sidebarCommand`) and the counters; `browser` holds
//! the two browser opens and the Find Prompts shortcut, which only ever looped back into Rust;
//! `projects` a project's Remove and Close; `board` and `board_links_host` the Project Board's
//! conversation requests.

mod agent;
mod asked_from;
mod board;
mod board_links_host;
mod bot;
mod browser;
mod claim;
mod cloud_box_setup;
mod command_terminal;
mod coordinator;
#[cfg(not(ghostex_web))]
mod failed_start;
mod focus_created;
mod folder_pick;
mod help_chat_timing;
mod os_integration;
mod projects;
mod shown_command_terminal;
mod start;
mod terminal;

pub(crate) use asked_from::AskedFrom;
pub(crate) use claim::CreateHost;
pub(crate) use start::{Landed, Start, StartProblem, StartWhat};
