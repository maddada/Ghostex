//! Run in terminal for the commands Ghostex shows a user (the Linux update command first).
mod installs;
mod registry;
mod terminal;

pub(crate) use installs::{failed_agent_cli_job_id, failed_tool_job_id};
pub(crate) use registry::{
    AGENT_SWITCH_INSTALL, AGENT_SYSTEM_UPDATE, BUN_UPGRADE, CLAUDE_SWAP_INSTALL,
    CODEX_SWAP_INSTALL, GEMINI_API_CONFIGURE, GH_AUTH_LOGIN, GH_PROJECTS_SCOPE, GLAB_AUTH_LOGIN,
    GWS_AUTH_SETUP, LINUX_UPDATE, SYSTEM_TOOLS_INSTALL,
};
// Only Linux's Enable SSH (remote_access/ssh_enable.rs) offers it.
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use registry::SSH_SERVER;
pub(crate) use terminal::{
    close_terminal, handle_open_shown_command_terminal_http, run_in_project_terminal,
    OPEN_SHOWN_COMMAND_TERMINAL_ENDPOINT,
};
