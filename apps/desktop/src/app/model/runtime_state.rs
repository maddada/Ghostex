// C1 wave-3 extraction: the keep-awake, remote/gxserver connection, project-context, and source-code-server runtime value types moved verbatim out of main.rs (pure
// move, no logic changes; items made pub(crate) so main.rs and sibling
// modules can still reach them). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use crate::app::consts::*;
use crate::app::element::cef_surface::*;
use crate::app::helpers::agents_hub::catalog_fs_scan::*;
use crate::app::helpers::os_cli::cli_install::*;
use crate::app::helpers::project::contract_and_paths::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::ssh_connection_share::*;
use crate::app::helpers::remote::tunnel_registry::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::source_server::*;
use crate::app::helpers::web_bridge_types::SidebarRuntimeSettingsSnapshot;
use crate::app::model::code_windows::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::titlebar_mode::*;
use crate::component_store;
use crate::prelude::*;
use crate::shared_settings;
use crate::support_logs;
use ghostex_paths::lasting_program::LastingChild;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiKeepAwakeRuntimeSource {
    Manual,
    Automatic,
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiKeepAwakeLidSleepAction {
    Enable { install_if_needed: bool },
    Disable,
    Heartbeat,
}

pub(crate) struct GpuiKeepAwakeRuntime {
    pub(crate) runtime_id: u64,
    pub(crate) duration_minutes: shared_settings::SharedKeepAwakeDurationMinutes,
    pub(crate) source: GpuiKeepAwakeRuntimeSource,
    #[allow(dead_code)]
    // keep-awake runtime bookkeeping: recorded for diagnostics, nothing reads it back
    pub(crate) started_at: Instant,
    pub(crate) fire_at: Option<Instant>,
    #[cfg(target_os = "macos")]
    pub(crate) child: std::process::Child,
    #[cfg(target_os = "macos")]
    pub(crate) remote_display: Option<ghostex_power_hold::RemoteDisplay>,
    #[cfg(target_os = "macos")]
    pub(crate) lid_sleep_prevention_enabled: bool,
    #[cfg(target_os = "macos")]
    pub(crate) lid_sleep_prevention_install_attempted: bool,
    #[cfg(target_os = "macos")]
    pub(crate) lid_sleep_prevention_update_in_flight: bool,
    #[cfg(target_os = "macos")]
    pub(crate) lid_sleep_prevention_warning_sent: bool,
    #[cfg(target_os = "macos")]
    pub(crate) lid_sleep_prevention_last_refresh_at: Option<Instant>,
}

/*
CDXC:RemoteMachines 2026-08-20:
A remote machine runs the gxserver package this app installed for it, so it can
implement fewer operations than the app that is driving it. The authenticated
`/api/health/server` probe this connection already performs carries the daemon's
own capability inventory, so record the bounded selectors remote requests have to
choose between instead of sending a newer selector and losing the whole action to
a 400. Keep this to fixed capability names: no daemon paths, ports, tokens, or
response text may be retained here. The one exception is the daemon's identity
(`instance`), kept to tell whether it is this computer's own.
*/
#[derive(Clone, Debug, Default)]
pub(crate) struct GpuiRemoteGxserverCapabilities {
    pub(crate) code_server_prompt_editor: bool,
    pub(crate) browser_tcp_websocket_v1: bool,
    /// The daemon says it cannot resolve its session host, so no session can start there. An older
    /// answer without the tool list reads as not missing.
    pub(crate) zmx_missing: bool,
    /// The daemon has Remote screen's calls (`remoteScreen`); whether it is turned on there is
    /// its `/api/remoteScreenStatus` (app/remote_screen_state.rs).
    pub(crate) remote_screen: bool,
    /// The daemon lets you turn its Remote screen on or off from here (`remoteScreenSwitch`,
    /// server/src/remote_screen/switch.rs), so its card offers Turn on while it is off there.
    pub(crate) remote_screen_switch: bool,
    /// The `protocolVersion` the daemon answers health with, `None` when it does not say.
    pub(crate) protocol_version: Option<u64>,
    /// The running daemon (server id, process id and start time), `None` when the answer does not
    /// say. Kept only to tell this computer's own gxserver from another computer's that shares its
    /// server id (`gpui_remote_is_this_computer`); it is never sent anywhere or shown.
    pub(crate) instance: Option<GpuiRemoteGxserverInstance>,
}

/// One running gxserver: the short server id, which two computers can share, plus the process id
/// and start time that tell two daemons apart. Read from a runtime file
/// (`gxserver/runtime/server.json`) or an authenticated health answer, which carry the same values.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GpuiRemoteGxserverInstance {
    pub(crate) server_id: String,
    pub(crate) pid: u32,
    pub(crate) started_at: String,
}

pub(crate) struct GpuiRemoteGxserverConnection {
    pub(crate) _base_url: String,
    pub(crate) capabilities: GpuiRemoteGxserverCapabilities,
    pub(crate) code_server_component_platform: Option<String>,
    pub(crate) execution_target: GpuiRemoteExecutionTarget,
    /// Unique monotonic id for this connection instance across all workspace windows, used to
    /// track connected-computer holders independently of `local_port`.
    pub(crate) holder_id: u64,
    pub(crate) local_port: u16,
    pub(crate) presentation_stream_cancel: Option<Arc<AtomicBool>>,
    pub(crate) presentation_stream_generation: Option<u64>,
    pub(crate) token: String,
    /// This app's own id for the machine (its settings), never anything the machine said.
    pub(crate) machine_id: String,
    /// The tunnel's ssh process, which owns the forward; `None` when the forward lives in the
    /// user's own SSH master (GitHub #496).
    pub(crate) child: Option<LastingChild>,
    /// The tunnel's forward in the user's SSH master, taken back when this connection ends
    /// (GitHub #496); `None` unless the machine reuses an existing connection.
    pub(crate) forward: Option<crate::app::helpers::GpuiRemoteSharedSshForward>,
    /// The watchdog's probes in a row that did not confirm the tunnel (helpers/remote/tunnel_liveness.rs).
    pub(crate) liveness: crate::app::helpers::GpuiRemoteTunnelLiveness,
    /// The machine's gxserver is this computer's own (`gpui_remote_is_this_computer`), so it is
    /// never installed or updated from here.
    pub(crate) this_computer: bool,
    /// The way back for the machine's agents to reach this computer (helpers/remote/reverse_tunnel.rs),
    /// opened after connecting (remote_conn/connected_computers.rs).
    pub(crate) reverse_tunnel: Option<crate::app::helpers::GpuiRemoteReverseTunnel>,
    /// The sign-in that waits for the next terminal there (helpers/remote/terminal_sign_in.rs).
    pub(crate) spare: Option<ghostex_paths::spare_sign_in::SpareSignIn>,
    /// Nothing comes through the tunnel at the moment (remote_conn/beside.rs).
    pub(crate) silent: bool,
    /// The addresses of the tunnels this one replaced, leading here (helpers/remote/kept_port.rs).
    pub(crate) kept_ports: Option<crate::app::helpers::remote::kept_port::GpuiRemoteKeptPorts>,
    /// Process-wide reservation of `local_port`, kept after `child`/`forward` so drop releases the
    /// port only after the tunnel listener is gone.
    pub(crate) port_guard: Option<crate::app::helpers::GpuiRemoteTunnelPortGuard>,
}

impl GpuiRemoteGxserverConnection {
    pub(crate) fn request_target(&self) -> GpuiRemoteGxserverRequestTarget {
        GpuiRemoteGxserverRequestTarget {
            capabilities: self.capabilities.clone(),
            code_server_component_platform: self.code_server_component_platform.clone(),
            execution_target: self.execution_target.clone(),
            local_port: self.local_port,
            token: self.token.clone(),
            machine_id: self.machine_id.clone(),
        }
    }

    pub(crate) fn terminate(&mut self) {
        if let Some(cancel) = self.presentation_stream_cancel.as_ref() {
            cancel.store(true, Ordering::SeqCst);
        }
        crate::app::helpers::gpui_remote_drop_kept_connections(self.local_port);
        self.spare = None;
        self.kept_ports = None;
        if let Some(mut child) = self.child.take() {
            gpui_forget_remote_tunnel(child.id());
            let _ = child.kill();
            let _ = child.wait();
        }
        // A forward ssh registered in the user's master outlives the client that asked for it.
        self.forward = None;
        if let Some(mut reverse) = self.reverse_tunnel.take() {
            reverse.terminate();
        }
        // Release the port reservation only after ssh has exited and any shared forward was
        // cancelled, so no other window can claim this port before it is actually free.
        self.port_guard = None;
    }
}

#[derive(Clone)]
pub(crate) struct GpuiRemoteGxserverRequestTarget {
    pub(crate) capabilities: GpuiRemoteGxserverCapabilities,
    #[allow(dead_code)]
    // carried from the connection's capability probe; no request builder reads it back today
    pub(crate) code_server_component_platform: Option<String>,
    pub(crate) execution_target: GpuiRemoteExecutionTarget,
    pub(crate) local_port: u16,
    pub(crate) token: String,
    /// This app's own id for the machine (its settings), which names the app's owner key and
    /// owner session there (app/owner_security); never taken from the machine.
    pub(crate) machine_id: String,
}

/// CDXC:RemoteMachines 2026-09-25 WHY:
/// The stream's snapshots and deltas fed the app runtime's copy of the machine, which is gone (the
/// Rust store's own client per machine draws it, gx_store/remote_clients.rs). The stream stays as
/// the tunnel's liveness check: its failure is what tears a dead tunnel down.
pub(crate) enum GpuiRemoteGxserverPresentationStreamMessage {
    Failed,
    /// The tunnel works, but no gxserver has answered behind it for a while.
    ServerStaysAway,
    /// Nothing comes through the tunnel at the moment.
    Silent,
    /// Something came through it again.
    Answers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiProjectContext {
    Project,
    QuickProjectless,
}

impl GpuiProjectContext {
    pub(crate) fn from_project_is_quick_bridge(project_is_quick: bool) -> Self {
        if project_is_quick {
            Self::QuickProjectless
        } else {
            Self::Project
        }
    }

    pub(crate) fn from_env_bridge() -> Self {
        let value = env::var(GPUI_PROJECT_IS_QUICK_ENV).ok();
        gpui_project_context_from_env_bridge_value(value.as_deref())
    }

    pub(crate) fn has_project_scoped_workareas(self) -> bool {
        matches!(self, Self::Project)
    }
}

/*
CDXC:CefRuntime 2026-06-24-07:41:
The live sidebar active-project snapshot is strict instead of a pre-bridge placeholder. The snapshot carries active project id, display name, Quick/projectless state, project-scoped availability, the allowlisted in-memory project path, and identity-only Source, Kanban, Automate, and gated Manage surface ids from explicit sidebar/native project-editor state without inventing .git, path, fixture, workspace-name, or fallback project detection. Browser runtime state plus Source/Kanban/Automate/Manage runtime URL, CEF, and file-bridge facts stay outside the snapshot; real workarea surfaces are created only through direct runtime gates after snapshot acceptance.

CDXC:CefRuntime 2026-06-22-18:14:
Project display names, project paths, and the sanitized Browser home URL are private runtime facts. `in_memory_project_path` and `browser_home_url` are accepted only from the allowlisted sidebar contract, are not probed on disk, and must not be serialized by GPUI shell-state persistence or emitted in logs; durable shell state may only store privacy-boundary booleans/count-like facts unless a later requirement explicitly adds a sanitized field.

CDXC:CefRuntime 2026-06-22-18:14:
The staged sidebar message contract is deliberately narrow: version 1, type `ghostex.gpui.sidebar.activeProjectContext`, and one `activeProject` object with explicit allowlisted fields. Reject non-object JSON, malformed booleans/strings, unknown keys, unsupported versions, unexpected message types, and Quick/projectless payloads that still carry project ids, paths, project-scoped surface ids, or enabled project-only workareas.

CDXC:CefRuntime 2026-06-23-06:53:
Active-project change semantics need deterministic duplicate handling: valid payloads are accepted, but only snapshots that differ from the stored runtime snapshot may replace it or trigger titlebar label, mode-availability coercion, and render notification work.

CDXC:CodeEditor 2026-06-23-12:16:
Source mounting may only use explicit active-project and Source surface identity from the sidebar snapshot. The active-project payload still does not carry runtime Source instantiation data, so GPUI must keep Source on the existing placeholder path instead of deriving readiness, URLs, paths, .git, labels, fixtures, filesystem probes, or localhost constants.

CDXC:CodeEditor 2026-06-23-12:25:
Normal sidebar project payloads may now carry the explicit Source workarea identity from the sidebar/native project-editor id. Missing or malformed Source identity still blocks without deriving ids or readiness from paths, titles, fixtures, probes, group ids, URLs, or localhost constants; runtime Source instantiation remains outside the active-project snapshot.

CDXC:CodeEditor 2026-06-24-07:41:
Source identity is not runtime authority. The app-owned code-server owner must turn the snapshot into the only Source runtime URL gate; this boundary must not treat raw URLs, localhost values, paths, filesystem probes, sidebar readiness messages, or placeholder shell state as readiness, mount permission, or placeholder replacement.

CDXC:CodeEditor 2026-06-24-23:17:
GPUI Source runtime authority now starts after this snapshot boundary: the snapshot may supply only explicit project identity, Source workarea identity, and in-memory project path; the app-owned runtime owner turns that into the macOS-compatible code-server folder URL only at the visible Source startup edge.

CDXC:CodeEditor 2026-06-23-14:36:
Source sleep/wake evidence must preserve explicit Source runtime identity while keeping code-server launch state separate from shell lifecycle. Shell sleep/wake may only toggle the placeholder lifecycle; it must not synthesize Source readiness, mount CEF/code-server, persist private ids/paths/URLs, or reset companion and command-pane shell state.

CDXC:CefRuntime 2026-06-23-15:18:
The active-project snapshot accepts identity-only Source, Kanban, Automate, and gated Manage surface ids, but Browser surface identity is not part of the snapshot. Browser availability may still gate the titlebar; any `browserWorkareaId` field must be rejected instead of stored as speculative identity.

CDXC:Workarea 2026-06-29-00:02:
Browser active-project readiness no longer has a GPUI proof store. Keep `browserWorkareaId` rejected in `surfaceIds`; Source/Kanban/Automate/Manage readiness messages are compatibility no-ops, and real workarea surfaces depend on direct runtime URL plus CEF surface ownership.
*/
#[allow(dead_code)]
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct GpuiProjectId(pub(crate) String);

#[allow(dead_code)]
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct GpuiProjectSurfaceIds {
    pub(crate) source_workarea_id: Option<String>,
    pub(crate) kanban_board_id: Option<String>,
    pub(crate) automate_board_id: Option<String>,
    pub(crate) manage_workspace_id: Option<String>,
}

#[allow(dead_code)]
impl GpuiProjectSurfaceIds {
    pub(crate) fn has_any(&self) -> bool {
        self.source_workarea_id.is_some()
            || self.kanban_board_id.is_some()
            || self.automate_board_id.is_some()
            || self.manage_workspace_id.is_some()
    }

    pub(crate) fn has_ids_for_unavailable_features(
        &self,
        feature_availability: GpuiProjectScopedFeatureAvailability,
    ) -> bool {
        /*
        CDXC:CefRuntime 2026-06-23-13:01:
        Surface ids must agree with explicit workarea availability. The sidebar may send Kanban and Automate identity only for project contexts. Docs identity is accepted independently of the old beta/debug titlebar gate so the Rust titlebar can expose Docs consistently while still relying on the direct runtime URL gate before any CEF surface is used.
        */
        (!feature_availability.source && self.source_workarea_id.is_some())
            || (!feature_availability.kanban && self.kanban_board_id.is_some())
            || (!feature_availability.automate && self.automate_board_id.is_some())
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GpuiProjectScopedFeatureAvailability {
    pub(crate) source: bool,
    pub(crate) browser: bool,
    pub(crate) kanban: bool,
    pub(crate) automate: bool,
    pub(crate) manage: bool,
}

#[allow(dead_code)]
impl GpuiProjectScopedFeatureAvailability {
    pub(crate) fn for_project_context(project_context: GpuiProjectContext) -> Self {
        let has_project = project_context.has_project_scoped_workareas();
        Self {
            source: true,
            browser: has_project,
            kanban: has_project,
            automate: has_project,
            manage: has_project,
        }
    }

    pub(crate) fn is_quick_projectless_compatible(self) -> bool {
        self.source && !self.browser && !self.kanban && !self.automate && !self.manage
    }

    pub(crate) fn shell_state_privacy_boundary_json(self) -> serde_json::Value {
        serde_json::json!({
            "source": self.source,
            "browser": self.browser,
            "kanban": self.kanban,
            "automate": self.automate,
            "manage": self.manage,
        })
    }
}

#[allow(dead_code)]
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct GpuiProjectSnapshot {
    pub(crate) active_project_id: Option<GpuiProjectId>,
    pub(crate) selection_owner_project_id: Option<GpuiProjectId>,
    pub(crate) display_name: String,
    pub(crate) browser_home_url: Option<String>,
    pub(crate) project_icon_data_url: Option<String>,
    pub(crate) in_memory_project_path: Option<PathBuf>,
    pub(crate) is_quick_projectless: bool,
    pub(crate) feature_availability: GpuiProjectScopedFeatureAvailability,
    pub(crate) surface_ids: GpuiProjectSurfaceIds,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuiGxserverPresentationFocusState {
    pub(crate) active_project_id: Option<String>,
    pub(crate) active_project_tab_sessions: Option<Vec<GpuiSidebarWorkspaceTabSession>>,
    pub(crate) focused_session_id: Option<String>,
    pub(crate) visible_session_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiProjectSwitchRequestKind {
    ActiveProjectContext,
    GxserverPresentationFocusState,
    WorkspaceTerminalFocus,
}

impl GpuiProjectSwitchRequestKind {
    pub(crate) fn breadcrumb_id(self) -> &'static str {
        match self {
            Self::ActiveProjectContext => "activeProjectContext",
            Self::GxserverPresentationFocusState => "gxserverPresentationFocusState",
            Self::WorkspaceTerminalFocus => "workspaceTerminalFocus",
        }
    }

    /// Only the two authoritative project snapshots perform the swap itself.
    /// The imperative session-focus requests merely have to land after it, so
    /// they never open a settle window of their own.
    pub(crate) fn opens_settle_window(self) -> bool {
        matches!(
            self,
            Self::ActiveProjectContext | Self::GxserverPresentationFocusState
        )
    }
}

/// A sidebar request collapsed into the trailing edge of a project switch.
/// `ActiveProjectContext` carries no payload because the parsed snapshot is
/// already stored in `latest_sidebar_project_snapshot`; replaying the marker
/// applies whatever the newest stored snapshot is.
#[derive(Clone, Debug)]
pub(crate) enum GpuiPendingProjectSwitchPayload {
    ActiveProjectContext,
    GxserverPresentationFocusState(GpuiGxserverPresentationFocusState),
    WorkspaceTerminalFocus(GpuiSidebarWorkspaceTerminalFocusMessage),
}

impl GpuiPendingProjectSwitchPayload {
    pub(crate) fn kind(&self) -> GpuiProjectSwitchRequestKind {
        match self {
            Self::ActiveProjectContext => GpuiProjectSwitchRequestKind::ActiveProjectContext,
            Self::GxserverPresentationFocusState(_) => {
                GpuiProjectSwitchRequestKind::GxserverPresentationFocusState
            }
            Self::WorkspaceTerminalFocus(_) => GpuiProjectSwitchRequestKind::WorkspaceTerminalFocus,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct GpuiPendingProjectSwitchRequest {
    pub(crate) target_project_id: Option<String>,
    pub(crate) payload: GpuiPendingProjectSwitchPayload,
}

#[allow(dead_code)]
impl GpuiProjectSnapshot {
    pub(crate) fn project_context(&self) -> GpuiProjectContext {
        if self.is_quick_projectless {
            GpuiProjectContext::QuickProjectless
        } else {
            GpuiProjectContext::Project
        }
    }

    pub(crate) fn titlebar_availability(&self) -> ProjectScopedWorkareaAvailability {
        ProjectScopedWorkareaAvailability::from_project_snapshot(self)
    }

    pub(crate) fn shell_state_privacy_boundary_json(&self) -> serde_json::Value {
        serde_json::json!({
            "hasActiveProject": self.active_project_id.is_some(),
            "isQuickProjectless": self.is_quick_projectless,
            "workareaAvailability": self.feature_availability.shell_state_privacy_boundary_json(),
        })
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiProjectSnapshotContractError {
    MalformedJson,
    ExpectedObject,
    UnexpectedKey,
    MissingField,
    MalformedField,
    UnexpectedVersion,
    UnexpectedMessageType,
    InconsistentProjectContext,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiGxserverPresentationFocusStateContractError {
    MalformedJson,
    ExpectedObject,
    UnexpectedKey,
    MissingField,
    MalformedField,
    UnexpectedVersion,
    UnexpectedMessageType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiProjectSnapshotStoreResult {
    Changed,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProjectScopedWorkareaAvailability {
    pub(crate) project_context: GpuiProjectContext,
    pub(crate) project_features: GpuiProjectScopedFeatureAvailability,
}

impl ProjectScopedWorkareaAvailability {
    pub(crate) fn from_env_bridge() -> Self {
        Self::new(GpuiProjectContext::from_env_bridge())
    }

    pub(crate) fn new(project_context: GpuiProjectContext) -> Self {
        Self {
            project_context,
            project_features: GpuiProjectScopedFeatureAvailability::for_project_context(
                project_context,
            ),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn from_project_snapshot(snapshot: &GpuiProjectSnapshot) -> Self {
        Self {
            project_context: snapshot.project_context(),
            project_features: snapshot.feature_availability,
        }
    }

    pub(crate) fn titlebar_mode_available(self, mode: TitlebarMode) -> bool {
        /*
        CDXC:Navigation 2026-07-04-01:00:
        Titlebar availability mirrors macOS: Agents and Source are always selectable; Browser, Kanban, Automate, and Docs are visible for all contexts but selectable only for real project-scoped contexts. The old Docs/Manage debuggingMode plus showBetaFeatures visibility gate must not participate in switcher visibility, activation guards, restored active-mode coercion, or persisted active-mode fallback.
        */
        match mode {
            // App-wide: the feed reads Hermes, not the project, so every context can show it.
            // The Work view's own condition (a work-mode project in the window) is the app's:
            // `work_view_available` in app/work_view/.
            TitlebarMode::Agents | TitlebarMode::BotFeed | TitlebarMode::Work => true,
            TitlebarMode::Extension(_) => self.project_context.has_project_scoped_workareas(),
            TitlebarMode::Source => self.project_features.source,
            TitlebarMode::Browser | TitlebarMode::Kanban | TitlebarMode::Automate => {
                self.project_context.has_project_scoped_workareas()
                    && match mode {
                        TitlebarMode::Browser => self.project_features.browser,
                        TitlebarMode::Kanban => self.project_features.kanban,
                        TitlebarMode::Automate => self.project_features.automate,
                        _ => false,
                    }
            }
            // A side chat tab's own condition (the project has one open) is the app's:
            // `titlebar_mode_available` in app/workarea/view_visibility.rs.
            TitlebarMode::Manage
            | TitlebarMode::Terminal
            | TitlebarMode::Changes
            | TitlebarMode::SideChat => self.project_context.has_project_scoped_workareas(),
        }
    }

    pub(crate) fn available_titlebar_mode_or_agents(self, mode: TitlebarMode) -> TitlebarMode {
        if self.titlebar_mode_available(mode) {
            mode
        } else {
            TitlebarMode::Agents
        }
    }

    pub(crate) fn titlebar_mode_switcher_items(self) -> Vec<TitlebarModeSwitcherItem> {
        let modes = vec![
            TitlebarMode::Agents,
            TitlebarMode::Source,
            TitlebarMode::Browser,
            TitlebarMode::Kanban,
            TitlebarMode::Automate,
            TitlebarMode::Manage,
            TitlebarMode::Changes,
            TitlebarMode::Terminal,
        ];

        modes
            .into_iter()
            .map(|mode| {
                let is_available = self.titlebar_mode_available(mode);
                let disabled_reason = if is_available {
                    None
                } else if matches!(self.project_context, GpuiProjectContext::QuickProjectless)
                    && matches!(
                        mode,
                        TitlebarMode::Browser
                            | TitlebarMode::Kanban
                            | TitlebarMode::Automate
                            | TitlebarMode::Manage
                            | TitlebarMode::Changes
                            | TitlebarMode::Terminal
                    )
                {
                    Some(TITLEBAR_PROJECT_CONTEXT_DISABLED_REASON)
                } else {
                    None
                };
                TitlebarModeSwitcherItem {
                    mode,
                    is_available,
                    disabled_reason,
                }
            })
            .collect()
    }
}

/*
CDXC:CodeEditor 2026-06-28-17:09:
Keep only the lean runtime value types needed to launch Source and create Source/Kanban/Automate/Manage CEF surfaces. These structs are process-local implementation state, not retired proof records, and must not grow JSON status APIs, persisted URL fields, private logging, fallback navigation, or placeholder-preflight evidence.
*/
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ProjectWorkareaCefSurfaceSlotKey {
    Source,
    Kanban,
    Automate,
    Manage,
    /// The Work page (`work.html`): app-wide, one per window.
    Work,
    Extension(ExtensionId),
    /// One of the Code view's extra VS Code windows (`app/workarea/code_windows.rs`), on the same
    /// code-server as `Source`.
    CodeWindow(CodeWindowId),
}

impl ProjectWorkareaCefSurfaceSlotKey {
    pub(crate) fn project_placeholder_slots() -> [Self; 4] {
        [Self::Source, Self::Kanban, Self::Automate, Self::Manage]
    }

    pub(crate) fn privacy_label(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Kanban => "kanban",
            Self::Automate => "automate",
            Self::Manage => "manage",
            Self::Work => "work",
            Self::Extension(id) => id.as_str(),
            Self::CodeWindow(_) => "code-window",
        }
    }

    /// The Code view's own window or one of its extra windows.
    pub(crate) fn is_code_editor(self) -> bool {
        matches!(self, Self::Source | Self::CodeWindow(_))
    }

    /// Whether the slot's page belongs to the project on screen (its folder in Code, its files in
    /// Files), so switching projects replaces it. The Work page and installed extension pages are
    /// app-wide; Kanban and Automate draw natively and have none.
    pub(crate) fn holds_project_page(self) -> bool {
        matches!(self, Self::Source | Self::CodeWindow(_) | Self::Manage)
    }

    /// The slot a view's page lives in, or nothing for the modes that own no workarea surface:
    /// `Agents` has no page, `Browser` keeps one surface per tab instead, and a Ghostex page is
    /// drawn by GPUI and never loads one.
    pub(crate) fn for_titlebar_mode(mode: TitlebarMode) -> Option<Self> {
        Some(match mode {
            TitlebarMode::Source => Self::Source,
            TitlebarMode::Kanban => Self::Kanban,
            TitlebarMode::Automate => Self::Automate,
            TitlebarMode::Manage => Self::Manage,
            TitlebarMode::Extension(id) => Self::Extension(id),
            TitlebarMode::Work => Self::Work,
            TitlebarMode::Agents
            | TitlebarMode::Browser
            | TitlebarMode::Terminal
            | TitlebarMode::BotFeed
            | TitlebarMode::Changes
            | TitlebarMode::SideChat => {
                return None;
            }
        })
    }

    pub(crate) fn titlebar_mode(self) -> TitlebarMode {
        match self {
            Self::Source => TitlebarMode::Source,
            Self::Kanban => TitlebarMode::Kanban,
            Self::Automate => TitlebarMode::Automate,
            Self::Manage => TitlebarMode::Manage,
            Self::Work => TitlebarMode::Work,
            Self::Extension(id) => TitlebarMode::Extension(id),
            Self::CodeWindow(_) => TitlebarMode::Source,
        }
    }

    pub(crate) fn cef_surface_id(self) -> String {
        match self {
            Self::CodeWindow(id) => format!("project-workarea-code-window-{}", id.0),
            _ => format!("project-workarea-{}", self.privacy_label()),
        }
    }

    /// Code windows share the Code view's profile, as VS Code's windows share one install.
    ///
    /// CDXC:CodeEditor 2026-11-05 WHY:
    /// The editor's launch key rides in a cookie for 127.0.0.1 (`ghostex-code-key-<port>`,
    /// .dependencies/code-server/src/node/ghostexKey.ts), and cookies are not kept apart by port. On
    /// the shared app-UI context every Browser tab sent that cookie to any local server it opened
    /// (`http://127.0.0.1:5173`), so a server another account runs could collect the key (security
    /// review 2026-11-05). The Code view therefore has a disk-backed profile of its own, prepared
    /// like a workspace Browser profile before its page opens (`prepare_workspace_browser_context`
    /// in runtime_surfaces.rs); its browser storage moves there once.
    pub(crate) fn cef_profile_id(self) -> String {
        match self {
            Self::Source | Self::CodeWindow(_) => CODE_VIEW_CEF_PROFILE.to_string(),
            _ => format!("project-workarea-{}", self.privacy_label()),
        }
    }
}

/// The Code view's own browser profile: a `workspace-` id, so it gets a disk-backed context of its
/// own (cef/shell/workspace_browser.rs) instead of the app-UI context the Browser shares.
pub(crate) const CODE_VIEW_CEF_PROFILE: &str = "workspace-code-view";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectWorkareaRealRuntimeUrl {
    pub(crate) value: String,
    pub(crate) project_view_key: Option<String>,
}

impl ProjectWorkareaRealRuntimeUrl {
    pub(crate) fn from_authorized_runtime_url(value: String) -> Option<Self> {
        let trimmed = value.trim();
        if trimmed.is_empty() || trimmed != value {
            return None;
        }

        let (scheme, rest) = trimmed.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https" | "file") || rest.trim().is_empty() {
            return None;
        }

        Some(Self {
            value,
            project_view_key: None,
        })
    }

    pub(crate) fn into_cef_url(self) -> String {
        self.value
    }
}

/*
CDXC:Workarea 2026-06-29-00:15:
Project workarea CEF ownership keeps only the process-local direct runtime URL identity beside the CefSurface so active-project changes can prune stale slot reuse. This identity is not a readiness/proof store, must not be serialized or logged, and must only be compared against `project_workarea_runtime_url_for_slot`.
*/
pub(crate) struct ProjectWorkareaRuntimeCefSurface {
    pub(crate) runtime_url: ProjectWorkareaRealRuntimeUrl,
    pub(crate) surface: Entity<CefSurface>,
    /// Set by the page's first main-frame load end; until then the view draws its skeleton and the child view stays hidden.
    pub(crate) page_loaded: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) created_at: Instant,
}

/// How long a page may stay behind its skeleton when it never reports a load end.
pub(crate) const PROJECT_WORKAREA_PAGE_SKELETON_MAX: Duration = Duration::from_secs(8);

impl ProjectWorkareaRuntimeCefSurface {
    /// Whether the page may be shown: its first load ended, or the skeleton hold ran out.
    pub(crate) fn page_ready(&self) -> bool {
        self.page_loaded.load(std::sync::atomic::Ordering::Relaxed)
            || self.created_at.elapsed() >= PROJECT_WORKAREA_PAGE_SKELETON_MAX
    }

    /// Whether an extension's page lost its server a moment ago.
    ///
    /// CDXC:Extensions 2026-12-30 WHY:
    /// An update of the extension ends its server, and a page that loads itself again then showed Chromium's "This site can't be reached" until the page of the new server took its place. The view's skeleton stands there instead. A server that is still away after that ended for another reason, so the error page may say so.
    pub(crate) fn server_just_gone(&self, cx: &gpui::App) -> bool {
        let page = self.surface.read(cx).browser();
        let gone = page.and_then(|page| page.extension_server_gone_for());
        gone.is_some_and(|gone| gone < PROJECT_WORKAREA_PAGE_SKELETON_MAX)
    }
}

impl ProjectWorkareaRuntimeCefSurface {
    pub(crate) fn matches_runtime_url(&self, runtime_url: &ProjectWorkareaRealRuntimeUrl) -> bool {
        self.runtime_url.eq(runtime_url)
    }

    /// Whether this page in `slot_key` serves every project alike (the Work page, an installed
    /// extension, a website with one address) rather than one project's Code, Files or website view.
    pub(crate) fn is_app_wide(&self, slot_key: ProjectWorkareaCefSurfaceSlotKey) -> bool {
        !slot_key.holds_project_page() && self.runtime_url.project_view_key.is_none()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SourceCodeServerRuntimeTarget {
    pub(crate) active_project_id: GpuiProjectId,
    pub(crate) source_workarea_id: String,
    pub(crate) project_path: PathBuf,
    pub(crate) endpoint: SourceCodeServerRuntimeEndpoint,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum SourceCodeServerRuntimeEndpoint {
    Local,
    Remote {
        component_platform: String,
        connection_generation: u64,
        execution_target: GpuiRemoteExecutionTarget,
        machine_config: GpuiRemoteMachineConfig,
        remote_machine_id: String,
    },
}

impl SourceCodeServerRuntimeTarget {
    pub(crate) fn component_platform(&self) -> Option<&str> {
        match &self.endpoint {
            SourceCodeServerRuntimeEndpoint::Local => None,
            SourceCodeServerRuntimeEndpoint::Remote {
                component_platform, ..
            } => Some(component_platform.as_str()),
        }
    }

    pub(crate) fn can_share_runtime_with(&self, other: &Self) -> bool {
        match (&self.endpoint, &other.endpoint) {
            (SourceCodeServerRuntimeEndpoint::Local, SourceCodeServerRuntimeEndpoint::Local) => {
                true
            }
            (
                SourceCodeServerRuntimeEndpoint::Remote {
                    component_platform: left_platform,
                    execution_target: left_execution,
                    machine_config: left_config,
                    remote_machine_id: left_machine,
                    ..
                },
                SourceCodeServerRuntimeEndpoint::Remote {
                    component_platform: right_platform,
                    execution_target: right_execution,
                    machine_config: right_config,
                    remote_machine_id: right_machine,
                    ..
                },
            ) => {
                // Code's independent tunnel survives API-generation changes; request
                // delivery still validates the exact current target and generation.
                left_machine == right_machine
                    && left_platform == right_platform
                    && left_execution == right_execution
                    && left_config == right_config
            }
            _ => false,
        }
    }
}

/// The computer an editor runs on: this one, or one the window is connected to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CodeMachine(Option<String>);

impl CodeMachine {
    fn of(target: &SourceCodeServerRuntimeTarget) -> Self {
        Self(match &target.endpoint {
            SourceCodeServerRuntimeEndpoint::Local => None,
            SourceCodeServerRuntimeEndpoint::Remote {
                remote_machine_id, ..
            } => Some(remote_machine_id.clone()),
        })
    }

    pub(crate) fn of_project(project_id: &str) -> Self {
        let remote = gpui_remote_project_reference_from_project_id(project_id);
        Self(remote.map(|remote| remote.remote_machine_id))
    }

    pub(crate) fn is(&self, remote_machine_id: &str) -> bool {
        self.0.as_deref() == Some(remote_machine_id)
    }

    pub(crate) fn is_local(&self) -> bool {
        self.0.is_none()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemotePromptEditorDeliveryTarget {
    GpuiEngineTerminal {
        target: GpuiEngineTerminalEventTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PendingRemotePromptEditorRequest {
    pub(crate) remote_key: GpuiRemoteAttachSessionKey,
    pub(crate) connection_generation: u64,
    pub(crate) source_target: SourceCodeServerRuntimeTarget,
    pub(crate) source_runtime_generation: u64,
    pub(crate) delivery_target: RemotePromptEditorDeliveryTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceCodeServerRuntimeSettings {
    pub(crate) link_vscode_user_config: bool,
    pub(crate) use_vscode_insiders_user_config: bool,
    pub(crate) vscode_user_config_dir: String,
}

impl SourceCodeServerRuntimeSettings {
    pub(crate) fn from_shared_settings(
        settings: &shared_settings::SharedSidebarSettingsSnapshot,
    ) -> Self {
        let link_vscode_user_config = settings
            .object()
            .get("codeServerLinkVscodeUserConfig")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let use_vscode_insiders_user_config = settings
            .object()
            .get("codeServerUseVscodeInsidersUserConfig")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        Self {
            link_vscode_user_config,
            use_vscode_insiders_user_config,
            vscode_user_config_dir: gpui_path_string(
                &ghostex_paths::vscode_user_config::vscode_user_config_dir(
                    use_vscode_insiders_user_config,
                ),
            ),
        }
    }

    pub(crate) fn from_sidebar_runtime_settings(settings: &SidebarRuntimeSettingsSnapshot) -> Self {
        let object = serde_json::from_str::<serde_json::Value>(&settings.saved_settings_json)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        Self::from_shared_settings(
            &shared_settings::SharedSidebarSettingsSnapshot::from_object(object),
        )
    }

    pub(crate) fn linked_vscode_user_config_dir(&self) -> Option<&str> {
        // CDXC:CodeEditor 2026-09-13 DECISION:
        // User: the separate Ghostex-3 instance may share hooks, but its configuration must be isolated.
        // A linked settings.json would otherwise let either editor change the other's settings.
        if gpui_uses_isolated_storage() {
            return None;
        }
        self.link_vscode_user_config
            .then_some(self.vscode_user_config_dir.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SourceCodeServerRuntimeLaunchState {
    #[default]
    Idle,
    InstallRequired,
    Installing,
    Launching,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceCodeServerRuntimeFailure {
    InstallDownload,
    InstallIntegrity,
    InstallOther,
    #[cfg(windows)]
    NativeEditorMissing,
    /// CDXC:CodeEditor 2026-12-30 DECISION:
    /// User (PR #3424 triage, Q3928): Intel macOS builds do not need VS Code (`code-server`) for now and should just tell the user it is not supported yet.
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    IntelMacUnsupported,
    /// CDXC:CodeEditor 2026-09-30 WHY:
    /// A Linux dev build with no sealed manifest and an unbuilt `.dependencies/code-server` has nothing to launch or install; reporting that as a launch timeout sent debugging after a startup problem that did not exist.
    EditorMissing,
    /// The remote computer's own Ghostex has no Code editor to run (a Mac that never downloaded
    /// it, or a Windows install without its native editor); a launch timeout would hide that.
    RemoteEditorMissing,
    /// Another program answers on the editor's port; the card's text comes from
    /// `SourceCodeServerRuntimeOwner::port_in_use`.
    PortInUse,
    Launch,
    /// The launch gave no answer within `SOURCE_CODE_SERVER_LAUNCH_GIVE_UP` (GitHub #928).
    LaunchStalled,
}

/// The program found on the editor's port when a launch gave up on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceCodeServerPortHolder {
    /// The program's file name (`node.exe`).
    pub(crate) name: String,
    pub(crate) pid: u32,
    /// A node process in another Windows session: a Code editor started over SSH from another computer.
    pub(crate) started_by_another_computer: bool,
    pub(crate) in_wsl: bool,
}

/// What the Code view's card shows while another program holds the editor's port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceCodeServerPortInUse {
    pub(crate) port: u16,
    pub(crate) holder: Option<SourceCodeServerPortHolder>,
    /// "Close it and retry" is ending the holder.
    pub(crate) closing: bool,
    /// Why the last "Close it and retry" could not end it.
    pub(crate) close_problem: Option<String>,
}

impl SourceCodeServerPortInUse {
    pub(crate) fn placeholder_message(&self) -> String {
        if self.closing {
            return format!(
                "Closing the program on the Code editor’s port ({})…",
                self.port
            );
        }
        let program = match &self.holder {
            Some(holder) if holder.started_by_another_computer => format!(
                "A Code editor another computer started ({}, pid {})",
                holder.name, holder.pid
            ),
            Some(holder) if holder.in_wsl => format!(
                "Another program, {} (pid {} in WSL),",
                holder.name, holder.pid
            ),
            Some(holder) => format!("Another program, {} (pid {}),", holder.name, holder.pid),
            None => "Another program".to_string(),
        };
        let message = format!(
            "{program} is using the Code editor’s port ({}). Close it or restart, then Retry.",
            self.port
        );
        match &self.close_problem {
            Some(problem) => format!("{message}\n{problem}"),
            None => message,
        }
    }
}

impl SourceCodeServerRuntimeFailure {
    pub(crate) fn placeholder_message(self) -> &'static str {
        match self {
            Self::InstallDownload => {
                "The VS Code IDE component couldn’t be downloaded. Check your connection and try again."
            }
            Self::InstallIntegrity => {
                "The VS Code IDE component failed verification and was not installed. Try again."
            }
            Self::InstallOther => "The VS Code IDE component couldn’t be installed. Try again.",
            #[cfg(windows)]
            Self::NativeEditorMissing => {
                "The native Windows editor is missing from this build. Install a build that includes the Windows editor."
            }
            #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
            Self::IntelMacUnsupported => "VS Code isn’t supported on Intel Macs yet.",
            Self::EditorMissing => "This Ghostex build doesn’t include the VS Code IDE component.",
            Self::RemoteEditorMissing => {
                "Ghostex on the remote computer doesn’t have the VS Code IDE yet. Open the VS Code view on that computer once to install it, or update Ghostex there, then try again."
            }
            Self::PortInUse => {
                "Another program is using the Code editor’s port. Close it or restart, then Retry."
            }
            Self::Launch => "VS Code didn’t start in time.",
            Self::LaunchStalled => "VS Code is taking too long to start. Retry starts it again.",
        }
    }
}

/// The Code editor process (or its SSH tunnel to a remote one), shared by every workspace window
/// whose Code view uses it; the process stops when the last of them lets go.
///
/// CDXC:AppWindows 2026-10-01 WHY:
/// code-server listens on one fixed port and keeps one profile, and one process already serves every local folder (each Code view is a folder URL on it), so a second window launching its own failed with the port in use. A window whose Code view needs the editor adopts the process another window runs for the same machine and settings, or waits for the one being launched, instead of starting a second (workarea/source_code_server.rs).
#[derive(Clone)]
pub(crate) struct SharedSourceCodeServerChild(Rc<RefCell<OwnedSourceCodeServerChild>>);

pub(crate) struct OwnedSourceCodeServerChild {
    child: LastingChild,
    /// The tunnel's forward in the user's SSH master, taken back when the process goes (GitHub #496).
    _forward: Option<GpuiRemoteSharedSshForward>,
}

impl Drop for OwnedSourceCodeServerChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl SharedSourceCodeServerChild {
    fn new(child: LastingChild, forward: Option<GpuiRemoteSharedSshForward>) -> Self {
        Self(Rc::new(RefCell::new(OwnedSourceCodeServerChild {
            child,
            _forward: forward,
        })))
    }

    fn try_wait(&self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.0.borrow_mut().child.try_wait()
    }
}

/// A ready process another window runs, as `SourceCodeServerRuntimeOwner::adopt_shared` takes it.
pub(crate) struct SharedSourceCodeServerRuntime {
    child: SharedSourceCodeServerChild,
    started_at: Option<Instant>,
    runtime_origin: String,
    runtime_key: Option<String>,
    prompt_editor_ipc_ready: bool,
}

pub(crate) struct SourceCodeServerRuntimeOwner {
    pub(crate) child: Option<SharedSourceCodeServerChild>,
    /// Launching here means waiting for another window's launch to finish, to adopt its process.
    pub(crate) waiting_for_shared_launch: bool,
    pub(crate) failure: Option<SourceCodeServerRuntimeFailure>,
    /// Set with `SourceCodeServerRuntimeFailure::PortInUse`.
    pub(crate) port_in_use: Option<SourceCodeServerPortInUse>,
    pub(crate) install_progress: Option<component_store::ComponentStoreProgressPhase>,
    /// The running install replaces an older version the user installed (an app update sealed a
    /// new one), so the Code view says "Updating" rather than "Installing".
    pub(crate) install_is_update: bool,
    pub(crate) started_at: Option<Instant>,
    /// When the last VS Code pane stopped using this ready local server, for the 10-minute warm keep-alive (Q3941).
    warm_idle_since: Option<Instant>,
    /// Its own among the runtimes of this app, so an answer finds the one it is for
    /// (`with_code_runtime`).
    pub(crate) generation: u64,
    pub(crate) state: SourceCodeServerRuntimeLaunchState,
    pub(crate) target: Option<SourceCodeServerRuntimeTarget>,
    /// The computer it last worked for, which it still says once it was stopped.
    machine: CodeMachine,
    pub(crate) settings: Option<SourceCodeServerRuntimeSettings>,
    pub(crate) runtime_origin: Option<String>,
    /// The running editor's launch key (CDXC:CodeEditor 2026-10-25 in helpers/source_server/code_server.rs).
    pub(crate) runtime_key: Option<String>,
    pub(crate) prompt_editor_ipc_ready: bool,
    pub(crate) pending_remote_prompt_editor_request: Option<PendingRemotePromptEditorRequest>,
    /// The remote machine (and its connect generation) whose system is being checked again, because
    /// its connection came up without one and the Code view has nothing to launch there.
    pub(crate) remote_platform_check: Option<(String, u64)>,
    /// The remote machine and connect generation whose system check failed again: the Code view
    /// shows that with Retry instead of loading forever (GitHub #928).
    pub(crate) remote_platform_check_failed: Option<(String, u64)>,
}

impl SourceCodeServerRuntimeOwner {
    pub(crate) fn new() -> Self {
        Self {
            child: None,
            waiting_for_shared_launch: false,
            failure: None,
            port_in_use: None,
            install_progress: None,
            install_is_update: false,
            started_at: None,
            warm_idle_since: None,
            generation: 0,
            state: SourceCodeServerRuntimeLaunchState::Idle,
            target: None,
            machine: CodeMachine::default(),
            settings: None,
            runtime_origin: None,
            runtime_key: None,
            prompt_editor_ipc_ready: false,
            pending_remote_prompt_editor_request: None,
            remote_platform_check: None,
            remote_platform_check_failed: None,
        }
    }

    pub(crate) fn next_generation(&mut self) -> u64 {
        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        self.generation = LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.generation
    }

    /// It has no editor, and nothing on its way or to say.
    pub(crate) fn is_unused(&self) -> bool {
        self.state == SourceCodeServerRuntimeLaunchState::Idle
            && self.child.is_none()
            && self.remote_platform_check.is_none()
            && self.remote_platform_check_failed.is_none()
    }

    /// The computer whose folders it serves; the last one after it was stopped.
    pub(crate) fn machine(&self) -> CodeMachine {
        if let Some(target) = &self.target {
            return CodeMachine::of(target);
        }
        let asked = self.remote_platform_check.as_ref();
        match asked.or(self.remote_platform_check_failed.as_ref()) {
            Some((machine, _)) => CodeMachine(Some(machine.clone())),
            None => self.machine.clone(),
        }
    }

    /// One editor serves every folder of its computer, and says "the project" of the one it was
    /// last asked for: that is `target` from now on, if it is of the same computer.
    pub(crate) fn work_for(&mut self, target: SourceCodeServerRuntimeTarget) {
        if self.warm_idle_since.is_some() {
            // One that ended while it waited starts anew; without this it would say it failed.
            let _ = self.refresh_child_exit();
        }
        let same =
            |current: &SourceCodeServerRuntimeTarget| current.can_share_runtime_with(&target);
        if self.target.as_ref().is_some_and(same) {
            self.target = Some(target);
            self.warm_idle_since = None;
        }
    }

    pub(crate) fn clear_warm_idle(&mut self) {
        self.warm_idle_since = None;
    }

    /// Starts or continues the warm-idle window for a ready local server and returns how much time
    /// remains before it should stop, or `None` when it should stop now.
    pub(crate) fn warm_idle_remaining(&mut self, keep_alive: Duration) -> Option<Duration> {
        let can_keep = self.machine().is_local()
            && self.state == SourceCodeServerRuntimeLaunchState::Ready
            && self.child.is_some()
            && self.prompt_editor_ipc_ready
            && self.runtime_origin.is_some();
        if !can_keep {
            self.warm_idle_since = None;
            return None;
        }
        let since = *self.warm_idle_since.get_or_insert_with(Instant::now);
        keep_alive
            .checked_sub(since.elapsed())
            .filter(|remaining| !remaining.is_zero())
    }

    pub(crate) fn queue_remote_prompt_editor_request(
        &mut self,
        request: PendingRemotePromptEditorRequest,
    ) {
        self.pending_remote_prompt_editor_request = Some(request);
    }

    pub(crate) fn cancel_remote_prompt_editor_request_for_remote_session(
        &mut self,
        remote_key: &GpuiRemoteAttachSessionKey,
    ) {
        if self
            .pending_remote_prompt_editor_request
            .as_ref()
            .is_some_and(|request| &request.remote_key == remote_key)
        {
            self.pending_remote_prompt_editor_request = None;
        }
    }

    pub(crate) fn owns_ready_remote_prompt_editor_ipc(
        &self,
        request: &PendingRemotePromptEditorRequest,
    ) -> bool {
        self.state == SourceCodeServerRuntimeLaunchState::Ready
            && self.generation == request.source_runtime_generation
            && self.target.as_ref() == Some(&request.source_target)
            && self.child.is_some()
            && self.prompt_editor_ipc_ready
            && self
                .runtime_origin
                .as_deref()
                .is_some_and(|origin| !origin.trim().is_empty())
            && request.source_target.active_project_id.0
                == gpui_remote_scoped_project_id(
                    request.remote_key.remote_machine_id.as_str(),
                    request.remote_key.project_id.as_str(),
                )
            && matches!(
                &request.source_target.endpoint,
                SourceCodeServerRuntimeEndpoint::Remote {
                    connection_generation,
                    remote_machine_id,
                    ..
                } if remote_machine_id == &request.remote_key.remote_machine_id
                    && *connection_generation == request.connection_generation
            )
    }

    pub(crate) fn runtime_url_for_target(
        &self,
        target: &SourceCodeServerRuntimeTarget,
    ) -> Option<ProjectWorkareaRealRuntimeUrl> {
        (self.state == SourceCodeServerRuntimeLaunchState::Ready
            && self.target.as_ref() == Some(target)
            && self.child.is_some()
            && self.prompt_editor_ipc_ready)
            .then(|| {
                source_code_server_runtime_url(
                    self.runtime_origin.as_deref()?,
                    self.runtime_key.as_deref(),
                    target.project_path.as_path(),
                )
            })
            .flatten()
    }

    pub(crate) fn can_reuse_ready_process(
        &self,
        target: &SourceCodeServerRuntimeTarget,
        settings: &SourceCodeServerRuntimeSettings,
    ) -> bool {
        self.state == SourceCodeServerRuntimeLaunchState::Ready
            && self.settings.as_ref() == Some(settings)
            && self.child.is_some()
            && self.prompt_editor_ipc_ready
            && self.runtime_origin.is_some()
            && self
                .target
                .as_ref()
                .is_some_and(|current| current.can_share_runtime_with(target))
    }

    pub(crate) fn launching_matches(
        &self,
        target: &SourceCodeServerRuntimeTarget,
        settings: &SourceCodeServerRuntimeSettings,
    ) -> bool {
        self.state == SourceCodeServerRuntimeLaunchState::Launching
            && self.target.as_ref() == Some(target)
            && self.settings.as_ref() == Some(settings)
    }

    pub(crate) fn launching_can_share(
        &self,
        target: &SourceCodeServerRuntimeTarget,
        settings: &SourceCodeServerRuntimeSettings,
    ) -> bool {
        self.state == SourceCodeServerRuntimeLaunchState::Launching
            && self.settings.as_ref() == Some(settings)
            && self
                .target
                .as_ref()
                .is_some_and(|current| current.can_share_runtime_with(target))
    }

    pub(crate) fn child_is_within_startup_grace(&self) -> bool {
        self.child.is_some()
            && self
                .started_at
                .is_some_and(|started_at| started_at.elapsed() < SOURCE_CODE_SERVER_STARTUP_TIMEOUT)
    }

    pub(crate) fn set_launching(
        &mut self,
        target: SourceCodeServerRuntimeTarget,
        settings: SourceCodeServerRuntimeSettings,
        started_at: Instant,
    ) {
        self.pending_remote_prompt_editor_request = None;
        self.waiting_for_shared_launch = false;
        self.state = SourceCodeServerRuntimeLaunchState::Launching;
        self.failure = None;
        self.port_in_use = None;
        self.install_progress = None;
        self.machine = CodeMachine::of(&target);
        self.target = Some(target);
        self.settings = Some(settings);
        self.started_at = Some(started_at);
        self.warm_idle_since = None;
        self.runtime_origin = None;
        self.runtime_key = None;
        self.prompt_editor_ipc_ready = false;
    }

    pub(crate) fn set_ready_target(
        &mut self,
        target: SourceCodeServerRuntimeTarget,
        settings: SourceCodeServerRuntimeSettings,
    ) {
        self.waiting_for_shared_launch = false;
        self.state = SourceCodeServerRuntimeLaunchState::Ready;
        self.failure = None;
        self.install_progress = None;
        self.machine = CodeMachine::of(&target);
        self.target = Some(target);
        self.settings = Some(settings);
        self.warm_idle_since = None;
        if self.started_at.is_none() {
            self.started_at = Some(Instant::now());
        }
    }

    pub(crate) fn set_ready(
        &mut self,
        target: SourceCodeServerRuntimeTarget,
        settings: SourceCodeServerRuntimeSettings,
        child: LastingChild,
        // The tunnel's forward in the user's SSH master, taken back with the process (GitHub #496).
        forward: Option<GpuiRemoteSharedSshForward>,
        started_at: Instant,
        runtime_origin: String,
        runtime_key: Option<String>,
        prompt_editor_ipc_ready: bool,
    ) {
        self.replace_child(child, forward);
        self.started_at = Some(started_at);
        self.warm_idle_since = None;
        self.runtime_origin = Some(runtime_origin);
        self.runtime_key = runtime_key;
        self.prompt_editor_ipc_ready = prompt_editor_ipc_ready;
        self.set_ready_target(target, settings);
    }

    pub(crate) fn set_failed(
        &mut self,
        target: SourceCodeServerRuntimeTarget,
        settings: SourceCodeServerRuntimeSettings,
        child: Option<(LastingChild, Option<GpuiRemoteSharedSshForward>)>,
        started_at: Option<Instant>,
        failure: SourceCodeServerRuntimeFailure,
    ) {
        self.pending_remote_prompt_editor_request = None;
        if let Some((child, forward)) = child {
            self.replace_child(child, forward);
        }
        self.started_at = started_at;
        self.warm_idle_since = None;
        self.waiting_for_shared_launch = false;
        self.state = SourceCodeServerRuntimeLaunchState::Failed;
        self.failure = Some(failure);
        self.port_in_use = None;
        self.install_progress = None;
        self.machine = CodeMachine::of(&target);
        self.target = Some(target);
        self.settings = Some(settings);
        self.runtime_origin = None;
        self.runtime_key = None;
        self.prompt_editor_ipc_ready = false;
    }

    pub(crate) fn set_install_required(
        &mut self,
        target: SourceCodeServerRuntimeTarget,
        settings: SourceCodeServerRuntimeSettings,
    ) {
        self.pending_remote_prompt_editor_request = None;
        self.waiting_for_shared_launch = false;
        self.state = SourceCodeServerRuntimeLaunchState::InstallRequired;
        self.failure = None;
        self.install_progress = None;
        self.started_at = None;
        self.warm_idle_since = None;
        self.machine = CodeMachine::of(&target);
        self.target = Some(target);
        self.settings = Some(settings);
        self.runtime_origin = None;
        self.runtime_key = None;
        self.prompt_editor_ipc_ready = false;
    }

    pub(crate) fn set_installing(
        &mut self,
        target: Option<SourceCodeServerRuntimeTarget>,
        settings: Option<SourceCodeServerRuntimeSettings>,
    ) {
        self.pending_remote_prompt_editor_request = None;
        self.waiting_for_shared_launch = false;
        self.state = SourceCodeServerRuntimeLaunchState::Installing;
        self.failure = None;
        self.install_progress = Some(component_store::ComponentStoreProgressPhase::Checking);
        self.install_is_update = false;
        self.started_at = Some(Instant::now());
        self.warm_idle_since = None;
        self.target = target;
        self.settings = settings;
        self.runtime_origin = None;
        self.runtime_key = None;
        self.prompt_editor_ipc_ready = false;
    }

    pub(crate) fn set_install_failed(
        &mut self,
        target: Option<SourceCodeServerRuntimeTarget>,
        settings: Option<SourceCodeServerRuntimeSettings>,
        failure: SourceCodeServerRuntimeFailure,
    ) {
        self.pending_remote_prompt_editor_request = None;
        self.waiting_for_shared_launch = false;
        self.state = SourceCodeServerRuntimeLaunchState::Failed;
        self.failure = Some(failure);
        self.install_progress = None;
        self.started_at = None;
        self.warm_idle_since = None;
        self.target = target;
        self.settings = settings;
        self.runtime_origin = None;
        self.runtime_key = None;
        self.prompt_editor_ipc_ready = false;
    }

    pub(crate) fn reset_after_install(&mut self) {
        self.pending_remote_prompt_editor_request = None;
        self.waiting_for_shared_launch = false;
        self.started_at = None;
        self.warm_idle_since = None;
        self.state = SourceCodeServerRuntimeLaunchState::Idle;
        self.failure = None;
        self.install_progress = None;
        self.target = None;
        self.settings = None;
        self.runtime_origin = None;
        self.runtime_key = None;
        self.prompt_editor_ipc_ready = false;
    }

    /// Dropping the previous handle stops its process unless another window still uses it.
    pub(crate) fn replace_child(
        &mut self,
        child: LastingChild,
        forward: Option<GpuiRemoteSharedSshForward>,
    ) {
        self.child = Some(SharedSourceCodeServerChild::new(child, forward));
    }

    /// This window's ready process, for another window to adopt: the same machine and settings.
    pub(crate) fn shareable_ready_process(
        &self,
        target: &SourceCodeServerRuntimeTarget,
        settings: &SourceCodeServerRuntimeSettings,
    ) -> Option<SharedSourceCodeServerRuntime> {
        if !self.can_reuse_ready_process(target, settings) {
            return None;
        }
        Some(SharedSourceCodeServerRuntime {
            child: self.child.clone()?,
            started_at: self.started_at,
            runtime_origin: self.runtime_origin.clone()?,
            runtime_key: self.runtime_key.clone(),
            prompt_editor_ipc_ready: self.prompt_editor_ipc_ready,
        })
    }

    /// Whether this window is launching a process of its own (not waiting for another's).
    pub(crate) fn owns_launch(&self) -> bool {
        self.state == SourceCodeServerRuntimeLaunchState::Launching
            && !self.waiting_for_shared_launch
    }

    /// Runs on another window's process, as if this window had launched it.
    pub(crate) fn adopt_shared(
        &mut self,
        target: SourceCodeServerRuntimeTarget,
        settings: SourceCodeServerRuntimeSettings,
        shared: SharedSourceCodeServerRuntime,
    ) {
        self.pending_remote_prompt_editor_request = None;
        self.child = Some(shared.child);
        self.started_at = shared.started_at;
        self.runtime_origin = Some(shared.runtime_origin);
        self.runtime_key = shared.runtime_key;
        self.prompt_editor_ipc_ready = shared.prompt_editor_ipc_ready;
        self.set_ready_target(target, settings);
    }

    /// Shows the Code view as starting while another window launches the process it will adopt.
    pub(crate) fn set_waiting_for_shared_launch(
        &mut self,
        target: SourceCodeServerRuntimeTarget,
        settings: SourceCodeServerRuntimeSettings,
    ) {
        self.set_launching(target, settings, Instant::now());
        self.waiting_for_shared_launch = true;
    }

    pub(crate) fn refresh_child_exit(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        let result = child.try_wait();
        match &result {
            Ok(Some(_)) | Err(_) => {
                support_logs::append_for_scenario(
                    support_logs::GpuiSupportLog::SidebarRefresh,
                    "native.sidebar.refresh",
                    "gpui.codeRuntime.childExited",
                    serde_json::json!({
                        "generation": self.generation,
                        "exitCode": result.as_ref().ok().and_then(|status| status.as_ref()).and_then(|status| status.code()),
                        "waitError": result.is_err(),
                    }),
                );
                let was_warm_idle = self.warm_idle_since.take().is_some();
                self.pending_remote_prompt_editor_request = None;
                self.child = None;
                self.waiting_for_shared_launch = false;
                self.started_at = None;
                if was_warm_idle {
                    // No VS Code pane was open while the warm-idle server exited; return to Idle
                    // so the next open starts fresh instead of showing a stale Retry card.
                    self.state = SourceCodeServerRuntimeLaunchState::Idle;
                    self.failure = None;
                    self.target = None;
                    self.settings = None;
                } else {
                    self.state = SourceCodeServerRuntimeLaunchState::Failed;
                    self.failure = Some(SourceCodeServerRuntimeFailure::Launch);
                }
                self.install_progress = None;
                self.runtime_origin = None;
                self.runtime_key = None;
                self.prompt_editor_ipc_ready = false;
                true
            }
            Ok(None) => false,
        }
    }

    pub(crate) fn stop(&mut self) -> bool {
        let had_state = self.child.is_some()
            || self.target.is_some()
            || self.state != SourceCodeServerRuntimeLaunchState::Idle;
        // The process stops here unless another window still uses it.
        self.child = None;
        self.waiting_for_shared_launch = false;
        self.next_generation();
        self.pending_remote_prompt_editor_request = None;
        self.started_at = None;
        self.warm_idle_since = None;
        self.state = SourceCodeServerRuntimeLaunchState::Idle;
        self.failure = None;
        self.port_in_use = None;
        self.install_progress = None;
        self.target = None;
        self.settings = None;
        self.runtime_origin = None;
        self.runtime_key = None;
        self.prompt_editor_ipc_ready = false;
        had_state
    }
}

pub(crate) struct SourceCodeServerRuntimeStartOutput {
    pub(crate) child: LastingChild,
    /// The tunnel's forward in the user's SSH master, taken back with the process (GitHub #496).
    pub(crate) forward: Option<GpuiRemoteSharedSshForward>,
    pub(crate) runtime_origin: String,
    /// The key this launch gave the editor; the Code view's first load carries it.
    pub(crate) runtime_key: Option<String>,
    pub(crate) prompt_editor_ipc_ready: bool,
    pub(crate) started_at: Instant,
    pub(crate) http_runtime_ready: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AgentsTerminalRuntimeSessionId(pub(crate) u64);
