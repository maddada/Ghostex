#[cfg(not(windows))]
mod atuin_pty_proxy;
#[cfg(not(windows))]
mod bash_startup;
mod codex_wrapper;
pub(crate) use codex_wrapper::{
    find_real_codex_in, find_real_codex_on_path, is_codex_wrapper, CODEX_VALUE_OPTIONS,
};
pub mod endpoint;
pub mod env;
#[cfg(not(windows))]
mod fish_startup;
mod foreground_job;
mod grok_startup;
mod guarded_send;
mod input_chunks;
#[cfg(unix)]
pub(crate) mod ipc_frame;
pub mod launch;
#[cfg(test)]
mod omp_identity_tests;
pub mod probe_cache;
mod process_context;
pub(crate) use process_context::{process_context, working_folder_gone};
pub mod process_identity;
#[cfg(unix)]
mod process_owner;
#[cfg(target_os = "macos")]
pub(crate) mod process_table_macos;
mod prompt_line_clear;
mod shell_prompt;
#[cfg(windows)]
mod shell_prompt_windows;
pub(crate) use prompt_line_clear::session_line_clear_input;
#[cfg(windows)]
pub use shell_prompt_windows::{run_console_at_prompt_child, CONSOLE_AT_PROMPT_COMMAND};
pub mod provider;
mod read_text_suggestion;
pub mod screen_capture;
pub mod scripts;
#[cfg(windows)]
pub(crate) mod scripts_windows;
#[cfg(unix)]
pub(crate) mod unix_client;
#[cfg(windows)]
mod wmx_client;
#[cfg(windows)]
pub(crate) use scripts_windows::*;
mod lost_folder_access;
#[cfg(not(windows))]
mod session_bin;
pub mod session_glue;
mod session_tree;
pub(crate) use lost_folder_access::{
    restart as restart_after_lost_folder_access, start_lost_folder_access_watch,
    ACTION_RESTART as LOST_FOLDER_ACCESS_ACTION_RESTART,
    NOTICE_KIND as LOST_FOLDER_ACCESS_NOTICE_KIND,
};
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use session_tree::linux_acp_host_pid;
#[cfg(unix)]
pub(crate) use session_tree::{all_process_ids, process_tree_rows_below, process_tree_rows_limit};
pub(crate) use session_tree::{
    read_zmx_session_tree, RoundProcessList, SessionProcess, SessionTree,
};
mod session_host;
pub(crate) use session_host::{remove_unused_session_hosts, session_daemon_zmx};
#[cfg(unix)]
mod stranded_daemons;
#[cfg(test)]
mod tests;
pub mod types;
pub mod wire_cycle;
#[cfg(not(windows))]
mod zsh_startup;

pub use endpoint::*;
pub use env::*;
#[cfg(unix)]
pub(crate) use foreground_job::command_program;
pub(crate) use foreground_job::{
    zmx_session_agent_front, zmx_session_runs_foreground_command, AgentFront,
};
pub(crate) use guarded_send::{send_after_screen_check, ZmxCheckedSend};
pub(crate) use launch::*;
pub use probe_cache::*;
pub(crate) use process_identity::*;
pub use provider::*;
pub(crate) use screen_capture::*;
#[cfg(not(windows))]
pub use scripts::zmx_provider_prompt_editor_setup_shell_command;
pub(crate) use scripts::*;
pub(crate) use session_glue::*;
pub(crate) use shell_prompt::{
    zmx_session_is_at_prompt, zmx_session_takes_command, TERMINAL_BUSY_CODE,
};
#[cfg(unix)]
pub(crate) use stranded_daemons::{end_stranded_zmx_session_daemons, on_present_volume};
pub use types::*;
pub(crate) use wire_cycle::*;
