//! The armed Delayed Send of a workspace session, added to the dialog's open message
//! when the dialog is opened by the hotkey or by the session's own bar (named by its shell id), so
//! it shows the countdown the row's menu item shows (gx-core `delayed_send_seed`).

use ghostex_gx_core::{SessionKey, delayed_send_seed};
use serde_json::Value;

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Writes the daemon's Delayed Send fields of `session` into the open message.
    pub(crate) fn gx_store_seed_daemon_delayed_send(
        &self,
        open_message: &mut Value,
        session: &SessionKey,
    ) {
        let Some(open) = open_message.as_object_mut() else {
            return;
        };
        open.extend(delayed_send_seed(
            self.gx_store.sidebar_list.view(),
            &self.gx_store.core,
            session,
        ));
    }
}
