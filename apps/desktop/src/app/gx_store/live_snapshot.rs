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
    /// sidebar row draws (`iconDataUrl`), from the live store as above, so the Project dropdown
    /// shows it without a gxserver read. A project the store does not hold keeps its letter tile.
    pub(crate) fn with_project_settings_icons(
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

    /// The letter or icon chosen for a project when `picture` is the picture gxserver stored of it
    /// (server/src/project_icon/chosen.rs `draw_into`), for a place that was handed only the
    /// picture. That picture has a tile of its own, so on the glass it would be a square in a square.
    pub(crate) fn gx_store_tile_of_picture(
        &self,
        picture: &str,
    ) -> Option<ghostex_gx_protocol::ProjectIconTile> {
        self.gx_store
            .core
            .presentation()
            .machines()
            .flat_map(|(_, machine)| machine.domain_projects())
            .find_map(|(_, project)| {
                let chosen = project.get("identityIcon")?;
                if chosen["iconDataUrl"].as_str() != Some(picture) {
                    return None;
                }
                let mut tile = ghostex_gx_protocol::ProjectIconTile::read(chosen)?;
                tile.letter = Some(tile.letter_for(project["name"].as_str().unwrap_or_default()));
                Some(tile)
            })
    }
}
