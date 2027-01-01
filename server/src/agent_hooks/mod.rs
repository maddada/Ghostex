mod ancestor_session;
pub mod api;
mod chat_channel_source;
mod claude_daemon;
pub(crate) mod claude_retention;
mod claude_session_record;
pub(crate) mod codex_status_line;
pub(crate) mod codex_trust;
pub mod config;
pub(crate) mod cursor_retired;
pub(crate) mod cursor_statusline;
pub mod event_mapping;
mod foreign_owner;
mod hermes_gateway;
pub(crate) mod hook_free;
mod hook_free_cleanup;
mod hook_store;
pub mod install;
pub(crate) mod native_mode;
pub(crate) mod nested_agent;
pub mod notify_runtime;
pub(crate) mod on_demand;
mod peer_start;
pub mod plugin_sources;
mod probe_cache;
pub mod probing;
pub mod resolution;
pub mod statusline;
pub(crate) mod statusline_command;
#[cfg(windows)]
mod statusline_launch_windows;
pub(crate) mod statusline_setting;
pub(crate) mod statusline_shared_limits;
pub(crate) mod statusline_styles;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(any(windows, test))]
pub(crate) mod wmx_pane;
mod zcode;

pub use ancestor_session::adopt_ancestor_session_for_cli;
pub use ancestor_session::caller_ancestry;
pub(crate) use ancestor_session::zmx_session_owning_agent;
pub(crate) use api::install_agent_hooks_for_running_agent;
pub(crate) use api::uninstall_agent_hooks_for_server;
pub use api::{
    install_agent_hooks, read_agent_hook_status, repair_installed_agent_hook_paths,
    uninstall_agent_hooks,
};
pub(crate) use claude_session_record::claude_session_record_live;
pub(crate) use hook_free_cleanup::remove_hook_free_agent_hooks;
pub(crate) use hook_store::write_claude_surface_record;
pub use notify_runtime::run_notify_hook;
pub(crate) use peer_start::install_for_peer_agent_start;
pub(crate) use resolution::read_claude_hook_surface_records;
pub(crate) use resolution::read_codex_hook_session_identities;
pub use statusline::run_statusline_hook;
#[cfg(windows)]
pub(crate) use wmx_pane::claude_processes;
pub(crate) use zcode::zcode_settings_files;
