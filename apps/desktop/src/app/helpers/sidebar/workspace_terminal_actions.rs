// C1 wave-1 deferred split: apps/desktop/src/app/helpers/sidebar.rs (~4.1k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds project-snapshot and workspace-terminal focus/rename/enter JSON parsing helpers.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-1 extraction: stateless helper functions moved verbatim out of
// main.rs (pure move, no logic changes). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use anyhow::Result;

use crate::app::consts::*;
use crate::app::helpers::board_gxserver::focus_state::*;
use crate::app::helpers::project::contract_and_paths::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::sidebar_bridge::request_allowlist::*;
use crate::app::model::runtime_state::*;
use crate::app::model::sidebar_bridge_messages::*;

pub(crate) fn store_latest_gpui_project_snapshot_from_sidebar_contract_json(
    latest_snapshot: &mut Option<GpuiProjectSnapshot>,
    text: &str,
    admit: impl FnOnce(&GpuiProjectSnapshot, Option<u64>) -> bool,
) -> Result<GpuiProjectSnapshotStoreResult, GpuiProjectSnapshotContractError> {
    /*
    CDXC:CefRuntime 2026-06-22-19:32:
    The live CEF sidebar bridge may update only the in-memory latest active-project snapshot after the strict contract parser succeeds. Malformed payloads leave the prior snapshot untouched, and the snapshot remains non-persistent.

    CDXC:CefRuntime 2026-06-22-19:44:
    Once stored, the latest valid sidebar snapshot becomes the App runtime availability source; the env bridge is only the fallback before any valid sidebar payload arrives. The store helper itself still does not log raw JSON or project details and does not coerce active mode without the App context.

    CDXC:CefRuntime 2026-06-23-06:53:
    The store helper returns an explicit change result so bridge callers can no-op duplicate valid payloads. Parse and validate exactly as before, preserve the previous snapshot on errors, and replace the in-memory snapshot only after the parsed snapshot differs; do not add project/path/name heuristics, fallbacks, persistence, or logging of raw contract data.
    */
    let value = serde_json::from_str::<serde_json::Value>(text)
        .map_err(|_| GpuiProjectSnapshotContractError::MalformedJson)?;
    let snapshot = gpui_project_snapshot_from_sidebar_contract_value(&value)?;
    /*
    CDXC:FocusRouting 2026-09-19 WHY:
    `focusStamp` was the newest store focus stamp the sidebar runtime had been told when it produced this payload, the same echo its focus state carried. A project context produced before the runtime heard of a newer local selection must not swap the workspace: the focus state that rides with it is judged stale and would swap it straight back (two workspace swaps and a lost click). The caller decides through `admit`; a payload it refuses is not stored, so the stored snapshot never names a project the workspace did not follow. Since the runtime was deleted on 2026-09-25 the only producer is the store's own publish (gx_store/focus_publish.rs), which sends no stamp and publishes the context again on its next focus change.
    */
    let focus_stamp = match value.get("focusStamp") {
        None => None,
        Some(stamp) => Some(
            stamp
                .as_u64()
                .ok_or(GpuiProjectSnapshotContractError::MalformedField)?,
        ),
    };
    if latest_snapshot
        .as_ref()
        .is_some_and(|latest_snapshot| latest_snapshot == &snapshot)
        || !admit(&snapshot, focus_stamp)
    {
        return Ok(GpuiProjectSnapshotStoreResult::Unchanged);
    }

    *latest_snapshot = Some(snapshot);
    Ok(GpuiProjectSnapshotStoreResult::Changed)
}

#[allow(dead_code)]
pub(crate) fn gpui_project_snapshot_from_sidebar_contract_json(
    text: &str,
) -> Result<GpuiProjectSnapshot, GpuiProjectSnapshotContractError> {
    let value = serde_json::from_str::<serde_json::Value>(text)
        .map_err(|_| GpuiProjectSnapshotContractError::MalformedJson)?;
    gpui_project_snapshot_from_sidebar_contract_value(&value)
}

#[allow(dead_code)]
pub(crate) fn gpui_project_snapshot_from_sidebar_contract_value(
    value: &serde_json::Value,
) -> Result<GpuiProjectSnapshot, GpuiProjectSnapshotContractError> {
    let object = gpui_contract_object(value)?;
    reject_unexpected_contract_keys(object, &["version", "type", "activeProject", "focusStamp"])?;

    let version = object
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .ok_or(GpuiProjectSnapshotContractError::UnexpectedVersion)?;
    if version != GPUI_SIDEBAR_PROJECT_CONTEXT_MESSAGE_VERSION {
        return Err(GpuiProjectSnapshotContractError::UnexpectedVersion);
    }

    let message_type = object
        .get("type")
        .and_then(serde_json::Value::as_str)
        .ok_or(GpuiProjectSnapshotContractError::UnexpectedMessageType)?;
    if message_type != GPUI_SIDEBAR_PROJECT_CONTEXT_MESSAGE_TYPE {
        return Err(GpuiProjectSnapshotContractError::UnexpectedMessageType);
    }

    let active_project = object
        .get("activeProject")
        .ok_or(GpuiProjectSnapshotContractError::MissingField)?;
    gpui_project_snapshot_from_contract_project_value(active_project)
}

pub(crate) fn gpui_sidebar_create_project_agent_from_json(
    text: &str,
) -> Result<GpuiSidebarCreateProjectAgentMessage, GpuiGxserverPresentationFocusStateContractError> {
    let value = serde_json::from_str::<serde_json::Value>(text)
        .map_err(|_| GpuiGxserverPresentationFocusStateContractError::MalformedJson)?;
    let object = gpui_gxserver_focus_contract_object(&value)?;
    reject_unexpected_gxserver_focus_contract_keys(
        object,
        &[
            "version",
            "type",
            "projectId",
            "agentId",
            "accountId",
            "agentModel",
            "agentEffort",
            "firstInputDraft",
            "preferredInterface",
            "requestId",
        ],
    )?;

    let version = object
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .ok_or(GpuiGxserverPresentationFocusStateContractError::UnexpectedVersion)?;
    if version != GPUI_SIDEBAR_CREATE_PROJECT_AGENT_MESSAGE_VERSION {
        return Err(GpuiGxserverPresentationFocusStateContractError::UnexpectedVersion);
    }

    let message_type = object
        .get("type")
        .and_then(serde_json::Value::as_str)
        .ok_or(GpuiGxserverPresentationFocusStateContractError::UnexpectedMessageType)?;
    if message_type != GPUI_SIDEBAR_CREATE_PROJECT_AGENT_MESSAGE_TYPE {
        return Err(GpuiGxserverPresentationFocusStateContractError::UnexpectedMessageType);
    }

    let project_id = gxserver_workspace_focus_project_id_field(object, "projectId")?;
    let preferred_interface = object
        .get("preferredInterface")
        .and_then(serde_json::Value::as_str)
        .and_then(GpuiPreferredAgentInterface::from_str)
        .ok_or(GpuiGxserverPresentationFocusStateContractError::MalformedField)?;
    let agent_id = object
        .get("agentId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| gpui_remote_sidebar_agent_id_allowed(value))
        .ok_or(GpuiGxserverPresentationFocusStateContractError::MalformedField)?
        .to_string();
    let account_id = match object.get("accountId") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 256)
                .ok_or(GpuiGxserverPresentationFocusStateContractError::MalformedField)?
                .to_string(),
        ),
    };
    let agent_model = match object.get("agentModel") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .map(str::trim)
                .filter(|id| !id.is_empty() && id.len() <= 256)
                .ok_or(GpuiGxserverPresentationFocusStateContractError::MalformedField)?
                .to_string(),
        ),
    };
    let agent_effort = match object.get("agentEffort") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .map(str::trim)
                .filter(|id| !id.is_empty() && id.len() <= 128)
                .ok_or(GpuiGxserverPresentationFocusStateContractError::MalformedField)?
                .to_string(),
        ),
    };
    let first_input_draft = match object.get("firstInputDraft") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|draft| !draft.trim().is_empty())
                .ok_or(GpuiGxserverPresentationFocusStateContractError::MalformedField)?
                .to_string(),
        ),
    };
    Ok(GpuiSidebarCreateProjectAgentMessage {
        account_id,
        agent_effort,
        agent_id,
        agent_model,
        first_input_draft,
        preferred_interface,
        project_id,
        request_id: gpui_remote_request_id_from_command(object),
    })
}

pub(crate) fn gpui_sidebar_create_project_terminal_from_json(
    text: &str,
) -> Result<GpuiSidebarCreateProjectTerminalMessage, GpuiGxserverPresentationFocusStateContractError>
{
    let value = serde_json::from_str::<serde_json::Value>(text)
        .map_err(|_| GpuiGxserverPresentationFocusStateContractError::MalformedJson)?;
    let object = gpui_gxserver_focus_contract_object(&value)?;
    reject_unexpected_gxserver_focus_contract_keys(
        object,
        &["version", "type", "projectId", "requestId"],
    )?;

    let version = object
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .ok_or(GpuiGxserverPresentationFocusStateContractError::UnexpectedVersion)?;
    if version != GPUI_SIDEBAR_CREATE_PROJECT_TERMINAL_MESSAGE_VERSION {
        return Err(GpuiGxserverPresentationFocusStateContractError::UnexpectedVersion);
    }

    let message_type = object
        .get("type")
        .and_then(serde_json::Value::as_str)
        .ok_or(GpuiGxserverPresentationFocusStateContractError::UnexpectedMessageType)?;
    if message_type != GPUI_SIDEBAR_CREATE_PROJECT_TERMINAL_MESSAGE_TYPE {
        return Err(GpuiGxserverPresentationFocusStateContractError::UnexpectedMessageType);
    }

    let project_id = gxserver_workspace_focus_project_id_field(object, "projectId")?;
    Ok(GpuiSidebarCreateProjectTerminalMessage {
        project_id,
        request_id: gpui_remote_request_id_from_command(object),
    })
}

pub(crate) fn gpui_sidebar_workspace_terminal_rename_command_from_json(
    text: &str,
) -> Result<
    GpuiSidebarWorkspaceTerminalRenameCommandMessage,
    GpuiGxserverPresentationFocusStateContractError,
> {
    let value = serde_json::from_str::<serde_json::Value>(text)
        .map_err(|_| GpuiGxserverPresentationFocusStateContractError::MalformedJson)?;
    gpui_sidebar_workspace_terminal_rename_command_from_value(&value)
}

pub(crate) fn gpui_sidebar_workspace_terminal_rename_command_from_value(
    value: &serde_json::Value,
) -> Result<
    GpuiSidebarWorkspaceTerminalRenameCommandMessage,
    GpuiGxserverPresentationFocusStateContractError,
> {
    /*
    CDXC:SessionTitles 2026-06-27-02:27:
    The fixed renderer payload must contain only version/type, raw local gxserver project/session ids, one already-trimmed bounded title, and an optional literal command selector. Reject extra keys, remote or combined ids, missing ids, untrimmed/empty/oversized/control-character titles, paths, free-text command fields, stdout/stderr, terminal content, tokens, and raw renderer envelopes before any terminal surface is consulted.
    */
    let object = gpui_gxserver_focus_contract_object(value)?;
    reject_unexpected_gxserver_focus_contract_keys(
        object,
        &[
            "version",
            "type",
            "projectId",
            "sessionId",
            "title",
            "command",
        ],
    )?;

    let version = object
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .ok_or(GpuiGxserverPresentationFocusStateContractError::UnexpectedVersion)?;
    if version != GPUI_SIDEBAR_WORKSPACE_TERMINAL_RENAME_COMMAND_MESSAGE_VERSION {
        return Err(GpuiGxserverPresentationFocusStateContractError::UnexpectedVersion);
    }

    let message_type = object
        .get("type")
        .and_then(serde_json::Value::as_str)
        .ok_or(GpuiGxserverPresentationFocusStateContractError::UnexpectedMessageType)?;
    if message_type != GPUI_SIDEBAR_WORKSPACE_TERMINAL_RENAME_COMMAND_MESSAGE_TYPE {
        return Err(GpuiGxserverPresentationFocusStateContractError::UnexpectedMessageType);
    }

    let project_id = gxserver_workspace_focus_project_id_field(object, "projectId")?;
    let session_id = gxserver_workspace_focus_session_id_field(object, "sessionId")?;
    let title = gxserver_workspace_terminal_rename_title_field(object, "title")?;
    let command = match object.get("command") {
        None => GpuiWorkspaceTerminalRenameCommandKind::Rename,
        Some(serde_json::Value::String(command)) if command == "rename" => {
            GpuiWorkspaceTerminalRenameCommandKind::Rename
        }
        Some(serde_json::Value::String(command)) if command == "name" => {
            GpuiWorkspaceTerminalRenameCommandKind::Name
        }
        Some(serde_json::Value::String(command)) if command == "title" => {
            GpuiWorkspaceTerminalRenameCommandKind::Title
        }
        Some(_) => {
            return Err(GpuiGxserverPresentationFocusStateContractError::MalformedField);
        }
    };
    Ok(GpuiSidebarWorkspaceTerminalRenameCommandMessage {
        command,
        project_id,
        session_id,
        title,
    })
}

#[cfg(test)]
mod create_project_agent_tests {
    use super::*;

    #[test]
    fn create_project_agent_payload_preserves_first_input_draft_and_model_choice() {
        let payload = serde_json::json!({
            "version": 1,
            "type": "ghostex.gpui.sidebar.createProjectAgent",
            "projectId": "P1abc",
            "agentId": "claude",
            "accountId": "acct_1",
            "agentModel": "claude-opus-5-6",
            "agentEffort": "high",
            "firstInputDraft": "Keep this text in the new chat",
            "preferredInterface": "chat",
        });
        let parsed = gpui_sidebar_create_project_agent_from_json(&payload.to_string())
            .expect("valid createProjectAgent payload");
        assert_eq!(parsed.project_id, "P1abc");
        assert_eq!(parsed.agent_id, "claude");
        assert_eq!(parsed.account_id.as_deref(), Some("acct_1"));
        assert_eq!(parsed.agent_model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(parsed.agent_effort.as_deref(), Some("high"));
        assert_eq!(
            parsed.first_input_draft.as_deref(),
            Some("Keep this text in the new chat")
        );
        assert_eq!(
            parsed.preferred_interface,
            GpuiPreferredAgentInterface::Chat
        );
    }
}
