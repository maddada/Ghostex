//! A chat of another computer on screen here: that computer hears that its updates were read
//! (gx-core `updates_read.rs`).

use std::sync::{Mutex, PoisonError};

use ghostex_gx_core::AgentActivityReport;
use ghostex_gx_core::updates_read::UpdatesRead;

use super::report::report_agent_activity;
use crate::GhostexGpuiApp;
use crate::app::gx_store::client_presence::sessions_in_front_of_user;
use crate::app::gx_store::host::now_ms;

/// One for the process: every workspace window has a store of its own, over the same chats.
static READ: Mutex<Option<UpdatesRead>> = Mutex::new(None);

impl GhostexGpuiApp {
    /// Runs with every frame and every change of the rows, so a chat that was open before its
    /// updates came, or before the user came back, counts as well.
    pub(crate) fn gx_store_report_updates_read(&self, cx: &gpui::App) {
        for session in sessions_in_front_of_user(cx) {
            let Some(connection) = session
                .machine
                .remote_id()
                .and_then(|machine| self.remote_gxserver_connections.get(machine))
            else {
                continue;
            };
            let Some(row) = self.gx_store.core.presentation().session(&session) else {
                continue;
            };
            let report = READ
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(UpdatesRead::default)
                .take(&session, &row, now_ms());
            if report {
                cx.background_executor()
                    .spawn(report_agent_activity(
                        Some(connection.request_target()),
                        session,
                        AgentActivityReport::Acknowledge,
                        None,
                    ))
                    .detach();
            }
        }
    }
}
