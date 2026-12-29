//! This machine's presentation snapshot as the app's live store holds it.
//!
//! CDXC:StateSync 2026-11-05 DECISION:
//! User (Q1244): the app's own readers take what its live store already holds instead of fetching
//! the whole snapshot over HTTP (about 0.9 MB on a Mac with 45 sessions, rebuilt by gxserver for
//! each read). The store keeps this machine current over the event socket, and its typed snapshot
//! carries the sessions, projects and groups whole (server test
//! `a_snapshot_survives_the_typed_store_whole`). Readers take it on the main thread before their
//! background work starts; a store that has not loaded this machine yet gives `None` and the
//! reader asks gxserver as before.

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The local machine's snapshot from the live store, shaped as `/api/readPresentationSnapshot`'s
    /// `snapshot`, or `None` while the stream has not delivered it.
    pub(crate) fn gx_store_local_snapshot_value(&self) -> Option<serde_json::Value> {
        let presentation = self.gx_store.core.presentation();
        let local = ghostex_gx_core::MachineId::Local;
        presentation.loaded_live(&local)?;
        serde_json::to_value(presentation.machine(&local)?.to_snapshot()?).ok()
    }

    /// Gives each project Settings > Projects lists (`hud.projectSettingsProjects`) the icon its
    /// sidebar row draws (`iconDataUrl`), from the live store as above, so the list shows it
    /// without a gxserver read, and marks Ghostex's own ones (`ghostexOwn`).
    pub(crate) fn with_project_settings_details(
        &self,
        mut message: serde_json::Value,
    ) -> serde_json::Value {
        let presentation = self.gx_store.core.presentation();
        let Some(machine) = presentation.machine(&ghostex_gx_core::MachineId::Local) else {
            return message;
        };
        let Some(projects) = message
            .pointer_mut("/hud/projectSettingsProjects")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return message;
        };
        for project in projects {
            let Some(project_id) = project["projectId"].as_str().map(str::to_string) else {
                continue;
            };
            if machine
                .loaded()
                .and_then(|loaded| loaded.project(&project_id))
                .is_some_and(ghostex_gx_core::is_ghostex_own_project)
            {
                project["ghostexOwn"] = serde_json::Value::Bool(true);
            }
            if let Some(tile) = ghostex_gx_core::project_sidebar_icon_tile(machine, &project_id) {
                project["iconTile"] = tile.to_icon();
            }
            if let Some(icon) = ghostex_gx_core::project_sidebar_icon_data_url(machine, &project_id)
            {
                project["iconDataUrl"] = serde_json::Value::String(icon);
            }
        }
        message
    }
}
