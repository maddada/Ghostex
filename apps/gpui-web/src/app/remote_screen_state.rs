//! The web build's stand-in for the desktop's `remote_screen_state.rs`: a page follows no
//! computer's Remote screen status, so it shows no Open screen entry.

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn remote_screen_open_available(&self, _machine_id: &str) -> bool {
        false
    }

    pub(crate) fn remote_screen_open_machines(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// A page never turns another computer's Remote screen on (the desktop's Turn on).
    pub(crate) fn remote_screen_can_turn_on(&self, _machine_id: &str) -> bool {
        false
    }

    /// A page never turns another computer's Remote screen on, so nothing is on its way.
    pub(crate) fn remote_screen_turning_on(&self, _machine_id: &str) -> bool {
        false
    }
}

/// A page follows no computer's macOS screen permissions (stand-in for desktop `remote_screen_state`).
pub(crate) fn remote_screen_permission_hint(_machine_id: &str, _name: &str) -> Option<String> {
    None
}
