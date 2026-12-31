//! The chat of a session on another computer, opened from what the sidebar already holds of it,
//! while the attach that wakes the session and reads its terminal still runs behind it.
//!
//! CDXC:RemoteMachines 2026-12-24 DECISION:
//! User, on the page "What else can feel instant", picked "Open a chat on another computer": the chat opens at once with its saved messages and catches up. If it fails, it stays open and says the computer can't be reached. Before, the Classic layout waited for that computer's answer before it showed the tab, and opened nothing while the computer was away. Ghostex Flow already opened it at once.

use ghostex_gx_core::SessionKey;
use ghostex_gx_protocol::PresentationSession;
use serde_json::{Value, json};

use crate::app::core::*;
use crate::app::helpers::agents_hub::workspace_agent_actions::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::cloud_box_attach::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::sidebar::native_action_types::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::workspace_tree::*;

impl GhostexGpuiApp {
    /// Shows the chat of a session whose click armed the Chat view. False when its row can't say
    /// that it is a chat, or it is not listed: the attach decides then, as it does for a terminal.
    pub(super) fn show_remote_chat_from_row(
        &mut self,
        key: &GpuiRemoteAttachSessionKey,
        pane_id: WorkspacePaneId,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let workspace_key = GpuiWorkspaceTerminalSessionKey::Remote(key.clone());
        if !self
            .pending_agents_chat_launch_intents
            .contains(&workspace_key)
        {
            return false;
        }
        let Some(metadata) = self.remote_chat_metadata(key) else {
            return false;
        };
        let keep_view = self.pending_keep_view_remote_focus.contains(key);
        self.show_pending_agents_chat_launch(workspace_key, &metadata, pane_id, keep_view, cx);
        self.remote_chat_is_open(key)
    }

    /// What the attach would say of a listed session whose agent has a chat.
    pub(super) fn remote_chat_metadata(&self, key: &GpuiRemoteAttachSessionKey) -> Option<Value> {
        let session = SessionKey::remote(
            key.remote_machine_id.as_str(),
            key.project_id.as_str(),
            key.session_id.as_str(),
        );
        let row = self.gx_store.core.presentation().session(&session)?;
        let metadata = attach_metadata_from_row(&row);
        metadata["attach"]
            .as_object()
            .and_then(gpui_workspace_attach_agent_icon)
            .and_then(crate::app::session_chat_surfaces::session_chat_agent_for_icon)?;
        Some(metadata)
    }

    /// Whether a session of a computer that isn't connected has a chat to open meanwhile.
    pub(crate) fn chat_opens_while_away(&self, session: &GpuiRemoteAttachSessionKey) -> bool {
        // A Cloud Box and a shared link say in their own words why they are away.
        !gpui_is_cloud_box_machine(&session.remote_machine_id)
            && crate::app::gx_store::linked::server(&session.remote_machine_id).is_none()
            && self.remote_chat_metadata(session).is_some()
    }

    /// Opens a chat whose computer isn't connected: it shows its saved messages and says so, and its
    /// terminal attaches when the computer is back (`attach_surfaced_remote_workspace_terminals`).
    pub(super) fn open_remote_chat_while_away(
        &mut self,
        reference: &GpuiRemoteAttachSessionReference,
        message: &GpuiSidebarNativeProjectPathActionMessage,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let session = GpuiRemoteAttachSessionKey::from(reference);
        if message.preferred_interface != GpuiPreferredAgentInterface::Chat
            || !self.chat_opens_while_away(&session)
        {
            return false;
        }
        let key = self.arm_remote_session_open(reference, message, cx);
        let beside = self.remote_opens_beside(&key);
        self.set_sidebar_gxserver_remote_attach_focus_state(&key, cx);
        if self.remote_attach_sessions.contains_key(&key) {
            self.show_rearming_gpui_remote_attach_tab(&key, cx);
        } else {
            let pane_id = self.agents_workspace.focused_pane;
            self.show_remote_chat_from_row(&key, pane_id, cx);
        }
        if let Some(front) = beside {
            self.split_remote_beside(&key, front, cx);
        }
        self.pending_keep_view_remote_focus.remove(&key);
        self.remote_chat_is_open(&key)
    }

    /// Whether the session's tab shows its chat.
    pub(super) fn remote_chat_is_open(&self, key: &GpuiRemoteAttachSessionKey) -> bool {
        self.remote_attach_sessions.get(key).is_some_and(|id| {
            self.agents_chat_mode_sessions.contains(id)
                && self.agents_workspace.pane_id_for_session(*id).is_some()
        })
    }
}

/// What `/api/attachSessionMetadata` would say of the session's name and agent, from its row.
fn attach_metadata_from_row(row: &PresentationSession) -> Value {
    json!({ "attach": {
        "agentIcon": row.agent_icon,
        "session": {
            "title": row.display_title.as_deref().unwrap_or(&row.title),
            "agentName": row.agent_name,
            "agentId": row.agent_id,
        },
    } })
}

/// Whether a failed attach needs a notice. A chat that is open already says when its computer can't
/// be reached and offers Retry; every other reason only the notice tells.
pub(super) fn failed_open_needs_notice(chat_open: bool, message: &str) -> bool {
    !(chat_open && message.contains("tunnel is not reachable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::helpers::project::attach_terminal::gpui_workspace_attach_title;

    fn row(agent_icon: Option<&str>) -> PresentationSession {
        serde_json::from_value(json!({
            "projectId": "P1", "sessionId": "G1", "groupId": "P1:active", "kind": "agent",
            "surface": "workspace", "sortKey": "1", "visibleInSidebarByDefault": true,
            "createdAt": "2026-12-24T00:00:00.000Z", "updatedAt": "2026-12-24T00:00:00.000Z",
            "lifecycleState": "running", "activity": "idle", "title": "claude",
            "displayTitle": "Search box", "agentIcon": agent_icon,
        }))
        .expect("the row parses")
    }

    #[test]
    fn a_chat_opens_from_its_row_and_a_terminal_waits() {
        let metadata = attach_metadata_from_row(&row(Some("claude")));
        let attach = metadata["attach"].as_object().unwrap();
        assert_eq!(gpui_workspace_attach_title(attach), "Search box");
        assert!(gpui_workspace_attach_agent_icon(attach).is_some());

        let metadata = attach_metadata_from_row(&row(None));
        let attach = metadata["attach"].as_object().unwrap();
        assert!(gpui_workspace_attach_agent_icon(attach).is_none());
    }

    #[test]
    fn a_failed_open_is_told_once() {
        let gone = "Remote gxserver tunnel is not reachable.";
        assert!(!failed_open_needs_notice(true, gone));
        assert!(failed_open_needs_notice(false, gone));
        // The open chat does not know of these.
        assert!(failed_open_needs_notice(
            true,
            "Session restore is blocked."
        ));
    }
}
