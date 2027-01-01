//! Mute and Unmute on a project's and a Space's menu (server/src/inbox_list/mutes.rs): a project's
//! goes to its gxserver's Inbox choices, a Space's into this computer's Spaces document, written
//! like Hide Space's (space_hide.rs).

use ghostex_gx_core::{
    MachineId, ProjectKey, SpacesDocument, copies_on_other_computers, plan_space_muted,
};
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

    /// Mutes or unmutes a project on every computer that has it: a mute is kept by each gxserver, and
    /// the sidebar shows the copies as one project. A copy whose computer is away keeps its own.
    pub(crate) fn gx_store_mute_project(
        &mut self,
        project: ProjectKey,
        muted: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        for copy in std::iter::once(project.clone()).chain(self.gx_store_other_copies(&project)) {
            let params = json!({ "op": "mute", "projectId": copy.project_id, "muted": muted });
            self.gx_store_choose_inbox_project(copy.machine, params, cx);
        }
    }

    /// The Muted list in Settings unmutes this computer's copy itself (tabs/general/muted.rs); this
    /// brings the copies on other computers along.
    pub(crate) fn gx_store_mute_follows_settings(
        &mut self,
        params: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let project = ProjectKey {
            machine: MachineId::Local,
            project_id: params["projectId"].as_str().unwrap_or_default().to_string(),
        };
        for copy in self.gx_store_other_copies(&project) {
            let mut params = params.clone();
            params["projectId"] = json!(copy.project_id);
            self.gx_store_choose_inbox_project(copy.machine, params, cx);
        }
    }

    pub(super) fn gx_store_other_copies(&self, project: &ProjectKey) -> Vec<ProjectKey> {
        // The list says it when it shows every computer's projects as one; else their origins do.
        if !self.gx_store.sidebar_list.last_inputs.host.merge_machines {
            return copies_on_other_computers(self.gx_store.core.presentation(), project);
        }
        (self.gx_store.sidebar_list.view())
            .project_copies(&project.to_sidebar_group_id())
            .into_iter()
            .flatten()
            .filter(|copy| copy.connected)
            .filter_map(|copy| ProjectKey::parse_sidebar_group_id(&copy.group_id))
            .filter(|copy| copy != project)
            .collect()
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
                let group = message["groupId"].as_str().unwrap_or_default();
                if let Some(project) = ProjectKey::parse_sidebar_group_id(group) {
                    self.gx_store_mute_project(project, muted, cx);
                }
                true
            }
            Some("setSpaceMuted") => {
                let held: SpacesDocument = self.gx_store.spaces.sync.document().clone();
                let space_id = message["spaceId"].as_str().unwrap_or_default();
                if let Some(document) = plan_space_muted(&held, space_id, muted) {
                    self.gx_document_edit::<SpacesDocument>(document, cx);
                } else if let Some(id) = message["machineId"].as_str() {
                    // A Space only that computer has (the Inbox lists every computer's).
                    let params = json!({ "op": "muteSpace", "spaceId": space_id, "muted": muted });
                    self.gx_store_choose_inbox_project(
                        MachineId::Remote(id.to_string()),
                        params,
                        cx,
                    );
                }
                true
            }
            _ => false,
        }
    }
}
