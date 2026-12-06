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
}
