//! Session chat host actions and the app modal bridge, chat drafts and attachments, and opening links and files from a chat, one sibling module per concern (each with its own `impl GhostexGpuiApp` block).

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: sidebar/app-modal/session-chat CEF bridge handlers and chat host actions

mod coordinator_v2_upgrade;
pub(crate) mod drafts_and_attachments;
mod file_browser;
mod file_open;
pub(crate) mod free_prompt;
mod host_actions;
pub(crate) mod run_in_terminal;
pub(crate) mod runnable_links;
pub(crate) mod session_details;
pub(crate) mod sounds;

pub(crate) use drafts_and_attachments::*;
pub(crate) use runnable_links::OtherAppLinkSource;
