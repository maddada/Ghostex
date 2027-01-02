//! What an update of Ghostex does to the terminals and agents that run on the computer.
//!
//! CDXC:Updates 2027-01-01 WHY:
//! macOS and Linux keep them, and so does Windows with WSL, whose sessions run inside Linux. In native Windows they ended until packages/paths/src/windows_running_programs.rs moved their programs out of the updater's way, which the Ghostex that is installed does when it is updated. It can't for a portable copy or an install on another drive, so there they still end, and an update that the user starts at this computer, in the app or from the tray icon, goes through the update window, which says how many (`install_updates`, server/src/app_update/http.rs, window/update_available_modal.rs), also while nothing runs yet: what starts during the download would end without a word. Supersedes the 2026-12-30 note, from when every update in native Windows ended them.
//! SEE-ALSO: go_back/swap.rs (Go back moves the folder aside instead, so there they keep running), server/src/updates/items.rs (the note of this computer's Ghostex).

use ghostex_gx_core::MachineId;

use crate::app::window::update_available_modal::EndingSessions;

/// Whether updating this computer's Ghostex ends its running terminals and agents.
#[cfg(windows)]
pub(crate) fn app_update_ends_sessions() -> bool {
    use crate::windows_terminal_backend::{WindowsTerminalBackendPreference, current_preference};
    static KEEPS: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::current_exe().is_ok_and(|executable| {
            executable
                .parent()
                .is_some_and(ghostex_paths::windows_running_programs::update_keeps_sessions)
        })
    });
    current_preference() == WindowsTerminalBackendPreference::PowerShell && !*KEEPS
}

#[cfg(not(windows))]
pub(crate) fn app_update_ends_sessions() -> bool {
    false
}

impl crate::GhostexGpuiApp {
    /// What an update of this computer's Ghostex would end now.
    pub(crate) fn sessions_app_update_ends(&self) -> EndingSessions {
        let core = &self.gx_store.core;
        if !app_update_ends_sessions() {
            return EndingSessions::None;
        }
        if core.presentation().loaded_live(&MachineId::Local).is_none() {
            return EndingSessions::Unknown;
        }
        match ghostex_gx_core::started_local_session_count(core) {
            0 => EndingSessions::None,
            count => EndingSessions::Some(count),
        }
    }
}
