use crate::app::terminal_sync::GpuiTerminalViewerRecipe;
// C1 wave-4 re-cluster: further split out of app/terminal_sync.rs (~5,603
// lines, itself moved verbatim out of main.rs) into descriptively named
// modules; pure move, no logic changes. Cluster: GPUI-engine terminal reconciliation (agents + command), startup spawn, and engine terminal view/agent action event handling.

use std::sync::atomic::Ordering;

use gpui::AppContext as _;

use crate::app::actions::*;
use crate::app::consts::*;
use crate::app::core::*;
#[cfg(target_os = "macos")]
use crate::app::helpers::os_cli::keyboard_router::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::window_glass::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::agents_terminal_startup::startup_types::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::model::runtime_state::*;
use crate::app::model::terminal_session_state::*;
use crate::app::model::terminal_surface_lifecycle::*;
use crate::prelude::*;
use crate::shared_settings;
use crate::support_logs;
use crate::terminal_element;
#[cfg(target_os = "macos")]
use crate::terminal_ghostty_surface;
use crate::terminal_gpui_engine;
use crate::terminal_model;
#[cfg(target_os = "windows")]
use crate::windows_terminal_backend;

/// The terminal engine's config file and the settings that shape every terminal: colours, font, scrollback. `None` when the file can't be read.
pub(crate) fn gpui_terminal_engine_config(
    settings: &shared_settings::SharedGpuiTerminalEngineSettings,
) -> Option<terminal_gpui_engine::GpuiTerminalEngineConfig> {
    #[cfg(target_os = "macos")]
    let mut engine_config = {
        let config_path = shared_settings::ghostex_terminal_config_path();
        match terminal_ghostty_surface::load_ghostty_terminal_engine_config_from_path(
            &config_path,
            terminal_gpui_engine::ghostty_theme_source(&settings.ghostty_theme),
        ) {
            Ok(config) => {
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.terminalEngine.configLoaded",
                    serde_json::json!({
                        "hasColors": config.colors.is_some(),
                        "scrollbackLimit": config.scrollback_limit_bytes,
                        "optionAsAlt": format!("{:?}", config.option_as_alt),
                    }),
                );
                config
            }
            Err(error) => {
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.terminalEngine.configLoadFailed",
                    serde_json::json!({ "error": format!("{error:?}") }),
                );
                return None;
            }
        }
    };
    #[cfg(not(target_os = "macos"))]
    let mut engine_config = terminal_gpui_engine::GpuiTerminalEngineConfig::from_shared(settings);
    engine_config.apply_color_scheme(
        settings,
        gpui_system_uses_light_appearance(),
        gpui_terminal_theme_background(settings),
    );
    engine_config.view.scroll_to_bottom_when_typing = settings.scroll_to_bottom_when_typing;
    engine_config.apply_bold_text_setting(settings);
    engine_config.view.background_image =
        terminal_gpui_engine::terminal_background_image_from_settings(settings);
    Some(engine_config)
}

impl GhostexGpuiApp {
    /*
    CDXC:Terminal 2026-07-04:
    GPUI-engine terminal reconciliation runs before native host sync so
    engine-claimed sessions exclude the retained native pipeline in the same
    frame on every OS. Exit consumption mirrors the native process-exit path
    (close the exact tab, then reconcile/persist), and Mounting sessions that
    still own a live engine view (sleep→wake placeholders) promote straight
    back to Running because the composited element needs no native remount.
    */
    pub(crate) fn sync_agents_gpui_engine_terminals(&mut self, cx: &mut gpui::Context<Self>) {
        // A window closing beside another one detaches its terminals; that is not their sessions
        // exiting (app/workspace_windows/).
        if self.workspace_window_closing {
            return;
        }
        // CDXC:Terminal 2026-09-19 WHY: every tab step used to retire the viewer of the tab it left and spawn an attach client for the tab it entered, so a held "next tab" key started and killed one process per repeat. While the selection is still moving both wait (gx_store/burst.rs); a tab whose viewer is already mounted is drawn regardless, and the settle repaints so this pass runs for the tab the user landed on.
        let selection_settling = self.gx_store_selection_is_settling();
        if !selection_settling {
            self.release_unused_agents_gpui_terminal_viewers(false, &HashSet::new(), cx);
        }
        // Prune records whose shell session or runtime identity is gone;
        // dropping a record kills the child through the model. Sleeping
        // sessions drop their record too (mirroring the command pane): a
        // gxserver sleep zmx-kills the daemon, so the local attach client is
        // dead or dying, and keeping it would let the exit poll close the
        // whole tab instead of leaving the sleeping placeholder in place.
        {
            let workspace = &self.agents_workspace;
            let runtime_sessions = &self.agents_terminal_runtime_sessions;
            self.agents_gpui_engine_terminals
                .retain(|session_id, record| {
                    workspace.has_session(*session_id)
                        && runtime_sessions.runtime_session_id_for_shell_session(*session_id)
                            == Some(record.runtime_session_id)
                        && !workspace.session(*session_id).is_some_and(|session| {
                            session.presentation_state == TerminalSessionPresentationState::Sleeping
                        })
                });
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        {
            let retained_askpass = self
                .agents_gpui_terminal_viewer_recipes
                .values()
                .chain(
                    self.parked_agents_terminal_runtimes_by_project
                        .values()
                        .flat_map(|runtime| runtime.viewer_recipes.values()),
                )
                .flat_map(|recipe| recipe.env_vars.iter())
                .filter(|(key, _)| key == "SSH_ASKPASS")
                .map(|(_, value)| value.clone())
                .collect::<HashSet<_>>();
            self.remote_attach_askpass_scripts.retain(|key, script| {
                retained_askpass.contains(&script.script.to_string_lossy().to_string())
                    || self
                        .remote_attach_sessions
                        .get(key)
                        .is_some_and(|session_id| self.agents_workspace.has_session(*session_id))
            });
        }

        {
            let workspace = &self.agents_workspace;
            let records = &self.agents_gpui_engine_terminals;
            self.agents_gpui_engine_close_confirms.retain(|slot_id| {
                records.contains_key(&slot_id.session_id)
                    && workspace.is_current_terminal_body_mount_slot(*slot_id)
            });
        }

        // Only a process that owns its tab closes it on exit. A local
        // daemon viewer can exit independently of the session it displays.
        let exited_session_ids = self
            .agents_gpui_engine_terminals
            .iter()
            .filter(|(_, record)| {
                !record.wait_after_command && record.view.read(cx).exit_status().is_some()
            })
            .map(|(session_id, _)| *session_id)
            .collect::<Vec<_>>();
        let mut shell_state_changed = false;
        let keyboard_owner_before = self.keyboard_owner_session();
        /*
        CDXC:Sessions 2026-10-03 WHY:
        A Full Reload's sleep kills the daemon, so the row's attach client exits, often before the sleep's answer marks the row Sleeping (which is what keeps an ordinary sleep's placeholder tab). Closing that tab here moved the focus to a neighbour in the middle of the reload, against the user's decision in gx-core reload.rs. Its dead viewer goes, as the wake's `forceRemount` would drop it, together with the viewer recipe so nothing re-attaches to the daemon being killed; the tab and its mapping stay for the wake to re-attach in place.
        */
        let reloading_shell_session_ids = self
            .gx_store
            .reloading_sessions
            .iter()
            .filter_map(|session| {
                self.local_workspace_session_mappings
                    .get(&GpuiLocalWorkspaceSessionKey {
                        project_id: session.project_id.clone(),
                        session_id: session.session_id.clone(),
                    })
                    .copied()
            })
            .collect::<HashSet<_>>();
        for session_id in exited_session_ids {
            self.agents_gpui_engine_terminals.remove(&session_id);
            if reloading_shell_session_ids.contains(&session_id) {
                self.agents_gpui_terminal_viewer_recipes.remove(&session_id);
                self.agents_terminal_chat_claims.remove(&session_id);
                cx.notify();
                continue;
            }
            // A switch to Native sleeps and wakes the session the same way, but nothing remounts
            // it afterwards: the tab keeps its chat view and its viewer recipe, so the viewer
            // re-attaches to the woken daemon (CDXC:SessionChat 2026-11-25 in
            // session_chat/drafts_and_attachments.rs).
            if self.agents_session_switching_host_mode(session_id) {
                self.agents_terminal_chat_claims.remove(&session_id);
                cx.notify();
                continue;
            }
            if self.disconnect_local_terminal_viewer(session_id, cx) {
                continue;
            }
            let Some(pane_id) = self.agents_workspace.pane_id_for_session(session_id) else {
                continue;
            };
            if self.agents_workspace.close_tab(pane_id, session_id) {
                self.forget_local_workspace_mappings_for_shell_session(session_id, cx);
                shell_state_changed = true;
            }
        }
        if shell_state_changed {
            self.agents_terminal_runtime_sessions
                .reconcile_with_workspace(&self.agents_workspace);
            self.follow_shell_focus_after_surface_removed(
                ShellFocusTarget::AgentsPane(self.agents_workspace.focused_pane),
                keyboard_owner_before,
                cx,
            );
            /*
            CDXC:SessionChat 2026-09-11 WHY:
            Closing an exited tab promotes a neighbour to the pane's active tab. When that neighbour is a chat-mode session whose page was evicted while hidden, the body renders "Loading Chat..." and nothing recreates the page: the chat reconcile ran on toggles, project switches and sidebar clicks only, so the placeholder stayed until the user clicked the session in the sidebar.
            Seen on 2026-09-11 when an automatic account switch cycled a session server-side: its zmx client exited, its tab closed, and the pane sat on "Loading Chat..." for a minute.
            */
            self.reconcile_agents_chat_surfaces(cx);
            self.persist_shell_layout_state();
            cx.notify();
        }

        // Wake: a Mounting session that still owns a live engine terminal
        // becomes Running again without native startup/reattach machinery.
        let mounting_session_ids = self
            .agents_gpui_engine_terminals
            .keys()
            .copied()
            .filter(|session_id| self.agents_workspace.session_is_mounting(*session_id))
            .collect::<Vec<_>>();
        for session_id in mounting_session_ids {
            if self
                .agents_workspace
                .transition_terminal_session_presentation_state(
                    session_id,
                    TerminalSessionPresentationState::Mounting,
                    TerminalSessionPresentationState::Running,
                )
            {
                cx.notify();
            }
        }

        let settings =
            shared_settings::shared_sidebar_settings_snapshot().gpui_terminal_engine_settings();
        if !selection_settling {
            for slot_id in self.agents_workspace.rendered_terminal_body_mount_slots() {
                if self
                    .agents_gpui_engine_terminals
                    .contains_key(&slot_id.session_id)
                {
                    continue;
                }
                let Some(runtime_session_id) = self
                    .agents_terminal_runtime_sessions
                    .runtime_session_id_for_shell_session(slot_id.session_id)
                else {
                    continue;
                };
                let Some(payload) = self
                    .agents_terminal_launch_payload_source
                    .take_explicit_payload_for_mount_slot(runtime_session_id, slot_id)
                else {
                    if self.agents_terminal_viewer_is_visible(slot_id.session_id) {
                        self.ensure_agents_gpui_engine_terminal_view(slot_id.session_id, cx);
                    }
                    continue;
                };
                if !self.agents_terminal_viewer_is_visible(slot_id.session_id)
                    && self.agents_terminal_viewer_may_wait(slot_id.session_id)
                    && !self.terminal_bell_notifications_enabled()
                    && self.terminal_viewer_target_is_daemon_backed(
                        GpuiEngineTerminalEventTarget::Agents(slot_id.session_id),
                    )
                    && payload.initial_input.as_deref().is_none_or(str::is_empty)
                    && payload.command.is_some()
                {
                    self.remember_gpui_terminal_viewer_recipe(
                        GpuiEngineTerminalEventTarget::Agents(slot_id.session_id),
                        GpuiTerminalViewerRecipe {
                            runtime_session_id,
                            working_directory: payload.working_directory,
                            command: payload.command,
                            env_vars: payload.env_vars,
                            wait_after_command: payload.wait_after_command,
                            grid: None,
                        },
                    );
                    continue;
                }
                if let Some(record) = self.spawn_gpui_engine_terminal_record(
                    GpuiEngineTerminalEventTarget::Agents(slot_id.session_id),
                    runtime_session_id,
                    payload.working_directory,
                    payload.command,
                    payload.env_vars,
                    payload.initial_input,
                    payload.wait_after_command,
                    None,
                    &settings,
                    cx,
                ) {
                    self.agents_gpui_engine_terminals
                        .insert(slot_id.session_id, record);
                    let target = GpuiEngineTerminalEventTarget::Agents(slot_id.session_id);
                    if matches!(
                        self.shell_keyboard_owner(),
                        ShellKeyboardOwner::EngineTerminal { target: current, .. } if current == target
                    ) {
                        self.flush_pending_terminal_wake_input(target, cx);
                    }
                    cx.notify();
                } else if self.disconnect_local_terminal_viewer(slot_id.session_id, cx) {
                    continue;
                } else if matches!(
                    self.workspace_terminal_key_for_shell_session(slot_id.session_id),
                    Some(GpuiWorkspaceTerminalSessionKey::Remote(_))
                ) {
                    /*
                    CDXC:RemoteMachines 2026-12-03 WHY (GitHub #1046):
                    A remote session's tab that cannot start its terminal here stays open on the "Terminal startup failed" card, which says why; its Retry asks the remote machine again. Closing it moved the selection to another session after a few seconds with no message, which looked like a sidebar bug.
                    */
                    if self
                        .agents_workspace
                        .transition_terminal_session_presentation_state(
                            slot_id.session_id,
                            TerminalSessionPresentationState::Running,
                            TerminalSessionPresentationState::StartupFailed,
                        )
                    {
                        self.persist_shell_layout_state();
                        cx.notify();
                    }
                } else if self
                    .agents_workspace
                    .close_tab(slot_id.pane_id, slot_id.session_id)
                {
                    // Spawn failure closes the tab honestly instead of
                    // leaving a Running session with no process behind it.
                    self.forget_local_workspace_mappings_for_shell_session(slot_id.session_id, cx);
                    self.persist_shell_layout_state();
                    cx.notify();
                }
            }
        }

        self.sync_agents_terminal_chat_claims(cx);
        self.sync_gpui_engine_first_prompt_input_suppression(cx);
        self.sync_gpui_engine_search_totals(cx);
        self.sync_agents_gpui_engine_terminal_zmx_visibility(cx);
    }

    /// CDXC:FocusRouting 2026-12-12 WHY:
    /// Even a successful zmx client exit can mean a detach while the shell is alive. Closing the tab moved the keyboard to a neighbouring chat while the sidebar still selected the shell. Keep its mapping until gxserver reports sleep or removal, and let Retry fetch a fresh attach for that exact session.
    pub(super) fn disconnect_local_terminal_viewer(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self
            .local_workspace_session_mappings
            .values()
            .any(|id| *id == session_id)
        {
            return false;
        }
        let Some(session) = self
            .agents_workspace
            .terminal_sessions
            .iter_mut()
            .find(|session| session.id == session_id && session.zmx_session_name.is_some())
        else {
            return false;
        };
        if session.presentation_state.is_running() {
            session.set_presentation_state(TerminalSessionPresentationState::StartupFailed);
            session.local_viewer_disconnected = true;
        }
        self.agents_gpui_terminal_viewer_recipes.remove(&session_id);
        self.agents_terminal_chat_claims.remove(&session_id);
        self.drop_pending_keyboard_handoff_for_session(session_id);
        cx.notify();
        true
    }

    /*
    CDXC:Terminal 2026-07-06:
    Engine startup consumption: consume the same startup launch plans the
    retained native hidden-host path understands, but resolve them on every OS
    by spawning the composited GPUI-engine terminal and applying the shared
    startup result.
    Ready flows through `apply_agents_terminal_startup_result`'s
    cross-platform coordinator arm (Mounting → Running plus startup-state
    cleanup, including payload retirement); a spawn failure applies Failed so
    the tab shows the honest StartupFailed retry card instead of hanging in
    Mounting. This is the only selected startup renderer path on every OS.
    */
    pub(crate) fn spawn_agents_terminal_startup_gpui_engine_terminals(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let plans = self
            .agents_terminal_startup_coordinator
            .startup_launch_plans();
        if plans.is_empty() {
            return;
        }
        let settings =
            shared_settings::shared_sidebar_settings_snapshot().gpui_terminal_engine_settings();
        for plan in plans {
            if self
                .agents_gpui_engine_terminals
                .contains_key(&plan.shell_session_id)
            {
                continue;
            }
            let Some(completion_intent) = self
                .agents_terminal_startup_coordinator
                .startup_completion_intents_by_runtime_session
                .get(&plan.runtime_session_id)
                .copied()
            else {
                continue;
            };
            let payload = self
                .agents_terminal_startup_launch_payload_source
                .explicit_payload_for_launch_plan(plan)
                .cloned();
            let (working_directory, command, env_vars, initial_input, wait_after_command) =
                match payload {
                    Some(payload) => (
                        payload.working_directory,
                        payload.command,
                        payload.env_vars,
                        payload.initial_input,
                        payload.wait_after_command,
                    ),
                    // No explicit payload means a plain new terminal: the
                    // engine spawn config resolves the user's default shell.
                    None => (None, None, Vec::new(), None, false),
                };
            if self.terminal_viewer_target_is_daemon_backed(GpuiEngineTerminalEventTarget::Agents(
                plan.shell_session_id,
            )) && !self.agents_terminal_viewer_is_visible(plan.shell_session_id)
                && self.agents_terminal_viewer_may_wait(plan.shell_session_id)
                && !self.terminal_bell_notifications_enabled()
                && initial_input.as_deref().is_none_or(str::is_empty)
                && command.is_some()
            {
                self.remember_gpui_terminal_viewer_recipe(
                    GpuiEngineTerminalEventTarget::Agents(plan.shell_session_id),
                    GpuiTerminalViewerRecipe {
                        runtime_session_id: plan.runtime_session_id,
                        working_directory,
                        command,
                        env_vars,
                        wait_after_command,
                        grid: None,
                    },
                );
                if self.apply_agents_terminal_startup_result(AgentsTerminalStartupResult::Ready {
                    completion_intent,
                }) {
                    cx.notify();
                }
                continue;
            }
            let result = if let Some(record) = self.spawn_gpui_engine_terminal_record(
                GpuiEngineTerminalEventTarget::Agents(plan.shell_session_id),
                plan.runtime_session_id,
                working_directory,
                command,
                env_vars,
                initial_input,
                wait_after_command,
                None,
                &settings,
                cx,
            ) {
                self.agents_gpui_engine_terminals
                    .insert(plan.shell_session_id, record);
                let target = GpuiEngineTerminalEventTarget::Agents(plan.shell_session_id);
                if matches!(
                    self.shell_keyboard_owner(),
                    ShellKeyboardOwner::EngineTerminal { target: current, .. } if current == target
                ) {
                    self.flush_pending_terminal_wake_input(target, cx);
                }
                AgentsTerminalStartupResult::Ready { completion_intent }
            } else {
                self.pending_terminal_wake_input
                    .discard(GpuiEngineTerminalEventTarget::Agents(plan.shell_session_id));
                AgentsTerminalStartupResult::Failed { completion_intent }
            };
            if self.apply_agents_terminal_startup_result(result) {
                cx.notify();
            }
        }
    }

    pub(crate) fn sync_command_gpui_engine_terminals(&mut self, cx: &mut gpui::Context<Self>) {
        /*
        CDXC:Workarea 2026-07-10:
        During app quit, dropping a composited terminal record intentionally
        detaches its zmx client. Do not reinterpret that renderer exit as the
        user's shell exiting: the normal exit path removes the command tab and
        explicitly closes the daemon-owned gxserver/zmx session.
        */
        if GPUI_APP_QUIT_IN_PROGRESS.load(Ordering::Acquire) || self.workspace_window_closing {
            return;
        }
        self.release_unused_command_gpui_terminal_viewers(cx);
        {
            /*
            CDXC:Terminal 2026-07-04-12:40:
            Native command-tab Sleep is a renderer AND process teardown
            (TerminalWorkspaceView closeTerminal with preserveLayoutPlaceholder:
            command sessions have no persistence provider, so the shell dies and
            wake starts a fresh terminal). The engine path previously kept the
            record — and therefore a live, invisible shell — for sleeping
            command sessions because retention only checked session existence.
            Drop the local renderer/attach process when its session sleeps, but
            keep the command gxserver mapping so the daemon-side zmx session is
            not killed. Wake re-claims the slot through the daemon attach flow.
            */
            let command_pane = &self.command_pane;
            self.command_gpui_engine_terminals.retain(|session_id, _| {
                command_pane.has_session(*session_id)
                    && !command_pane
                        .session(*session_id)
                        .is_some_and(|session| session.is_sleeping)
            });
        }

        {
            let command_pane = &self.command_pane;
            let records = &self.command_gpui_engine_terminals;
            self.command_gpui_engine_close_confirms.retain(|slot_id| {
                records.contains_key(&slot_id.session_id)
                    && command_pane.is_current_terminal_body_mount_slot(*slot_id)
            });
        }
        self.prune_command_gxserver_sessions_for_command_model(cx);

        // Exit consumption mirrors the native command path, including
        // Action-run completion feedback for mapped Action sessions.
        let exited_session_ids = self
            .command_gpui_engine_terminals
            .iter()
            .filter(|(_, record)| {
                !record.wait_after_command && record.view.read(cx).exit_status().is_some()
            })
            .map(|(session_id, _)| *session_id)
            .collect::<Vec<_>>();
        let mut shell_state_changed = false;
        let mut completions = Vec::new();
        let keyboard_owner_before = self.keyboard_owner_session();
        for session_id in exited_session_ids {
            self.command_gpui_engine_terminals.remove(&session_id);
            let Some((group_id, _)) = self
                .command_pane
                .flat_tab_ids()
                .into_iter()
                .find(|(_, tab_session_id)| *tab_session_id == session_id)
            else {
                continue;
            };
            let completion = self
                .command_pane
                .take_action_run_completion_for_exited_session(group_id, session_id);
            if self.command_pane.close_session(group_id, session_id) {
                self.forget_command_gxserver_session_for_closed_tab(session_id, cx);
                shell_state_changed = true;
                if let Some(completion) = completion {
                    completions.push(completion);
                }
            }
        }
        if shell_state_changed {
            self.dispatch_gpui_command_action_completions(completions, cx);
            self.prune_gpui_command_delayed_send_timers_for_command_model();
            self.prune_gpui_command_close_after_done_timers_for_command_model();
            self.clear_command_resize_hover_state_if_command_pane_hidden();
            if self.command_pane.has_sessions() {
                self.follow_shell_focus_after_surface_removed(
                    ShellFocusTarget::CommandPane,
                    keyboard_owner_before,
                    cx,
                );
                self.scroll_focused_command_active_tab();
            } else {
                self.restore_non_command_focus_after_surface_removed(keyboard_owner_before, cx);
            }
            self.sync_gpui_keep_awake_automation_from_current_settings(cx);
            self.persist_shell_layout_state();
            self.refresh_sidebar_command_pane_sessions_if_changed(cx);
            cx.notify();
        }

        let settings =
            shared_settings::shared_sidebar_settings_snapshot().gpui_terminal_engine_settings();
        for slot_id in self.command_pane.rendered_terminal_body_mount_slots() {
            if let Some(view) = self
                .command_gpui_engine_terminals
                .get(&slot_id.session_id)
                .map(|record| record.view.clone())
            {
                // CDXC:CommandPane 2026-11-18 WHY: an attach payload can land for a tab whose view
                // already exists (it was hidden when the payload was made, or a viewer came back
                // from its recipe first). Its typed input goes to that view now; left waiting, it
                // was lost, or typed long after when the view was next recreated.
                if let Some(input) = self
                    .command_terminal_launch_payload_source
                    .take_explicit_payload_for_mount_slot(slot_id)
                    .and_then(|payload| payload.initial_input)
                {
                    view.update(cx, |view, cx| view.send_text_input(&input, cx));
                }
                continue;
            }
            let Some(payload) = self
                .command_terminal_launch_payload_source
                .take_explicit_payload_for_mount_slot(slot_id)
            else {
                if self.ensure_command_gpui_engine_terminal_view(slot_id.session_id, cx) {
                    continue;
                }
                if !self
                    .command_gxserver_attach_pending
                    .contains(&slot_id.session_id)
                {
                    let title = self
                        .command_pane
                        .session(slot_id.session_id)
                        .map(|session| session.title.clone())
                        .unwrap_or_else(|| COMMAND_PANE_DEFAULT_SESSION_TITLE.to_string());
                    self.start_command_terminal_gxserver_attach_for_slot(
                        slot_id, title, None, None, None, cx,
                    );
                }
                continue;
            };
            let Some(runtime_session_id) = self
                .command_gxserver_session_key_for_command_tab(slot_id.session_id)
                .as_ref()
                .map(command_terminal_runtime_session_id_from_gxserver_key)
                .or_else(|| {
                    /*
                    CDXC:RemoteMachines 2026-08-29:
                    A remote Action tab has no local daemon identity, so its
                    runtime owner is derived from the remote session it attaches
                    to. Without this the mounted attach would be reported as
                    lost attach state and the tab would close itself.
                    */
                    self.command_remote_action_session_for_command_tab(slot_id.session_id)
                        .as_ref()
                        .map(command_terminal_runtime_session_id_from_remote_reference)
                })
                .or_else(|| {
                    #[cfg(target_os = "windows")]
                    if matches!(
                        windows_terminal_backend::resolve_current(),
                        Ok(windows_terminal_backend::ResolvedWindowsTerminalBackend::PowerShell)
                    ) {
                        return Some(command_terminal_runtime_session_id(slot_id));
                    }
                    None
                })
            else {
                self.close_command_terminal_after_gxserver_attach_failure(
                    slot_id,
                    "Ghostex lost track of this command terminal before it started. Run it again.",
                    cx,
                );
                continue;
            };
            if let Some(record) = self.spawn_gpui_engine_terminal_record(
                GpuiEngineTerminalEventTarget::Command(slot_id.session_id),
                runtime_session_id,
                payload.working_directory,
                payload.command,
                payload.env_vars,
                payload.initial_input,
                payload.wait_after_command,
                None,
                &settings,
                cx,
            ) {
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.terminalEngine.commandSpawned",
                    serde_json::json!({
                        "groupId": slot_id.group_id.0,
                        "sessionId": slot_id.session_id.0,
                    }),
                );
                self.command_gpui_engine_terminals
                    .insert(slot_id.session_id, record);
                let target = GpuiEngineTerminalEventTarget::Command(slot_id.session_id);
                if matches!(
                    self.shell_keyboard_owner(),
                    ShellKeyboardOwner::EngineTerminal { target: current, .. } if current == target
                ) {
                    self.flush_pending_terminal_wake_input(target, cx);
                }
                cx.notify();
            } else if self
                .command_pane
                .close_session(slot_id.group_id, slot_id.session_id)
            {
                self.forget_command_gxserver_session_for_closed_tab(slot_id.session_id, cx);
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.terminalEngine.commandSpawnFailedClosedTab",
                    serde_json::json!({
                        "groupId": slot_id.group_id.0,
                        "sessionId": slot_id.session_id.0,
                    }),
                );
                self.persist_shell_layout_state();
                cx.notify();
            }
        }

        /*
        CDXC:Diagnostics 2026-07-04-12:40:
        Grid breadcrumbs for command engine terminals under the existing
        `native.terminal.focus` scenario gate. The element resizes the model
        from prepaint bounds, so the applied cols/rows sequence recorded here
        is a faithful trace of the body rectangle the terminal actually got:
        a terminal that never leaves rows<=1 while its panel is expanded is
        rendering into a collapsed rectangle, while a terminal with no grid
        entries after spawn is never being rendered at all. Numeric ids and
        cell counts only; no terminal content, commands, paths, or keys.
        */
        {
            let records = &self.command_gpui_engine_terminals;
            self.command_gpui_engine_grid_log_states
                .retain(|session_id, _| records.contains_key(session_id));
        }
        let grid_changes = self
            .command_gpui_engine_terminals
            .iter()
            .filter_map(|(session_id, record)| {
                let grid = record.view.read(cx).model().size();
                (self.command_gpui_engine_grid_log_states.get(session_id) != Some(&grid))
                    .then_some((*session_id, grid))
            })
            .collect::<Vec<_>>();
        for (session_id, grid) in grid_changes {
            self.command_gpui_engine_grid_log_states
                .insert(session_id, grid);
            support_logs::append(
                support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.terminalEngine.commandGridChanged",
                serde_json::json!({
                    "sessionId": session_id.0,
                    "cols": grid.0,
                    "rows": grid.1,
                }),
            );
        }
    }

    /// Spawn one GPUI-engine terminal from launch-payload fields, wiring the
    /// view's events back into the app's runtime OSC/bell/url paths.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_gpui_engine_terminal_record(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
        working_directory: Option<String>,
        command: Option<String>,
        env_vars: Vec<(String, String)>,
        initial_input: Option<String>,
        wait_after_command: bool,
        initial_grid: Option<(u16, u16)>,
        settings: &shared_settings::SharedGpuiTerminalEngineSettings,
        cx: &mut gpui::Context<Self>,
    ) -> Option<terminal_gpui_engine::GpuiEngineTerminalRecord> {
        terminal_gpui_engine::register_gpui_terminal_engine_fonts(cx);
        let engine_config = gpui_terminal_engine_config(settings)?;
        let viewer_recipe = GpuiTerminalViewerRecipe {
            runtime_session_id,
            working_directory: working_directory.clone(),
            command: command.clone(),
            env_vars: env_vars.clone(),
            wait_after_command,
            grid: initial_grid,
        };
        // A local wmx viewer gets its own control pipe for the claims ConPTY would drop
        // (terminal_model/zmx_control.rs); the recipe keeps no pipe name, each spawn mints one.
        #[cfg(windows)]
        let env_vars = {
            let mut env_vars = env_vars;
            if self.agents_terminal_is_local_wmx_viewer(target) && command.is_some() {
                env_vars.push((
                    terminal_model::WMX_ATTACH_CONTROL_ENV.to_string(),
                    terminal_model::zmx_control::new_wmx_attach_control_pipe_name(),
                ));
            }
            env_vars
        };
        let mut spawn_config = terminal_gpui_engine::gpui_engine_terminal_spawn_config(
            working_directory,
            command,
            env_vars,
            engine_config.scrollback_limit_bytes,
        );
        // A replacement viewer starts at the grid its slot was last shown at, so the attach
        // client's first size report is already the real one (`GpuiTerminalViewerRecipe::grid`).
        if let Some((cols, rows)) = initial_grid {
            spawn_config.cols = cols;
            spawn_config.rows = rows;
        }
        let font = terminal_gpui_engine::gpui_engine_terminal_font_config(&engine_config);
        let (sink, event_rx) = terminal_element::TerminalView::event_channel();
        let argument_utf16_length = spawn_config
            .args
            .iter()
            .map(|argument| argument.encode_utf16().count() + 1)
            .sum::<usize>();
        let command_line_utf16_length =
            argument_utf16_length + spawn_config.program.encode_utf16().count() + 2;
        let spawn_result = terminal_model::TerminalModel::spawn(spawn_config, sink);
        if let GpuiEngineTerminalEventTarget::Agents(session_id) = target {
            if spawn_result.is_ok() {
                self.agents_terminal_spawn_failures.remove(&session_id);
            } else {
                self.agents_terminal_spawn_failures.insert(
                    session_id,
                    if cfg!(windows)
                        && command_line_utf16_length
                            > GpuiTerminalSpawnFailure::WINDOWS_COMMAND_LINE_MAX_UTF16
                    {
                        GpuiTerminalSpawnFailure::CommandTooLong
                    } else {
                        GpuiTerminalSpawnFailure::Other
                    },
                );
            }
        }
        let mut model = match spawn_result {
            Ok(model) => model,
            Err(error) => {
                self.pending_terminal_wake_input.discard(target);
                let os_error = error
                    .chain()
                    .find_map(|cause| cause.downcast_ref::<std::io::Error>())
                    .and_then(std::io::Error::raw_os_error);
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.terminalEngine.spawnFailed",
                    serde_json::json!({
                        "osErrorCode": os_error,
                        "argumentUtf16Length": argument_utf16_length,
                    }),
                );
                return None;
            }
        };
        model.set_option_as_alt(engine_config.option_as_alt);
        if let Some(colors) = &engine_config.colors {
            model
                .set_default_colors(
                    colors.foreground,
                    colors.background,
                    colors.cursor,
                    &colors.palette,
                )
                .ok()?;
        }
        let view_settings = engine_config.view.clone();
        let confirm_close_behavior =
            terminal_gpui_engine::gpui_engine_confirm_close_behavior(&engine_config);
        let uses_zmx_visibility_claims = matches!(
            target,
            GpuiEngineTerminalEventTarget::Agents(session_id)
                if self.agents_gpui_engine_terminal_is_zmx_client(session_id)
        );
        let app = cx.weak_entity();
        let view = cx.new(|cx| {
            let mut view = terminal_element::TerminalView::from_model(
                model,
                event_rx,
                font,
                Box::new(move |position, can_copy, link, window, cx| {
                    // A link under the pointer leads the menu (app/link_menu.rs).
                    let mut menu = crate::app::context_menu::GpuiContextMenu::new();
                    if let Some(link) = link
                        .filter(|link| crate::app::link_menu::link_opens_in_default_browser(link))
                    {
                        let computer = app.upgrade().and_then(|app| {
                            app.read(cx).remote_project_for_terminal_target(target)
                        });
                        let computer = computer.map(|project| project.remote_machine_id);
                        menu = crate::app::link_menu::with_link_rows(menu, &link, computer)
                            .separator();
                    }
                    let mut menu = menu
                        .menu_with_disabled(
                            "Copy",
                            !can_copy,
                            Box::new(terminal_element::TerminalContextMenuCopy),
                        )
                        .menu(
                            "Paste",
                            Box::new(terminal_element::TerminalContextMenuPaste),
                        )
                        // CDXC:Terminal 2026-12-03 DECISION: User: "in the terminal let's please add right click for select all not just copy and paste please". It runs the terminal's own Select All (Cmd+A, Edit > Select All).
                        .menu(
                            "Select All",
                            Box::new(terminal_element::TerminalContextMenuSelectAll),
                        );
                    // Add to Chat shows while text is selected and a chat can take it
                    // (terminal_add_to_chat.rs).
                    if can_copy
                        && app.upgrade().is_some_and(|app| {
                            app.read(cx).terminal_add_to_chat_target(target).is_some()
                        })
                    {
                        menu = menu.menu(
                            "Add to Chat",
                            Box::new(terminal_element::TerminalContextMenuAddToChat),
                        );
                    }
                    menu.show(position, window, cx);
                }),
                cx,
            );
            view.apply_settings(view_settings);
            view.set_copy_handler(Box::new(gpui_copy_feedback));
            view.set_edit_menu_actions(terminal_element::TerminalEditMenuActions {
                copy: std::any::TypeId::of::<GpuiEditMenuCopy>(),
                paste: std::any::TypeId::of::<GpuiEditMenuPaste>(),
                select_all: std::any::TypeId::of::<GpuiEditMenuSelectAll>(),
            });
            if uses_zmx_visibility_claims {
                view.enable_zmx_visibility_claims();
            }
            if let Some(initial_input) = &initial_input {
                let _ = view.model().write_input(initial_input.as_bytes());
            }
            view
        });
        let view_id = view.entity_id();
        let subscription = cx.subscribe(
            &view,
            move |this: &mut Self, _view, event: &terminal_element::TerminalViewEvent, cx| {
                if !this.gpui_terminal_viewer_matches_entity(target, view_id) {
                    return;
                }
                this.handle_gpui_engine_terminal_view_event(target, event, cx);
            },
        );
        self.remember_gpui_terminal_viewer_recipe(target, viewer_recipe);
        Some(terminal_gpui_engine::GpuiEngineTerminalRecord {
            view,
            runtime_session_id,
            wait_after_command,
            confirm_close_behavior,
            _subscription: subscription,
            viewer_leases: Default::default(),
        })
    }

    pub(crate) fn handle_gpui_engine_terminal_view_event(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        event: &terminal_element::TerminalViewEvent,
        cx: &mut gpui::Context<Self>,
    ) {
        use terminal_element::TerminalViewEvent;

        let (runtime_session_id, agents_shell_session_id) = match target {
            GpuiEngineTerminalEventTarget::Agents(session_id) => {
                let Some(record) = self.agents_terminal_record(session_id) else {
                    return;
                };
                (record.runtime_session_id, Some(session_id))
            }
            GpuiEngineTerminalEventTarget::Command(session_id) => {
                let Some(record) = self.command_gpui_engine_terminals.get(&session_id) else {
                    return;
                };
                (record.runtime_session_id, None)
            }
        };
        if matches!(event, TerminalViewEvent::PromptEditorShortcutRequested) {
            self.handle_gpui_engine_prompt_editor_shortcut(target, runtime_session_id, cx);
            return;
        }
        let osc_states = self.terminal_osc_states_mut(target);
        match event {
            TerminalViewEvent::TitleChanged(title) => {
                osc_states.entry(runtime_session_id).or_default().title = if title.is_empty() {
                    None
                } else {
                    Some(title.clone())
                };
                #[cfg(target_os = "windows")]
                if let Some(shell_session_id) = agents_shell_session_id {
                    self.dispatch_gpui_workspace_terminal_title_changed(
                        shell_session_id,
                        title,
                        cx,
                    );
                }
                cx.notify();
            }
            TerminalViewEvent::PwdChanged(pwd) => {
                osc_states.entry(runtime_session_id).or_default().pwd = if pwd.is_empty() {
                    None
                } else {
                    Some(pwd.clone())
                };
                cx.notify();
            }
            TerminalViewEvent::Bell => {
                let state = osc_states.entry(runtime_session_id).or_default();
                state.bell_count = state.bell_count.wrapping_add(1);
                if let Some(shell_session_id) = agents_shell_session_id {
                    self.dispatch_gpui_workspace_terminal_bell(shell_session_id, cx);
                }
                cx.notify();
            }
            TerminalViewEvent::OpenUrlRequested(url) => {
                let working_directory = osc_states
                    .get(&runtime_session_id)
                    .and_then(|state| state.pwd.clone());
                self.open_gpui_engine_terminal_action_url(
                    url,
                    working_directory.as_deref(),
                    target,
                    cx,
                );
            }
            // The terminal asked for a paste (its Paste menu item, the Edit menu, Super+V or
            // Ctrl+V); one that finds no terminal holding the keyboard says so instead of
            // vanishing (CDXC:Clipboard 2026-11-17 in terminal_input/paste_and_shortcuts.rs).
            TerminalViewEvent::PasteRequested => {
                if !self.paste_into_focused_terminal_from_clipboard(cx) {
                    self.report_terminal_paste_failure(
                        crate::app::terminal_input::TerminalPasteFailure::FocusMoved,
                        cx,
                    );
                }
            }
            TerminalViewEvent::ControlVRequested => {
                if !self.paste_image_or_send_control_v(cx) {
                    self.report_terminal_paste_failure(
                        crate::app::terminal_input::TerminalPasteFailure::FocusMoved,
                        cx,
                    );
                }
            }
            TerminalViewEvent::PathsDropped(paths) => {
                self.insert_paths_into_gpui_engine_terminal(target, runtime_session_id, paths, cx);
            }
            TerminalViewEvent::AttachPathsRequested => {
                if let Some(attachment_target) =
                    self.gpui_terminal_attachment_target_for_engine_target(target)
                {
                    self.request_gpui_engine_terminal_attachment_paths(
                        attachment_target,
                        runtime_session_id,
                        cx,
                    );
                }
            }
            TerminalViewEvent::AddToChatRequested(text) => {
                self.add_terminal_selection_to_chat(target, text, cx);
            }
            TerminalViewEvent::AgentActionRequested(action) => {
                self.handle_gpui_engine_terminal_agent_action(target, *action, cx);
            }
            TerminalViewEvent::EscapePressed => {
                if let Some(shell_session_id) = agents_shell_session_id {
                    self.dispatch_gpui_workspace_terminal_escape_pressed(shell_session_id, cx);
                }
            }
            TerminalViewEvent::FirstPromptTitleGenerationCancelRequested => {
                if let Some(shell_session_id) = agents_shell_session_id {
                    self.dispatch_gpui_workspace_first_prompt_title_generation_cancel(
                        shell_session_id,
                        cx,
                    );
                }
            }
            TerminalViewEvent::PromptEditorShortcutRequested => {}
            TerminalViewEvent::FocusChanged { focused } => {
                // Focus Last Terminal returns here (focus/terminal_focus_hotkeys.rs).
                if *focused {
                    self.last_keyboard_terminal = Some(target);
                }
                #[cfg(target_os = "macos")]
                update_gpui_keyboard_router_composited_terminal_focus(
                    self.parent_ns_view,
                    target,
                    *focused,
                    self.first_responder_target,
                );
                let (surface, session_id) = match target {
                    GpuiEngineTerminalEventTarget::Agents(session_id) => ("agents", session_id.0),
                    GpuiEngineTerminalEventTarget::Command(session_id) => ("command", session_id.0),
                };
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.terminalEngine.focusChanged",
                    serde_json::json!({
                        "surface": surface,
                        "sessionId": session_id,
                        "focused": focused,
                        "activeMode": format!("{:?}", self.active_mode),
                        "shellFocus": format!("{:?}", self.shell_focus),
                        "firstResponderTarget": format!("{:?}", self.first_responder_target),
                    }),
                );
            }
            TerminalViewEvent::KeyRouteDiagnostic(route) => {
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.terminalEngine.keyDispatched",
                    serde_json::json!({
                        "action": route.action,
                        "accepted": route.accepted,
                        "consumedMods": route.consumed_mods,
                        "key": route.key_name,
                        "keyCodepoint": route.key_codepoint,
                        "keyCharCodepoint": route.key_char_codepoint,
                        "kittyKeyboardFlags": route.kitty_keyboard_flags,
                        "mods": route.mods,
                        "optionAsAltTranslation": route.option_as_alt_translation,
                        "surface": if agents_shell_session_id.is_some() { "agents" } else { "command" },
                        "terminalSessionId": agents_shell_session_id.map(|session_id| session_id.0),
                        "utf8Codepoint": route.utf8_codepoint,
                    }),
                );
            }
            // Exit consumption stays in the sync pass so ordering matches
            // the native process-exit path.
            TerminalViewEvent::Exited(_) => cx.notify(),
        }
    }

    pub(crate) fn handle_gpui_engine_terminal_agent_action(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        action: terminal_element::TerminalAgentActionRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        use terminal_element::TerminalAgentActionRequest;

        let GpuiEngineTerminalEventTarget::Agents(session_id) = target else {
            return;
        };
        if self.focused_agents_or_companion_shell_session_id() != Some(session_id) {
            return;
        }
        match action {
            TerminalAgentActionRequest::Rename => {
                let _ = self.open_gpui_rename_session_modal_for_focused_agents_session(cx);
            }
            TerminalAgentActionRequest::Sleep => {
                let Some(pane_id) = self.agents_workspace.pane_id_for_session(session_id) else {
                    return;
                };
                let _ = self.sleep_agents_tabs_for_scope(
                    pane_id,
                    session_id,
                    AgentsWorkspaceTabSleepScope::Sleep,
                    cx,
                );
            }
            TerminalAgentActionRequest::DelayedActions => {
                let _ = self.open_gpui_delayed_send_modal_for_agents_session(session_id, cx);
            }
            TerminalAgentActionRequest::CloseAfterDone => {
                let _ = self.toggle_gpui_close_after_done_for_agents_session(session_id, cx);
            }
            // The chat's and the terminal bar's Fork run the store's fork, the one the sidebar
            // row's Fork runs, so both switch to the fork the same way (CDXC:SessionFork
            // 2026-09-24 in gx_store/sidebar_lifecycle.rs). A fork the store declines goes on to
            // the session action route (gx_store/terminal_lifecycle/runtime_actions.rs), which runs
            // the same store fork; until 2026-09-25 the runtime took the forks the store declined.
            TerminalAgentActionRequest::Fork => {
                let key = self
                    .local_workspace_session_mappings
                    .iter()
                    .find_map(|(key, mapped)| (*mapped == session_id).then(|| key.clone()));
                if key.is_some_and(|key| {
                    self.gx_store_run_workspace_session_fork(&key.project_id, &key.session_id, cx)
                }) {
                    return;
                }
                let _ = self.dispatch_gpui_workspace_terminal_runtime_action(
                    "forkSession",
                    session_id,
                    cx,
                );
            }
            TerminalAgentActionRequest::FullReload => {
                let _ = self.dispatch_gpui_workspace_terminal_runtime_action(
                    "fullReloadSession",
                    session_id,
                    cx,
                );
            }
            /*
            CDXC:TranscriptExport 2026-08-20:
            The transcript file only exists on the machine that runs the agent,
            so the export is a daemon call, not a local read. Route it through
            the same session action path Fork uses: the store
            (gx_store/git/export_transcript.rs; the sidebar runtime until
            2026-09-25) owns the gxserver client for the local daemon and the
            authenticated tunnel for remote machines, and it opens the result
            dialog once the daemon answers with the written path.
            */
            TerminalAgentActionRequest::ExportTranscript => {
                let _ = self.dispatch_gpui_workspace_terminal_runtime_action(
                    "exportTranscript",
                    session_id,
                    cx,
                );
            }
            /*
            The note editor is the sidebar's own full-window app modal, not a
            terminal-local panel, so the terminal bar opens the exact dialog the
            session row's context menu opens. It is routed through the sidebar
            runtime for the same reason Export transcript is: that runtime owns
            the presentation the note text and heading come from, and the
            gxserver client the confirm writes through.
            */
            TerminalAgentActionRequest::SessionNote => {
                let _ = self.dispatch_gpui_workspace_terminal_runtime_action(
                    "openSessionNote",
                    session_id,
                    cx,
                );
            }
            TerminalAgentActionRequest::StashPrompt => {
                self.request_gpui_stash_prompt_for_active_input(session_id, cx);
            }
            TerminalAgentActionRequest::StashedPrompts => {
                let _ = self.open_gpui_stashed_prompts_modal_for_session(session_id, cx);
            }
            TerminalAgentActionRequest::ToggleChatView => {
                self.request_terminal_handoff_to_session_chat(session_id, cx);
            }
        }
    }
}
