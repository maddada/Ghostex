// C1 wave-3 re-cluster: local workspace session-key/attach/lifecycle plumbing, including the local and remote workspace session mapping persistence helpers, moved verbatim out of the
// types1.rs..types6.rs chunk split (docs/2026-08-22/repo-restructure/SPLITS.md
// C1) into this descriptively named module per its FOLLOW-UPS.md note (pure
// move, no logic changes).

use crate::app::consts::*;
use crate::app::helpers::board_gxserver::focus_state::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::sidebar_bridge::request_allowlist::*;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::helpers::remote::types::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::json_helpers::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::workspace::defaults::*;
use crate::app::model::workspace_tree::*;
use crate::prelude::*;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct GpuiLocalWorkspaceSessionKey {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiLocalWorkspaceAttachIntent {
    Attach,
    Wake,
    RestoreWake,
}

impl GpuiLocalWorkspaceAttachIntent {
    pub(crate) fn rpc_path(self) -> &'static str {
        match self {
            Self::Attach => "/api/attachSessionMetadata",
            Self::Wake | Self::RestoreWake => "/api/wakeSession",
        }
    }

    pub(crate) fn for_focus(self, message: &GpuiSidebarWorkspaceTerminalFocusMessage) -> Self {
        if !message.wake_sleeping && self == Self::Attach {
            Self::Attach
        } else if message.keep_sleeping || message.startup_restore {
            Self::RestoreWake
        } else {
            Self::Wake
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiLocalWorkspaceAttachOrigin {
    SidebarFocus,
    /// A fork's focus, which names the session it was forked from as its placement target.
    /// Completion lands it unless the user selected something else in the meantime; it does not
    /// wait for the published focus to name the fork (CDXC:SessionFork 2026-09-24 in
    /// gx_store/sidebar_lifecycle.rs).
    Fork,
    SurfacedRestore,
    WakeRecovery,
    /// A keep-view focus (another project's remembered view stays up) whose
    /// session has no usable tab yet. Completion inserts or re-arms the tab as
    /// the pane's active one without switching to Agents or taking focus.
    BackgroundSelect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiLocalWorkspaceLifecycleAction {
    Close,
    Sleep,
    Wake,
}

impl GpuiLocalWorkspaceLifecycleAction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Sleep => "sleep",
            Self::Wake => "wake",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiLocalWorkspaceLifecycleMutationKind {
    DirectClose,
    ScopedClose,
    DirectSleep,
    DirectWake,
    /// CDXC:Workarea 2026-09-04 WHY:
    /// A startup-restore wake of any pane, including the focused pane.
    /// It mutates the tab exactly like `DirectWake`, but the sidebar must not move its focused session to it: every restored split pane wakes at once, the RPCs finish in any order, and the last one to finish used to become the persisted focus, so the next restart came back on a different pane's session.
    RestoreWake,
    ScopedSleep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GpuiLocalWorkspaceLifecycleRequest {
    pub(crate) action: GpuiLocalWorkspaceLifecycleAction,
    pub(crate) mutation_kind: GpuiLocalWorkspaceLifecycleMutationKind,
    pub(crate) pane_id: WorkspacePaneId,
    pub(crate) replacement_shell_session_id: Option<TerminalSessionId>,
    pub(crate) shell_session_id: TerminalSessionId,
}

pub(crate) fn gpui_local_workspace_lifecycle_request_is_pending(
    requests: &HashMap<u64, GpuiLocalWorkspaceLifecycleRequest>,
    request: &GpuiLocalWorkspaceLifecycleRequest,
) -> bool {
    /*
    CDXC:Workarea 2026-06-27-00:33:
    Pending mapped Sleep/Wake requests must de-dupe only exact native mutations. Direct/scoped Sleep, replacement focus, and pane origin carry different macOS tab semantics, so session/action-only de-dupe can apply the wrong UX when a second request races an async SidebarApp ack. Close is local-first and never enters this pending set.
    */
    requests.values().any(|pending| pending == request)
}

impl From<&GpuiSidebarWorkspaceTerminalFocusMessage> for GpuiLocalWorkspaceSessionKey {
    fn from(message: &GpuiSidebarWorkspaceTerminalFocusMessage) -> Self {
        Self {
            project_id: message.project_id.clone(),
            session_id: message.session_id.clone(),
        }
    }
}

impl From<&GpuiSidebarWorkspaceTerminalRenameCommandMessage> for GpuiLocalWorkspaceSessionKey {
    fn from(message: &GpuiSidebarWorkspaceTerminalRenameCommandMessage) -> Self {
        Self {
            project_id: message.project_id.clone(),
            session_id: message.session_id.clone(),
        }
    }
}

pub(crate) fn local_workspace_session_mappings_to_shell_state_json(
    mappings: &HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
    workspace: &WorkspaceModel,
) -> serde_json::Value {
    let mut entries = mappings
        .iter()
        .filter(|(_, shell_session_id)| workspace.has_session(**shell_session_id))
        .map(|(key, shell_session_id)| {
            (
                shell_session_id.0,
                key.project_id.as_str(),
                key.session_id.as_str(),
            )
        })
        .collect::<Vec<_>>();
    entries.sort_unstable();
    serde_json::Value::Array(
        entries
            .into_iter()
            .map(|(shell_session_id, project_id, session_id)| {
                serde_json::json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "shellSessionId": shell_session_id,
                })
            })
            .collect(),
    )
}

pub(crate) fn remote_workspace_session_mappings_to_shell_state_json(
    mappings: &HashMap<GpuiRemoteAttachSessionKey, TerminalSessionId>,
    workspace: &WorkspaceModel,
    workspace_project_id: Option<&str>,
) -> serde_json::Value {
    let mut entries = mappings
        .iter()
        .filter_map(|(key, shell_session_id)| {
            let scoped_project_id = gpui_remote_scoped_project_id(
                key.remote_machine_id.as_str(),
                key.project_id.as_str(),
            );
            (workspace_project_id == Some(scoped_project_id.as_str())
                && workspace.has_session(*shell_session_id))
            .then_some({
                (
                    shell_session_id.0,
                    key.remote_machine_id.as_str(),
                    key.project_id.as_str(),
                    key.session_id.as_str(),
                )
            })
        })
        .collect::<Vec<_>>();
    entries.sort_unstable();
    serde_json::Value::Array(
        entries
            .into_iter()
            .map(
                |(shell_session_id, remote_machine_id, project_id, session_id)| {
                    serde_json::json!({
                        "remoteMachineId": remote_machine_id,
                        "projectId": project_id,
                        "sessionId": session_id,
                        "shellSessionId": shell_session_id,
                    })
                },
            )
            .collect(),
    )
}

pub(crate) fn local_workspace_session_mappings_from_shell_state(
    value: &serde_json::Value,
    workspace: &WorkspaceModel,
) -> Option<HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>> {
    let entries = value.as_array()?;
    if entries.len() > GPUI_SIDEBAR_WORKSPACE_TAB_SESSIONS_MAX {
        return None;
    }
    let mut mappings = HashMap::with_capacity(entries.len());
    let mut mapped_shell_session_ids = HashSet::with_capacity(entries.len());
    for entry in entries {
        let object = entry.as_object()?;
        if object.len() != 3
            || !object.contains_key("projectId")
            || !object.contains_key("sessionId")
            || !object.contains_key("shellSessionId")
        {
            return None;
        }
        let project_id = json_string_field(object, "projectId")?.trim();
        let session_id = json_string_field(object, "sessionId")?.trim();
        let shell_session_id = TerminalSessionId(json_u64_field(object, "shellSessionId")?);
        if !gpui_remote_sidebar_project_id_allowed(project_id)
            || !gpui_sidebar_local_gxserver_session_id_allowed(session_id)
            || !workspace.has_session(shell_session_id)
        {
            return None;
        }
        let key = GpuiLocalWorkspaceSessionKey {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
        };
        if mappings.insert(key, shell_session_id).is_some()
            || !mapped_shell_session_ids.insert(shell_session_id)
        {
            return None;
        }
    }
    Some(mappings)
}

pub(crate) fn remote_workspace_session_mappings_from_shell_state(
    value: &serde_json::Value,
    workspace: &WorkspaceModel,
    workspace_project_id: Option<&str>,
) -> Option<HashMap<GpuiRemoteAttachSessionKey, TerminalSessionId>> {
    let entries = value.as_array()?;
    if entries.len() > GPUI_SIDEBAR_WORKSPACE_TAB_SESSIONS_MAX {
        return None;
    }
    let mut mappings = HashMap::with_capacity(entries.len());
    let mut mapped_shell_session_ids = HashSet::with_capacity(entries.len());
    for entry in entries {
        let object = entry.as_object()?;
        if object.len() != 4
            || !object.contains_key("remoteMachineId")
            || !object.contains_key("projectId")
            || !object.contains_key("sessionId")
            || !object.contains_key("shellSessionId")
        {
            return None;
        }
        let remote_machine_id = json_string_field(object, "remoteMachineId")?.trim();
        let project_id = json_string_field(object, "projectId")?.trim();
        let session_id = json_string_field(object, "sessionId")?.trim();
        let shell_session_id = TerminalSessionId(json_u64_field(object, "shellSessionId")?);
        let remote_machine_id = gpui_normalize_remote_machine_id(remote_machine_id)?;
        let scoped_project_id =
            gpui_remote_scoped_project_id(remote_machine_id.as_str(), project_id);
        if !gpui_remote_sidebar_project_id_allowed(project_id)
            || !gpui_remote_sidebar_session_id_allowed(session_id)
            || workspace_project_id != Some(scoped_project_id.as_str())
            || !workspace.has_session(shell_session_id)
        {
            return None;
        }
        let key = GpuiRemoteAttachSessionKey {
            remote_machine_id,
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
        };
        if mappings.insert(key, shell_session_id).is_some()
            || !mapped_shell_session_ids.insert(shell_session_id)
        {
            return None;
        }
    }
    Some(mappings)
}
