//! Undo for Settings > Agents > Delete agent.
//!
//! CDXC:AgentLauncher 2026-12-29 DECISION:
//! User, on the Settings pages: Delete agent goes at once and gets a notice with Undo. The page
//! sends the writes that make the agent what it was (its row, off if it was off, its place in the
//! list) with the delete; Undo runs them one after the other.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::sidebar::metadata_apply::gpui_apply_sidebar_agent_metadata_write;
use crate::app::helpers::sidebar::metadata_write_builders::gpui_sidebar_agent_metadata_write_from_command;
use crate::app::helpers::sidebar::sidebar_defaults_types::{
    GpuiSidebarAgentMetadataWrite, GpuiSidebarMetadataWriteKind,
};

/// An agent that is being deleted, and what brings it back.
pub(super) struct DeletedAgent {
    name: String,
    writes: Vec<GpuiSidebarAgentMetadataWrite>,
}

impl DeletedAgent {
    /// `None` for any other command, and for a delete that came without its way back.
    pub(super) fn from_command(command: &Map<String, Value>) -> Option<Self> {
        if command.get("type")?.as_str()? != "deleteSidebarAgent" {
            return None;
        }
        let writes = command
            .get("restore")?
            .as_array()?
            .iter()
            .map(|write| gpui_sidebar_agent_metadata_write_from_command(write.as_object()?).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            name: command.get("name")?.as_str()?.to_string(),
            writes,
        })
    }
}

impl GhostexGpuiApp {
    /// The agent is gone: its row goes too, and the notice offers it back.
    pub(super) fn agent_was_deleted(&mut self, agent: DeletedAgent, cx: &mut gpui::Context<Self>) {
        self.agent_list_changed(cx);
        let title = ghostex_i18n::tr_args("{name} deleted", &[("name", &agent.name)]);
        let app = cx.weak_entity();
        // Raised here, not by the page's `toast_with_undo`: the delete is known to have worked.
        self.show_settings_toast(
            "success",
            title,
            String::new(),
            Some(Rc::new(move |cx| {
                let writes = agent.writes.clone();
                let _ = app.update(cx, |app, cx| app.bring_agent_back(writes, cx));
            })),
            cx,
        );
    }

    fn bring_agent_back(
        &mut self,
        writes: Vec<GpuiSidebarAgentMetadataWrite>,
        cx: &mut gpui::Context<Self>,
    ) {
        let active_project_id = self.gpui_app_modal_active_project_id();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    writes.into_iter().try_for_each(|write| {
                        gpui_apply_sidebar_agent_metadata_write(write, active_project_id.clone())
                            .map(drop)
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.finish_gpui_sidebar_metadata_write(
                    GpuiSidebarMetadataWriteKind::Agents,
                    result.map(|()| None),
                    None,
                    cx,
                );
                this.agent_list_changed(cx);
            });
        })
        .detach();
    }

    /// Settings > Agents reads its list again. It follows the agents that are on by itself; one
    /// that is off comes and goes without a trace there.
    fn agent_list_changed(&mut self, cx: &mut gpui::Context<Self>) {
        self.dispatch_open_gpui_app_modal_message(json!({ "type": "agentRosterChanged" }), cx);
    }
}
