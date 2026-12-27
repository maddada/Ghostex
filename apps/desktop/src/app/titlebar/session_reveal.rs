use crate::GhostexGpuiApp;
use crate::prelude::*;

impl GhostexGpuiApp {
    pub(crate) fn reveal_sidebar_session(
        &mut self,
        session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        // CDXC:Sidebar 2026-09-20 DECISION:
        // User (ruling 7B): the floating reveal is on all three platforms, so Reveal Active Session
        // floats the sidebar everywhere and never changes its saved collapsed state. This
        // supersedes the Windows and Linux behaviour of expanding the docked sidebar instead.
        if self.sidebar_layout_collapsed() {
            self.floating_reveal.want.sidebar = true;
            self.update_sidebar_reveal(true, false, cx);
        }
        self.show_session_row_in_sidebar(session_id, cx);
    }

    /// Unfolds and scrolls to a session's row, without floating a hidden sidebar out.
    pub(crate) fn show_session_row_in_sidebar(
        &mut self,
        session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let request_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("current time is after the Unix epoch")
            .as_micros() as u64;
        // This reveal is this app's own, so it never came back on the runtime's facts channel: the
        // store records it as the newest request (which is what the installed list carries and what
        // scrolls the row into view) and answers it here rather than waiting for the publish that
        // used to carry it back (gx_store/runtime_facts.rs). Those two calls are the WHOLE reveal:
        // the `revealSidebarSession` message that went out beside them until 2026-09-21 was read by
        // the sidebar page, which is deleted, and by nothing since.
        self.gx_store_note_local_sidebar_reveal(session_id, request_id);
        self.gx_store_note_sidebar_reveal(session_id, request_id, cx);
    }
}
