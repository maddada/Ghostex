//! Mute and Unmute on a project's and a Space's menu (server/src/inbox_list/mutes.rs): a project's
//! goes to its gxserver's Inbox choices, a Space's into this computer's Spaces document, written
//! like Hide Space's (space_hide.rs).

use ghostex_gx_core::{MachineId, SpacesDocument, plan_space_muted};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Whether this computer's Space is muted; `None` for one that can't be (Home, Other, Active
    /// projects, another computer's).
    pub(crate) fn gx_store_space_muted(&self, space_id: &str) -> Option<bool> {
        self.gx_store_space_hidden(space_id)?;
        let document = self.gx_store.spaces.sync.document();
        document.state.spaces.get(space_id).map(|space| space.muted)
    }

    /// Answers `setProjectMuted` and `setSpaceMuted`. Returns `true` when the command is one.
    pub(crate) fn gx_store_run_mute(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let message = match command["type"].as_str() {
            Some("command") => &command["message"],
            _ => command,
        };
        let muted = message["muted"] == true;
        match message["type"].as_str() {
            Some("setProjectMuted") => {
                let params =
                    json!({ "op": "mute", "projectId": message["projectId"], "muted": muted });
                self.gx_store_choose_inbox_project(MachineId::Local, params, cx);
                true
            }
            Some("setSpaceMuted") => {
                let held: SpacesDocument = self.gx_store.spaces.sync.document().clone();
                let space_id = message["spaceId"].as_str().unwrap_or_default();
                if let Some(document) = plan_space_muted(&held, space_id, muted) {
                    self.gx_document_edit::<SpacesDocument>(document, cx);
                }
                true
            }
            _ => false,
        }
    }
}
