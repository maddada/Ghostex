//! Quick Access as a model: the search over everything and its kinds (Chats, Projects, Files, Inbox,
//! Commands, Settings, Prompts), their data requests, filters, ranking and rows, and every command
//! the native window sends back.
//!
//! The host feeds it the sidebar's groups and HUD ([`QuickAccessData`]), the client storage it reads
//! ([`QuickAccessStorage`]) and a clock ([`QuickAccessClock`]), and performs the effects it returns.

mod commands;
mod controller;
mod controller_rows;
mod data;
mod feedback_command;
mod files;
mod found;
mod hotkeys;
mod icons;
mod names;
pub(crate) use names::parse_history_id;
mod pages;
mod preview;
mod projects;
mod prompts;
#[cfg(test)]
mod prompts_open_tests;
mod row_actions;
mod search;
mod search_rows;
mod session_titles;
mod sessions;
#[cfg(test)]
mod sessions_tests;
mod settings_names;
mod store_groups;
mod text;
mod wire;

pub use controller::{
    QuickAccessContext, QuickAccessController, QuickAccessEffect, QuickAccessTab,
};
pub use data::{
    HotkeyPlatformWire, QuickAccessCollection, QuickAccessData, QuickAccessExtension,
    QuickAccessHiddenItems, QuickAccessInboxItem, QuickAccessMachine, QuickAccessOpenTarget,
    QuickAccessRecoveredDraft, QuickAccessRemoteScreen, QuickAccessRunState, QuickAccessSession,
    QuickAccessSpace, QuickAccessStorage, QuickAccessStoreGroup,
};
pub use store_groups::quick_access_store_groups;
pub use text::{FixedClock, HotkeyPlatform, QuickAccessClock};
pub use wire::QuickAccessUpdate;
