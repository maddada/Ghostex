// C1 wave-4 deferred split: apps/desktop/src/app/remote_conn.rs (~4.5k lines
// of `impl GhostexGpuiApp` methods) further divided into responsibility-scoped
// submodules, pure move, no logic changes. Each submodule holds its own
// `impl GhostexGpuiApp { .. }` block with a subset of the methods; since these
// are inherent impl methods on GhostexGpuiApp (not free functions or types),
// callers resolve them through `self.method_name(..)` regardless of which
// submodule defines them, so no re-export globs are needed here (unlike the
// os_cli/ and helpers/remote/ splits, which re-export free functions and
// types). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
pub(crate) mod app_modal_bridge;
pub(crate) mod app_update;
pub(crate) mod app_update_question;
pub(crate) mod attach_request;
pub(crate) mod attach_terminal;
mod beside;
pub(crate) mod chat_computers;
mod chat_from_row;
pub(crate) mod clone_job_and_preview;
pub(crate) mod connected_computers;
pub(crate) mod coordinator_catalog;
pub(crate) mod dispatch_results;
pub(crate) mod easy_connect_machines;
pub(crate) mod native_action;
pub(crate) mod presentation_and_watchdog;
pub(crate) mod project_browse_and_add;
pub(crate) mod project_files_open;
pub(crate) mod reconnect;
pub(crate) mod reconnect_ladder;
pub(crate) mod reconnect_schedule;
pub(crate) mod settings_and_install_probe;
pub(crate) mod settings_rpc;
pub(crate) mod sidebar_request_and_recent_projects;
pub(crate) mod sidebar_rpc;
#[cfg(target_os = "windows")]
mod windows_environment;
