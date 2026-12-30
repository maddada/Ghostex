//! What an update of Ghostex does to the terminals and agents that run on the computer.
//!
//! CDXC:Updates 2026-12-30 WHY:
//! macOS and Linux keep them, and so does Windows with WSL, whose sessions run inside Linux. In native Windows the session hosts (`wmx.exe`) and the agents under them run from the app's own folder (`Ghostex\current\resources\native`), and Velopack's Update.exe ends every program in that folder before it replaces it. The Update button's tooltip, the Updates list and the page said all the same that sessions keep running, and nothing asked first. So each of them says it as it is there, and an update that the user starts at this computer, in the app or from the tray icon, goes through the update window, which says how many end (`install_updates`, server/src/app_update/http.rs, window/update_available_modal.rs), also while nothing runs yet: what starts during the download would end without a word.
//! SEE-ALSO: go_back/swap.rs (Go back moves the folder aside instead, so there they keep running), server/src/updates/items.rs (the note of this computer's Ghostex).

use ghostex_gx_core::MachineId;

use crate::app::window::update_available_modal::EndingSessions;

/// Whether updating this computer's Ghostex ends its running terminals and agents.
pub(crate) fn app_update_ends_sessions() -> bool {
    use crate::windows_terminal_backend::{WindowsTerminalBackendPreference, current_preference};
    cfg!(windows) && current_preference() == WindowsTerminalBackendPreference::PowerShell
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
        match ghostex_gx_core::running_local_session_ids(core).len() {
            0 => EndingSessions::None,
            count => EndingSessions::Some(count),
        }
    }
}
