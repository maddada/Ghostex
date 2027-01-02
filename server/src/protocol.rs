use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::constants::{
    GXSERVER_LOCAL_API_HOST, GXSERVER_LOCAL_API_PORT, GXSERVER_PRODUCT, GXSERVER_PROTOCOL_VERSION,
    GXSERVER_REMOTE_API_HOST, GXSERVER_REMOTE_API_PORT,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiPermission {
    FullLocal,
    RemoteAllowed,
    RemoteBlocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Http,
    WebSocket,
}

#[derive(Clone, Debug)]
pub struct EndpointDescriptor {
    pub path: String,
    pub permission: ApiPermission,
    pub requires_auth: bool,
    pub requires_protocol_version: bool,
    pub transport: Transport,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ListenerKind {
    Local,
    Remote,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerAuthConfig {
    pub mode: String,
    pub required: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<ListenerAuthConfig>,
    pub enabled: bool,
    pub host: String,
    pub kind: String,
    pub port: u16,
}

impl ListenerConfig {
    pub fn local_default() -> Self {
        Self::local_with_port(GXSERVER_LOCAL_API_PORT)
    }

    pub fn local_with_port(port: u16) -> Self {
        Self {
            auth: None,
            enabled: true,
            host: GXSERVER_LOCAL_API_HOST.to_string(),
            kind: "local".to_string(),
            port,
        }
    }

    pub fn remote_default() -> Self {
        Self {
            auth: Some(ListenerAuthConfig {
                mode: "bearerToken".to_string(),
                required: true,
            }),
            enabled: false,
            host: GXSERVER_REMOTE_API_HOST.to_string(),
            kind: "remote".to_string(),
            port: GXSERVER_REMOTE_API_PORT,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenersConfig {
    pub local: ListenerConfig,
    pub remote: ListenerConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationStatus {
    pub applied_migrations: Vec<String>,
    pub current_version: usize,
    pub state_db_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_imports: Option<MigrationStateImports>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationStateImports {
    pub legacy_macos_state: LegacyMacosStateImportStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyMacosStateImportStatus {
    /*
    CDXC:ServerDaemon 2026-06-22-05:10:
    Migration status is a storage wire contract, not only an internal Rust shape. Keep legacy import detail fields optional so `notRun`, skipped, completed, and TypeScript-created state.db metadata can serialize with the same field presence as the TypeScript daemon.
    */
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs_imported: Option<LegacyMacosLogsImportStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects_imported: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessions_imported: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_files_read: Option<Vec<String>>,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyMacosLogsImportStatus {
    pub files_read: usize,
    pub malformed_line_count: usize,
    pub migrated_line_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeMetadata {
    pub build_identity: String,
    pub pid: u32,
    pub port: u16,
    pub protocol_version: u64,
    pub server_id: String,
    pub started_at: String,
    pub version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MinimalHealthResponse {
    pub ok: bool,
    pub product: String,
    pub protocol_version: u64,
    pub version: String,
}

impl MinimalHealthResponse {
    pub fn new(version: &str) -> Self {
        Self {
            ok: true,
            product: GXSERVER_PRODUCT.to_string(),
            protocol_version: GXSERVER_PROTOCOL_VERSION,
            version: version.to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHealthResponse {
    pub ok: bool,
    pub product: String,
    pub protocol_version: u64,
    pub version: String,
    pub build_identity: String,
    pub capabilities: Vec<String>,
    pub listeners: ListenersConfig,
    pub migration: MigrationStatus,
    pub pid: u32,
    pub port: u16,
    pub server_id: String,
    pub started_at: String,
    pub tools: Vec<ToolCapabilityStatus>,
    /// Windows only: how this daemon was started (`platform/launch_context.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_context: Option<LaunchContextReport>,
    /// Unix only: the daemon's open-file soft limit and how many descriptors it holds now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_files: Option<OpenFilesReport>,
    /// Set while no thread is free for blocking work, so chats can't be read or sent: for how many
    /// milliseconds (`server/stall_watch.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking_pool_full_ms: Option<u64>,
}

/// CDXC:ServerDaemon 2026-11-05 WHY:
/// gxserver raises its own RLIMIT_NOFILE at start (`raise_open_file_limit` in main.rs), so nothing outside can tell its real limit from launchctl's 256. `cargo xtask rebuild`'s post-start check (tooling/xtask/src/rebuild/health.rs) reads both numbers here to catch a descriptor leak before agents' messages fail.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFilesReport {
    pub soft_limit: u64,
    pub open: Option<u64>,
}

/// CDXC:PlatformSupport 2026-10-04 SEE-ALSO:
/// The desktop app reads `limited` and `background` to replace a Windows gxserver started from SSH or session 0 (`gpui_local_gxserver_limited_launch` in apps/desktop/src/app/helpers/board_gxserver/gxserver_health_and_daemon.rs), and `gxserver start` reads them to replace it from a desktop hand-off.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchContextReport {
    /// Started in session 0 or with a network logon (SSH).
    pub background: bool,
    /// `background`, or RedirectionGuard is enforced: agents under it cannot use junction-based tools.
    pub limited: bool,
    pub network_logon: Option<bool>,
    pub redirection_trust_enforced: Option<bool>,
    pub restricted_token: bool,
    pub windows_session_id: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCapabilityStatus {
    pub availability: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_paths: Option<Vec<String>>,
    pub capability: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guidance: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub tool: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<ServerHealthResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<RuntimeMetadata>,
    pub message: String,
    pub ok: bool,
    pub product: String,
    pub state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcSuccessResponse {
    pub ok: bool,
    pub product: String,
    pub protocol_version: u64,
    pub request_id: String,
    pub result: Value,
}

/// `RpcSuccessResponse` around any serializable result, written with the same fields in the
/// same order, for a result that is not built as a `Value` (a cached list's text).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcSuccessOf<T: Serialize> {
    pub ok: bool,
    pub product: &'static str,
    pub protocol_version: u64,
    pub request_id: String,
    pub result: T,
}

pub fn rpc_success_of<T: Serialize>(request_id: impl Into<String>, result: T) -> RpcSuccessOf<T> {
    RpcSuccessOf {
        ok: true,
        product: GXSERVER_PRODUCT,
        protocol_version: GXSERVER_PROTOCOL_VERSION,
        request_id: request_id.into(),
        result,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcErrorResponse {
    pub error: String,
    pub message: String,
    pub ok: bool,
    pub product: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

pub fn rpc_success(request_id: impl Into<String>, result: Value) -> RpcSuccessResponse {
    RpcSuccessResponse {
        ok: true,
        product: GXSERVER_PRODUCT.to_string(),
        protocol_version: GXSERVER_PROTOCOL_VERSION,
        request_id: request_id.into(),
        result,
    }
}

pub fn rpc_error(
    error: impl Into<String>,
    message: impl Into<String>,
    request_id: Option<String>,
) -> RpcErrorResponse {
    RpcErrorResponse {
        error: error.into(),
        message: message.into(),
        ok: false,
        product: GXSERVER_PRODUCT.to_string(),
        protocol_version: Some(GXSERVER_PROTOCOL_VERSION),
        request_id,
    }
}

pub fn protocol_mismatch_error(
    actual_protocol_version: Option<Value>,
    request_id: Option<String>,
) -> RpcErrorResponse {
    let actual = actual_protocol_version
        .map(js_string_for_protocol_version)
        .unwrap_or_else(|| "undefined".to_string());
    rpc_error(
        "protocolMismatch",
        format!(
            "gxserver protocol mismatch. Expected protocol {GXSERVER_PROTOCOL_VERSION}, got {actual}. Update Ghostex and gxserver so their protocol versions match."
        ),
        request_id,
    )
}

/*
CDXC:ServerApi 2026-06-22-04:10:
Protocol-mismatch messages are part of the client contract. TypeScript reports `String(actualProtocolVersion)`, so Rust must preserve JavaScript-like stringification for non-scalar JSON values instead of leaking serde JSON syntax into update guidance.
*/
fn js_string_for_protocol_version(value: Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => {
            if value {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        Value::Number(value) => value.to_string(),
        Value::String(value) => value,
        Value::Array(values) => values
            .into_iter()
            .map(|value| match value {
                Value::Null => String::new(),
                other => js_string_for_protocol_version(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

/*
CDXC:ServerApi 2026-06-14-20:37:
Phase 1 mirrors the TypeScript endpoint catalog so auth, method, protocol, and remote-listener gates run before any Rust milestone-specific handler decides whether an endpoint is implemented.
*/
pub fn endpoint_for(path: &str) -> Option<EndpointDescriptor> {
    let remote_allowed = |path| {
        descriptor(
            path,
            ApiPermission::RemoteAllowed,
            true,
            true,
            Transport::Http,
        )
    };
    let remote_blocked = |path| {
        descriptor(
            path,
            ApiPermission::RemoteBlocked,
            true,
            true,
            Transport::Http,
        )
    };
    let full_local = |path| descriptor(path, ApiPermission::FullLocal, true, true, Transport::Http);
    Some(match path {
        "/api/health" => descriptor(
            path,
            ApiPermission::RemoteAllowed,
            false,
            false,
            Transport::Http,
        ),
        "/api/health/server" => remote_allowed(path),
        // CDXC:SettingsSync 2026-11-06 WHY: another computer of the user exchanges synced settings over the peer link (its token opens only this one of them, connected_computers/scope.rs), and Settings > Sync reads and edits this computer's sync from a desktop connected to it.
        "/api/settingsSyncExchange"
        | "/api/readSettingsSync"
        | "/api/undoSettingsSyncChange"
        | "/api/removeSettingsSyncComputer"
        | "/api/restoreSettingsSyncComputer"
        | "/api/deleteSyncedProjectGroup"
        | "/api/setSettingsSyncPrimary"
        | "/api/answerSettingsSyncOffer"
        | "/api/previewSettingsSync"
        | "/api/turnOnSettingsSync"
        | "/api/stopSettingsSync"
        | "/api/restoreSettingsSyncBackup" => remote_allowed(path),
        // The phone and a desktop connected to this computer turn Autopilot on and off and read its log too.
        "/api/autopilot" => remote_allowed(path),
        // Settings > Agents' Title Generation Agent picker, which only projects the model picker
        // for a pick the caller sends (server/title_agent_menu.rs); a desktop's Settings for a
        // connected computer reads it too.
        "/api/titleAgentMenu" => remote_allowed(path),
        // Settings > Agents' Default model pickers, which only project the model picker for the
        // agent and pick the caller sends, and save one from the user's own phone
        // (server/agent_default_model_menu.rs).
        "/api/agentDefaultModelMenu" => remote_allowed(path),
        // The Boost pill's prompt editor on the phone and on a desktop connected to this
        // computer: the prompts this computer adds under its sessions' messages (boosts.rs).
        crate::boosts::BOOSTS_ENDPOINT => remote_allowed(path),
        // CDXC:GhostexDocs 2026-12-18 WHY: the public docs' page list, search and text (docs_site/mod.rs); a desktop or phone connected to this computer reads them like the desktop does.
        crate::docs_site::DOCS_ENDPOINT => remote_allowed(path),
        // CDXC:RemoteScreen 2026-11-26 WHY: a viewer reaches this computer's screen through its own tunnel to the local listener (the desktop's SSH or Easy Connect link, the phone's); another computer's agents on the way-back listener never start one.
        p if crate::remote_screen::REMOTE_SCREEN_ENDPOINTS.contains(&p) => full_local(path),
        // Ghostex Collab: the owner's shares (the phone stops and approves them too), and the
        // typing signal both the owner and a guest send (server/src/collab_shim/http.rs; the component answers a guest's).
        // A guest's page reads the chat's pages and sends their answers through the same tunnel.
        "/api/collab"
        | "/api/collabTyping"
        | "/api/collabGuestPage"
        | "/api/collabGuestPageAnswers"
        // Installing Collab (with the owner's signed approval), updating and uninstalling it,
        // from the desktop, a desktop connected to this computer, or the phone.
        | "/api/extensionComponents"
        // Built-in tunnel sharing for Live pages and localhost ports (server/src/sharing/http.rs);
        // gated to the owner's computer and paired phones (`is_owner_device`).
        | "/api/sharing" => remote_allowed(path),
        // The Collab component's calls (server/src/collab_shim/http.rs): no gxserver token, only
        // the host token gxserver handed the component on its stdin, checked by the handler.
        "/api/collabHost" => descriptor(
            path,
            ApiPermission::RemoteBlocked,
            false,
            false,
            Transport::Http,
        ),
        "/api/events" => descriptor(
            path,
            ApiPermission::RemoteAllowed,
            true,
            true,
            Transport::WebSocket,
        ),
        "/api/control/stop" | "/api/control/stopAll" => remote_blocked(path),
        // CDXC:Projects 2026-11-19 WHY: moving a project's folder renames a folder on disk, so only this computer's own CLI may ask for it until the move has been proven (docs/2026-11-19/project-move-folder/PLAN.md, risk 14); it is not on the peer allowlist either.
        "/api/moveProjectFolder" => remote_blocked(path),
        // CDXC:Projects 2026-12-15 WHY: adding an extra folder names a new folder every agent of the project may then read and write, so only this computer's own app and CLI may ask for it (the phone and other computers have no folder picker for it either).
        "/api/addProjectFolder" => remote_blocked(path),
        // The GPUI web build's settings (server/shared_settings_watch.rs): this computer's own clients.
        "/api/readSharedSettings" => full_local(path),
        // The "How Ghostex works" Live page this computer's app opens after onboarding
        // (ghostex_way_page.rs) and the onboarding pictures it shares with the desktop modal.
        "/api/openGhostexWayPage" | "/api/ghostexWayAsset" => full_local(path),
        // The tray icon's status and its rows for connected computers' sessions (server/src/tray/):
        // only this computer's tray helper.
        crate::tray::TRAY_STATUS_ENDPOINT | crate::tray::TRAY_SHOW_SESSION_ENDPOINT => {
            remote_blocked(path)
        }
        // The app's language files (server/src/languages.rs): the desktop and the web page read
        // their Language's file and its download from this computer.
        crate::languages::LANGUAGES_ENDPOINT => full_local(path),
        "/api/readAgentSettings"
        | "/api/updateAgentSettings"
        | "/api/ingestAgentHookEvent"
        | crate::acp::claude_session_start_hook::READ_SESSION_START_CONTEXT_ENDPOINT
        | "/api/createSession"
        /*
        CDXC:RemoteMachines 2026-08-16:
        Remote GPUI project-header terminal creation uses the daemon-owned
        atomic workspace-terminal endpoint so the new session, provider, and
        attach plan are created as one operation. It carries only a trusted
        project id plus the bounded prompt-editor selector and is the atomic
        equivalent of the already remote-allowed createSession and
        startSessionProvider operations, so blocking it makes the native
        sidebar action fail before a terminal can be created.
        */
        | "/api/createWorkspaceTerminal"
        | "/api/createAgentSession"
        // Ask an agent in Add Project (project_chat/), on the computer picked there: it takes the
        // user's words and starts an ordinary chat.
        | crate::project_chat::START_PROJECT_CHAT_ENDPOINT
        | "/api/relocateProject"
        // Move to project takes a chat out of No project (no_project/move_chat.rs): project and session ids and the target project's id.
        | "/api/moveSessionToProject"
        | "/api/checkProjectMove"
        | "/api/forkSession"
        // Bring back a fork's new turns to its parent conversation (Q5394).
        | "/api/bringBackFork"
        // Side chats are forks (above) and read and send like chat; they carry project and session ids and the question text.
        | "/api/startSideChat"
        | "/api/listSideChats"
        | "/api/bringBackSideChat"
        | "/api/deleteSideChat"
        /*
        CDXC:Drafts 2026-08-28:
        Switching a draft's agent is remote-allowed for the same reason
        createAgentSession and startSessionProvider above are: the agent CLI
        runs on the machine that owns the project, so a client looking at a
        remote machine has to ask that machine. It carries only bounded project
        / session / agent ids the daemon itself published.
        */
        | "/api/switchDraftAgent"
        // Same reasoning: a chat with a conversation gets another of the computer's own agents
        // (joined_chat/switch.rs); it takes ids and a model.
        | "/api/switchChatAgent"
        | "/api/packChatMove"
        | "/api/unpackChatMove"
        | "/api/finishChatMove"
        | "/api/cancelChatMove"
        | "/api/coordinatorMove"
        | "/api/moveDraftSession"
        // CDXC:AgentBox 2026-10-01 WHY: same reasoning as switchDraftAgent above; where a draft
        // runs is decided by the daemon that owns the row and runs its CLI.
        | "/api/draftRunLocation"
        // CDXC:Worktrees 2026-10-31 WHY: a new chat's worktree tray asks the daemon that owns the
        // draft, like draftRunLocation above; it takes ids, a branch name, an opaque worktree key
        // from that daemon's own list and the message, never a path.
        | "/api/draftWorktree"
        // CDXC:Git 2026-11-30 WHY: remote-allowed like draftWorktree: the branch picker on a started chat's branch chip asks the daemon that runs the session, whose folder it switches (worktree_ops/session_branch.rs). It takes ids and a branch name, never a path.
        | "/api/sessionBranch"
        // CDXC:AgentProviders 2026-09-03: same reasoning as switchDraftAgent
        // above; the resume command is built by the daemon that owns the row.
        | "/api/switchSessionAgent"
        | "/api/agentCliMaintenance"
        | "/api/managedTools"
        // CDXC:RemoteMachines 2026-10-26 WHY: remote-allowed like managedTools; a client looking at a
        // machine asks that machine which skills it has, and installs only skills gxserver lists.
        | "/api/machineIntegrations"
        /*
        CDXC:AgentBox 2026-10-01 WHY:
        Remote-allowed like managedTools beside it: the boxes and the agentbox CLI belong to the machine that owns the project, so a client looking at a remote machine asks that machine. Setup commands come back as text gxserver chose, never text the caller supplied.
        */
        | "/api/agentbox"
        /*
        CDXC:CloudBoxes 2026-11-02 WHY:
        Remote-allowed like agentbox above: the registry, the provider keys and the projects live on the computer that owns them, so the phone (over the paired link) and the GPUI web build ask that computer. Keys are only ever sent in (connect); no action hands one back, and connectInfo returns only a box's own gxserver token.
        */
        | "/api/cloudBoxes"
        | "/api/agentAccounts"
        | "/api/readAgentResumePlan"
        | "/api/requestSessionRename"
        | "/api/generateSessionTitle"
        | "/api/previewSessionTitle"
        | "/api/cancelFirstPromptAutoTitle"
        | "/api/ingestTerminalTitleEvent"
        | "/api/updateAgentActivity"
        | "/api/readPresentationSnapshot"
        | "/api/readSidebarHud"
        | "/api/mutateSidebarHudSettings"
        | "/api/updateWorkspaceSessionGroups"
        | "/api/readWorkspaceSessionGroups"
        /*
        CDXC:Navigation 2026-08-19:
        Titlebar Back/Forward walks a daemon-owned trail of previously active
        sessions and projects. It carries only the same bounded routing ids and
        display titles the sidebar projection already sends, so it is remote
        allowed exactly like the other sidebar-state endpoints beside it.
        */
        | "/api/readNavigationHistory"
        | "/api/recordNavigationVisit"
        | "/api/navigateHistory"
        /*
        CDXC:Notifications 2026-09-11 WHY:
        The notification feed is a sidebar-state document like the trail above:
        bounded routing ids, display titles, and the agent's last message, read
        by the desktop bell, the web app, and mobile alike, so it is remote
        allowed beside the other sidebar-state endpoints.
        */
        | "/api/readNotificationFeed"
        // CDXC:Inbox 2026-12-23 WHY: remote-allowed like readNotificationFeed: the Inbox of every project is read, answered and muted on the machine that runs the sessions, from the phone and from another computer's app (server/src/inbox_list).
        | "/api/readInbox"
        | "/api/updateInbox"
        | "/api/updateNotificationFeed"
        | "/api/createNotification"
        | "/api/readSidebarProjectCollections"
        | "/api/updateSidebarProjectCollections"
        | "/api/assignProjectToSidebarCollection"
        /*
        CDXC:Spaces 2026-08-27:
        Spaces are a saved sidebar filter owned by the daemon that owns the
        projects, so a remote gxserver section must be able to read and edit its
        own Space set. The document carries only the same bounded ids, names,
        icon ids, and colors the collections endpoints beside it already do.
        */
        | "/api/readSidebarSpaces"
        | "/api/updateSidebarSpaces"
        // Ghostex Flow's lanes: the same kind of document, refused while Flow is off.
        | "/api/readFlowLanes"
        | "/api/updateFlowLanes"
        /*
        CDXC:Sessions 2026-09-11 WHY:
        The custom tag catalog belongs to the daemon whose sessions carry the
        ids, so a remote gxserver section reads and edits its own catalog
        exactly like its Spaces. The document carries only bounded ids, names,
        icon ids, and colors.
        */
        | "/api/readCustomSessionTags"
        | "/api/updateCustomSessionTags"
        | "/api/scheduleDelayedSend"
        | "/api/cancelDelayedSend"
        | "/api/postponeDelayedSend"
        | "/api/readAutomationState"
        | "/api/saveAutomation"
        | "/api/deleteAutomation"
        | "/api/runAutomationNow"
        | "/api/setAutomationEnabled"
        | "/api/archiveAutomationRun"
        | "/api/markAutomationRunRead"
        | "/api/cancelAgentReminder"
        | "/api/listPreviousSessions"
        /*
        CDXC:SessionFork 2026-08-28:
        Remote-allowed for the same reason `/api/listPreviousSessions` above it
        is: the fork family is derived from the registry on the machine that ran
        the sessions. It carries only the bounded project/session ids, titles,
        and lifecycle states those list rows already send.
        */
        | "/api/sessionForkBranches"
        /*
        CDXC:SessionChat 2026-09-02:
        Remote-allowed for the same reason `/api/sendSessionChatMessage` is: the
        rewind is driven through the agent CLI's own dialog in the terminal, and
        that terminal only exists on the machine running the session, so a
        client looking at a remote daemon has to ask that machine. It carries
        only projectId / sessionId plus a transcript row id the daemon itself
        published, and it writes nothing but keystrokes into that one session.
        */
        | "/api/rewindSessionChat"
        | "/api/selectSessionChatModel"
        | "/api/readSessionTranscriptSizes"
        | "/api/transitionSession"
        /*
        CDXC:KeepAwake 2026-08-19:
        Ghostex mobile attaches over SSH and renews a keep-awake lease so the
        machine's Auto Sleep sweep cannot retire a terminal the phone is looking
        at. It carries only bounded project/session ids plus a TTL, exactly like
        the other session-scoped lifecycle calls next to it.
        */
        | "/api/holdSessionsAwake"
        /*
        CDXC:Notifications 2026-12-06 DECISION (W281, Q713-Q716):
        The desktop app and GPUI web build report throttled user interaction (typing, clicking or
        focusing Ghostex) so gxserver holds phone push notifications while active at any connected
        computer. Handler limits callers to this computer's own Ghostex clients (Owner / LocalAgent).
        */
        | "/api/reportClientActivity"
        /*
        CDXC:Zmx 2026-10-08 WHY:
        A chat shown on a remote machine's session claims that session's grid on the machine running it, like the keep-awake lease above. It carries only project/session ids, a holder id and a TTL.
        */
        | "/api/holdSessionChatGrid"
        /*
        CDXC:Coordinators 2026-09-30 WHY:
        A coordinator and its threads live on the machine that runs them, so a
        client looking at a remote machine reads and steers them there, like
        the session calls around these. They carry project/session ids plus
        bounded text (goal, instructions, memory notes).
        */
        | "/api/readCoordinator"
        | "/api/readCoordinatorThreads"
        | "/api/readCoordinatorRunningThreads"
        | "/api/listCoordinators"
        | "/api/updateCoordinator"
        | "/api/linkCoordinatorThread"
        | "/api/unlinkCoordinatorThread"
        | "/api/setCoordinatorThreadResolved"
        | "/api/sessionTaskWait"
        | "/api/renameCoordinatorThread"
        | "/api/keepCoordinatorThreadHere"
        | "/api/renameRemoteSession"
        // Stable role addresses, resumable verified handoffs, and safe archive/cleanup previews
        // (GitHub #1604).
        | "/api/roleAddresses"
        | "/api/roleHandoff"
        | "/api/cleanup"
        | "/api/cleanupGrants"
        // A thread's card and wait, for its coordinator on another computer (coordinators/
        // remote_relay.rs): ids, bounded card text and the saved accounts' names.
        | "/api/readRemoteThreadWait"
        // The subworkers here of a connected computer's sessions (agents/subworker_links/remote.rs).
        | "/api/subworkerSessions"
        // Finished workers here of a connected computer's coordinators (server/finished_worker_runtime.rs).
        | "/api/finishedWorkers"
        // Repoints `remoteCoordinatorThreadOf` on the thread's computer when a coordinator here
        // moves an existing remote thread to another coordinator here (coordinators/remote_relay.rs).
        | "/api/repointRemoteCoordinatorThread"
        | "/api/sendCoordinatorThreadNote"
        | "/api/coordinatorThreadTitleReminder"
        | "/api/checkAgentSessionWrite"
        // The coordinator's board (coordinators/board.rs): its items carry ids and bounded text.
        | "/api/coordinatorBoard"
        // Its work items (coordinators/work.rs), with the same ids and bounded text.
        | "/api/coordinatorWork"
        // Right-click > Make main coordinator on a remote computer's coordinator: ids only.
        | "/api/setMainCoordinator"
        // Lead links (agents/lead_links): link, unlink, Stop leading and list; ids and an op only.
        | "/api/leadLinks"
        // Per-session standing role line (agents/standing_role): set, show, clear; ids and bounded text.
        | "/api/sessionStandingRole"
        // CDXC:Coordinators 2026-10-19 WHY: an orchestrator reads its playbook from the machine that runs it, so a client looking at a remote machine reads and edits that machine's. They carry a project id, a session id and bounded text.
        | "/api/readCoordinatorPlaybook"
        | "/api/setCoordinatorPlaybook"
        | "/api/readCoordinatorGuide"
        // Coordinators v2 rollout: one-time startup notice, plain-language numbers page, and
        // queued idle v1 -> v2 coordinator conversion (coordinators/v2_rollout.rs).
        | "/api/readCoordinatorsV2Notice"
        | "/api/dismissCoordinatorsV2Notice"
        | "/api/openCoordinatorsV2NumbersPage"
        | "/api/convertCoordinatorToV2"
        | "/api/importCoordinatorWork"
        // The user's default coordinator setup (coordinators/setup.rs): a small JSON object.
        | "/api/readCoordinatorSetup"
        | "/api/setCoordinatorSetup"
        // Settings > Coordinators (coordinators/settings.rs): the shared setup, its lineup, the
        // coordinators' rules state, and Tell it to re-read; ids, picks and a percentage only.
        | "/api/coordinatorControlPanel"
        | "/api/readCoordinatorSettings"
        | "/api/setCoordinatorSettings"
        // Its Thread models pickers (server/coordinator_work_menu.rs): a kind, the picker's view
        // and a pick, which it saves as `setCoordinatorSettings` does.
        | "/api/coordinatorWorkMenu"
        // Copy from <main> (coordinators/copy_from.rs): an op, and the other computer's
        // copyable setup and Playbook switches (picks, a percentage and five settings values).
        | "/api/copyCoordinatorSettings"
        // Settings > Permissions with this computer picked on another (server/machine_settings.rs):
        // an op and a patch of the Permissions keys, checked as every API settings write is.
        | "/api/machineSettings"
        | "/api/tellCoordinatorReread"
        | "/api/resolveCoordinatorThread"
        // CDXC:SessionChat 2026-10-14 WHY: `ghostex agents send` hands gxserver a message it left waiting so the sender's chat card can say when it arrived (agent_message_deliveries.rs); like `linkCoordinatorThread` it carries project/session ids, a send id and the message text.
        | "/api/watchAgentMessageDelivery"
        | "/api/openCoordinatorThread"
        | "/api/promoteCoordinator"
        | "/api/acknowledgeCoordinatorThreads"
        | "/api/toggleCloseAfterDone"
        // A Reply box's unsent words by session and row (session_reply_drafts.rs), read and kept
        // on the computer that runs the session as its chat box draft is: ids and bounded text.
        | "/api/sessionReplyDrafts"
        | "/api/openConversation"
        | "/api/restorePreviousSession"
        | "/api/sleepSession"
        | "/api/wakeSession"
        // CDXC:AgentProviders 2026-10-14 WHY: `ghostex agents reload` is the sleep and wake above in one call, so it is remote-allowed like they are; it carries only project and session ids.
        | "/api/reloadSessionAgent"
        | "/api/startSessionProvider"
        | "/api/killSession"
        | "/api/closeSessions"
        | "/api/readResourceSessionOwners"
        | "/api/listSessions"
        | crate::connected_computers::probe::ENDPOINT
        // The few sessions a CLI selector names by an id, instead of listSessions' every row
        // (domain/repository/session_find.rs); ids and the rows listSessions would return.
        | "/api/findSessions"
        | "/api/removeSession"
        | crate::session_delete::DELETE_ENDPOINT
        | crate::session_delete::UNDO_ENDPOINT
        | "/api/readSessionText"
        /*
        CDXC:PromptSearch 2026-08-20:
        The Find surface is remote-allowed for the same reason chat is: an
        agent's prompt history lives on the machine that ran the agent, so a
        client looking at a remote machine has to ask that machine. These calls
        carry a bounded query plus index positions the daemon itself handed out;
        they never name a filesystem path and never write outside the favorites
        file the terminal picker already owns.
        */
        | "/api/searchAgentPrompts"
        | "/api/readAgentPromptText"
        | "/api/toggleAgentPromptFavorite"
        | "/api/resolveAgentPromptLaunch"
        | "/api/readSessionChat"
        /*
        CDXC:SessionChat 2026-08-26:
        Remote-allowed for the same reason `/api/readSessionText` next to it is:
        the screen only exists on the machine running the session, and this
        carries a bounded thirty-line tail of it plus the composer verdict. A
        client that just had a send refused needs to SHOW the user what is in
        the terminal, and it cannot do that from the other side of an SSH hop
        without asking.
        */
        | "/api/readSessionTerminalTail"
        // CDXC:SessionChat 2026-10-25 WHY: remote-allowed like readSessionTerminalTail: Copy Report reads the screen, queue and send log of the machine that runs the session.
        | "/api/readSessionChatReport"
        // CDXC:SessionChat 2026-10-31 WHY: remote-allowed like readSessionChat: the transcript it reads lives on the machine that runs the session.
        | "/api/readSessionChatResource"
        // CDXC:SessionChat 2026-11-18 WHY: remote-allowed like readSessionChatResource: the question tags it reads come from the transcript of the machine that runs the session. It was routed (route_http/chat.rs) but never listed here, so `ghostex coordinator next-tag` and `ghostex work next-tag` were refused as an unknown endpoint.
        | "/api/readSessionChatQuestionTags"
        // CDXC:CatchMeUp 2026-10-11 WHY: remote-allowed like readSessionChat: the transcript and the summary agent live on the machine that runs the session.
        | "/api/catchUpSession"
        // CDXC:FilesAndLinks 2026-10-12 WHY: remote-allowed like readSessionChat: the transcripts it reads live on the machine that runs the sessions.
        | "/api/readSessionFilesLinks"
        // CDXC:SessionDetails 2026-10-25 WHY: remote-allowed like readSessionChat: the transcript, the agent process and the checkout the panel reads live on the machine that runs the session.
        | "/api/readSessionDetails"
        | "/api/stopSessionBackgroundTask"
        // CDXC:SessionChat 2026-11-17 WHY: remote-allowed like readSessionDetails: the checkout, the box record and the terminal backend the where pill reads live on the machine that runs the session (session_where.rs).
        | "/api/readSessionWhere"
        // CDXC:AgentProviders 2026-11-20 WHY: remote-allowed like readSessionWhere: the model picker's Fetch latest models reads the agent CLI of the machine that runs the session and serves its lineup (agent_model_catalog.rs). It carries only an agent id.
        | "/api/refreshAgentModelLineup"
        // CDXC:AgentProviders 2026-12-22 WHY: remote-allowed like refreshAgentModelLineup: an opened model picker lists the models of the computer it is for (agent_model_reads.rs). It carries only an agent id and whether to wait.
        | "/api/agentModelPickerOpened"
        // CDXC:SessionChat 2026-12-23 WHY: remote-allowed like restartSessionInMode: a compaction's row turns its setting off on the computer that did it. It takes only the compaction settings (chat_compactions.rs).
        | "/api/setAutomaticCompaction"
        // CDXC:SessionChat 2026-11-14 WHY: remote-allowed like reloadSessionAgent: the Mode menu's "Restart in Bypass when idle" restarts the agent on the machine that runs it; it carries only ids, the mode and on or off (session_chat_mode_restart.rs).
        | "/api/restartSessionInMode"
        // CDXC:Permissions 2026-12-30 WHY: remote-allowed like restartSessionInMode: "Stop asking in this chat" on an approval card changes the chat on the computer that runs it. Its handler takes it only from the user's own devices, never from an agent or another computer (stop_asking/endpoint.rs).
        | "/api/stopAskingInChat"
        // CDXC:Connectors 2026-12-11 WHY: remote-allowed like restartSessionInMode: Session details' Reload connectors restarts the agent on the machine that runs it; it carries only ids (connectors/reload/api.rs).
        | "/api/reloadSessionConnectors"
        | "/api/readSessionChatSkills"
        | "/api/readSessionChatFiles"
        // CDXC:SessionChat 2026-12-03 WHY: remote-allowed like readSessionChatFiles: the `#` list reads the pull requests of the project on the machine that runs the session, with that machine's `gh` (session_chat_pull_requests.rs). It carries only ids.
        | "/api/readSessionChatPullRequests"
        | "/api/sendSessionChatMessage"
        // CDXC:Coordinators 2026-12-23 WHY: remote-allowed like sendSessionChatMessage: an answer waiting out its Undo is kept on the machine that runs the session, and goes through that machine's own gate when it is sent (server/held_answers.rs).
        | "/api/holdSessionChatAnswer"
        // CDXC:SessionChat 2026-11-20 WHY: remote-allowed like sendSessionChatMessage, whose `--with-next` holds the messages it lists and withdraws on the machine that runs the session (session_chat_send/with_next.rs). It carries ids and the held text.
        | "/api/heldWithNext"
        // CDXC:SessionChat 2026-11-13 WHY: remote-allowed like sendSessionChatMessage: answers brought back from an exported page are a message to a session on the machine that runs it (visual_pages/import.rs).
        | "/api/importVisualPageAnswers"
        // CDXC:LivePages 2026-12-21 WHY: remote-allowed like importVisualPageAnswers: Withdraw page, Undo withdraw, and Ask for changes act on the Live page hosted by this gxserver for owner devices (desktop, web, paired phone). Security gate refuses non-owner callers (`visual_page_user_action_refusal`).
        | "/api/withdrawVisualPage"
        | "/api/undoWithdrawVisualPage"
        | "/api/takeBackVisualPageAnswers"
        | "/api/requestVisualPageChanges"
        | "/api/saveSessionChatImage"
        | "/api/saveSessionChatAttachment"
        | "/api/readSessionChatImage"
        // CDXC:SessionChat 2026-11-12 WHY: remote-allowed like readSessionChat: the whole text of a tool output the phone got cut lives in the transcript of the machine that runs the session (session_chat_tool_outputs.rs).
        | "/api/readSessionChatToolOutput"
        // CDXC:SessionChat 2026-11-26 WHY: remote-allowed like readSessionChat: the History pill's list of sent messages reads the transcript of the machine that runs the session (session_chat_sent.rs).
        | "/api/readSessionChatSent"
        // CDXC:SessionChat 2026-12-23 WHY: remote-allowed like readSessionChat: a phone or another computer showing the chat asks the machine that runs it, and it answers only messages that session itself sent (server/sent_agent_messages.rs).
        | "/api/readSentAgentMessages"
        | "/api/answerSessionChatPrompt"
        // CDXC:AgentProviders 2026-12-01 WHY: remote-allowed like answerSessionChatPrompt, so the owner's paired phone can paste the code its sign-in page showed into the computer's running login (Q216). The route itself takes only the user's own devices (route_http/agents.rs), and the body carries an agent id and the code.
        | "/api/agentSignInCode"
        | "/api/interruptSessionChat"
        | "/api/acknowledgeSessionChatDraftHandoff"
        | "/api/handoffSessionChatDraft"
        | "/api/replaceSessionChatDraft"
        | "/api/takeBackSessionChatQueuedMessage"
        // A new coordinator's waiting first message is the session's own, like its queue below.
        | "/api/startSessionChatFirstMessage"
        | "/api/editSessionChatFirstMessage"
        | "/api/claimSessionChatLaunchDraft"
        /*
        CDXC:SessionChat 2026-08-21:
        The chat prompt queue and the synced composer draft are remote-allowed
        for the same reason chat itself is: the queue is owned by the daemon
        that runs the session, so a client looking at a remote machine (or a
        phone over SSH) has to ask that machine. They carry only projectId /
        sessionId, a row id the daemon itself handed out, and prompt text the
        user typed into that session's composer.
        */
        | "/api/readSessionChatQueue"
        | "/api/queueSessionChatPrompt"
        | "/api/updateSessionChatQueuedPrompt"
        | "/api/removeSessionChatQueuedPrompt"
        | "/api/reorderSessionChatQueue"
        | "/api/sendSessionChatQueuedPrompt"
        | "/api/setSessionChatDraft"
        // CDXC:SessionChat 2026-11-11 WHY: a chat's view pick is kept by the computer that runs the session (session_chat_view.rs), so a client looking at a remote machine sets it there; it carries project/session ids and four booleans with their times.
        | "/api/setSessionChatView"
        | "/api/switchSessionAcpToCli"
        | "/api/switchSessionCliToAcp"
        | "/api/switchEligibleSessionsToAcp"
        /*
        CDXC:TranscriptExport 2026-08-20:
        Exporting a transcript is remote-allowed for the same reason reading a
        chat is: the transcript file only exists on the machine that runs the
        agent, so a client looking at a remote session has to ask that machine.
        It carries only projectId/sessionId, reads a transcript the daemon
        resolved itself, and writes into the daemon's own exports directory —
        the caller never names a path.
        */
        | "/api/exportSessionTranscript"
        | "/api/countSessionTranscriptTurns"
        | "/api/handoffToExistingSession"
        | "/api/listSessionHandovers"
        | "/api/recordSessionHandover"
        | "/api/sendSessionText"
        | "/api/sendSessionMessage"
        | "/api/sendSessionEnter"
        | "/api/focusSession"
        | "/api/dispatchRendererCommand"
        | "/api/attachSessionMetadata"
        | "/api/createProject"
        | "/api/updateProject"
        | "/api/listProjects"
        | "/api/closeProjectToRecent"
        | "/api/listRecentProjects"
        | "/api/restoreRecentProject"
        | "/api/removeRecentProject"
        | "/api/addProjectPath"
        | "/api/listProjectWorktrees"
        | "/api/createProjectWorktree"
        | "/api/openProjectWorktree"
        // Remote-allowed like createProjectWorktree: a desktop creating a worktree on another
        // computer asks that computer's gxserver to trust the project file there. It takes a
        // project id only; trusting is refused unless the caller is one of the user's devices.
        | "/api/projectFile"
        | "/api/mergeWorktreeIntoMain"
        | "/api/checkoutProjectNewBranch"
        | "/api/removeProject"
        // Like updateProject: a sidebar showing another computer's projects renames one there, and `ghostex rename-project --computer` relays it. Display name only; the caller names a project, never a folder.
        | "/api/renameProject"
        // The same for the project's icon. Looking for its logo reads only the project's own folder.
        | "/api/setProjectIcon"
        | "/api/findProjectIcon"
        // A project's extra folders from a sidebar or phone showing that computer: take one out or
        // make one the main folder. Both only reorder the project's own list; adding a folder
        // names a new path for agents, so it stays with the computer's own clients.
        | "/api/removeProjectFolder"
        | "/api/setProjectMainFolder"
        | "/api/deleteWorktreeProject"
        /*
        CDXC:Worktrees 2026-08-09-18:40:
        Renaming a worktree is remote-allowed for the same reason deleting one
        is: a GPUI sidebar showing a remote machine's projects has to be able to
        rename a worktree there. `projectId` is an opaque selector and `name` is
        validated against the daemon's own ref policy before it reaches git; the
        destination folder is computed by the daemon, never named by the caller.
        */
        | "/api/renameWorktreeProject"
        /*
        CDXC:Worktrees 2026-07-29-00:00:
        Worktree sessions are remote-allowed for the same reason the other
        worktree RPCs are: a GPUI sidebar showing a remote machine's projects has
        to be able to start work in a worktree there. The `existingWorktree.path`
        and `worktreePath` parameters are SELECTORS, never authority — each is
        accepted only after it matches an entry in that daemon's own
        `git worktree list` for the requested project's family, so a renderer
        still cannot name an arbitrary directory on the remote machine.
        */
        | "/api/createWorktreeSession"
        | "/api/removeSessionWorktree"
        | "/api/updateSession"
        | "/api/updateSessionOrder"
        /*
        CDXC:StateSync 2026-07-29-00:00:
        Settle/snooze is sidebar inventory state, so the remote listener must
        expose it exactly like the other session-metadata RPCs: a GPUI sidebar
        showing a remote machine's sessions has to be able to settle and snooze
        them too.
        */
        | "/api/settleSession"
        | "/api/unsettleSession"
        | "/api/snoozeSession"
        | "/api/unsnoozeSession"
        | "/api/runGitAction"
        | "/api/readProjectGitState"
        | "/api/runGitHubAction"
        | "/api/runWorktreeAction"
        | "/api/runBeadsAction"
        /*
        CDXC:ProjectBoard 2026-11-11 WHY:
        Remote-allowed like runBeadsAction beside it: the Beads view shows the Beads workspace of a project on another computer, read by that computer's bd. beadsView takes only project selectors; beadsGenerateTitle takes a project selector and text, and runs only the agent that computer's own Title Generation setting names, never a command the caller sends.
        */
        | "/api/beadsView"
        | "/api/beadsGenerateTitle"
        | "/api/runProjectDocsAction"
        // CDXC:AppModal 2026-10-17 WHY: remote-allowed like runProjectDocsAction: Quick Access's Files tab searches a remote machine's projects on that machine, naming projects only, never folders.
        | "/api/searchProjectFiles"
        /*
        CDXC:ProjectBoard 2026-08-08:
        Remote board dispatch is allowed because it creates and starts the
        worker on the selected daemon. beadId, projectId, and agent are opaque
        selectors only; none is interpreted as a path or command.
        */
        | "/api/startBoardWork"
        /*
        CDXC:ProjectBoard 2026-08-24:
        Associating is remote-allowed for the same reason dispatching is: the
        board being worked can live on another daemon, and the call carries only
        opaque beadId/projectId/sessionId selectors. It links a session that
        daemon already owns; a session it does not know is rejected.
        */
        | "/api/associateBoardSession"
        /*
        CDXC:ProjectBoard 2026-12-05 WHY:
        Remote-allowed like startBoardWork beside them: a board or a phone showing another
        computer's project reads and saves that project's Start work default there, and sends a
        bead to that computer's main coordinator. projectId and beadId are opaque selectors, target
        is one of two words, and the message to the coordinator is built by this gxserver from bd.
        */
        | "/api/boardStartWorkTarget"
        | "/api/sendBoardWorkToCoordinator"
        | "/api/previewRepositoryClone"
        | "/api/startRepositoryClone"
        | "/api/readRepositoryCloneJob"
        | "/api/cancelRepositoryCloneJob"
        | "/api/browseProjectDirectories"
        /*
        CDXC:AddProject 2026-11-21:
        The picker's sidebar places are remote-allowed like browsing: a remote computer's picker
        shows that computer's disks and folders. `pin` / `unpin` only change the list of pinned
        folders kept in gxserver's own state folder.
        */
        | "/api/projectPickerPlaces"
        /*
        CDXC:AddProject 2026-08-18:
        Creating the destination folder is remote-allowed for the same reason
        browsing is: the Add Project dialog runs against a chosen machine and
        has to be able to make a folder there before adding or cloning into it.
        `parentPath` must already be an existing directory and `name` is a
        single validated path segment, so this creates one child of a directory
        the caller could already browse.
        */
        | "/api/createProjectDirectory"
        /*
        CDXC:AddProject 2026-07-30:
        The Add Project dialog runs against a chosen machine, so a GPUI sidebar
        adding a project on a remote daemon must be able to ask THAT daemon
        which hosting CLIs it has and to resolve `owner/repo` there. Discovery
        returns readiness plus an install/auth hint with token lines stripped,
        and lookup returns only the repository's public clone URLs, so neither
        hands the renderer authority it did not already have over the clone
        endpoints below.
        */
        | "/api/discoverSourceControl"
        | "/api/lookupRepository"
        /*
        CDXC:AddProject 2026-11-25:
        The GitHub repository list and its sign-in run on the chosen computer like lookup does:
        the list holds only repository names and clone URLs from that computer's own `gh`, and
        the sign-in hands back only GitHub's one-time code and its device page. The token stays
        in that computer's `gh`.
        */
        | "/api/listRepositories"
        | "/api/githubSignIn"
        | "/api/listExtensions"
        | "/api/extensionsCatalog"
        | "/api/extensionStoreContent"
        | "/api/installExtension"
        | "/api/uninstallExtension"
        | "/api/updateExtensionState"
        | "/api/projectView"
        | "/api/startExtension"
        | "/api/stopExtension"
        | "/api/extensionStatus"
        | "/api/extensionBadge"
        // A tap on a sidebar extension's panel from a client (extensions/ext_api.rs).
        | "/api/extensionPanelAction"
        // A script extension's chat action, slot message and slot page, from a chat showing this
        // computer's session, a phone's among them (extensions/script/routes.rs).
        | "/api/chatExtensionAction"
        | "/api/chatExtensionSlotMessage"
        | "/api/chatExtensionSlotPage"
        /*
        CDXC:WorkMode 2026-10-09 WHY:
        A sidebar showing a remote machine's projects can flip their Work mode switch and set a
        session's links like any other session metadata; both take opaque project and session ids.
        */
        | "/api/setProjectWorkMode"
        | "/api/setSessionWorkLinks"
        // The Link to picker's suggestions and the merged-PR Clean up / Keep answer act on one
        // session by its ids, like the links themselves.
        | "/api/listWorkLinkCandidates"
        | "/api/answerWorkCleanup"
        // A coordinator's banner answers its threads' offers together, by the coordinator's ids.
        | "/api/answerWorkCleanupThreads"
        // CDXC:SessionLinks 2026-10-24 WHY: a sidebar or phone showing a remote machine's sessions adds, removes and reads their links like work links: opaque ids and a link's text.
        | "/api/addSessionLink"
        | "/api/removeSessionLink"
        | "/api/restoreSessionLink"
        | "/api/pinSessionLink"
        // CDXC:SessionLinks 2026-12-03 WHY: Watch, Merge, Ready, Close, Fix and Resolve are clicks on a link row, which a sidebar or phone showing a remote machine's sessions draws too; they take opaque ids and a link key and act with that machine's own gh login.
        | "/api/watchSessionLink"
        | "/api/sessionPullRequestAction"
        | "/api/sessionPullRequestTask"
        | "/api/refreshSessionLinks"
        | "/api/readSessionLinks"
        /*
        CDXC:WorkMode 2026-10-09 WHY:
        Starting work on a ticket and creating a Linear ticket are remote-allowed like
        createWorktreeSession: a sidebar showing a remote machine's projects starts work there. They
        use that machine's Linear key without ever returning it, and take only opaque ids and text.
        */
        | "/api/startWorkOnTicket"
        | "/api/createLinearIssue"
        | "/api/listLinearTeams"
        | "/api/listLinearProjects" => remote_allowed(path),
        /*
        CDXC:WorkMode 2026-10-09 WHY:
        The Work page reads the daemon that owns the projects, like the sidebar: the list, a
        ticket's details and its team flow take opaque ids and return what Linear and `gh` say,
        never a key. Editing the team flow is a setting of this computer's.
        */
        "/api/listWorkItems" | "/api/readWorkItem" | "/api/readTeamFlow" => remote_allowed(path),
        /*
        CDXC:WorkMode 2026-10-09 WHY:
        A remote sidebar creates a GitHub issue on the machine that owns the project, like a Linear
        ticket, and closes the Work page's notice there. Reading and changing a workspace's tracker
        is a setting of this computer's (a team workspace's choice goes through its member token).
        */
        "/api/createGithubIssue" | "/api/dismissWorkNotice" => remote_allowed(path),
        // CDXC:RemoteMachines 2026-11-12 WHY: a computer's icon is a picture name the user picked for it (computer_icon.rs); every client that reaches this computer reads it, and the desktop app and phone of its owner set it from wherever they are, so both answer on either listener.
        "/api/computerIcon"
        | "/api/setComputerIcon"
        | "/api/setComputerShortName"
        | "/api/setComputerLetters" => remote_allowed(path),
        "/api/readWorkTracker" | "/api/setWorkTracker" => full_local(path),
        "/api/updateTeamFlow" => full_local(path),
        /*
        CDXC:WorkMode 2026-10-10 WHY:
        A cloud session starts with this computer's own `claude` login and Git remote, and its
        link is recorded on this computer, so only this computer's clients may draft or start one.
        */
        "/api/draftCloudWork" | "/api/startCloudWork" => full_local(path),
        "/api/claudeCloud" => full_local(path),
        /*
        CDXC:GBots 2026-11-08 WHY:
        GBots run on this computer's own agent logins; another computer reaches them through its own `--computer` relay, never this route directly.
        */
        "/api/gbots" => full_local(path),
        /*
        CDXC:Theming 2026-11-14 WHY:
        The look is this computer's settings, changed through its own desktop app; the "Theme changed" card's Undo reaches it from the chat that shows the card, like the "GBot added" card's.
        */
        "/api/theme" => full_local(path),
        // `communitySubmit` with a screenshot (server/src/theme/community_submit.rs): the same
        // computer's own look, under a path with room for the picture.
        "/api/themeSubmit" => full_local(path),
        // A sidebar extension's web pages call the extension API with this (extensions/ext_api.rs).
        "/api/extensionPageToken" => full_local(path),
        // `ghostex extensions dev <folder>` and `logs <id>` (extensions/script/mod.rs): a folder on
        // this computer and its console.
        "/api/devExtension" | "/api/extensionLogs" => full_local(path),
        /*
        CDXC:PiChatChannel 2026-11-05 WHY:
        The Ghostex Pi and OMP extensions poll it from inside the agent process on this computer, with the same token their hook reports use; it hands them chat commands for their own session only, so no other computer has any business with it.
        */
        "/api/agentChatChannel" => full_local(path),
        // A coordinator hands its own thread the file its brief came from (coordinators/read_grants.rs): that file is on this computer.
        "/api/sessionReadGrants" => full_local(path),
        /*
        CDXC:Workspaces 2026-10-09 WHY:
        Workspaces belong to the daemon that owns the projects, exactly like its Spaces, so a
        remote gxserver section reads and edits its own; the document carries only bounded ids,
        names, letters, colors and an account id.
        */
        "/api/readWorkspaces"
        | "/api/createWorkspace"
        | "/api/updateWorkspace"
        | "/api/deleteWorkspace"
        | "/api/readWorkspaceInstructions"
        | "/api/writeWorkspaceInstructions"
        | "/api/moveProjectToWorkspace"
        | "/api/moveMachineToWorkspace"
        | "/api/moveRemoteProjectToWorkspace" => remote_allowed(path),
        /*
        CDXC:WorkMode 2026-11-28 WHY:
        The Linear key and the Jira sign-in are secrets kept on this computer. `full_local` here only keeps these routes off a remote listener, and every client (the app, a paired phone through its tunnel, the CLI, agents) lands on the local one, so the label decides nothing by itself: who may set or remove them is decided by `tracker_sign_in_refused` in server/security_gates.rs (you, never an agent), and anyone signed in may ask which ones exist, never their values. This replaces the 2026-10-09 comment that said only this computer's clients could.
        */
        "/api/setLinearApiKey" | "/api/setJiraSignIn" | "/api/readWorkModeStatus" => {
            full_local(path)
        }
        /*
        CDXC:VoiceMode 2026-10-20 WHY:
        The voice agent's keys are secrets kept on this computer: any client may ask which providers have one (the phone shows whether voice works). Forgetting the remembered conversation is allowed from the phone, which shows it too.
        CDXC:VoiceMode 2026-12-17 DECISION: GitHub #1740: a computer that runs gxserver only has no Settings of its own, so its key (or "Use my ChatGPT sign-in") is given from the phone's Settings › Voice or from another computer's Settings › Voice Agent with it picked. `/api/setVoiceAgentKey` stays off the remote listener and the connected-computer list: the phone and the desktop's tunnel reach it on the local listener; the key is sent once, checked with the provider there and sealed on that computer, never sent back.
        */
        "/api/readVoiceAgent" | "/api/forgetVoiceAgentMemory" | "/api/setVoiceAgentSettings" => {
            remote_allowed(path)
        }
        // Claude Code's idle compaction settings, which the phone's Settings › Chat shows per
        // computer (agents/claude_idle_compaction.rs); it changes them with `updateSettingsPatch`.
        "/api/readClaudeCompaction" => remote_allowed(path),
        // Which optional things are set up here, for the pages Settings lists
        // (settings_pages_in_use.rs). It changes nothing.
        "/api/readSettingsPagesInUse" => remote_allowed(path),
        // The memory guard's switches, which the phone's Settings › Connection shows per computer
        // (memory_guard/mod.rs); it changes them with `updateSettingsPatch`.
        "/api/readMemoryGuard" => remote_allowed(path),
        // Whether this computer is short of memory or free disk, for the apps' warning
        // (computer_load.rs); it changes nothing.
        "/api/readComputerLoad" => remote_allowed(path),
        // Whether this computer is in use and how much room it has, for the user's own connected
        // computers, and every computer's with the user's rules for this one's clients and the
        // phone (free_computers/). They change nothing.
        "/api/readComputerState" | "/api/listComputerStates" => remote_allowed(path),
        "/api/readThreadModelRoom" => remote_allowed(path),
        // The questions this computer asked about expiring limit resets, for the user's other
        // computers (accounts/reset_asks/peers.rs). It changes nothing.
        "/api/readResetAsks" => remote_allowed(path),
        // The Ghostex app on this computer says how long it had no input (free_computers/).
        "/api/reportComputerInput" => full_local(path),
        // Hides the warning until what is low clears (or snoozes memory alerts), from any of the user's devices.
        "/api/dismissComputerLoad" => remote_allowed(path),
        // Canonical per-session, build, app and `/tmp` memory snapshot and safe one-click relief
        // actions (resources/mod.rs), shared across desktop, web, CLI, remote computers and phone.
        "/api/readResources" | "/api/resourcesAction" => remote_allowed(path),
        // The Storage page (storage_extension/http.rs), for any of the user's devices and through
        // another computer's relay: removals from anyone but your own devices need the owner's
        // signed approval, which the handler asks for.
        ghostex_gx_protocol::storage_component::STORAGE_STATE_ENDPOINT
        | ghostex_gx_protocol::storage_component::STORAGE_SCAN_ENDPOINT
        | ghostex_gx_protocol::storage_component::STORAGE_GHOSTEX_SPACE_ENDPOINT
        | ghostex_gx_protocol::storage_component::STORAGE_REMOVE_ENDPOINT
        | ghostex_gx_protocol::storage_component::STORAGE_CLEAN_UP_ENDPOINT => remote_allowed(path),
        // The sign-ins choice and the Read chats from outside Ghostex switch, which the phone's
        // Accounts screen shows per computer (agent_data_access.rs); it changes them with
        // `updateSettingsPatch`.
        "/api/readAgentDataAccess" => remote_allowed(path),
        // Import Chats (chat_import/mod.rs): the import screen's counts, the import job and its
        // progress, for any of the user's devices.
        "/api/scanImportableChats" | "/api/startChatImport" | "/api/readChatImportProgress" => {
            remote_allowed(path)
        }
        // A recorded or typed turn for a call the client opened (`voice_agent/clip.rs`): any client that may call.
        "/api/voiceAgentClip" | "/api/voiceAgentText" => remote_allowed(path),
        "/api/setVoiceAgentKey" => full_local(path),
        // What this computer's chats work on, for Hey Ghostex on the user's other computers.
        "/api/heyGhostexAbout" => remote_allowed(path),
        // Hey Ghostex's check of the name, its pick of the chat and what it keeps of a request, for
        // the app on this computer, whose microphone listens (voice_agent/hey_ghostex.rs).
        "/api/heyGhostexCheck" | "/api/heyGhostexPick" | "/api/noteDictationRequest" => {
            full_local(path)
        }
        // Media Gen (server/src/media/): image, image-edit, and video generation across OpenRouter,
        // Google AI Studio, fal.ai, and official Antigravity/Codex subscription workers. Keys and
        // gallery live on the main computer (`/api/mediaRemote` for peer gxserver-to-gxserver calls).
        crate::media::READ_MEDIA_GEN_ENDPOINT
        | crate::media::SET_MEDIA_GEN_CONFIG_ENDPOINT
        | crate::media::SET_MEDIA_MAIN_COMPUTER_ENDPOINT
        | crate::media::LIST_MEDIA_MODELS_ENDPOINT
        | crate::media::GENERATE_MEDIA_ENDPOINT
        | crate::media::LIST_MEDIA_HISTORY_ENDPOINT
        | crate::media::DELETE_MEDIA_ITEM_ENDPOINT
        | crate::media::READ_MEDIA_FILE_ENDPOINT
        | crate::media::READ_MEDIA_VOICE_SAMPLE_ENDPOINT
        | crate::media::MEDIA_REMOTE_ENDPOINT => remote_allowed(path),
        // The shape is only for the app on this computer.
        crate::media::SET_MEDIA_GEN_KEY_ENDPOINT | crate::media::READ_MEDIA_GEN_SHAPE_ENDPOINT => {
            full_local(path)
        }
        // The Library (library/http.rs): the user's own apps on any of their devices; who else may
        // read the list is decided there. Only the app on this computer hands a file in by path.
        "/api/saveToLibrary" => full_local(path),
        path if crate::library::is_library_endpoint(path) => remote_allowed(path),
        // Freefall (freefall/): local install/start/keys/state reporting stay FullLocal; remote
        // command/status (`/api/freefallCommand`) is RemoteAllowed so paired phones can drive and
        // watch Freefall while `owner_only` in server/security_gates.rs refuses agents and peers.
        "/api/readFreefall"
        | "/api/installFreefall"
        | "/api/startFreefall"
        | "/api/stopFreefall"
        | "/api/setFreefallKey"
        | "/api/reportFreefallState" => full_local(path),
        "/api/freefallCommand" => remote_allowed(path),
        // Settings' Check button for an "Any ACP agent" runs the typed command on this computer;
        // the label keeps nobody out, so acp/command_check.rs checks the caller.
        crate::acp::command_check::CHECK_ENDPOINT => full_local(path),
        // `ghostex acp-agents add`/`remove`; acp/local_command_api.rs checks the caller.
        crate::acp::local_command_api::ACP_AGENTS_ENDPOINT => full_local(path),
        /*
        CDXC:Secrets 2026-11-02 WHY:
        A secret request is created and waited for by the `ghostex secret request` an agent runs on this computer, and answered from any chat that shows the session, the phone included (the value only travels to this computer). Secret providers are a setting of this computer's: only its own clients list, change or test them.
        */
        "/api/answerSecretRequest" => remote_allowed(path),
        // A session's to-dos for the user (session_needs_you/): kept by the `ghostex needs-you`
        // an agent runs on this computer. The user's Done arrives as `/api/coordinatorBoard`.
        "/api/sessionNeedsYou" => full_local(path),
        // What agents changed in Ghostex, with undo, and the things they may change (agent_controls/).
        crate::agent_controls::AGENT_CONTROLS_ENDPOINT => full_local(path),
        // "Enable leads for this project"; agents/lead_links/project_switch.rs checks the caller.
        crate::agents::lead_links::PROJECT_LEADS_ENDPOINT => full_local(path),
        "/api/agentReminders" => full_local(path),
        // `ghostex automation-fire` (automations/events.rs): a script, CI step or agent on this
        // computer fires an automation's event trigger.
        "/api/fireAutomationEvent" => full_local(path),
        // `ghostex clear-command` (server/session_clear_http.rs): this computer only.
        "/api/clearSessionConversation" => full_local(path),
        // `ghostex compact-command`, the same route (server/session_clear_http.rs).
        "/api/compactSessionConversation" => full_local(path),
        // How that compaction is going; only reads.
        "/api/sessionCompactionProgress" => full_local(path),
        // The user's numbered messages, read by the `ghostex message` an agent runs on this
        // computer (chat_message_numbers.rs).
        crate::chat_message_numbers::CHAT_MESSAGES_ENDPOINT => full_local(path),
        // The one search (Cmd+K) of the user's devices: what was said in every chat, a few messages
        // around a result, and the names of closed chats, Live pages and automations (chat_search/,
        // search_names.rs). The same words and titles `/api/listPreviousSessions` with `chatSearch`
        // and a chat's own transcript already give them.
        // Live pages by their words and the user's answers (page_search/), which these devices open.
        crate::chat_search::SEARCH_ENDPOINT
        | crate::chat_search::PREVIEW_ENDPOINT
        | crate::page_search::SEARCH_ENDPOINT
        | crate::search_names::SEARCH_NAMES_ENDPOINT => remote_allowed(path),
        // One question by its tag, read by the `ghostex question show` an agent runs on this
        // computer (chat_item_quotes/).
        crate::chat_item_quotes::CHAT_QUESTIONS_ENDPOINT => full_local(path),
        // CDXC:GrokBot 2026-11-19 WHY: the Grok Bot webhook key lives on this computer, and
        // `ghostex grokbot` here connects, tests or sends through it (grokbot/). The label alone
        // keeps no phone out: grokbot/api.rs `require_this_computer` checks the caller.
        crate::grokbot::GROKBOT_ENDPOINT => full_local(path),
        // Settings > Extensions with this computer picked on another computer's app, and
        // `ghostex extensions builtin` (with `--computer`, through that computer's relay, so it is
        // in the peer allow-list, which takes only `RemoteAllowed` endpoints): the label keeps
        // nobody out (every request reaches the router as a local one), so machine_extensions.rs
        // checks the caller (CDXC:Extensions 2026-11-21 and 2026-12-03 there).
        crate::machine_extensions::MACHINE_EXTENSIONS_ENDPOINT => remote_allowed(path),
        // `ghostex accounts hub setup`: like machineExtensions above, reachable through a
        // connected computer's relay; accounts/hub/setup/ checks the caller.
        crate::accounts::hub::setup::ENDPOINT => remote_allowed(path),
        // Turn on on a computer's card in Remote, and `ghostex screen enable --computer` through
        // that computer's relay: like machineExtensions, remote_screen/switch.rs checks the caller
        // (CDXC:RemoteScreen 2026-12-14 there).
        crate::remote_screen::REMOTE_SCREEN_SWITCH_ENDPOINT => remote_allowed(path),
        // Settings > System > Permissions with this Mac picked on another computer, and the phone's
        // read-only list; mac_permissions.rs checks who may do more than read.
        ghostex_gx_protocol::mac_permissions::MAC_PERMISSIONS_ENDPOINT => remote_allowed(path),
        // CDXC:AgentProviders 2026-12-03 WHY: Settings > Agents' Memory group with this computer
        // picked on another computer's app reads and writes Claude's and Codex's own settings files
        // here; like machineExtensions above, every request reaches the router as a local one, so
        // agent_memory.rs lets only the owner's own apps write.
        crate::agent_memory::AGENT_MEMORY_ENDPOINT => full_local(path),
        "/api/createSecretRequest"
        | "/api/waitSecretRequest"
        | "/api/cancelSecretRequest"
        | "/api/listSavedSecrets"
        | "/api/describeSavedSecret"
        | "/api/readSecretProviders"
        | "/api/readSecretShape"
        | "/api/saveSecretProvider"
        | "/api/removeSecretProvider"
        | "/api/checkSecretReference" => full_local(path),
        /*
        CDXC:VoiceMode 2026-10-20 WHY:
        Dictate's recordings are kept on this computer and the phone dictates through it, so the phone uploads, transcribes, lists and dismisses recordings here too; the key never leaves this computer.
        */
        "/api/saveDictationRecording"
        | "/api/transcribeDictation"
        | "/api/dismissDictation"
        | "/api/listDictations"
        | "/api/readDictationAudio"
        | "/api/deleteDictation" => remote_allowed(path),
        /*
        CDXC:Dictate 2026-11-05 WHY:
        Dictate's engine, its old models and clean-up belong to the computer whose gxserver transcribes, and the phone changes them per computer (Q1275), so every client may read and change them; no key is read or written here.
        */
        "/api/readDictateSettings"
        | "/api/setDictateSettings"
        | "/api/readDictateEngine"
        | "/api/deleteOldSpeechModels"
        | "/api/skipDictationPolish" => remote_allowed(path),
        // The desktop asks it by itself, only for its own page's skeletons.
        "/api/readCoordinatorShape"
        | "/api/readDevicesShape"
        | "/api/readDictateShape"
        | "/api/readVoiceAgentShape"
        | crate::accounts::shape::ENDPOINT => full_local(path),
        /*
        CDXC:Connectors 2026-12-11 WHY:
        The Connectors Hub map is read-only and holds no secret (service names, which way each agent gets them, MCP server names and addresses without their query, headers or keys), and the user chose the map on the phone (Q1103 A), so every client may read it.
        */
        "/api/readConnectorsMap" => remote_allowed(path),
        /*
        CDXC:AgentLauncher 2026-12-21 WHY:
        The phone gets the same Agents Hub as the desktop (Q2129, design A), so every client may read it and change what it lists: the agents' instruction, skill and settings files, which agent sessions can already change with their own tools, and Ghostex's hooks, whose install route is remote-allowed too. A file must be one a Hub read listed (agents_hub/files.rs).
        */
        "/api/readAgentsHub"
        | "/api/readAgentsHubFile"
        | "/api/saveAgentsHubFile"
        | "/api/readAgentsHubSkill"
        | "/api/setAgentsHubSkillMode"
        | "/api/removeAgentsHubSkill"
        | "/api/compareAgentsHubSkill"
        | "/api/useSharedAgentsHubSkill"
        | "/api/searchAgentsHubSkills"
        | "/api/previewAgentsHubSkill"
        | "/api/addAgentsHubSkill"
        | "/api/fixAgentsHubProblem" => remote_allowed(path),
        /*
        CDXC:Connectors 2026-10-15 WHY:
        A workspace's Composio sign-in and the computer's Executor CLI sign-in are secrets on this computer, and their browser sign-ins come back to this computer's listeners, so only this computer's clients may read or change connectors.
        */
        "/api/readConnectors"
        | "/api/signInComposio"
        | "/api/signOutComposio"
        | "/api/refreshComposio"
        | "/api/connectComposioApp"
        | "/api/disconnectComposioApp"
        | "/api/listComposioTools"
        | "/api/callComposioTool"
        | "/api/requestExecutorSetup"
        | "/api/executorSetup"
        | "/api/installExecutorCli"
        | "/api/signInExecutorCli"
        | "/api/cancelExecutorCliSignIn"
        | "/api/signOutExecutorCli"
        | "/api/removeOldExecutor"
        | "/api/listConnectorAgentTools"
        | "/api/callConnectorAgentTool"
        | "/api/cancelConnectorAgentToolCall"
        | "/api/waitConnectorAgentTools"
        | "/api/readConnectorRules"
        | "/api/setConnectorRule"
        | "/api/setConnectorAppRule"
        | "/api/signInConnectorCli"
        | "/api/cancelConnectorCliSignIn"
        | "/api/signOutConnectorCli"
        | "/api/setConnectorCliClient"
        | "/api/setConnectorsMainComputer"
        | "/api/addConnectorServer"
        | "/api/signInConnectorServer"
        | "/api/removeConnectorServer"
        | "/api/refreshConnectorServer"
        // The Claude logins helper (connectors/claude_logins/): runs this computer's Claude logins.
        | "/api/checkClaudeLoginConnectors"
        | "/api/addServerToClaudeLogin"
        // Slack for this computer's Claude accounts (connectors/claude_slack/).
        | "/api/signInClaudeSlack"
        | "/api/finishClaudeSlackSignIn"
        | "/api/cancelClaudeSlackSignIn"
        | "/api/signOutClaudeSlack"
        // Ghostex's own tools (crate::ghostex_tools): a chat's agent runs on this computer.
        | "/api/callGhostexTool"
        | "/api/cancelGhostexToolCall"
        | "/api/ghostexToolRules" => full_local(path),
        // CDXC:Connectors 2026-12-11 WHY: the user's other computers send their agents' connector calls to the main computer for connectors (connectors/main_computer/); that computer's gxserver sends the call (never its relay, relay.rs), and the handler answers only a peer, and only while this computer is the main one.
        "/api/connectorsRemote" => remote_allowed(path),
        // An app the user let in on another computer (outside_apps/visits.rs): the handler answers
        // only a peer.
        crate::outside_apps::OUTSIDE_APP_CALL_ENDPOINT => remote_allowed(path),
        // A Claude account's one-year token for this computer, from the user's computer that made it
        // (accounts/long_token/receive.rs): the handler answers only a peer.
        crate::accounts::long_token::ENDPOINT => remote_allowed(path),
        /*
        CDXC:TeamSync 2026-10-09 WHY:
        These hold or use this computer's member token for the team's Convex project, so only this
        computer's clients may call them; a remote sidebar gets its own machine's team data there.
        */
        "/api/joinTeamSync"
        | "/api/connectTeamSync"
        | "/api/leaveTeamSync"
        | "/api/readTeamSyncStatus"
        | "/api/createTeamSyncInvite"
        | "/api/setTeamSyncIdentity"
        | "/api/pingTeamSync"
        | "/api/listTeamSyncCommands"
        | "/api/listTicketSlackThreads"
        | "/api/setTeamLinearKey"
        | "/api/setOwnLinearKey"
        | "/api/readSlackFlowSettings"
        | "/api/setSlackFlowSettings"
        | "/api/readSlackManifest"
        | "/api/postSlackWorkingThread" => full_local(path),
        "/api/syncBotProjects" => full_local(path),
        /*
        CDXC:Bots 2026-11-12 WHY:
        New bot runs `hermes profile create` on the computer whose Bots list it was pressed in, so a
        sidebar showing another computer reaches that computer's gxserver; it only adds a profile,
        the way starting a bot's session there already does.
        */
        "/api/createBot" => remote_allowed(path),
        /*
        CDXC:Bots 2026-09-27 WHY:
        The feed reads this computer's Hermes cron output, which holds whole
        agent reports, so only the desktop on this computer may read it.
        */
        "/api/listBotFeed" => full_local(path),
        /*
        CDXC:Telemetry 2026-08-26:
        The desktop app's loopback analytics ping. Authenticated like every other
        local endpoint, but deliberately NOT protocol-version gated: the caller
        is fire-and-forget, never reads the response, and has no way to react to
        a 426 — so a version skew would silently turn into a retry loop against a
        wall instead of an event that simply does not arrive. Local-only, because
        a remote helper's analytics are the desktop's to report, not its own.
        */
        "/api/recordClientEvent" => descriptor(
            path,
            ApiPermission::FullLocal,
            true,
            false,
            Transport::Http,
        ),
        /*
        CDXC:Telemetry 2026-11-24 (privacy overhaul, Q22):
        Read-only local preview of the exact sanitized telemetry payloads for
        Settings > About ("View what's sent"). Local-only and owner-device gated.
        */
        "/api/telemetryPreview" => full_local(path),
        // The Getting started card and the Achievements page (achievements/endpoint.rs).
        crate::achievements::ACHIEVEMENTS_ENDPOINT => full_local(path),
        /*
        CDXC:AgentHooks 2026-11-07 WHY:
        Hook read/install/uninstall inspect or write the agent CLIs' own config files, so they need auth and the protocol-version gate. They are remote-allowed (superseding the 2026-06-19 full-local contract) because a headless computer has no other way to get Ghostex's hooks: the desktop's Settings > Agents with that computer picked and `ghostex agent-hooks --computer` reach them from another computer (issue #431, connected_computers/scope.rs).
        */
        "/api/readAgentHookStatus" | "/api/installAgentHooks" | "/api/uninstallAgentHooks" => {
            remote_allowed(path)
        }
        // The hook-free activity comparison (`ghostex hookless-activity`), a local debugging read.
        "/api/readHooklessActivityComparison"
        // First-run setup's agent sign-in check and browser sign-in (agent_sign_in.rs): it runs
        // the agent's own login on this computer, so it is never reachable from another one.
        | "/api/agentSignIn"
        /*
        CDXC:ServerDaemon 2026-06-24-13:30:
        Pinned Prompts can carry user-authored bodies, so their shared gxserver
        RPCs are local-only authenticated endpoints rather than remote-listener
        APIs.
        */
        | "/api/readAppUserData"
        | "/api/savePinnedPrompt"
        /*
        CDXC:SavedPrompts 2026-07-29-00:00:
        Stashed prompts carry user-authored prompt bodies captured from the
        prompt editor, so like Pinned Prompts they stay local-only
        authenticated endpoints.
        */
        | "/api/saveStashedPrompt"
        | "/api/listStashedPrompts"
        | "/api/deleteStashedPrompt"
        /*
        CDXC:SavedPrompts 2026-08-23:
        Tag names are user-authored labels for those same prompt bodies, so the
        tag catalogue and its assignments stay on the same local-only
        authenticated listener as the prompts they describe.
        */
        | "/api/saveStashedPromptTag"
        | "/api/deleteStashedPromptTag"
        | "/api/setStashedPromptTags"
        /*
        CDXC:SessionNotes 2026-08-24:
        A session note is user-authored prose about a conversation, so it stays
        in the same class as Pinned and Stashed prompts: local-only
        authenticated endpoints, and the body is never logged.
        */
        | "/api/saveSessionAgentNote"
        | "/api/readSessionAgentNote"
        /*
        CDXC:Git 2026-06-24-16:11:
        Commit-message generation carries staged diff content and generated
        commit text through the authenticated response. Keep this endpoint on
        the local listener, but allow GPUI saved-machine SSH tunnels to reach
        the remote daemon's localhost API after the Rust bridge validates the
        machine id, endpoint, timeout, and response shape.

        CDXC:Git 2026-06-24-16:28:
        Background PR creation confirms `gh pr create --fill` through a
        sanitized gxserver result before GPUI can open the PR or delete a
        worktree. Remote GPUI may use the same local-listener endpoint only
        through its saved-machine tunnel, and the GPUI bridge strips PR URL
        launch authority from remote responses.
        */
        | "/api/generateCommitMessage"
        | "/api/createPullRequest"
        | "/api/runGitShipWorkflow"
        /*
        CDXC:RemoteMachines 2026-10-16 WHY:
        Updating this computer's Ghostex is asked by a desktop or phone connected through the SSH or Easy Connect tunnel, which arrives on the local listener, so the remote listener never gets to restart the app.
        */
        | "/api/appUpdateStatus"
        | "/api/appUpdateCheck"
        | "/api/appUpdateInstall"
        | "/api/appUpdateSetAuto"
        | "/api/appUpdateReady"
        // Run in terminal types a command into a new terminal here, so it stays with the app update endpoints.
        | "/api/openShownCommandTerminal"
        // CDXC:Updates 2026-11-05 WHY: Settings > Updates can install the app's update (Update all ends with it), so it stays with the app update endpoints above.
        | "/api/updates"
        /*
        CDXC:RemotePairing 2026-09-01:
        The tailcat status response carries the address blob that dials this
        machine, so both endpoints stay on the authenticated local listener and
        are never reachable from the remote listener.
        */
        | "/api/tailcatStatus"
        | "/api/installTailcat"
        | "/api/updateTailcatState"
        /*
        CDXC:RemotePairing 2026-09-03:
        The pairing code carries the one-time pairing secret and the login
        user, and enabling SSH access opens an admin prompt on this machine,
        so all three stay on the authenticated local listener.
        */
        | "/api/remoteAccessStatus"
        | "/api/enableSshAccess"
        | "/api/remotePairingCode"
        /*
        CDXC:RemotePairing 2026-09-03:
        Paired-device management edits `~/.ssh/authorized_keys` and the tailcat
        allow-list, so it stays on the authenticated local listener like the
        pairing code that created the devices.
        */
        | "/api/pairedDevices"
        | "/api/removePairedDevice"
        | "/api/pairedDeviceSeen"
        // Connecting an app outside Ghostex opens this computer to it (outside_apps/http.rs), so it
        // stays with the paired devices.
        | crate::outside_apps::OUTSIDE_APPS_ENDPOINT
        // CDXC:RemotePairing 2026-11-08 WHY: this computer asks another to let it connect through Easy Connect (remote_access/computer_pairing.rs); it opens a tunnel from here, so only this computer's own clients may start it.
        | "/api/pairComputer"
        | "/api/computerPairingStatus"
        | "/api/cancelComputerPairing"
        // CDXC:RemotePairing 2026-11-14 WHY: Connect both ways (remote_access/connect_back.rs): this computer signs its ask with its pairing key, and the computer it connected to takes the ask from its desktop's connection; the ask is checked against that computer's paired computers, so the token alone can't start one.
        | crate::remote_access::connect_back::SIGN_CONNECT_BACK_ENDPOINT
        | "/api/signManagerEnroll"
        | crate::remote_access::connect_back::CONNECT_BACK_ENDPOINT
        | crate::remote_access::connect_back::OWNER_CONNECT_BACK_ENDPOINT
        /*
        CDXC:RemotePairing 2026-11-06 WHY:
        A paired phone asks for this computer's Easy Connect addresses with its device token, through the tunnel, which lands on the local listener; the addresses dial this computer, so like the tailcat status they never reach the remote listener.
        */
        | "/api/easyConnectAddresses"
        // CDXC:RemotePairing 2026-11-10 WHY: a paired device registers its own Easy Connect key through the tunnel, which lands on the local listener; it edits the allow-list, so like the pairing routes it never answers on the remote listener.
        | crate::remote_access::EASY_CONNECT_CLIENT_KEY_ENDPOINT
        // CDXC:RemotePairing 2026-11-10 WHY: the desktop app asks its own gxserver for the key it dials a paired computer with; the answer is a key file on this computer, so only the local listener serves it.
        | crate::remote_access::computer_link_keys::EASY_CONNECT_LINK_KEY_ENDPOINT
        // CDXC:CloudBoxes 2026-11-21 WHY: `ghostex cloud attach` asks this computer's gxserver for the loopback port of its one link to a box (cloud_boxes/box_link.rs); the port is on this computer, so only the local listener serves it.
        | crate::cloud_boxes::box_link::BOX_LINK_ENDPOINT
        // CDXC:ServerLinks 2026-11-19 WHY: this computer's CLI and apps list, add and remove its
        // server links (remote_access/server_link_dialer.rs); adding one opens an Easy Connect
        // tunnel from here, so like `/api/pairComputer` only this computer's own clients reach it.
        | crate::remote_access::server_links::SERVER_LINKS_ENDPOINT
        // CDXC:ServerLinks 2026-12-05 WHY: the owner's app (its owner session) or a paired phone
        // approves the link back of a server link this computer started; like the pairing routes it
        // edits who may come in, so only the local listener (the app's tunnel lands there) serves it.
        | crate::remote_access::server_link_back::APPROVE_SERVER_LINK_BACK_ENDPOINT
        | "/api/queryLogs" => full_local(path),
        /*
        CDXC:Feedback 2026-10-04 WHY:
        Sending feedback files a public GitHub issue through the Ghostex
        relay, so only this computer's own app may ask for it; a remote
        listener caller must never post issues in this user's name.
        */
        "/api/draftFeedback" | "/api/sendFeedback" | "/api/startFeedbackAgent" => full_local(path),
        // CDXC:Feedback 2026-12-11 WHY: a follow-up posts a public comment in this user's name with the follow-up keys saved on this computer, so like sending feedback only this computer's own clients reach it.
        crate::feedback::FEEDBACK_COMMENT_ENDPOINT => full_local(path),
        // CDXC:Feedback 2026-12-31 WHY: it lists and cancels the reports this computer still has to send, their text included.
        crate::feedback::FEEDBACK_WAITING_ENDPOINT => full_local(path),
        // CDXC:Feedback 2026-11-21 WHY: `ghostex feedback brief` writes a report folder on this computer for an agent here (Ask Ghostex AI) to file an issue from; like the feedback calls above, only this computer's own clients reach it.
        crate::feedback::FEEDBACK_BRIEF_ENDPOINT => full_local(path),
        // CDXC:Feedback 2026-12-16 WHY: the agent list Start Agent offers; it reaches only the clients that may start the feedback agent.
        crate::feedback::FEEDBACK_AGENT_OPTIONS_ENDPOINT => full_local(path),
        // CDXC:Chief 2026-11-08 WHY: another computer's Chief finds this computer's Chief through `status` (`ghostex chief send --computer`), and the desktop reaches a connected computer's Chief through its tunnel. Creating or moving Chief stays with this computer's own app, phone and terminal: the handler refuses peers and sessions (chief/endpoint.rs `may_change_chief`).
        crate::chief::CHIEF_ENDPOINT => remote_allowed(path),
        // CDXC:Islands 2026-12-23 WHY: Ghostex Flow asks the gxserver it runs on, which knows every connected computer's chats; a connected computer has a Flow of its own and gets the lanes through sync.
        crate::flow_agent::FLOW_AGENT_ENDPOINT => full_local(path),
        // CDXC:GBots 2026-11-09 WHY: a GBot's chat on a connected computer reads its brief and keeps its memory on the GBot's home computer; that computer's gxserver sends the call (never its relay, relay.rs), and the handler answers only a peer, for a session it started there as that GBot's chat (gbots/computer/home.rs).
        crate::gbots::GBOTS_REMOTE_ENDPOINT => remote_allowed(path),
        /*
        CDXC:ServerApi 2026-10-06 WHY:
        `ghostex show` publishes a page an agent on this computer wrote, so only the loopback listener accepts it; the remote listener must not let another machine store pages that this gxserver then serves.
        */
        "/api/publishVisualPage" => full_local(path),
        // CDXC:AgentSandbox 2026-12-18 WHY: a page check starts a browser on this computer (visual_page_check/request.rs), so like publishing it only the loopback listener takes it.
        crate::ghostex_cli::visual_page_check::CHECK_VISUAL_PAGE_ENDPOINT => full_local(path),
        // CDXC:GhostexApps 2026-11-25 WHY: like `ghostex show`, apps are published, opened and allowed powers only on this computer's own loopback listener, never by another machine through the remote one.
        crate::ghostex_apps::PUBLISH_GHOSTEX_APP_ENDPOINT
        | crate::ghostex_apps::LIST_GHOSTEX_APPS_ENDPOINT
        | crate::ghostex_apps::READ_GHOSTEX_APP_ENDPOINT
        | crate::ghostex_apps::OPEN_GHOSTEX_APP_ENDPOINT
        | crate::ghostex_apps::SET_GHOSTEX_APP_GRANT_ENDPOINT
        | crate::ghostex_apps::DELETE_GHOSTEX_APP_ENDPOINT => full_local(path),
        // CDXC:Security 2026-11-08 WHY: the security log is read by this computer's own Settings and CLI (and a phone through its tunnel, which lands on this listener); it names devices and computers, so it never answers on the remote listener.
        crate::audit::SECURITY_LOG_ENDPOINT
        | crate::security_upgrade::SECURITY_UPGRADE_NOTICE_ENDPOINT
        | crate::tailcat::helper_notice::EASY_CONNECT_HELPER_NOTICE_ENDPOINT => full_local(path),
        /*
        CDXC:ServerApi 2026-10-11 WHY:
        A page card's picture is stored only by this computer's desktop app, from a page of this gxserver it showed (visual_pages/thumbnail.rs). Reading one is on the peer list (connected_computers/scope.rs): a chat shown over a computer link opens the page itself already (visual_pages/computer.rs), and its card had no picture.
        */
        "/api/storeVisualPageThumbnail" => full_local(path),
        "/api/readVisualPageThumbnail" => remote_allowed(path),
        /*
        CDXC:ServerApi 2026-10-22 WHY:
        Refresh reads the HTML file a page was published from on this computer and replaces the page, so like publishing it is for this computer's own clients only: the desktop app asks here, or through its tunnel for a remote machine's page (visual_pages/source.rs).
        */
        "/api/readVisualPageSource" | "/api/refreshVisualPage" => full_local(path),
        // CDXC:ServerApi 2026-11-13 WHY: `ghostex visual export` reads an HTML file on this computer (visual_pages/exported.rs), so like publishing it is for this computer's own clients only; the page card and window download through `GET /visual/<id>/export` instead.
        "/api/exportVisualPage" => full_local(path),
        // CDXC:ServerApi 2026-12-28 WHY: it starts a chat on this computer that puts a page on the user's claude.ai, so only this computer's own clients reach it, and the handler takes only the user (visual_pages/claude_copy.rs).
        crate::visual_pages::SEND_PAGE_TO_CLAUDE_ENDPOINT => full_local(path),
        // CDXC:Coordinators 2026-11-29 WHY: a coordinator on another computer reads its thread's page, or the page file the thread names, to publish it in its own chat (visual_pages/forward.rs); it is on the peer list (connected_computers/scope.rs).
        crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT => remote_allowed(path),
        // CDXC:ServerApi 2026-11-17 WHY: `ghostex page retire` (visual_pages/retire.rs) is what an agent on this computer runs for a page it published here, like publishing, so only this computer's own clients accept it; it was handled in route_http/chat.rs but never registered here, so it answered "No gxserver endpoint" from 11.8.0 on.
        crate::visual_pages::RETIRE_VISUAL_PAGES_ENDPOINT
        | crate::visual_pages::REPORT_VISUAL_PAGE_CARD_ENDPOINT => full_local(path),
        // CDXC:RemoteMachines 2026-11-03 WHY: the desktop app registers the computers it is connected to (and, through its tunnel, how a connected computer reaches this one back); it carries a loopback address and that computer's token, so only this computer's own clients and the tunnel may call these.
        crate::connected_computers::pairs::ENDPOINT
        | crate::connected_computers::mesh::ENDPOINT
        | crate::connected_computers::mesh::REQUESTS_ENDPOINT
        | crate::connected_computers::mesh::PHONES_ENDPOINT
        | crate::phone_net_log::ENDPOINT
        | "/api/registerConnectedComputer"
        | "/api/unregisterConnectedComputer"
        | "/api/listConnectedComputers"
        | crate::connected_computers::checks::ENDPOINT
        | crate::connected_computers::agent_trial::ENDPOINT
        | "/api/issueComputerGrant"
        | "/api/revokeComputerGrant" => full_local(path),
        // The finished list the CLI prints for a phone (sessions_list_stream.rs), whole, so only this computer's own clients ask for it.
        crate::server::sessions_list_stream::READ_MOBILE_SUMMARY_ENDPOINT => full_local(path),
        // CDXC:RemoteMachines 2026-11-08 WHY: a message held for a computer that is offline (connected_computers/held_sends.rs) is sent later with that computer's token, so only this computer's own clients (and a phone through its tunnel) may hold, list or cancel one.
        "/api/holdSessionChatSend"
        | "/api/listHeldSessionChatSends"
        | "/api/cancelHeldSessionChatSend" => full_local(path),
        // CDXC:RemoteMachines 2026-11-03 WHY: a coordinator's threads on another computer are linked on the coordinator's own computer, by its own CLI, so only this computer's clients may change them.
        "/api/linkRemoteCoordinatorThread"
        | "/api/updateRemoteCoordinatorThread"
        | "/api/listRemoteCoordinatorThreads"
        // Which computer's coordinator leads a project (coordinators/joined_main.rs): asks the connected computers, so only this computer's own clients ask it.
        | crate::coordinators::joined_main::JOINED_MAIN_ENDPOINT => full_local(path),
        /*
        CDXC:Notifications 2026-10-31 WHY:
        A phone registers its push token over the link it already uses, the SSH or Easy Connect forward to the loopback listener with the bearer token; no other listener serves it. The token is a send credential, so the route never answers on the remote listener.
        SEE-ALSO: server/src/push/registration.rs, packages/shared/gxserver-protocol-core.ts.
        */
        "/api/registerPushToken" => full_local(path),
        // A paired phone hands its Live Activity tokens to the one computer that pushes its banner
        // (live_activity/registration.rs).
        "/api/registerLiveActivity" => full_local(path),
        /*
        CDXC:RemotePairing 2026-09-03:
        The only unauthenticated write endpoint. A phone registers its SSH key
        through the Easy Connect tunnel before it holds any gxserver credential,
        so the bearer gate is off and the one-time pairing secret (hash-compared,
        single-use, 15-minute TTL, 5 attempts/minute) is the gate instead. It
        stays FullLocal: only the loopback API listener (and the tunnel that
        forwards to it) serves it, never the remote listener.
        */
        /*
        CDXC:RemotePairing 2026-11-08 DECISION:
        Pairing v2 (GitHub #495): a pending phone asks where its pairing stands, and a paired phone
        renews its device token, before it holds a working token, so like `/api/pairDevice` these
        take no bearer token; each ask is signed by the phone's device key instead (checked
        against the key it paired with, timestamps fresh and only ever newer) and the answer
        carries a token only for that key. FullLocal like `/api/pairDevice`.
        */
        // CDXC:RemotePairing 2026-11-10 WHY: a paired computer registers Easy Connect keys of its own the same way, signed with its pairing device key, since a computer never holds a device token (remote_access/pair_device.rs `register_computer_keys_signed`).
        "/api/pairDevice"
        | "/api/pairingStatus"
        | "/api/cancelPairing"
        | "/api/renewDeviceToken"
        | crate::remote_access::COMPUTER_EASY_CONNECT_KEYS_ENDPOINT
        // CDXC:ServerLinks 2026-11-19 WHY: a computer linked as a server asks for its agents'
        // grant (and to pair back, or to end the link) the same way, signed with its pairing
        // device key over this computer's server id; it holds no token here (server_links.rs).
        | crate::remote_access::server_links::SERVER_LINK_ENDPOINT => descriptor(
            path,
            ApiPermission::FullLocal,
            false,
            true,
            Transport::Http,
        ),
        // A phone signing in over SSH asks to pair through that login, with the token file it
        // reads there (remote_access/pair_device.rs `begin_ssh_pairing`).
        "/api/pairOverSsh" => descriptor(
            path,
            ApiPermission::FullLocal,
            true,
            true,
            Transport::Http,
        ),
        /*
        CDXC:Security 2026-11-08 WHY:
        The approval API (crate::security, server/src/server/security_http.rs). The phone and a desktop connected to this computer list, approve and deny requests too; approving needs a signature from a registered approver key, and only the owner's devices pass the capability check, so the listener is not what protects it.
        */
        "/api/listApprovalRequests"
        | "/api/readApprovalRequest"
        | "/api/approveApprovalRequest"
        | "/api/denyApprovalRequest"
        | "/api/listApproverKeys"
        | "/api/enrollApproverKey"
        | "/api/removeApproverKey"
        | "/api/securityStatus" => remote_allowed(path),
        // CDXC:Security 2026-11-08 WHY: the desktop proves its owner key to this computer's own gxserver only; the loopback listener (and the tunnels that forward to it) serves these, never the remote listener.
        "/api/enrollOwnerKey"
        | "/api/ownerChallenge"
        | "/api/openOwnerSession"
        | "/api/approveWithOwnerKey"
        // A joined computer's SSH login proves its ask to manage this one (CDXC:Security
        // 2026-11-17 DECISION at `terminal_may_approve` in security/policy.rs): loopback only,
        // where the caller's process can be traced.
        | "/api/proveOwnerHandover" => full_local(path),
        // `ghostex extensions open`: opens an extension's view in this computer's app
        // (extensions/open_view.rs); an extension's own server uses `/api/ext/v1/openView`.
        crate::extensions::open_view::OPEN_EXTENSION_VIEW_ENDPOINT => full_local(path),
        // Lend to Agent: the app on this computer lends one of its Browser tabs to a session here
        // and takes it back (server/src/browser_tab_lends.rs); never from another computer.
        crate::browser_tab_lends::LEND_BROWSER_TAB_ENDPOINT
        | crate::browser_tab_lends::TAKE_BACK_BROWSER_TAB_ENDPOINT => full_local(path),
        "/api/updateAuth"
        | "/api/updateListenerConfig"
        | "/api/installTool"
        | "/api/browseFilesystem"
        | "/api/destructiveAdminAction"
        => return None,
        _ => return None,
    })
}

fn descriptor(
    path: &str,
    permission: ApiPermission,
    requires_auth: bool,
    requires_protocol_version: bool,
    transport: Transport,
) -> EndpointDescriptor {
    EndpointDescriptor {
        path: path.to_string(),
        permission,
        requires_auth,
        requires_protocol_version,
        transport,
    }
}

pub fn is_remote_endpoint_allowed(listener_kind: ListenerKind, permission: ApiPermission) -> bool {
    matches!(listener_kind, ListenerKind::Local)
        || matches!(permission, ApiPermission::RemoteAllowed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn protocol_mismatch_message_uses_typescript_stringification() {
        let object = protocol_mismatch_error(Some(json!({ "version": 2 })), Some("r1".to_string()));
        assert!(object.message.contains("got [object Object]."));

        let array = protocol_mismatch_error(Some(json!([1, null, "x"])), Some("r2".to_string()));
        assert!(array.message.contains("got 1,,x."));

        let missing = protocol_mismatch_error(None, Some("r3".to_string()));
        assert!(missing.message.contains("got undefined."));
    }
}
