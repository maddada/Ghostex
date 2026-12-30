//! What an update of Ghostex does to the terminals and agents that run on the computer.
//!
//! CDXC:Updates 2026-12-30 WHY:
//! macOS and Linux keep them, and so does Windows with WSL, whose sessions run inside Linux. In native Windows the session hosts (`wmx.exe`) and the agents under them run from the app's own folder (`Ghostex\current\resources\native`), and Velopack's Update.exe ends every program in that folder before it replaces it. The Update button's tooltip, the Updates list and the page said all the same that sessions keep running, and nothing asked first. So each of them says it as it is there, and an update that the user starts at this computer while something runs goes through the update window, which says how many end (`install_updates`, window/update_available_modal.rs).
//! SEE-ALSO: go_back/swap.rs (Go back moves the folder aside instead, so there they keep running), server/src/updates/items.rs (the note of this computer's Ghostex).

/// Whether updating this computer's Ghostex ends its running terminals and agents.
pub(crate) fn app_update_ends_sessions() -> bool {
    use crate::windows_terminal_backend::{WindowsTerminalBackendPreference, current_preference};
    cfg!(windows) && current_preference() == WindowsTerminalBackendPreference::PowerShell
}

impl crate::GhostexGpuiApp {
    /// How many terminals and agents an update of this computer's Ghostex would end now.
    pub(crate) fn sessions_app_update_ends(&self) -> usize {
        match app_update_ends_sessions() {
            true => ghostex_gx_core::running_local_session_ids(&self.gx_store.core).len(),
            false => 0,
        }
    }
}
