//! A connected computer's menu in the sidebar: what the computers of the Unified filter open.
//!
//! CDXC:RemoteMachines 2027-01-02 DECISION: the sidebar has no icon or tab per computer any more
//! (gx-core `sidebar_view/merged.rs`), so the computer icons beside the Spaces (2026-11-11) and the
//! card a click on one opened (Q1562) went with them. Open screen stays in this menu, in Devices and
//! in Settings.
//! SEE-ALSO: unified/header.rs (`unified_filter_row_menu`, which opens it), remote_screen_state.rs.

use crate::GhostexGpuiApp;
use serde_json::json;

impl GhostexGpuiApp {
    /// The menu a remote machine's row in the Unified filter dropdown opens. This computer has none.
    pub(crate) fn native_machine_tab_menu(&self, machine_id: &str) -> serde_json::Value {
        serde_json::Value::Array(self.native_machine_menu_items(machine_id))
    }

    /// The rows of a remote computer's menu.
    fn native_machine_menu_items(&self, machine_id: &str) -> Vec<serde_json::Value> {
        #[cfg(not(ghostex_web))]
        if crate::app::gx_store::linked::link_only(machine_id).is_some() {
            return vec![
                json!({"label":"Manage Devices","icon":"settings","command":{"type":"machineAction","action":"configure","machineId":machine_id}}),
            ];
        }
        let mut items = Vec::new();
        if let Some(label) = self
            .remote_app_update_tab_badge(machine_id)
            .and_then(|update| update.menu_label)
        {
            items.push(json!({"label": label, "icon": "download", "command": {"type": "remoteAppUpdate", "op": "install", "remoteMachineId": machine_id}}));
            items.push(json!({"separator": true}));
        }
        // CDXC:RemoteScreen 2026-12-06 DECISION: Open screen leads a connected computer's menu
        // while it has Remote screen turned on (Q665, app/remote_screen_state.rs).
        if self.remote_screen_open_available(machine_id) {
            items.push(json!({"label": "Open screen", "icon": "device-desktop", "command": {"type": "openRemoteScreen", "machineId": machine_id}}));
            items.push(json!({"separator": true}));
        }
        items.push(json!({"label": "Hide Machine", "icon": "eye-off", "command": {"type": "machineAction", "action": "hide", "machineId": machine_id}}));
        // The tab's workspace on this computer (gx-core `machine_workspace_menu`).
        if let Some(workspace_menu) = self.gx_store_machine_workspace_menu(machine_id) {
            items.push(workspace_menu);
        }
        items.push(json!({"separator": true}));
        items.push(json!({"label": "Manage Devices", "icon": "settings", "command": {"type": "machineAction", "action": "configure", "machineId": machine_id}}));
        items
    }
}
