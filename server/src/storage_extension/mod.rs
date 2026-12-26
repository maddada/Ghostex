//! The Storage extension, gxserver's side: the `ghostex-storage` disk scanner it downloads on
//! Install (install.rs), runs one-shot (helper.rs) for the disk map (scan.rs) and sizes, the
//! "Ghostex space" list (space.rs, worktrees.rs), removals (remove.rs), the cleanup passes the
//! Storage page's switches turn on (cleanup.rs) and the low-space notice (notices.rs).
//!
//! SEE-ALSO: packages/gx-protocol/src/storage_component.rs (the contract), server/storage-scan (the
//! scanner), apps/desktop/src/app/native_storage (the Storage page),
//! server/src/server/work_cleanup_threads.rs (a coordinator's merged threads, with their banner).

mod cleanup;
mod helper;
pub(crate) mod http;
pub(crate) mod install;
mod notices;
mod remove;
mod scan;
mod settings;
mod space;
mod volume;
mod worktrees;

use std::sync::Arc;

use crate::server::AppState;

pub(crate) use http::{handle_storage_http, STORAGE_ENDPOINTS};

/// Whether the disk scanner is installed here.
pub(crate) fn installed() -> bool {
    install::installed().is_some()
}

/// Whether "Warn when low on space" is on, which the computer-load notice
/// (server/src/computer_load/notice.rs) follows for its disk part too.
pub(crate) fn low_space_warning_on(state: &AppState) -> bool {
    settings::switch(state, settings::LOW_SPACE_WARNING)
}

/// At gxserver start: the cleanup passes (a while after start, then daily) and the low-space watch.
pub(crate) fn start(state: Arc<AppState>) {
    cleanup::start_scheduled_cleanups(state.clone());
    notices::start_low_space_watch(state);
}
