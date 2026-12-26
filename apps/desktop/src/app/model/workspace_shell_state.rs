// C1 wave-3 re-cluster: workspace shell-state persistence: restore-version checks, workspace/session-mapping/chat-mode JSON round trips, moved verbatim out of the
// types1.rs..types6.rs chunk split (docs/2026-08-22/repo-restructure/SPLITS.md
// C1) into this descriptively named module per its FOLLOW-UPS.md note (pure
// move, no logic changes).

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::focus_state::*;
use crate::app::helpers::project::contract_and_paths::*;
use crate::app::helpers::remote::sidebar_bridge::request_allowlist::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::sidebar::env_and_bridge::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::browser_profiles::*;
use crate::app::model::browser_shell_state::*;
use crate::app::model::command_pane_delayed_send::*;
use crate::app::model::command_pane_shell_state::*;
use crate::app::model::json_helpers::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::model::project_editor_shell::*;
use crate::app::model::resize_drag_state::*;
use crate::app::model::shell_focus_state::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::tab_groups::*;
use crate::app::model::terminal_session_state::*;
use crate::app::model::terminal_surface_lifecycle::*;
use crate::app::model::titlebar_mode::*;
use crate::app::model::workspace::defaults::*;
use crate::app::model::workspace_tree::*;
use crate::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiWorkspaceShellStateRestoreVersion {
    Current,
    LegacyUnversioned,
}

pub(crate) fn gpui_workspace_shell_state_restore_version(
    object: &serde_json::Map<String, serde_json::Value>,
) -> Option<GpuiWorkspaceShellStateRestoreVersion> {
    if let Some(version) = object.get("version") {
        return matches!(
            version,
            serde_json::Value::Number(number)
                if number.as_u64() == Some(GPUI_WORKSPACE_SHELL_STATE_VERSION)
        )
        .then_some(GpuiWorkspaceShellStateRestoreVersion::Current);
    }

    gpui_workspace_shell_state_is_legacy_unversioned_object(object)
        .then_some(GpuiWorkspaceShellStateRestoreVersion::LegacyUnversioned)
}

pub(crate) fn gpui_workspace_shell_state_has_current_required_fields(
    object: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    json_string_field(object, "activeMode")
        .and_then(TitlebarMode::from_slug)
        .is_some()
        && object
            .get("shellFocus")
            .is_some_and(|value| value.is_object())
        && object
            .get("previousNonCommandFocus")
            .is_some_and(|value| value.is_null() || value.is_object())
        && object
            .get("agentsWorkspace")
            .is_some_and(|value| value.is_object())
        && object
            .get("commandPane")
            .is_some_and(|value| value.is_object())
        && object
            .get("browserProfiles")
            .is_some_and(|value| value.is_object())
        && object
            .get("browserTabs")
            .is_some_and(|value| value.is_object())
        && object
            .get("projectEditorShell")
            .is_some_and(|value| value.is_object())
}

pub(crate) fn gpui_workspace_shell_state_is_legacy_unversioned_object(
    object: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    json_string_field(object, "activeMode")
        .and_then(TitlebarMode::from_slug)
        .is_some()
        && object
            .get("shellFocus")
            .is_some_and(|value| value.is_object())
        && object
            .get("agentsWorkspace")
            .is_some_and(|value| value.is_object())
        && object
            .get("commandPane")
            .is_some_and(|value| value.is_object())
        && object
            .get("browserTabs")
            .is_some_and(|value| value.is_object())
        && object
            .get("projectEditorShell")
            .is_some_and(|value| value.is_object())
}

const AGENTS_WORKSPACES_BY_PROJECT_KEY: &str = "agentsWorkspacesByProject";
const COMMAND_PANES_BY_PROJECT_KEY: &str = "commandPanesByProject";

type ParkedShellStateBlobs = Vec<(String, std::sync::Arc<serde_json::Value>)>;

/// CDXC:Workarea 2026-11-26 WHY:
/// The layout file is about 470 KB and was cloned and pretty-printed on the UI thread at every
/// save (a fifth of the main thread in a profile). The parked per-project blobs, the largest part,
/// are shared here instead of copied, and the writer thread turns the snapshot into bytes. The
/// file is only ever read back by `GpuiShellLayoutState::load_or_default`, so it is written
/// compact.
pub(crate) struct GpuiWorkspaceShellStateSnapshot {
    /// The state, with `null` standing in for the two parked maps below.
    state: serde_json::Value,
    agents_workspaces_by_project: ParkedShellStateBlobs,
    command_panes_by_project: ParkedShellStateBlobs,
}

impl GpuiWorkspaceShellStateSnapshot {
    fn to_bytes(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }
}

impl serde::Serialize for GpuiWorkspaceShellStateSnapshot {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        struct Blobs<'a>(&'a ParkedShellStateBlobs);
        impl serde::Serialize for Blobs<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_map(self.0.iter().map(|(key, value)| (key, &**value)))
            }
        }
        let serde_json::Value::Object(object) = &self.state else {
            return self.state.serialize(serializer);
        };
        let mut map = serializer.serialize_map(Some(object.len()))?;
        for (key, value) in object {
            match key.as_str() {
                AGENTS_WORKSPACES_BY_PROJECT_KEY => {
                    map.serialize_entry(key, &Blobs(&self.agents_workspaces_by_project))?
                }
                COMMAND_PANES_BY_PROJECT_KEY => {
                    map.serialize_entry(key, &Blobs(&self.command_panes_by_project))?
                }
                _ => map.serialize_entry(key, value)?,
            }
        }
        map.end()
    }
}

fn parked_shell_state_blobs(
    parked: &HashMap<String, std::sync::Arc<serde_json::Value>>,
) -> ParkedShellStateBlobs {
    parked
        .iter()
        .map(|(project_id, blob)| (project_id.clone(), blob.clone()))
        .collect()
}

pub(crate) fn gpui_workspace_shell_state_json(
    app: &GhostexGpuiApp,
) -> GpuiWorkspaceShellStateSnapshot {
    let active_mode = app.available_titlebar_mode_or_agents(app.active_mode);
    // CDXC:SessionChat 2026-07-31: bare shell session ids
    // only (layout metadata) — which sessions last showed Session Chat.
    let mut agents_chat_mode_session_ids = app
        .agents_chat_mode_sessions
        .iter()
        .filter(|session_id| app.agents_workspace.has_session(**session_id))
        .map(|session_id| session_id.0)
        .collect::<Vec<_>>();
    agents_chat_mode_session_ids.sort_unstable();
    let state = serde_json::json!({
        "version": GPUI_WORKSPACE_SHELL_STATE_VERSION,
        "activeMode": active_mode.element_slug(),
        "shellFocus": shell_focus_to_shell_state_json(app.shell_focus),
        "previousNonCommandFocus": app
            .previous_non_command_focus
            .map(shell_focus_to_shell_state_json),
        "sidebarUsagePinned": app.sidebar_usage_visible,
        "agentsWorkspace": workspace_model_to_shell_state_json(&app.agents_workspace),
        "agentsWorkspaceProjectId": app.agents_workspace_project_id,
        AGENTS_WORKSPACES_BY_PROJECT_KEY: serde_json::Value::Null,
        "agentsWorkspaceSessionMappings": local_workspace_session_mappings_to_shell_state_json(
            &app.local_workspace_session_mappings,
            &app.agents_workspace,
        ),
        "agentsWorkspaceRemoteSessionMappings": remote_workspace_session_mappings_to_shell_state_json(
            &app.remote_attach_sessions,
            &app.agents_workspace,
            app.agents_workspace_project_id.as_deref(),
        ),
        "agentsChatModeSessions": agents_chat_mode_session_ids,
        "agentsChatViewObservations": agents_chat_view_observations_to_shell_state_json(
            &app.agents_chat_auto_switch_observed_sessions,
            &app.agents_workspace,
        ),
        "agentsDelayedSends": agents_delayed_sends_to_shell_state_json(
            &app.local_workspace_session_mappings,
            &app.agents_workspace,
            &app.agents_delayed_send_timers,
            &app.agents_send_when_stopped_watchers,
            SystemTime::now(),
        ),
        "commandPane": command_pane_model_to_shell_state_json_with_delayed_send_timers(
            &app.command_pane,
            &app.command_delayed_send_timers,
            SystemTime::now(),
        ),
        "commandPaneProjectId": app.command_pane_project_id,
        COMMAND_PANES_BY_PROJECT_KEY: serde_json::Value::Null,
        "pendingCommandSessionCleanup": pending_command_gxserver_cleanup_to_shell_state(
            &app.pending_command_gxserver_cleanup,
        ),
        "browserProfiles": browser_profile_model_to_shell_state_json(&app.browser_profiles),
        "browserTabs": browser_tab_model_to_shell_state_json(&app.browser_tabs),
        "browserTabsProjectId": app.browser_tabs_project_id,
        "browserTabsByProject": app
            .parked_browser_tabs_by_project
            .iter()
            .map(|(project_id, tabs)| {
                (project_id.clone(), browser_tab_model_to_shell_state_json(tabs))
            })
            .collect::<serde_json::Map<_, _>>(),
        "projectEditorShell": project_editor_shell_to_shell_state_json(&app.project_editor_shell),
        "projectViewStates": app
            .project_view_states_for_shell_state()
            .iter()
            .map(|(project_id, state)| {
                (project_id.clone(), project_view_state_to_shell_state_json(state))
            })
            .collect::<serde_json::Map<_, _>>(),
        "openViews": app
            .open_views
            .iter()
            .map(|mode| serde_json::Value::String(mode.element_slug()))
            .collect::<Vec<_>>(),
        "viewStrip": app.view_strip_layout.to_shell_state_json(),
        "viewPanelMaximized": app.view_panel_maximized,
        "viewPanelPickerOpen": app.view_panel_picker_open,
        "claudeTakeover": app
            .claude_takeover
            .as_ref()
            .map(crate::app::claude_web::ClaudeTakeover::to_shell_state_json),
        "islands": app.islands_saved_json(),
        "lastOpenViewMode": app.last_open_view_mode.map(TitlebarMode::element_slug),
        "viewPaneLayouts": app.view_pane_layouts_with_live_values().to_shell_state_json(),
    });
    GpuiWorkspaceShellStateSnapshot {
        state,
        agents_workspaces_by_project: parked_shell_state_blobs(
            &app.parked_agents_workspaces_by_project,
        ),
        command_panes_by_project: parked_shell_state_blobs(&app.parked_command_panes_by_project),
    }
}

pub(crate) fn persist_gpui_workspace_shell_state(app: &GhostexGpuiApp) {
    // Each window writes its own slot's file; a closing window's slot is being forgotten
    // (app/workspace_windows/slots.rs).
    if app.workspace_window_closing {
        return;
    }
    /*
    CDXC:Telemetry 2026-06-23-13:18:
    Phase 10 persistence re-audit keeps this as the only GPUI-owned workspace shell-state writer. It may write writer-owned layout/focus/tab/profile/lifecycle metadata, bounded canonical gxserver P/G identities, the validated bounded command Action selector used for restart reuse, safe Agents Delayed Send trigger/remaining-time checkpoints, complete sanitized Browser HTTP(S) URLs, plus the `sidebarUsagePinned` and `viewPanelPickerOpen` UI booleans only; raw settings JSON, terminal content, command text, stdout/stderr, project paths, file paths, page titles, profile paths, cookies, URL credentials, raw payloads, unrelated private user content, and runtime surface data must stay out at the serializer boundary.
    */
    shell_state_writer(app.workspace_window_slot).enqueue(gpui_workspace_shell_state_json(app));
}

/// Write the shell state synchronously. Only the quit path uses this, so the last layout is on disk before the process exits.
pub(crate) fn flush_gpui_workspace_shell_state(app: &GhostexGpuiApp) {
    if app.workspace_window_closing {
        return;
    }
    let Some(data) = gpui_workspace_shell_state_json(app).to_bytes() else {
        return;
    };
    shell_state_writer(app.workspace_window_slot).write_now(data);
}

/// A closed window's slot: drops a write still on its way, so it cannot land after the file is
/// deleted, then deletes the file (app/workspace_windows/slots.rs).
pub(crate) fn discard_gpui_workspace_shell_state(slot: u32) {
    shell_state_writer(slot).discard();
}

/// CDXC:SessionChat 2026-09-16 WHY:
/// The shell state is persisted on every session switch, tab change and layout edit (well over a hundred call sites) and used to be written to disk synchronously on the UI thread, inside the click path.
/// The snapshot goes to one writer thread that serializes and writes the newest pending state (serializing moved there on 2026-11-26), and a sequence number keeps a slower background write from landing after the synchronous quit-time flush.
struct ShellStateWriter {
    /// The window slot's layout file (app/workspace_windows/slots.rs).
    path: std::path::PathBuf,
    pending: std::sync::Mutex<Option<(u64, GpuiWorkspaceShellStateSnapshot)>>,
    wake: std::sync::Condvar,
    written: std::sync::Mutex<u64>,
    sequence: std::sync::atomic::AtomicU64,
}

impl ShellStateWriter {
    fn next_sequence(&self) -> u64 {
        self.sequence
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }

    fn enqueue(&self, snapshot: GpuiWorkspaceShellStateSnapshot) {
        let sequence = self.next_sequence();
        if let Ok(mut pending) = self.pending.lock() {
            *pending = Some((sequence, snapshot));
        }
        self.wake.notify_one();
    }

    fn write_now(&self, data: Vec<u8>) {
        let sequence = self.next_sequence();
        if let Ok(mut pending) = self.pending.lock() {
            *pending = None;
        }
        self.write_if_newer(sequence, &data);
    }

    fn write_if_newer(&self, sequence: u64, data: &[u8]) {
        let Ok(mut written) = self.written.lock() else {
            return;
        };
        if sequence <= *written {
            return;
        }
        let _ = ghostex_paths::durable_file::write_durably(&self.path, data);
        *written = sequence;
    }

    fn discard(&self) {
        let sequence = self.next_sequence();
        if let Ok(mut pending) = self.pending.lock() {
            *pending = None;
        }
        let Ok(mut written) = self.written.lock() else {
            return;
        };
        let _ = fs::remove_file(&self.path);
        *written = sequence;
    }

    fn run(&self) {
        loop {
            let (sequence, snapshot) = {
                let Ok(mut pending) = self.pending.lock() else {
                    return;
                };
                loop {
                    if let Some(next) = pending.take() {
                        break next;
                    }
                    pending = match self.wake.wait(pending) {
                        Ok(guard) => guard,
                        Err(_) => return,
                    };
                }
            };
            if let Some(data) = snapshot.to_bytes() {
                self.write_if_newer(sequence, &data);
            }
        }
    }
}

/// One writer per window slot, each with its own thread, kept for the life of the process: slots
/// are few and a reopened window reuses its slot's writer.
fn shell_state_writer(slot: u32) -> &'static ShellStateWriter {
    static WRITERS: std::sync::OnceLock<std::sync::Mutex<HashMap<u32, &'static ShellStateWriter>>> =
        std::sync::OnceLock::new();
    let mut writers = WRITERS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    writers.entry(slot).or_insert_with(|| {
        let writer: &'static ShellStateWriter = Box::leak(Box::new(ShellStateWriter {
            path: crate::app::workspace_windows::workspace_window_state_path(
                gpui_workspace_shell_state_path(),
                slot,
            ),
            pending: std::sync::Mutex::new(None),
            wake: std::sync::Condvar::new(),
            written: std::sync::Mutex::new(0),
            sequence: std::sync::atomic::AtomicU64::new(0),
        }));
        let _ = std::thread::Builder::new()
            .name("gpui-shell-state-writer".to_string())
            .spawn(move || writer.run());
        writer
    })
}

pub(crate) fn sole_local_workspace_mapping_project_id(
    mappings: &HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
) -> Option<String> {
    let mut project_ids = mappings.keys().map(|key| key.project_id.as_str());
    let project_id = project_ids.next()?;
    project_ids
        .all(|candidate| candidate == project_id)
        .then(|| project_id.to_string())
}

pub(crate) fn agents_workspace_project_state_to_shell_state_json(
    workspace: &WorkspaceModel,
    workspace_project_id: Option<&str>,
    mappings: &HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
    remote_mappings: &HashMap<GpuiRemoteAttachSessionKey, TerminalSessionId>,
    chat_mode_sessions: &HashSet<TerminalSessionId>,
    chat_view_observations: &HashMap<TerminalSessionId, GpuiPreferredAgentInterface>,
    timers: &HashMap<TerminalSessionId, GpuiCommandDelayedSendTimer>,
    watchers: &HashMap<TerminalSessionId, GpuiAgentsSendWhenStoppedWatcher>,
    now: SystemTime,
) -> serde_json::Value {
    serde_json::json!({
        "workspace": workspace_model_to_shell_state_json(workspace),
        "sessionMappings": local_workspace_session_mappings_to_shell_state_json(
            mappings,
            workspace,
        ),
        "remoteSessionMappings": remote_workspace_session_mappings_to_shell_state_json(
            remote_mappings,
            workspace,
            workspace_project_id,
        ),
        "chatModeSessions": agents_chat_mode_sessions_to_shell_state_json(
            chat_mode_sessions,
            workspace,
        ),
        "chatViewObservations": agents_chat_view_observations_to_shell_state_json(
            chat_view_observations,
            workspace,
        ),
        "delayedSends": agents_delayed_sends_to_shell_state_json(
            mappings,
            workspace,
            timers,
            watchers,
            now,
        ),
    })
}

pub(crate) fn agents_workspace_project_state_from_shell_state(
    value: &serde_json::Value,
    workspace_project_id: Option<&str>,
) -> Option<(
    WorkspaceModel,
    HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
    HashMap<GpuiRemoteAttachSessionKey, TerminalSessionId>,
    HashSet<TerminalSessionId>,
    HashMap<TerminalSessionId, GpuiPreferredAgentInterface>,
    Vec<GpuiAgentsDelayedSendRestoreIntent>,
)> {
    let object = value.as_object()?;
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "workspace"
                | "sessionMappings"
                | "remoteSessionMappings"
                | "chatModeSessions"
                | "chatViewObservations"
                | "delayedSends"
        )
    }) {
        return None;
    }
    let workspace = object
        .get("workspace")
        .and_then(workspace_model_from_shell_state)?;
    let mappings = object
        .get("sessionMappings")
        .and_then(|value| local_workspace_session_mappings_from_shell_state(value, &workspace))?;
    let remote_mappings = match object.get("remoteSessionMappings") {
        Some(value) => remote_workspace_session_mappings_from_shell_state(
            value,
            &workspace,
            workspace_project_id,
        )?,
        None => HashMap::new(),
    };
    let chat_mode_sessions =
        agents_chat_mode_sessions_from_shell_state(object.get("chatModeSessions"), &workspace);
    let chat_view_observations = agents_chat_view_observations_from_shell_state(
        object.get("chatViewObservations"),
        &workspace,
    );
    let delayed_sends = match object.get("delayedSends") {
        Some(value) => agents_delayed_send_restore_intents_from_shell_state(value, &mappings)?,
        None => Vec::new(),
    };
    Some((
        workspace,
        mappings,
        remote_mappings,
        chat_mode_sessions,
        chat_view_observations,
        delayed_sends,
    ))
}

pub(crate) fn agents_chat_mode_sessions_to_shell_state_json(
    sessions: &HashSet<TerminalSessionId>,
    workspace: &WorkspaceModel,
) -> serde_json::Value {
    let mut session_ids = sessions
        .iter()
        .filter(|session_id| workspace.has_session(**session_id))
        .map(|session_id| session_id.0)
        .collect::<Vec<_>>();
    session_ids.sort_unstable();
    serde_json::json!(session_ids)
}

pub(crate) fn agents_chat_mode_sessions_from_shell_state(
    value: Option<&serde_json::Value>,
    workspace: &WorkspaceModel,
) -> HashSet<TerminalSessionId> {
    value
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_u64)
        .map(TerminalSessionId)
        .filter(|session_id| workspace.has_session(*session_id))
        .collect()
}

/// CDXC:SessionChat 2026-10-24 DECISION:
/// User chose to keep a view picked before a restart through the next wake too. The automatic Chat switch's record of which sessions it has already considered, and under which Default Agent View (`automatic_chat_switch_due` in apps/desktop/src/app/terminal_input/text_input_handoff.rs), is saved with the layout as `{"<shell session id>": "chat" | "terminal"}`, beside `agentsChatModeSessions` and in every parked project. Optional schema growth: a file written before it restores with an empty record; ids not in the restored workspace and unknown values drop.
pub(crate) fn agents_chat_view_observations_to_shell_state_json(
    observations: &HashMap<TerminalSessionId, GpuiPreferredAgentInterface>,
    workspace: &WorkspaceModel,
) -> serde_json::Value {
    serde_json::Value::Object(
        observations
            .iter()
            .filter(|(session_id, _)| workspace.has_session(**session_id))
            .map(|(session_id, interface)| {
                (
                    session_id.0.to_string(),
                    serde_json::json!(interface.as_str()),
                )
            })
            .collect(),
    )
}

pub(crate) fn agents_chat_view_observations_from_shell_state(
    value: Option<&serde_json::Value>,
    workspace: &WorkspaceModel,
) -> HashMap<TerminalSessionId, GpuiPreferredAgentInterface> {
    value
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(session_id, interface)| {
            Some((
                TerminalSessionId(session_id.parse().ok()?),
                GpuiPreferredAgentInterface::from_str(interface.as_str()?)?,
            ))
        })
        .filter(|(session_id, _)| workspace.has_session(*session_id))
        .collect()
}

pub(crate) fn agents_delayed_sends_to_shell_state_json(
    mappings: &HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
    workspace: &WorkspaceModel,
    timers: &HashMap<TerminalSessionId, GpuiCommandDelayedSendTimer>,
    watchers: &HashMap<TerminalSessionId, GpuiAgentsSendWhenStoppedWatcher>,
    now: SystemTime,
) -> serde_json::Value {
    /*
    CDXC:DelayedSend 2026-07-22:
    Agents Delayed Send restart state is keyed only by the canonical gxserver
    project/session identity already accepted by the workspace mapping parser.
    Fixed timers keep the same bounded remaining-time checkpoint as command
    timers; status triggers keep only their enum scope and re-evaluate live
    activity after launch. Never persist shell ids, mount/runtime owners,
    generations, titles, paths, commands, terminal content, or status payloads.
    */
    let mut entries = mappings
        .iter()
        .filter_map(|(key, shell_session_id)| {
            if !workspace.has_session(*shell_session_id) {
                return None;
            }
            let mut entry = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
            });
            if let Some(timer) = timers.get(shell_session_id).copied() {
                let remaining_ms = timer.remaining_ms(now);
                if remaining_ms == 0 {
                    return None;
                }
                entry["trigger"] = serde_json::json!("timer");
                entry["remainingMs"] = serde_json::json!(remaining_ms);
                return Some((shell_session_id.0, entry));
            }
            let watcher = watchers.get(shell_session_id)?;
            entry["trigger"] = match &watcher.scope {
                GpuiAgentsSendWhenStoppedScope::Session => {
                    serde_json::json!("agentFinishesWorking")
                }
                GpuiAgentsSendWhenStoppedScope::Project(project_id)
                    if project_id == &key.project_id =>
                {
                    serde_json::json!("allAgentsFinishWorking")
                }
                GpuiAgentsSendWhenStoppedScope::Project(_) => return None,
            };
            Some((shell_session_id.0, entry))
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|(shell_session_id, _)| *shell_session_id);
    serde_json::Value::Array(entries.into_iter().map(|(_, entry)| entry).collect())
}

pub(crate) fn agents_delayed_send_restore_intents_from_shell_state(
    value: &serde_json::Value,
    mappings: &HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
) -> Option<Vec<GpuiAgentsDelayedSendRestoreIntent>> {
    let entries = value.as_array()?;
    if entries.len() > GPUI_SIDEBAR_WORKSPACE_TAB_SESSIONS_MAX {
        return None;
    }
    let mut restored_session_ids = HashSet::with_capacity(entries.len());
    let mut intents = Vec::with_capacity(entries.len());
    for entry in entries {
        let object = entry.as_object()?;
        let project_id = json_string_field(object, "projectId")?.trim();
        let session_id = json_string_field(object, "sessionId")?.trim();
        let trigger = json_string_field(object, "trigger")?;
        if !gpui_remote_sidebar_project_id_allowed(project_id)
            || !gpui_sidebar_local_gxserver_session_id_allowed(session_id)
        {
            return None;
        }
        let key = GpuiLocalWorkspaceSessionKey {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
        };
        let shell_session_id = *mappings.get(&key)?;
        if !restored_session_ids.insert(shell_session_id) {
            return None;
        }
        let trigger = match trigger {
            "timer"
                if object.len() == 4
                    && object.contains_key("remainingMs")
                    && object.keys().all(|key| {
                        matches!(
                            key.as_str(),
                            "projectId" | "sessionId" | "trigger" | "remainingMs"
                        )
                    }) =>
            {
                GpuiAgentsDelayedSendRestoreTrigger::Timer {
                    remaining_ms: object
                        .get("remainingMs")
                        .and_then(gpui_command_delayed_send_restore_remaining_ms)?,
                }
            }
            "agentFinishesWorking"
                if object.len() == 3
                    && object.keys().all(|key| {
                        matches!(key.as_str(), "projectId" | "sessionId" | "trigger")
                    }) =>
            {
                GpuiAgentsDelayedSendRestoreTrigger::WhenAgentFinishesWorking
            }
            "allAgentsFinishWorking"
                if object.len() == 3
                    && object.keys().all(|key| {
                        matches!(key.as_str(), "projectId" | "sessionId" | "trigger")
                    }) =>
            {
                GpuiAgentsDelayedSendRestoreTrigger::WhenAllAgentsFinishWorking {
                    project_id: project_id.to_string(),
                }
            }
            _ => return None,
        };
        intents.push(GpuiAgentsDelayedSendRestoreIntent {
            session_id: shell_session_id,
            trigger,
        });
    }
    Some(intents)
}

pub(crate) fn workspace_model_to_shell_state_json(model: &WorkspaceModel) -> serde_json::Value {
    /*
    CDXC:SessionStatus 2026-06-22-16:27:
    Agents tab status persistence is intentionally limited to enum/boolean shell metadata so restored placeholder tabs keep their semantic dots without storing delayed-send deadlines, labels, commands, terminal output, paths, tokens, private titles, or user content.
    */
    serde_json::json!({
        "terminalSessions": model
            .terminal_sessions
            .iter()
            .map(|session| {
                serde_json::json!({
                    "id": session.id.0,
                    "presentationState": session.presentation_state.element_slug(),
                    "activity": session.activity.element_slug(),
                    "agentIcon": session.agent_icon,
                    "kind": session.kind.shell_state_slug(),
                    "delayedSendActive": session.delayed_send_active,
                })
            })
            .collect::<Vec<_>>(),
        "root": workspace_node_to_shell_state_json(&model.root),
        "focusedPaneId": model.focused_pane.0,
        "focusModePaneId": model
            .focus_mode_pane
            .map(|pane_id| serde_json::json!(pane_id.0))
            .unwrap_or(serde_json::Value::Null),
        "nextPaneId": model.next_pane_id,
        "nextSplitId": model.next_split_id,
        "nextSessionId": model.next_session_id,
    })
}

pub(crate) fn workspace_node_to_shell_state_json(node: &WorkspaceNode) -> serde_json::Value {
    match node {
        WorkspaceNode::Leaf(leaf) => serde_json::json!({
            "type": "leaf",
            "paneId": leaf.pane_id.0,
            "activeSessionId": leaf.tab_group.active_tab.0,
            "tabs": leaf
                .tab_group
                .tabs
                .iter()
                .map(|tab| serde_json::json!(tab.session_id.0))
                .collect::<Vec<_>>(),
        }),
        WorkspaceNode::Split(split) => serde_json::json!({
            "type": "split",
            "splitId": split.id.0,
            "axis": split.axis.element_slug(),
            "ratio": json_number_f32(workspace_split_ratio(split.ratio)),
            "defaultRatio": json_number_f32(workspace_split_ratio(split.default_ratio)),
            "first": workspace_node_to_shell_state_json(&split.first),
            "second": workspace_node_to_shell_state_json(&split.second),
        }),
    }
}

pub(crate) fn workspace_model_from_shell_state(
    value: &serde_json::Value,
) -> Option<WorkspaceModel> {
    let object = value.as_object()?;
    let sessions = json_array_field(object, "terminalSessions")?
        .iter()
        .map(terminal_session_from_shell_state)
        .collect::<Option<Vec<_>>>()?;
    if has_duplicate_u64(
        &sessions
            .iter()
            .map(|session| session.id.0)
            .collect::<Vec<_>>(),
    ) {
        return None;
    }

    let session_ids = sessions
        .iter()
        .map(|session| session.id)
        .collect::<Vec<_>>();
    let root = workspace_node_from_shell_state(object.get("root")?, &session_ids)?;
    let empty_root_pane_id = workspace_empty_root_leaf_id(&root);
    let workspace_is_empty = sessions.is_empty() && empty_root_pane_id.is_some();
    /*
    CDXC:Workarea 2026-06-26-05:23:
    The macOS workspace can close the last visible terminal and keep the project open. GPUI shell-state restore therefore accepts only the exact empty Agents root-leaf shape with zero terminal sessions, while split layouts and non-empty session lists must still reference real terminal tabs.
    */
    if sessions.is_empty() != workspace_is_empty {
        return None;
    }
    let mut pane_ids = Vec::new();
    collect_workspace_leaf_ids(&root, &mut pane_ids);
    let mut all_pane_ids = Vec::new();
    collect_workspace_all_leaf_ids(&root, &mut all_pane_ids);
    if (!workspace_is_empty && pane_ids.is_empty())
        || all_pane_ids.is_empty()
        || has_duplicate_u64(
            &all_pane_ids
                .iter()
                .map(|pane_id| pane_id.0)
                .collect::<Vec<_>>(),
        )
    {
        return None;
    }

    let mut referenced_session_ids = Vec::new();
    collect_workspace_node_session_ids(&root, &mut referenced_session_ids);
    if (!workspace_is_empty && referenced_session_ids.is_empty())
        || has_duplicate_u64(
            &referenced_session_ids
                .iter()
                .map(|session_id| session_id.0)
                .collect::<Vec<_>>(),
        )
    {
        return None;
    }

    let terminal_sessions = if workspace_is_empty {
        Vec::new()
    } else {
        sessions
            .into_iter()
            .filter(|session| referenced_session_ids.contains(&session.id))
            .collect::<Vec<_>>()
    };
    if !workspace_is_empty && terminal_sessions.is_empty() {
        return None;
    }

    let first_pane_id = pane_ids.first().copied().or(empty_root_pane_id)?;
    let focused_pane = json_u64_field(object, "focusedPaneId")
        .map(WorkspacePaneId)
        .filter(|pane_id| all_pane_ids.contains(pane_id))
        .unwrap_or(first_pane_id);
    let next_pane_id = json_u64_field(object, "nextPaneId").unwrap_or(0).max(
        all_pane_ids
            .iter()
            .map(|pane_id| pane_id.0)
            .max()
            .unwrap_or(0)
            + 1,
    );
    let mut split_ids = Vec::new();
    collect_workspace_split_ids(&root, &mut split_ids);
    if has_duplicate_u64(
        &split_ids
            .iter()
            .map(|split_id| split_id.0)
            .collect::<Vec<_>>(),
    ) {
        return None;
    }
    let next_split_id = json_u64_field(object, "nextSplitId").unwrap_or(0).max(
        split_ids
            .iter()
            .map(|split_id| split_id.0)
            .max()
            .unwrap_or(0)
            + 1,
    );
    let next_session_id = json_u64_field(object, "nextSessionId").unwrap_or(0).max(
        referenced_session_ids
            .iter()
            .map(|session_id| session_id.0)
            .max()
            .unwrap_or(0)
            + 1,
    );

    let mut model = WorkspaceModel {
        terminal_sessions,
        root,
        focused_pane,
        pane_focus_history: vec![focused_pane],
        focus_mode_pane: None,
        next_pane_id,
        next_split_id,
        next_session_id,
    };
    if let Some(focus_mode_pane) = object
        .get("focusModePaneId")
        .and_then(json_u64_value)
        .map(WorkspacePaneId)
        .filter(|pane_id| model.find_leaf(*pane_id).is_some())
    {
        model.focus_mode_pane = Some(focus_mode_pane);
        if model.focus_mode_eligible_leaf_count() <= 1
            || !model.leaf_is_focus_mode_eligible(focus_mode_pane)
        {
            model.focus_mode_pane = None;
        }
    }
    model.normalize_workspace_tree();
    Some(model)
}

pub(crate) fn terminal_session_from_shell_state(
    value: &serde_json::Value,
) -> Option<TerminalSession> {
    let object = value.as_object()?;
    let id = TerminalSessionId(json_u64_field(object, "id")?);
    if id.0 == 0 {
        return None;
    }
    let presentation_state = json_string_field(object, "presentationState")
        .and_then(TerminalSessionPresentationState::from_slug)
        .unwrap_or(TerminalSessionPresentationState::Running);
    let activity = json_string_field(object, "activity")
        .and_then(AgentTerminalActivity::from_slug)
        .unwrap_or_default();
    let agent_icon = json_string_field(object, "agentIcon")
        .and_then(|value| gpui_sidebar_agent_icon(Some(value)));
    let kind = json_string_field(object, "kind")
        .and_then(AgentsWorkspaceSessionKind::from_sidebar_kind)
        .unwrap_or_default();
    let delayed_send_active = json_bool_field(object, "delayedSendActive").unwrap_or(false);
    let mut session =
        TerminalSession::placeholder(id, terminal_session_title_for_id(id), presentation_state)
            .with_activity(activity)
            .with_agent_icon(agent_icon)
            .with_kind(kind)
            .with_delayed_send_active(delayed_send_active);
    if presentation_state == TerminalSessionPresentationState::Mounting {
        /*
        CDXC:Terminal 2026-06-23-18:00:
        Shell-state JSON intentionally stores only the visible `mounting` presentation, not whether that Mounting tab came from a new startup, failed retry, wake, materialize, or reattach action. Restored Mounting sessions therefore come back as non-startup-eligible placeholders so a pre-restart wake/reattach state cannot create a new Ghostty process or claim a parked runtime owner that no longer exists.

        CDXC:Terminal 2026-06-23-18:12:
        Slice 229 keeps restored `presentationState:"mounting"` out of startup eligibility at the restore boundary itself. New Mounting terminal creation and in-process failed-startup retry set eligibility through runtime-only transitions after restore, not through persisted shell state.
        */
        session.set_presentation_state_with_startup_eligibility(presentation_state, false);
    }
    Some(session)
}

pub(crate) fn workspace_node_from_shell_state(
    value: &serde_json::Value,
    session_ids: &[TerminalSessionId],
) -> Option<WorkspaceNode> {
    let object = value.as_object()?;
    match json_string_field(object, "type")? {
        "leaf" => {
            let pane_id = WorkspacePaneId(json_u64_field(object, "paneId")?);
            if pane_id.0 == 0 {
                return None;
            }
            let tabs = json_array_field(object, "tabs")?
                .iter()
                .map(json_u64_value)
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .map(TerminalSessionId)
                .collect::<Vec<_>>();
            if tabs.is_empty() {
                if session_ids.is_empty() {
                    return Some(WorkspaceNode::Leaf(WorkspaceLeaf {
                        pane_id,
                        tab_group: WorkspaceTabGroup {
                            tabs: Vec::new(),
                            active_tab: TerminalSessionId(0),
                        },
                    }));
                }
                return None;
            }
            if has_duplicate_u64(
                &tabs
                    .iter()
                    .map(|session_id| session_id.0)
                    .collect::<Vec<_>>(),
            ) || tabs
                .iter()
                .any(|session_id| !session_ids.contains(session_id))
            {
                return None;
            }
            let active_tab = json_u64_field(object, "activeSessionId")
                .map(TerminalSessionId)
                .filter(|session_id| tabs.contains(session_id))
                .unwrap_or(tabs[0]);
            Some(WorkspaceNode::Leaf(WorkspaceLeaf {
                pane_id,
                tab_group: WorkspaceTabGroup {
                    tabs: tabs
                        .into_iter()
                        .map(|session_id| WorkspaceTab { session_id })
                        .collect(),
                    active_tab,
                },
            }))
        }
        "split" => {
            let split_id = WorkspaceSplitId(json_u64_field(object, "splitId")?);
            if split_id.0 == 0 {
                return None;
            }
            Some(WorkspaceNode::Split(WorkspaceSplit {
                id: split_id,
                axis: json_string_field(object, "axis").and_then(WorkspaceSplitAxis::from_slug)?,
                ratio: json_f32_field(object, "ratio")
                    .map(workspace_split_ratio)
                    .unwrap_or(0.5),
                default_ratio: json_f32_field(object, "defaultRatio")
                    .map(workspace_split_ratio)
                    .unwrap_or(0.5),
                first: Box::new(workspace_node_from_shell_state(
                    object.get("first")?,
                    session_ids,
                )?),
                second: Box::new(workspace_node_from_shell_state(
                    object.get("second")?,
                    session_ids,
                )?),
            }))
        }
        _ => None,
    }
}

pub(crate) fn collect_workspace_node_session_ids(
    node: &WorkspaceNode,
    session_ids: &mut Vec<TerminalSessionId>,
) {
    match node {
        WorkspaceNode::Leaf(leaf) => {
            session_ids.extend(leaf.tab_group.tabs.iter().map(|tab| tab.session_id));
        }
        WorkspaceNode::Split(split) => {
            collect_workspace_node_session_ids(&split.first, session_ids);
            collect_workspace_node_session_ids(&split.second, session_ids);
        }
    }
}

pub(crate) fn collect_workspace_split_ids(
    node: &WorkspaceNode,
    split_ids: &mut Vec<WorkspaceSplitId>,
) {
    match node {
        WorkspaceNode::Leaf(_) => {}
        WorkspaceNode::Split(split) => {
            split_ids.push(split.id);
            collect_workspace_split_ids(&split.first, split_ids);
            collect_workspace_split_ids(&split.second, split_ids);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_view_record_survives_the_restart() {
        use GpuiPreferredAgentInterface::{Chat, Terminal};
        let mut workspace = WorkspaceModel::empty_default();
        for id in [1, 2] {
            workspace
                .terminal_sessions
                .push(TerminalSession::placeholder(
                    TerminalSessionId(id),
                    format!("Session {id}"),
                    TerminalSessionPresentationState::Sleeping,
                ));
        }
        // Session 1 was moved to Terminal under a Chat default; session 9 is gone from the workspace.
        let observations = HashMap::from([
            (TerminalSessionId(1), Chat),
            (TerminalSessionId(2), Terminal),
            (TerminalSessionId(9), Chat),
        ]);
        let saved = agents_chat_view_observations_to_shell_state_json(&observations, &workspace);
        assert_eq!(saved, serde_json::json!({"1": "chat", "2": "terminal"}));
        let restored = agents_chat_view_observations_from_shell_state(Some(&saved), &workspace);
        assert_eq!(
            restored,
            HashMap::from([
                (TerminalSessionId(1), Chat),
                (TerminalSessionId(2), Terminal)
            ])
        );
        // A file written before the record restores with none, and bad entries drop.
        assert!(agents_chat_view_observations_from_shell_state(None, &workspace).is_empty());
        let malformed = serde_json::json!({"1": "web", "x": "chat", "2": 3});
        assert!(
            agents_chat_view_observations_from_shell_state(Some(&malformed), &workspace).is_empty()
        );
    }
}
