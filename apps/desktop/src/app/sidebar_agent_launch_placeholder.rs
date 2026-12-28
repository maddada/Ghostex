use crate::GpuiWorkspaceTerminalSessionKey;
use crate::app::core::*;
use crate::app::helpers::agents_hub::agent_hook_status::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::sidebar::env_and_bridge::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::terminal_mount_slots::*;
use crate::app::model::terminal_session_state::*;
use crate::shared_settings;
use ghostex_gx_core::SessionKey;
use serde_json::Value;
use std::time::{Duration, Instant};

/// How long a terminal-only placeholder waits before it is taken down.
const AGENT_LAUNCH_PLACEHOLDER_TIMEOUT: Duration = Duration::from_secs(20);

/// A tab opened by an agent launcher before gxserver has created the session.
pub(crate) struct AgentLaunchPlaceholder {
    project_id: String,
    shell_session_id: TerminalSessionId,
    staged_at: Instant,
    closed_by_user: bool,
    /// The row that stands for its chat in the sidebar until the chat is made. Two chats can be on
    /// their way in one project, and each has its own text in its own tab.
    row: Option<SessionKey>,
    /// Its row comes in the same click (`tie_agent_launch_placeholder`). Ghostex AI's has none.
    gets_row: bool,
    /// The session it is for, made while another project was on screen. The tab becomes that
    /// session's once its own project is back (`map_made_agent_launch_placeholders`).
    made: Option<SessionKey>,
}

impl GhostexGpuiApp {
    /// The placeholder's project is the one on screen, so its tab number names its own tab: every
    /// project numbers its tabs from 1, and a placeholder outlives a project switch.
    fn agent_launch_placeholder_shown(&self, placeholder: &AgentLaunchPlaceholder) -> bool {
        self.agents_workspace_project_id.as_deref() == Some(placeholder.project_id.as_str())
    }

    /// The tab in front is the one that waits for `created`, or its own already.
    pub(crate) fn agent_launch_placeholder_in_front(&self, created: &SessionKey) -> bool {
        let workspace = &self.agents_workspace;
        let Some(front) = workspace.active_session_in_pane(workspace.focused_pane) else {
            return false;
        };
        let project = created.project_key().to_workspace_project_id();
        let mut launches = self.agent_launch_placeholders.iter();
        let waiting = launches
            .position(|launch| launch.row.as_ref() == Some(created) && launch.made.is_none())
            .or_else(|| self.agent_launch_placeholder_for(None, &project));
        waiting.is_some_and(|index| {
            let placeholder = &self.agent_launch_placeholders[index];
            placeholder.shell_session_id == front
                && self.agent_launch_placeholder_shown(placeholder)
        }) || self.workspace_terminal_key_for_shell_session(front)
            == Some(crate::app::islands::workspace_key(created))
    }

    /// CDXC:AgentLauncher 2026-09-22 WHY:
    /// The sidebar publishes its session list before the create operation's focus message. Reconciling that list first deleted the unmapped composer and allocated a different tab for the new server ID, losing text typed during launch. Keep the local tab until the focus message binds its identity.
    pub(crate) fn has_unbound_agent_chat_launch(&self) -> bool {
        self.agent_launch_placeholders.iter().any(|placeholder| {
            !placeholder.closed_by_user
                && self.agents_workspace_project_id.as_deref()
                    == Some(placeholder.project_id.as_str())
                && self
                    .native_chat_views
                    .contains_key(&placeholder.shell_session_id)
                && self
                    .agents_workspace
                    .pane_id_for_session(placeholder.shell_session_id)
                    .is_some()
        })
    }

    /// CDXC:AgentLauncher 2026-09-19 DECISION:
    /// User: creating an agent session from the sidebar must show it instantly; all the processing runs in the background, and a send that comes too early already waits for the agent's input box.
    /// The click used to reach the pane only after the hook status check, the create call, the focus bridge and the attach metadata read. Now the header click itself opens a mounting tab carrying the agent's name and mark, in Chat when that agent prefers it, and the created session adopts that tab when its focus message arrives (`adopt_agent_launch_placeholder`), so the ordinary attach completion fills it in place. Terminal-only placeholders expire; an editable chat stays available through slow creation. Remote projects and Windows keep their own launch paths.
    pub(crate) fn stage_agent_launch_placeholder(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let picker_launch = command["type"] == "runSidebarAgent";
        let launch = picker_launch
            || matches!(
                (command["type"].as_str(), command["action"].as_str()),
                (Some("projectAction"), Some("agent")) | (Some("agentAccounts"), Some("launch"))
            );
        let Some(agent_id) = command["agentId"].as_str() else {
            return;
        };
        if !launch || cfg!(target_os = "windows") {
            return;
        }
        let target_project = self.resolve_agent_launch_placeholder_project(command, picker_launch);
        let Some(project_key) = target_project else {
            return;
        };
        self.stage_agent_launch_placeholder_for_project(
            project_key,
            agent_id,
            command["runLocation"].as_str(),
            false,
            cx,
        );
    }

    fn resolve_agent_launch_placeholder_project(
        &self,
        command: &Value,
        picker_launch: bool,
    ) -> Option<ghostex_gx_core::ProjectKey> {
        if let Some(group_id) = command["groupId"].as_str() {
            if let Some(project) = ghostex_gx_core::ProjectKey::parse_sidebar_group_id(group_id) {
                return Some(project);
            }
        }
        if let Some(snapshot) = self.native_sidebar.snapshot.as_ref() {
            if let Some(group) =
                snapshot
                    .groups
                    .iter()
                    .find(|group| match command["groupId"].as_str() {
                        Some(group_id) => group.group_id == group_id,
                        None => picker_launch && group.is_active,
                    })
            {
                if let Some(project) =
                    ghostex_gx_core::ProjectKey::parse_sidebar_group_id(&group.group_id)
                {
                    return Some(project);
                }
                if let Some(remote) = group.remote_machine_context.as_ref() {
                    if let (Some(machine_id), Some(project_id)) =
                        (remote["machineId"].as_str(), remote["projectId"].as_str())
                    {
                        return Some(ghostex_gx_core::ProjectKey::remote(
                            machine_id.to_string(),
                            project_id.to_string(),
                        ));
                    }
                }
                if let Some(project_id) = group
                    .project_context
                    .as_ref()
                    .and_then(|project| project["editor"]["projectId"].as_str())
                {
                    return Some(ghostex_gx_core::ProjectKey::local(project_id.to_string()));
                }
            }
        }
        if picker_launch {
            return self
                .gx_store_new_session_default_group_id()
                .and_then(|id| ghostex_gx_core::ProjectKey::parse_sidebar_group_id(&id));
        }
        None
    }

    /// Stages an instant mounting chat (or local terminal) tab for `project_key` and `agent_id`,
    /// switching the workspace to that project immediately if needed. Works for local projects
    /// (including merged repo copies, home/No-project headers and cross-project launches), connected
    /// remote projects, and Ghostex AI New Chat (`force_chat = true`).
    pub(crate) fn stage_agent_launch_placeholder_for_project(
        &mut self,
        project_key: ghostex_gx_core::ProjectKey,
        agent_id: &str,
        run_location: Option<&str>,
        force_chat: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // In Islands the chat opens in the strip once it is made; a staged tab would wait unseen.
        if cfg!(target_os = "windows") || agent_id.trim().is_empty() || self.islands_on() {
            return;
        }
        // Only the shown project's tabs can be looked up by number; another project's placeholder
        // is judged once its project is shown again.
        let shown_project = self.agents_workspace_project_id.as_deref();
        let workspace = &self.agents_workspace;
        self.agent_launch_placeholders.retain(|placeholder| {
            if placeholder.closed_by_user {
                return placeholder.staged_at.elapsed() < AGENT_LAUNCH_PLACEHOLDER_TIMEOUT;
            }
            shown_project != Some(placeholder.project_id.as_str())
                || workspace
                    .pane_id_for_session(placeholder.shell_session_id)
                    .is_some()
        });
        let (machine_id, raw_project_id, workspace_project_id, is_remote) =
            match project_key.machine {
                ghostex_gx_core::MachineId::Local => (
                    crate::app::gx_chat::LOCAL_MACHINE_ID.to_string(),
                    project_key.project_id.clone(),
                    project_key.project_id,
                    false,
                ),
                ghostex_gx_core::MachineId::Remote(machine_id) => {
                    // Only stage a remote placeholder when the tunnel is connected; otherwise the
                    // launch will toast "not connected" right away.
                    if self
                        .gpui_remote_gxserver_request_target(&machine_id)
                        .is_none()
                    {
                        return;
                    }
                    let workspace_id =
                        gpui_remote_scoped_project_id(&machine_id, &project_key.project_id);
                    (machine_id, project_key.project_id, workspace_id, true)
                }
            };
        let hud_agent = self
            .native_sidebar
            .snapshot
            .as_ref()
            .and_then(|snapshot| {
                snapshot.hud["agents"]
                    .as_array()
                    .and_then(|agents| agents.iter().find(|agent| agent["agentId"] == agent_id))
                    .cloned()
            })
            .or_else(|| {
                self.gx_store_launch_hud().and_then(|hud| {
                    hud["agents"]
                        .as_array()
                        .and_then(|agents| agents.iter().find(|agent| agent["agentId"] == agent_id))
                        .cloned()
                })
            })
            .or_else(|| {
                self.new_thread_picker_agents.as_ref().and_then(|agents| {
                    agents
                        .iter()
                        .find(|agent| agent["agentId"] == agent_id)
                        .cloned()
                })
            });
        let name = hud_agent
            .as_ref()
            .and_then(|agent| agent["name"].as_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Agent")
            .to_string();
        let icon = gpui_sidebar_agent_icon(
            hud_agent
                .as_ref()
                .and_then(|agent| agent["icon"].as_str())
                .or(Some(agent_id)),
        );
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let interface = if force_chat {
            GpuiPreferredAgentInterface::Chat
        } else {
            gpui_preferred_agent_interface_override_from_settings(settings.object(), agent_id)
                .unwrap_or_else(|| {
                    gpui_effective_preferred_agent_interface_for_agent_icon(settings.object(), icon)
                })
        };
        // A box session has no transcript on this computer for Chat View to read; it opens in the
        // terminal (CDXC:AgentBox in gx-core agentbox.rs).
        let box_launch = ghostex_gx_core::is_agentbox_run_location(run_location);
        let open_in_chat = (force_chat
            || (interface == GpuiPreferredAgentInterface::Chat && !box_launch))
            && icon
                .and_then(crate::app::session_chat_surfaces::session_chat_agent_for_icon)
                .is_some();
        // Remote terminal-only launches keep their own SSH attach path.
        if is_remote && !open_in_chat {
            return;
        }
        self.note_opened_session(crate::app::claude_web::OpenedSession::Created, cx);
        if self.agents_workspace_project_id.as_deref() != Some(workspace_project_id.as_str()) {
            self.swap_agents_workspace_to_project_id(Some(workspace_project_id.clone()), cx);
        }
        let focused_pane = self.agents_workspace.focused_pane;
        let Some(shell_session_id) = self
            .agents_workspace
            .add_mounting_session_to_pane(focused_pane)
        else {
            return;
        };
        if let Some(session) = self
            .agents_workspace
            .terminal_sessions
            .iter_mut()
            .find(|session| session.id == shell_session_id)
        {
            session.title = format!("{name} Session");
            session.agent_icon = icon;
            // Not a startup-pipeline candidate: the created session's attach owns this tab.
            session.set_presentation_state_with_startup_eligibility(
                TerminalSessionPresentationState::Mounting,
                false,
            );
        }
        if open_in_chat
            && self
                .agents_session_chat_transcript_agent(shell_session_id)
                .is_some()
        {
            self.agents_chat_mode_sessions.insert(shell_session_id);
            self.stage_native_chat_launch(
                shell_session_id,
                &machine_id,
                &raw_project_id,
                agent_id,
                &name,
                icon,
                cx,
            );
            if !is_remote {
                self.track_untouched_agent_chat(
                    shell_session_id,
                    raw_project_id,
                    agent_id.to_string(),
                    cx,
                );
            }
        }
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_session_id) else {
            return;
        };
        // CDXC:Workarea 2026-09-20 WHY:
        // The launch keeps the view panel open (CDXC:AgentLauncher 2026-09-14) and the new session's
        // pane is on screen beside it either way, so the pane takes focus without a view switch.
        self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
        self.scroll_workspace_pane_active_tab(pane_id);
        self.reconcile_agents_pane_surfaces(cx);
        self.update_active_mode_cef_child_visibility(cx);
        self.agent_launch_placeholders
            .push_back(AgentLaunchPlaceholder {
                project_id: workspace_project_id,
                shell_session_id,
                staged_at: Instant::now(),
                closed_by_user: false,
                row: None,
                gets_row: !force_chat,
                made: None,
            });
        self.focus_staged_chat_after_picker(cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(AGENT_LAUNCH_PLACEHOLDER_TIMEOUT)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.expire_agent_launch_placeholder(shell_session_id, cx)
            });
        })
        .detach();
    }

    /// The row of the agent that was just clicked is there: the tab of that click is its tab.
    pub(crate) fn tie_agent_launch_placeholder(&mut self, row: &SessionKey) {
        let project = row.project_key().to_workspace_project_id();
        let mut launches = self.agent_launch_placeholders.iter_mut().rev();
        if let Some(launch) =
            launches.find(|launch| launch.gets_row && launch.project_id == project)
        {
            launch.gets_row = false;
            launch.row = Some(row.clone());
        }
    }

    /// The tab of the chat whose row is `row`. One without a row has the tab without one that waits
    /// longest in its project.
    fn agent_launch_placeholder_for(
        &self,
        row: Option<&SessionKey>,
        workspace_project_id: &str,
    ) -> Option<usize> {
        self.agent_launch_placeholders
            .iter()
            .position(|placeholder| {
                let shell = placeholder.shell_session_id;
                let shown = self.agent_launch_placeholder_shown(placeholder);
                let is_chat = match shown {
                    true => self.native_chat_views.contains_key(&shell),
                    false => self
                        .parked_agents_chat_runtimes_by_project
                        .get(&placeholder.project_id)
                        .is_some_and(|parked| parked.native_views.contains_key(&shell)),
                };
                !placeholder.closed_by_user
                    && placeholder.made.is_none()
                    && placeholder.row.as_ref() == row
                    && placeholder.project_id == workspace_project_id
                    && (is_chat
                        || placeholder.staged_at.elapsed() < AGENT_LAUNCH_PLACEHOLDER_TIMEOUT)
                    && (!shown || self.agents_workspace.pane_id_for_session(shell).is_some())
            })
    }

    /// An agent's session was made: the tab staged for it is that session's from now on, whether its
    /// project is on screen or not, so a message that waits in it goes out at once.
    ///
    /// CDXC:AgentLauncher 2026-12-28 WHY:
    /// The first session focused in the project used to take the tab over. That was the new one while a new chat always opened. Now it can stay unseen (CDXC:FocusRouting 2026-12-28 in gx_store/create/asked_from.rs), and the next chat the user clicked there got its tab and the message in it.
    pub(crate) fn claim_agent_launch_placeholder(
        &mut self,
        created: &SessionKey,
        row: Option<&SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = crate::app::islands::workspace_key(created);
        if self.workspace_session_has_a_tab(&key) {
            return;
        }
        let project = created.project_key().to_workspace_project_id();
        let Some(index) = self.agent_launch_placeholder_for(row, &project) else {
            return;
        };
        if self.agent_launch_placeholder_shown(&self.agent_launch_placeholders[index]) {
            if let Some(placeholder) = self.agent_launch_placeholders.remove(index) {
                self.give_agent_launch_tab(placeholder.shell_session_id, key, cx);
            }
            return;
        }
        let placeholder = &mut self.agent_launch_placeholders[index];
        placeholder.made = Some(created.clone());
        let shell = placeholder.shell_session_id;
        self.bind_parked_native_chat(&project, shell, key, cx);
    }

    fn workspace_session_has_a_tab(&self, key: &GpuiWorkspaceTerminalSessionKey) -> bool {
        match key {
            GpuiWorkspaceTerminalSessionKey::Local(key) => {
                self.local_workspace_session_mappings.contains_key(key)
            }
            GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                self.remote_attach_sessions.contains_key(key)
            }
        }
    }

    fn give_agent_launch_tab(
        &mut self,
        shell: TerminalSessionId,
        key: GpuiWorkspaceTerminalSessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.map_workspace_session(key, shell);
        // Bind the composer created by the click as soon as the server identity arrives.
        if self.agents_chat_mode_sessions.contains(&shell) {
            self.reconcile_agents_pane_surfaces(cx);
            self.bind_native_chat_behind(shell, cx);
            cx.notify();
        }
    }

    /// The project on screen is back: the tabs whose sessions were made meanwhile are theirs.
    pub(crate) fn map_made_agent_launch_placeholders(&mut self, cx: &gpui::App) {
        let placeholders = std::mem::take(&mut self.agent_launch_placeholders);
        for placeholder in placeholders {
            let Some(made) = placeholder
                .made
                .as_ref()
                .filter(|_| self.agent_launch_placeholder_shown(&placeholder))
            else {
                self.agent_launch_placeholders.push_back(placeholder);
                continue;
            };
            let shell = placeholder.shell_session_id;
            let key = crate::app::islands::workspace_key(made);
            // The tab of a card has its row's key until then.
            if let Some(row) = &placeholder.row {
                self.unmap_tab_of_start(row);
            }
            if self.agents_workspace.pane_id_for_session(shell).is_none()
                || self.workspace_session_has_a_tab(&key)
            {
                continue;
            }
            // Its box said so while nobody listened.
            let view = self.native_chat_views.get(&shell);
            if view.is_some_and(|view| view.read(cx).composer_ready) {
                self.session_chat_composer_ready_sessions.insert(shell);
            }
            self.map_workspace_session(key, shell);
        }
    }

    /// A chat or terminal that did not start has started now, while another project is on screen: its
    /// tab there is `made`'s, and a message that waits in it goes out.
    pub(crate) fn give_parked_tab(
        &mut self,
        row: &SessionKey,
        shell: TerminalSessionId,
        made: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let project_id = made.project_key().to_workspace_project_id();
        let key = crate::app::islands::workspace_key(made);
        self.agent_launch_placeholders
            .push_back(AgentLaunchPlaceholder {
                project_id: project_id.clone(),
                shell_session_id: shell,
                staged_at: Instant::now(),
                closed_by_user: false,
                row: Some(row.clone()),
                gets_row: false,
                made: Some(made.clone()),
            });
        self.bind_parked_native_chat(&project_id, shell, key, cx);
    }

    fn map_workspace_session(
        &mut self,
        key: GpuiWorkspaceTerminalSessionKey,
        shell: TerminalSessionId,
    ) {
        match key {
            GpuiWorkspaceTerminalSessionKey::Local(key) => {
                self.local_workspace_session_mappings.insert(key, shell);
            }
            GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                self.remote_attach_sessions.insert(key, shell);
            }
        }
    }

    /// Records that the user closed an unbound launch placeholder tab before its create RPC
    /// returned, so the created draft will be closed in the background instead of reopening.
    pub(crate) fn mark_agent_launch_placeholder_closed_by_user(
        &mut self,
        shell_session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let shown = self.agents_workspace_project_id.as_deref();
        let mut launches = self.agent_launch_placeholders.iter_mut();
        let Some(launch) = launches.find(|launch| {
            !launch.closed_by_user
                && launch.shell_session_id == shell_session_id
                && shown == Some(launch.project_id.as_str())
        }) else {
            return;
        };
        launch.closed_by_user = true;
        if let Some(row) = launch.row.clone() {
            self.gx_store_mark_pending_closed(&row, cx);
        }
    }

    /// If the user already closed this launch's unbound placeholder tab before create returned,
    /// consume that cancellation, hide the newly created row immediately, and close it in the
    /// background so it never pops back onto screen.
    pub(crate) fn discard_created_session_if_placeholder_closed_by_user(
        &mut self,
        remote_machine_id: Option<&str>,
        project_id: &str,
        session_id: &str,
        row: Option<&SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let workspace_project_id = match remote_machine_id {
            Some(machine_id) => gpui_remote_scoped_project_id(machine_id, project_id),
            None => project_id.to_string(),
        };
        let Some(index) = self
            .agent_launch_placeholders
            .iter()
            .position(|placeholder| {
                placeholder.closed_by_user
                    && placeholder.row.as_ref() == row
                    && placeholder.project_id == workspace_project_id
                    && placeholder.staged_at.elapsed() < AGENT_LAUNCH_PLACEHOLDER_TIMEOUT
            })
        else {
            return false;
        };
        self.agent_launch_placeholders.remove(index);
        let session = match remote_machine_id {
            Some(machine_id) => ghostex_gx_core::SessionKey::remote(
                machine_id.to_string(),
                project_id.to_string(),
                session_id.to_string(),
            ),
            None => ghostex_gx_core::SessionKey::local(project_id, session_id),
        };
        self.gx_store_tab_lifecycle_intent(ghostex_gx_core::Intent::HideSession { session }, cx);
        match remote_machine_id {
            Some(machine_id) => {
                let params = serde_json::json!({
                    "closeSource": "desktop.tabCloseBeforeCreate",
                    "projectId": project_id,
                    "reason": "closeTerminal",
                    "sessionId": session_id,
                });
                let task = self.start_gpui_remote_sidebar_rpc(
                    machine_id,
                    "/api/killSession",
                    Some(params),
                    Duration::from_secs(15),
                    crate::app::remote_conn::sidebar_rpc::GpuiRemoteSidebarRpcMode::FireAndForget,
                    cx,
                );
                task.detach();
            }
            None => {
                let params = serde_json::json!({
                    "action": "close",
                    "closeSource": "desktop.tabCloseBeforeCreate",
                    "projectId": project_id,
                    "reason": "closeTerminal",
                    "sessionId": session_id,
                });
                cx.spawn(async move |_, _| {
                    let _ =
                        crate::app::gx_store::gx_rpc(None, "/api/transitionSession", params).await;
                })
                .detach();
            }
        }
        true
    }

    /// Tears down an unbound placeholder tab when its background launch failed, was refused, or
    /// stopped on the Hooks Required modal before creating a session. Without a row it is the newest
    /// one that has none.
    pub(crate) fn cancel_agent_launch_placeholder_for_workspace_project(
        &mut self,
        row: Option<&SessionKey>,
        workspace_project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(index) = self.open_agent_launch(row, workspace_project_id) else {
            return;
        };
        let Some(placeholder) = self.agent_launch_placeholders.remove(index) else {
            return;
        };
        if !self.agent_launch_placeholder_shown(&placeholder) {
            return;
        }
        let shell_session_id = placeholder.shell_session_id;
        if self
            .local_workspace_session_mappings
            .values()
            .any(|mapped| *mapped == shell_session_id)
            || self
                .remote_attach_sessions
                .values()
                .any(|mapped| *mapped == shell_session_id)
        {
            return;
        }
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_session_id) else {
            return;
        };
        self.agents_chat_mode_sessions.remove(&shell_session_id);
        self.remove_agents_chat_surface_for_session(shell_session_id, cx);
        self.agents_workspace.close_tab(pane_id, shell_session_id);
        self.persist_shell_layout_state();
        cx.notify();
    }

    fn open_agent_launch(&self, row: Option<&SessionKey>, project: &str) -> Option<usize> {
        self.agent_launch_placeholders.iter().rposition(|launch| {
            !launch.closed_by_user
                && launch.made.is_none()
                && launch.row.as_ref() == row
                && launch.project_id == project
        })
    }

    /// The tab that was put up for the agent of `row`, which did not start, becomes that of its card
    /// (start_failure_panes.rs). In Flow there is one when the window went over meanwhile.
    pub(crate) fn take_agent_launch_placeholder(
        &mut self,
        row: &SessionKey,
    ) -> Option<TerminalSessionId> {
        let project = row.project_key().to_workspace_project_id();
        let at = self.open_agent_launch(Some(row), &project)?;
        let launch = self.agent_launch_placeholders.remove(at)?;
        Some(launch.shell_session_id)
    }

    /// The message box that was put up for the agent of `row` on its way in `project`.
    pub(crate) fn box_of_launch(
        &self,
        row: Option<&SessionKey>,
        project: &ghostex_gx_core::ProjectKey,
    ) -> Option<gpui::Entity<crate::app::native_chat::state::NativeChatView>> {
        let at = self.open_agent_launch(row, &project.to_workspace_project_id())?;
        let launch = &self.agent_launch_placeholders[at];
        let views = if self.agent_launch_placeholder_shown(launch) {
            &self.native_chat_views
        } else {
            let parked = &self.parked_agents_chat_runtimes_by_project;
            &parked.get(&launch.project_id)?.native_views
        };
        views.get(&launch.shell_session_id).cloned()
    }

    /// Cancels an unbound placeholder staged for a sidebar `group_id`.
    pub(crate) fn cancel_agent_launch_placeholder_for_group(
        &mut self,
        row: Option<&SessionKey>,
        group_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let project = group_id
            .and_then(ghostex_gx_core::ProjectKey::parse_sidebar_group_id)
            .or_else(|| {
                self.gx_store_new_session_default_group_id()
                    .and_then(|id| ghostex_gx_core::ProjectKey::parse_sidebar_group_id(&id))
            });
        let Some(project) = project else {
            return;
        };
        let workspace_project_id = match project.machine {
            ghostex_gx_core::MachineId::Local => project.project_id,
            ghostex_gx_core::MachineId::Remote(machine_id) => {
                gpui_remote_scoped_project_id(&machine_id, &project.project_id)
            }
        };
        self.cancel_agent_launch_placeholder_for_workspace_project(row, &workspace_project_id, cx);
    }

    fn expire_agent_launch_placeholder(
        &mut self,
        shell_session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(index) = self
            .agent_launch_placeholders
            .iter()
            .position(|placeholder| {
                placeholder.shell_session_id == shell_session_id
                    && self.agent_launch_placeholder_shown(placeholder)
            })
        else {
            return;
        };
        if self.native_chat_views.contains_key(&shell_session_id) {
            return;
        }
        self.agent_launch_placeholders.remove(index);
        if self
            .local_workspace_session_mappings
            .values()
            .any(|mapped| *mapped == shell_session_id)
        {
            return;
        }
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_session_id) else {
            return;
        };
        self.agents_chat_mode_sessions.remove(&shell_session_id);
        self.remove_agents_chat_surface_for_session(shell_session_id, cx);
        self.agents_workspace.close_tab(pane_id, shell_session_id);
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// A new plain terminal's tab is selected in the focused pane as soon as the create returns,
    /// showing the terminal skeleton, and its attach fills that same tab in place.
    ///
    /// CDXC:FocusRouting 2026-10-10 WHY:
    /// The tab used to be selected only when the attach plan came back, and on Windows that plan
    /// starts the shell and its wmx daemon (about 0.8s measured, longer on a busy machine), so the
    /// new row was in the sidebar while the work area stayed on the previous session. A tab with
    /// nothing attached yet is Mounting and never a startup candidate, so it cannot launch a shell
    /// of its own; the attach completion reuses the mapped tab (`insert_gpui_local_workspace_attach_terminal`).
    pub(crate) fn show_created_terminal_tab_while_attaching(
        &mut self,
        project_id: &str,
        session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = GpuiLocalWorkspaceSessionKey {
            project_id: project_id.trim().to_string(),
            session_id: session_id.trim().to_string(),
        };
        // Only while this create's attach is still in flight and nothing newer took the focus.
        if self.agents_workspace_project_id.as_deref() != Some(key.project_id.as_str())
            || self.local_workspace_latest_focus_key.as_ref() != Some(&key)
            || !self.local_workspace_attach_pending.contains(&key)
        {
            return;
        }
        let mapped = self
            .local_workspace_session_mappings
            .get(&key)
            .copied()
            .filter(|shell_session_id| {
                self.agents_workspace
                    .pane_id_for_session(*shell_session_id)
                    .is_some()
            });
        let shell_session_id = match mapped {
            Some(shell_session_id) => shell_session_id,
            None => {
                let focused_pane = self.agents_workspace.focused_pane;
                let Some(shell_session_id) = self
                    .agents_workspace
                    .add_mounting_session_to_pane(focused_pane)
                else {
                    return;
                };
                self.local_workspace_session_mappings
                    .insert(key.clone(), shell_session_id);
                shell_session_id
            }
        };
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_session_id) else {
            return;
        };
        let pane_id = self.pull_workspace_session_into_focused_pane(pane_id, shell_session_id);
        let slot_id = AgentsTerminalBodyMountSlotId {
            pane_id,
            session_id: shell_session_id,
        };
        let has_attach_state = self.local_workspace_terminal_has_attach_state(slot_id);
        if let Some(session) = self
            .agents_workspace
            .terminal_sessions
            .iter_mut()
            .find(|session| session.id == shell_session_id)
        {
            if session.title.trim().is_empty() {
                session.title = "Terminal".to_string();
            }
            if !has_attach_state {
                session.set_presentation_state_with_startup_eligibility(
                    TerminalSessionPresentationState::Mounting,
                    false,
                );
            }
        }
        self.agents_workspace.select_tab(pane_id, shell_session_id);
        self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
        self.scroll_workspace_pane_active_tab(pane_id);
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }
}
