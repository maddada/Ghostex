use crate::app::core::*;
use crate::app::helpers::agents_hub::agent_hook_status::*;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::sidebar::env_and_bridge::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::command_pane_geometry::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::terminal_session_state::*;
use crate::app::model::titlebar_mode::*;
use crate::app::model::workspace_tree::*;
use crate::app::native_sidebar::model::NativeSidebarSession;
use crate::shared_settings;
use std::sync::Arc;

/// What a row click did in process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeSidebarClickReaction {
    /// The session's tab has a live terminal and was selected.
    InProcess,
    /// The session got a staged tab; the store's focus (wake and attach, gx_store/focus_perform.rs) fills it.
    Staged,
    /// Not a local session row (a browser or remote row, or one the sidebar snapshot does not hold): the store's focus route owns it.
    NotApplied,
}

impl GhostexGpuiApp {
    /// A row click's whole in-process reaction: the tab switch when the session already has a live tab, otherwise the staged tab the store's wake and attach will fill.
    pub(crate) fn react_to_native_sidebar_session_click(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> NativeSidebarClickReaction {
        // Islands opens the session where the store's focus of this click ends (islands/open.rs).
        #[cfg(not(ghostex_web))]
        if self.islands_on() {
            return NativeSidebarClickReaction::NotApplied;
        }
        let switched_project =
            self.swap_native_sidebar_click_workspace_project(sidebar_session_id, cx);
        let keep_view = switched_project && self.native_sidebar_click_keeps_remembered_view();
        let reaction =
            if !keep_view && self.focus_native_sidebar_session_in_process(sidebar_session_id, cx) {
                NativeSidebarClickReaction::InProcess
            } else if self.stage_native_sidebar_session_tab(sidebar_session_id, keep_view, cx) {
                NativeSidebarClickReaction::Staged
            } else {
                NativeSidebarClickReaction::NotApplied
            };
        // The store's focus of the same click follows at the end of this frame and wakes or attaches a staged tab (gx_store/sidebar_focus_route.rs).
        reaction
    }

    /// CDXC:Sidebar 2026-09-20 WHY:
    /// A row click on another project's session reached the workspace only after the runtime had published the project change, so nothing on the pane moved until then and the previous project's session stayed on screen for the whole wake and attach. Everything the swap needs is already in the model, so the click's own frame runs it and the runtime's later project change lands on the project that is already active; a stale active-project payload produced before this selection is refused by the store's focus stamp (gx_store/local_focus.rs), which the reaction below advances.
    /// Browser rows and remote sessions keep the bridge path, which owns their own activation.
    fn swap_native_sidebar_click_workspace_project(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(key) = gpui_combined_presentation_session_key(sidebar_session_id) else {
            return false;
        };
        if self.agents_workspace_project_id.as_deref() == Some(key.project_id.as_str()) {
            return false;
        }
        let Some(row) = self.native_sidebar_session_row(sidebar_session_id) else {
            return false;
        };
        if row.is_browser() {
            return false;
        }
        self.swap_agents_workspace_to_project_id(Some(key.project_id.clone()), cx);
        self.agents_workspace_project_id.as_deref() == Some(key.project_id.as_str())
    }

    /// CDXC:Navigation 2026-09-20 WHY:
    /// The 2026-09-11 decision in `focus_local_workspace_terminal_from_message` (workspace_events.rs) is that landing on another project keeps that project's remembered view. The swap above restored that view, so a click that changed the project reads it here: when the destination came back to a view rather than to Agents, the click selects its session in the background and leaves the view holding the keyboard.
    fn native_sidebar_click_keeps_remembered_view(&self) -> bool {
        self.active_mode != TitlebarMode::Agents
    }

    /// CDXC:Sidebar 2026-09-19 WHY:
    /// A row click reached the workspace only after the service thread ran the sidebar command, the runtime routed the focus, and the bridge message came back, so the pane switched one service-thread turn after the row highlight even when the session already had a tab; Waku switches in the click's own frame.
    /// A local, awake session of the active project whose tab already has a live terminal is selected here, synchronously, through the same tab selection the bridge path ends in. The store's focus route (gx_store/sidebar_focus_route.rs; the runtime until 2026-09-25) still performs the command so presentation focus, attention acknowledgement and the sidebar snapshot follow. Another project's session reaches this path once `swap_native_sidebar_click_workspace_project` has made it the active one, and only when the destination's remembered view is Agents; remote and browser sessions keep the bridge path, which owns their activation and gxserver attach plans.
    /// The selection is a store intent (gx_store/local_focus.rs). Until the runtime was deleted on 2026-09-25, its focus message for the same click was recognised by the store's stamp order, not by time: it was applied while the click was still the newest selection and dropped once the user had moved on. This supersedes the `sidebar_in_process_focus` marker and its three second echo window of earlier the same day.
    pub(crate) fn focus_native_sidebar_session_in_process(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(key) = gpui_combined_presentation_session_key(sidebar_session_id) else {
            return false;
        };
        if self.agents_workspace_project_id.as_deref() != Some(key.project_id.as_str()) {
            return false;
        }
        let Some(shell_session_id) = self.local_workspace_session_mappings.get(&key).copied()
        else {
            return false;
        };
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_session_id) else {
            return false;
        };
        if !self.local_workspace_terminal_can_focus_existing(pane_id, shell_session_id) {
            return false;
        }
        // The same preamble `focus_local_workspace_terminal_from_message` runs before selecting an existing tab.
        self.begin_sidebar_focus_border_handoff(cx);
        self.local_workspace_latest_focus_key = Some(key.clone());
        self.advance_presentation_focus_to_in_process_click(&key);
        // The bootstrap carries the focused session to the store's transport, the chat endpoints and the app-modal host, one refresh per change. A held previous or next session key must not send one per row; the tell that ends the burst refreshes it (gx_store/burst.rs).
        if !self.gx_store_key_is_held() && !self.gx_store_selection_is_settling() {
            self.refresh_sidebar_gxserver_bootstrap_if_changed(cx);
        }
        if !self.focus_existing_gpui_local_workspace_terminal(&key, cx) {
            return false;
        }
        self.reconcile_preferred_agents_chat_launch_intents(cx);
        true
    }

    /// CDXC:FocusRouting 2026-09-19 WHY:
    /// The click is the new focus: record it here, and the store's published focus state (gx_store/focus_publish.rs) confirms it a moment later.
    fn advance_presentation_focus_to_in_process_click(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
    ) {
        let focus_state = &mut self.sidebar_gxserver_presentation_focus_state;
        if focus_state.active_project_id.as_deref() == Some(key.project_id.as_str()) {
            focus_state.focused_session_id = Some(key.session_id.clone());
        }
    }

    /// CDXC:Sidebar 2026-09-19 DECISION:
    /// User: clicking a sleeping session, or one not opened recently, must react on the pane at once and show that session, with its chat fading in once its transcript is ready (no skeleton since 2026-09-24), instead of waiting for the wake and attach while the current session stays on screen; people flip between sessions quickly.
    /// The session's tab is selected now, or created now as a mounting placeholder mapped to the session, so the pane switches in the click's frame. The store's wake and attach (gx_store/focus_perform.rs) then fill that same tab: the attach completion reuses a mapped tab in place. A session whose agent prefers Chat and that already has a transcript gets its chat surface immediately, so the chat runtime boots while the daemon is still waking the session.
    fn stage_native_sidebar_session_tab(
        &mut self,
        sidebar_session_id: &str,
        keep_view: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(key) = gpui_combined_presentation_session_key(sidebar_session_id) else {
            return false;
        };
        if self.agents_workspace_project_id.as_deref() != Some(key.project_id.as_str()) {
            return false;
        }
        let mapped = self
            .local_workspace_session_mappings
            .get(&key)
            .copied()
            .filter(|shell| self.agents_workspace.pane_id_for_session(*shell).is_some());
        let shell_session_id = match mapped {
            Some(shell) => shell,
            None => {
                let Some(row) = self.native_sidebar_session_row(sidebar_session_id) else {
                    return false;
                };
                if row.is_browser() {
                    return false;
                }
                let (focused_pane, showed) = self.front_pane();
                let session = ghostex_gx_core::SessionKey::local(
                    key.project_id.clone(),
                    key.session_id.clone(),
                );
                let beside = self.take_open_beside(&session) && showed.is_some();
                let workspace = &mut self.agents_workspace;
                let shell = if beside {
                    let split = workspace.split_mounting_session_to_right_of_pane(focused_pane);
                    split.map(|(_, shell)| shell)
                } else {
                    workspace.add_mounting_session_to_pane(focused_pane)
                };
                let Some(shell) = shell else {
                    return false;
                };
                let icon = gpui_sidebar_agent_icon(row.agent_icon.as_deref());
                if let Some(session) = self
                    .agents_workspace
                    .terminal_sessions
                    .iter_mut()
                    .find(|session| session.id == shell)
                {
                    session.title = row.title().to_owned();
                    session.agent_icon = icon;
                    // Not a startup-pipeline candidate: the attach owns this tab. A sleeping
                    // session that selection must not wake starts as its Resume pill instead,
                    // which the store's focus then selects asleep (sleeping_tab_focus.rs).
                    let settings = shared_settings::shared_sidebar_settings_snapshot();
                    let stays_asleep = row.lifecycle_state.as_deref() == Some("sleeping")
                        && !gpui_wake_sleeping_sessions_on_select_from_shared_settings(&settings)
                        && gpui_click_to_wake_sleeping_sessions_from_shared_settings(&settings);
                    session.set_presentation_state_with_startup_eligibility(
                        if stays_asleep {
                            TerminalSessionPresentationState::Sleeping
                        } else {
                            TerminalSessionPresentationState::Mounting
                        },
                        false,
                    );
                }
                self.local_workspace_session_mappings
                    .insert(key.clone(), shell);
                let is_native_chat = self
                    .gx_store
                    .core
                    .presentation()
                    .is_native_chat_local_session(&key.project_id, &key.session_id);
                // A Claude cloud session's chat is its claude.ai page (claude_cloud_chat_page.rs).
                // A Native chat (`non_cli_mode`) always opens in Chat view.
                let has_transcript = row.is_draft
                    || is_native_chat
                    || row
                        .details
                        .get("claudeCloud")
                        .is_some_and(serde_json::Value::is_object)
                    || row
                        .details
                        .get("agentSessionId")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|id| !id.trim().is_empty());
                let settings = shared_settings::shared_sidebar_settings_snapshot();
                if (is_native_chat
                    || (has_transcript
                        && gpui_effective_preferred_agent_interface_for_agent_icon(
                            settings.object(),
                            icon,
                        ) == GpuiPreferredAgentInterface::Chat))
                    && self.agents_session_chat_transcript_agent(shell).is_some()
                {
                    self.agents_chat_mode_sessions.insert(shell);
                }
                shell
            }
        };
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_session_id) else {
            return false;
        };
        self.stage_mapped_local_session_tab(&key, pane_id, shell_session_id, keep_view, cx);
        true
    }

    pub(crate) fn stage_mapped_local_session_tab(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
        pane_id: WorkspacePaneId,
        shell_session_id: TerminalSessionId,
        keep_view: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // An already mapped tab (a sleeping one) opens in Chat the same way.
        self.adopt_preferred_chat_view_on_selection(shell_session_id, cx);
        // A kept view selects in the background; otherwise the session comes to the focused pane
        // like any other selection (session_pane_placement.rs).
        let pane_id = if keep_view {
            pane_id
        } else {
            self.pull_workspace_session_into_focused_pane(pane_id, shell_session_id)
        };
        self.agents_workspace.select_tab(pane_id, shell_session_id);
        // The sidebar highlight reads the store, so the staged tab is a selection like any other.
        self.gx_store_select_local_session(key, false, false, cx);
        // CDXC:Workarea 2026-09-20 WHY:
        // Staging a tab in the Agents column is enough now: the column is on screen whatever the
        // view panel shows, so there is no companion to retarget and no view to leave. What a
        // kept view still owns is the keyboard: a click that landed on another project leaves
        // focus where it is, the way `select_local_workspace_terminal_keeping_view` does.
        if !keep_view {
            self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
        }
        self.scroll_workspace_pane_active_tab(pane_id);
        self.reconcile_agents_pane_surfaces(cx);
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }

    pub(crate) fn native_sidebar_session_row(
        &self,
        sidebar_session_id: &str,
    ) -> Option<Arc<NativeSidebarSession>> {
        self.native_sidebar
            .snapshot
            .as_ref()?
            .groups
            .iter()
            .flat_map(|group| group.sessions.iter())
            .find(|session| session.session_id == sidebar_session_id)
            .cloned()
    }
}
