// C1 wave-4 deferred split: apps/desktop/src/app/titlebar.rs (~3.9k lines)
// further divided into responsibility-scoped submodules, pure move (the
// only edit from the original app/titlebar.rs body is wrapping each group
// of `impl GhostexGpuiApp` methods in its own impl block; multiple impl
// blocks for the same type across files is the established pattern used by
// every sibling file in apps/desktop/src/app/). This file holds titlebar action link/browser-url opening and command-action terminal launching.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: titlebar menus, popups, actions, and titlebar render_* builders

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::Window;

use super::super::session_chat::free_prompt::{TypedAtPrompt, type_at_free_prompt};
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::project::project_settings::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::browser_sites::*;
use crate::app::helpers::remote::command_action::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::titlebar::titlebar_actions::*;
use crate::app::helpers::titlebar::urls_and_sessions::*;
use crate::app::model::agents_terminal_startup::startup_types::*;
use crate::app::model::command_pane_action_run::*;
use crate::app::model::command_pane_ids::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::launch_payload::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::terminal_mount_slots::*;
use crate::app::model::titlebar_mode::*;

/// Which tab an Action runs in.
enum ActionTab {
    /// Its own idle one, or a new one.
    Choose,
    /// Its own idle one, where the run with this id was typed at the prompt already.
    Typed(CommandSessionId, String),
    New,
}

impl GhostexGpuiApp {
    pub(crate) fn open_gpui_titlebar_action_links(
        &mut self,
        links: &[GpuiTitlebarActionLink],
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Projects 2026-07-31-12:00:
        Terminal Actions open their saved links right after the command-pane
        launch. Integrated links reuse the same Browser tab path as renderer
        `openBrowserUrl` commands (same-origin reuse, otherwise a new loaded
        tab) so re-running an Action does not multiply tabs; external links go
        through the http/https-only OS open helper after the same toolbar
        normalization as typed addresses.
        */
        let remote_project = self.view_remote_project_reference();
        for link in links {
            // CDXC:RemoteMachines 2026-09-23 WHY:
            // An Action's localhost belongs to its project host, so an integrated link keeps the machine-scoped Browser route of remote chat and terminal links. An external one goes outside with its computer (open_link_outside.rs).
            if link.target == GpuiTitlebarActionLinkTarget::Integrated
                && gpui_remote_link_is_loopback(&link.url)
                && let Some(reference) = remote_project.as_ref()
            {
                self.open_browser_url_from_renderer_command_with_machine(
                    GpuiSidebarOpenBrowserUrlMessage {
                        url: link.url.clone(),
                        reuse: GpuiBrowserRendererOpenReuse::Similar,
                        from_quick_header: false,
                        project_id: Some(gpui_remote_scoped_project_id(
                            &reference.remote_machine_id,
                            &reference.project_id,
                        )),
                    },
                    Some(reference.remote_machine_id.clone()),
                    window,
                    cx,
                );
                continue;
            }
            match link.target {
                GpuiTitlebarActionLinkTarget::Integrated => {
                    self.open_browser_url_from_renderer_command(
                        GpuiSidebarOpenBrowserUrlMessage {
                            url: link.url.clone(),
                            reuse: GpuiBrowserRendererOpenReuse::Similar,
                            from_quick_header: false,
                            project_id: self.islands_action_project(),
                        },
                        window,
                        cx,
                    );
                }
                GpuiTitlebarActionLinkTarget::External => {
                    let machine_id = remote_project
                        .as_ref()
                        .map(|project| project.remote_machine_id.as_str());
                    self.open_link_outside(&link.url, machine_id, cx);
                }
            }
        }
    }

    /// CDXC:Islands 2026-12-25 WHY:
    /// Start runs in the strip's project. A page that names none opens in the project Classic has selected when a view like Files has the focus, so in Flow an Action's page names the strip's. Classic names none, as before.
    fn islands_action_project(&self) -> Option<String> {
        self.islands_on()
            .then(|| self.view_project_id().map(str::to_owned))
            .flatten()
    }

    pub(crate) fn open_gpui_browser_action_url(
        &mut self,
        url: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Titlebar 2026-06-24-14:24:
        Browser Actions must enter the existing GPUI Browser tab/CEF path: switch to Browser, wake the Browser shell, load the saved URL into the active Browser tab, and let Browser surface machinery own navigation. Do not call OS open, shell commands, external browsers, persistent logs, or duplicate CEF surfaces from the titlebar action.
        */
        /*
        CDXC:Extensions 2026-08-23:
        Running a saved Browser Action is a deliberate click, so a Browser
        turned off in Settings → Customize owes the user the URL and a reason
        instead of an Action that appears to do nothing.
        */
        if !self.titlebar_mode_available(TitlebarMode::Browser) {
            self.copy_path_for_disabled_project_workarea(&url, "Browser", cx);
            return;
        }
        // Without the web runtime the saved page opens in the system browser, as links do
        // (CDXC:CefRuntime 2026-09-28 in workspace_events.rs).
        if !crate::app::helpers::web_runtime::web_runtime_available() {
            if let Some(url) = normalize_address(&url) {
                let _ = gpui_open_external_http_url(&url);
            }
            return;
        }
        let message = GpuiSidebarOpenBrowserUrlMessage {
            url: url.clone(),
            reuse: GpuiBrowserRendererOpenReuse::Similar,
            from_quick_header: false,
            project_id: self.islands_action_project(),
        };
        if self.islands_open_link(&message, cx) {
            return;
        }
        self.change_active_mode_with_pane_state(TitlebarMode::Browser, cx);
        self.focus_shell_target(
            ShellFocusTarget::BrowserPane(self.browser_tabs.focused_pane),
            cx,
        );
        self.set_browser_address_input_value_unchecked(
            self.browser_tabs.focused_pane,
            url.clone(),
            window,
            cx,
        );
        self.commit_browser_address(url, cx);
    }

    pub(crate) fn open_gpui_debug_command_action_terminal(
        &mut self,
        title: String,
        command: String,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:CommandPane 2026-06-25-10:29:
        `runMode:"debug"` must match macOS Debug Action behavior: create a normal visible Agents workspace terminal titled `Debug: <Action>` and send the saved command as visible initial input with the Atuin-ignore prefix. Do not reuse command-pane tabs, post command-button run state, write command status files, or hide the wrapper process for debug runs.
        */
        let working_directory = self
            .latest_sidebar_project_snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.in_memory_project_path.as_ref())
            .and_then(|path| path.to_str())
            .map(str::to_string);
        let payload = AgentsTerminalStartupExplicitLaunchPayload {
            working_directory,
            command: None,
            env_vars: Vec::new(),
            initial_input: Some(gpui_debug_command_action_initial_input(&command)),
            wait_after_command: false,
        };
        if payload.validate_launch_strings().is_err() {
            self.dispatch_gpui_app_modal_toast(
                "warning",
                "Action unavailable",
                "Ghostex couldn't prepare the debug Action terminal.",
                cx,
            );
            return;
        }

        let requested_pane_id = self.agents_workspace.focused_pane;
        let Some(session_id) = self
            .agents_workspace
            .add_mounting_session_to_pane(requested_pane_id)
        else {
            self.dispatch_gpui_app_modal_toast(
                "warning",
                "Action unavailable",
                "Ghostex couldn't create a debug Action terminal.",
                cx,
            );
            return;
        };
        if let Some(session) = self
            .agents_workspace
            .terminal_sessions
            .iter_mut()
            .find(|session| session.id == session_id)
        {
            session.title = format!("Debug: {title}");
        }
        let pane_id = self.agents_workspace.focused_pane;
        let runtime_session_id = self
            .agents_terminal_runtime_sessions
            .ensure_runtime_session_id(session_id);
        self.agents_terminal_startup_launch_payload_source
            .insert_explicit_payload_for_startup_key(
                runtime_session_id,
                session_id,
                AgentsTerminalStartupBodySlotId {
                    pane_id,
                    session_id,
                },
                payload,
            );
        self.change_active_mode_with_pane_state(TitlebarMode::Agents, cx);
        self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
        self.scroll_workspace_pane_active_tab(pane_id);
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// Runs an Action in the Commands panel. Its idle tab is asked first whether its shell waits at
    /// an empty prompt: text left there would join the command, and a program the user started
    /// there would get it as input, so then the Action gets a new tab.
    pub(crate) fn open_gpui_command_action_terminal(
        &mut self,
        command_id: String,
        title: String,
        command: String,
        play_completion_sound: bool,
        close_terminal_on_exit: bool,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let idle = self
            .command_pane
            .find_reusable_action_session(&command_id, &title)
            .filter(|(kind, ..)| matches!(kind, CommandPaneActionSessionSelectionKind::Reused))
            .and_then(|(_, _, session_id)| {
                let key = self.command_gxserver_session_key_for_command_tab(session_id)?;
                let run_id = create_gpui_command_action_run_id();
                let status_file = gpui_command_action_status_file_path(session_id);
                let run = gpui_command_action_execution_text_for_current_backend(
                    &command,
                    &run_id,
                    &status_file,
                );
                let text = gpui_command_action_startup_text(&run, &status_file)?;
                Some((session_id, key, run_id, text))
            });
        let Some((session_id, key, run_id, text)) = idle else {
            self.start_gpui_command_action_terminal(
                command_id,
                title,
                command,
                play_completion_sound,
                close_terminal_on_exit,
                ActionTab::Choose,
                window,
                cx,
            );
            return;
        };
        // Before the answer, so that a second click does not start a second run.
        self.begin_titlebar_quick_action_button_cooldown(cx);
        let epoch = self.command_pane_project_epoch;
        cx.spawn_in(window, async move |this, cx| {
            let typed =
                type_at_free_prompt(None, &key.project_id, &key.session_id, text.clone()).await;
            if !matches!(typed, TypedAtPrompt::Typed | TypedAtPrompt::MayHaveArrived) {
                gpui_discard_command_action_startup_text(&text);
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.typed_at_prompt_notice(&typed, cx);
                // The panel may show another project by now, whose Action this is not.
                if this.command_pane_project_epoch != epoch {
                    return;
                }
                let tab = match typed {
                    TypedAtPrompt::Typed | TypedAtPrompt::MayHaveArrived => {
                        ActionTab::Typed(session_id, run_id)
                    }
                    TypedAtPrompt::Busy => ActionTab::New,
                    // Its shell does not run, so it starts anew with the command.
                    TypedAtPrompt::Unknown => ActionTab::Choose,
                    TypedAtPrompt::TurnedDown(_) => return,
                };
                this.start_gpui_command_action_terminal(
                    command_id,
                    title,
                    command,
                    play_completion_sound,
                    close_terminal_on_exit,
                    tab,
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn start_gpui_command_action_terminal(
        &mut self,
        command_id: String,
        title: String,
        command: String,
        play_completion_sound: bool,
        close_terminal_on_exit: bool,
        tab: ActionTab,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Titlebar 2026-06-24-14:24:
        Terminal Actions must create a real command-pane terminal startup path, not run a process from the titlebar. Insert command text only as an explicit launch payload for the newly selected command-pane body slot, use the active project snapshot path only when the sidebar supplied it, and keep run-state success/error feedback tied to the command Action lifecycle rather than titlebar-side command execution.

        CDXC:CommandPane 2026-06-24-23:17:
        Sidebar/titlebar terminal Actions should mirror macOS command-pane startup by using Ghostty's launch command field for the wrapped zsh action process instead of pasting command text as visible initial input. The payload remains process-local and exact-slot keyed; command text is not logged, persisted, inferred from labels, or stored in shell-state JSON.

        CDXC:CommandPane 2026-06-24-23:36:
        Re-running an action should reuse a matching idle command-pane tab instead of multiplying tabs. New or inactive reused tabs receive the wrapped command through the launch-payload boundary; an already mounted reused tab receives the same wrapper through the exact mounted command surface, with status reset driven by the session-state file.

        CDXC:CommandPane 2026-06-24-23:49:
        GPUI command Actions now mirror macOS sidebar button feedback: post `running` for the selected run id immediately, then let the status-file poller post success/error and play the configured action completion sound when the wrapped command exits. The feedback path carries only command id, run id, state, exit code, and sound preference.

        CDXC:CommandPane 2026-06-25-11:47:
        Command Actions open the hidden command pane through the same default-height rule as macOS sidebar Actions. Reset height only when the pane was hidden before selecting or creating the Action-owned tab; visible panes keep their live resize while the run metadata and launch payload update.

        CDXC:CommandPane 2026-06-26-04:59:
        Command-pane Action runs ignore the saved/requested close-on-exit flag at run start so the selected Action tab remains reusable after completion, matching native `runNativeSidebarCommand`. The parsed flag must not enter launch payloads, status files, shell-state JSON, logs, command text, cwd/env, terminal output, or project paths.

        CDXC:CommandPane 2026-06-27-01:45:
        Default terminal Actions select and reveal their command tab but keep the current shell first responder, matching native `focusAfterCreate: false`. Only explicit command-pane focus routes and Debug Actions may transfer typing focus.

        CDXC:CommandPane 2026-06-27-07:54:
        Default terminal Action execution is mutually exclusive like native: mounted idle reuse writes the staged wrapper to the exact current command surface and submits Return without enqueueing startup data, while created or unmounted Action tabs receive an exact-slot launch payload for first mount. Do not use a launch payload as fallback for a mounted reused shell.
        */
        self.prepare_hidden_command_pane_open_height_from_shared_settings(window);
        let mut typed_run = None;
        let mut selection = match tab {
            ActionTab::Choose => self
                .command_pane
                .select_or_create_action_session(command_id.clone(), title.clone()),
            ActionTab::New => self
                .command_pane
                .create_action_session(command_id.clone(), title.clone()),
            ActionTab::Typed(session_id, run_id) => {
                let tabs = self.command_pane.flat_tab_ids();
                let Some((group_id, _)) = tabs.into_iter().find(|(_, id)| *id == session_id) else {
                    return;
                };
                typed_run = Some(run_id);
                self.command_pane.reuse_action_session(
                    CommandPaneActionSessionSelectionKind::Reused,
                    group_id,
                    session_id,
                    command_id.clone(),
                    title.clone(),
                )
            }
        };
        if matches!(
            selection.kind,
            CommandPaneActionSessionSelectionKind::ReusedActive
        ) {
            /*
            CDXC:CommandPane 2026-08-27:
            Re-running an Action whose owner tab is still working restarts it:
            close that tab through the direct tab-close path (which kills the
            gxserver zmx session and the running command with it), then launch
            a fresh run in a replacement tab, replacing the old select-only
            no-op. Spam protection lives at the click source via the titlebar
            quick-action cooldown, not here.
            */
            if self.close_command_pane_tab(selection.group_id, selection.session_id, cx) {
                self.prepare_hidden_command_pane_open_height_from_shared_settings(window);
                selection = self
                    .command_pane
                    .select_or_create_action_session(command_id.clone(), title.clone());
            }
        }
        let group_id = selection.group_id;
        let session_id = selection.session_id;
        /*
        CDXC:CommandPane 2026-09-30 WHY:
        Clicking a quick action while the command pane is collapsed only expanded the pane and never ran the command. Reveal makes the slot count as mounted, but the surface record left over from before the collapse is stale, so the rerun wrote to it (or found nothing to write to) and skipped the launch payload. Judge mounted reuse by whether the slot was on screen before the reveal; a collapsed pane takes the exact-slot launch payload path, which the remount consumes.
        */
        let slot_was_rendered_before_reveal = self
            .command_pane
            .is_current_terminal_body_mount_slot(CommandTerminalBodyMountSlotId {
                group_id,
                session_id,
            });
        self.reveal_command_group_dock(group_id, cx);
        if matches!(
            selection.kind,
            CommandPaneActionSessionSelectionKind::ReusedActive
        ) {
            /*
            CDXC:CommandPane 2026-08-09:
            The still-running owner tab could not be closed (or a second live
            owner claimed the same command id). Never write a second command
            into a process that is still running: select and reveal only.
            */
            self.refresh_sidebar_command_pane_sessions_if_changed(cx);
            self.scroll_command_group_active_tab(group_id);
            self.scroll_focused_command_active_tab();
            self.persist_shell_layout_state();
            cx.notify();
            return;
        }
        let slot_id = CommandTerminalBodyMountSlotId {
            group_id,
            session_id,
        };
        let already_typed = typed_run.is_some();
        let run_id = typed_run.unwrap_or_else(create_gpui_command_action_run_id);
        let action_scope = self.gpui_action_scope_for_command(&command_id);
        if let Some(session) = self.command_pane.session_mut(session_id) {
            session.action_scope = action_scope;
        }
        let status_file_path = gpui_command_action_status_file_path(session_id);
        let execution_text = gpui_command_action_execution_text_for_current_backend(
            &command,
            &run_id,
            &status_file_path,
        );
        let mounted_reuse_surface_available = matches!(
            selection.kind,
            CommandPaneActionSessionSelectionKind::Reused
        ) && slot_was_rendered_before_reveal
            && self.gpui_command_action_mounted_reuse_surface_available(slot_id);
        let startup_text = if already_typed || mounted_reuse_surface_available {
            None
        } else {
            let Some(text) = gpui_command_action_startup_text(&execution_text, &status_file_path)
            else {
                self.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Action unavailable",
                    "Ghostex could not prepare the Action script.",
                    cx,
                );
                return;
            };
            Some(text)
        };
        let delayed_send_cleared = self.clear_gpui_command_delayed_send_timer(session_id);
        let action_started = self.command_pane.mark_action_session_run_started(
            session_id,
            command_id.clone(),
            title,
            run_id.clone(),
            status_file_path.clone(),
            play_completion_sound,
            close_terminal_on_exit,
        );
        if delayed_send_cleared || action_started {
            self.sync_gpui_keep_awake_automation_from_current_settings(cx);
        }
        self.refresh_gpui_command_close_after_done_timer_for_session(session_id, cx);
        self.dispatch_gpui_sidebar_command_run_state(
            &command_id,
            &run_id,
            GpuiSidebarCommandRunState::Running,
        );
        self.refresh_sidebar_command_pane_sessions_if_changed(cx);
        let wrote_to_mounted_reuse = !already_typed
            && mounted_reuse_surface_available
            && self.send_gpui_command_action_script_to_mounted_terminal(
                slot_id,
                &execution_text,
                &status_file_path,
                cx,
            );
        let has_view = self.command_gpui_engine_terminals.contains_key(&session_id);
        if !(already_typed && has_view)
            && gpui_command_action_should_insert_launch_payload(
                selection.kind,
                mounted_reuse_surface_available,
                wrote_to_mounted_reuse,
            )
        {
            let action_title = self
                .command_pane
                .session(session_id)
                .map(|session| session.title.clone())
                .unwrap_or_else(|| COMMAND_PANE_DEFAULT_SESSION_TITLE.to_string());
            self.start_command_terminal_gxserver_attach_for_slot(
                slot_id,
                action_title.clone(),
                startup_text,
                Some(command_id.clone()),
                Some(action_title),
                cx,
            );
        }
        if gpui_command_pane_default_action_should_focus_command_pane() {
            self.focus_command_pane(cx);
            self.request_command_terminal_text_focus_handoff(slot_id);
        }
        self.begin_titlebar_quick_action_button_cooldown(cx);
        self.scroll_command_group_active_tab(group_id);
        self.scroll_focused_command_active_tab();
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// The project Start and Open work in, when another computer has it.
    pub(super) fn view_remote_project_reference(&self) -> Option<GpuiRemoteProjectReference> {
        self.view_project_id()
            .and_then(gpui_remote_project_reference_from_project_id)
    }

    pub(crate) fn active_gpui_remote_project_reference(
        &self,
    ) -> Option<GpuiRemoteProjectReference> {
        gpui_active_project_id_from_snapshot(self.latest_sidebar_project_snapshot.as_ref())
            .and_then(gpui_remote_project_reference_from_project_id)
    }
}
