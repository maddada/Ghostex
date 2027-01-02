pub(crate) mod child_output;
#[cfg(windows)]
pub(crate) mod desktop_session;
#[cfg(windows)]
mod desktop_shell;
pub(crate) mod disk_space;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod file_watch;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) mod folder_watch;
#[cfg(target_os = "macos")]
mod folder_watch_macos;
#[cfg(any(windows, target_os = "macos"))]
mod folder_watch_shared;
pub mod git_program;
pub(crate) mod kept_file;
#[cfg(windows)]
pub(crate) mod launch_context;
#[cfg(target_os = "linux")]
pub mod linux_desktop_env;
pub(crate) mod live_path;
pub(crate) mod opened_path;
#[cfg(unix)]
pub(crate) mod orphans;
pub(crate) mod owner_only;
pub mod process;
#[cfg(windows)]
pub(crate) mod process_files;
pub(crate) mod process_start;
pub mod resources;
pub mod shell;
#[cfg(windows)]
pub(crate) mod standard_user;
pub(crate) mod symlinks;
#[cfg(windows)]
pub(crate) mod windows_app_dirs;
