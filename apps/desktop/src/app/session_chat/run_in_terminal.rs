//! A chat's Run in terminal and Paste in terminal: the command a reply showed, run (Enter pressed)
//! or only typed, in a terminal of the Commands panel.
//!
//! CDXC:SessionChat 2026-10-24 DECISION: User: "please make clicking on the floating terminal button that we added add that command to a terminal in the commands panel not a new terminal session in the sidebar". Run and Paste in terminal type into the bottom Commands panel's terminal: its focused plain terminal tab when that is idle (not an Action's tab, not running something), else another idle plain tab, else a new tab (free_prompt.rs says what is idle); the panel opens and that tab takes focus. Supersedes the earlier new sidebar terminal session. The chat's own terminal never gets the command, where the agent would read it as a prompt. A session outside the project the Commands panel belongs to (the window's active project) keeps the new terminal session in its own folder (`gx_store/create/command_terminal.rs`).
//! SEE-ALSO: packages/gx-chat-core/src/transcript/run_command.rs decides which commands qualify and what runs; `ghostex run-in-terminal` (server/src/ghostex_cli/run_in_terminal.rs) types into the same Commands panel terminal for the phone.

use ghostex_gx_core::{MachineId, ProjectKey, SessionKey};
use gpui::{Task, Window};

use super::free_prompt::{TypedAtPrompt, type_at_free_prompt};
use crate::app::model::*;
use crate::*;

/// A second press of Run in terminal this soon after the first is not meant.
const PRESSED_TWICE: std::time::Duration = std::time::Duration::from_secs(2);

/// A chat's command for a terminal. `submit` presses Enter after it.
#[derive(Clone, PartialEq)]
pub(crate) struct ChatCommand {
    chat: SessionKey,
    command: String,
    submit: bool,
}

impl GhostexGpuiApp {
    pub(crate) fn run_session_chat_command_in_terminal(
        &mut self,
        session_id: TerminalSessionId,
        command: &str,
        submit: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = match self.workspace_terminal_key_for_shell_session(session_id) {
            Some(GpuiWorkspaceTerminalSessionKey::Local(key)) => {
                SessionKey::local(key.project_id, key.session_id)
            }
            Some(GpuiWorkspaceTerminalSessionKey::Remote(key)) => {
                SessionKey::remote(key.remote_machine_id, key.project_id, key.session_id)
            }
            None => {
                self.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Could not run the command",
                    "Open the chat's terminal first, then try again.",
                    cx,
                );
                return;
            }
        };
        // The second press would find the first one's terminal busy and run it again in another.
        let pressed = ChatCommand {
            chat: session.clone(),
            command: command.to_string(),
            submit,
        };
        if self.chat_commands.contains(&pressed) {
            return;
        }
        self.chat_commands.push(pressed.clone());
        let sent = self.send_session_chat_command(session, command.to_string(), submit, window, cx);
        cx.spawn(async move |this, cx| {
            let moment = cx.background_executor().timer(PRESSED_TWICE);
            sent.await;
            moment.await;
            let _ = this.update(cx, |this, _| {
                this.chat_commands.retain(|sent| *sent != pressed);
            });
        })
        .detach();
    }

    fn send_session_chat_command(
        &mut self,
        session: SessionKey,
        command: String,
        submit: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Task<()> {
        let cwd = self
            .gx_store
            .core
            .presentation()
            .session(&session)
            .and_then(|row| row.cwd.clone());
        // Flow has no Commands panel: there the terminal is a pane beside the chat.
        if self.islands_on() {
            return self.islands_run_chat_command(session, cwd, command, submit, cx);
        }
        let project = ProjectKey {
            machine: session.machine.clone(),
            project_id: session.project_id.clone(),
        };
        if !self.command_pane_belongs_to_session_project(&session) {
            return self.gx_store_create_command_terminal(project, cwd, command, submit, cx);
        }
        let epoch = self.command_pane_project_epoch;
        let tabs = self.idle_command_pane_terminals();
        cx.spawn_in(window, async move |this, cx| {
            let enter = if submit { "\r" } else { "" };
            for tab in tabs {
                let key = this.update(cx, |this, _| {
                    this.command_gxserver_session_key_for_command_tab(tab.session_id)
                });
                // A tab with no session behind it yet is a new terminal, with nothing at its prompt.
                let Ok(Some(key)) = key else {
                    let fresh = this.update_in(cx, |this, window, cx| {
                        this.command_pane_project_epoch == epoch
                            && this.start_chat_command_in_new_tab(tab, &command, submit, window, cx)
                    });
                    if fresh.unwrap_or(true) {
                        return;
                    }
                    continue;
                };
                let text = format!("{command}{enter}");
                let typed = type_at_free_prompt(None, &key.project_id, &key.session_id, text).await;
                if matches!(typed, TypedAtPrompt::Busy | TypedAtPrompt::Unknown) {
                    continue;
                }
                let _ = this.update_in(cx, |this, window, cx| {
                    // The panel may show another project by now.
                    if !matches!(typed, TypedAtPrompt::TurnedDown(_))
                        && this.command_pane_project_epoch == epoch
                    {
                        this.show_command_pane_tab(tab, window, cx);
                    }
                    this.typed_at_prompt_notice(&typed, cx);
                });
                return;
            }
            let made = this.update_in(cx, |this, window, cx| {
                if this.command_pane_project_epoch != epoch {
                    return Some(
                        this.gx_store_create_command_terminal(project, cwd, command, submit, cx),
                    );
                }
                let target_group = this.command_pane.bottom_dock_target_group();
                let (group_id, session_id) = this.command_pane.add_new_session(target_group)?;
                let tab = CommandTerminalBodyMountSlotId {
                    group_id,
                    session_id,
                };
                this.start_chat_command_in_new_tab(tab, &command, submit, window, cx);
                None
            });
            if let Ok(Some(made)) = made {
                made.await;
            }
        })
    }

    /// Whether the Commands panel shown now is the session's project's: the panel follows the
    /// window's active project, on this computer or a remote one.
    fn command_pane_belongs_to_session_project(&self, session: &SessionKey) -> bool {
        let remote = self.active_gpui_remote_project_reference();
        match &session.machine {
            MachineId::Local => {
                remote.is_none()
                    && gpui_active_project_id_from_snapshot(
                        self.latest_sidebar_project_snapshot.as_ref(),
                    ) == Some(session.project_id.as_str())
            }
            MachineId::Remote(machine_id) => remote.is_some_and(|remote| {
                remote.remote_machine_id == *machine_id && remote.project_id == session.project_id
            }),
        }
    }

    /// The Commands panel tabs a command may go to, the best one first: the focused group's active
    /// tab, the active tabs of the other groups, then the rest. Only plain terminals of the bottom
    /// panel that are not known to be busy.
    fn idle_command_pane_terminals(&self) -> Vec<CommandTerminalBodyMountSlotId> {
        let idle = |group_id: CommandPaneGroupId, session_id: CommandSessionId| {
            self.command_pane.dock_for_group(group_id) == Some(CommandPaneDock::Panel)
                && self
                    .command_pane
                    .session(session_id)
                    .is_some_and(|session| {
                        session.action_command_id.is_none()
                            && session.remote_action_session.is_none()
                            && session.activity != CommandTerminalActivity::Working
                            && !session.is_sleeping
                            && !session.delayed_send_active
                    })
        };
        let active = self
            .command_pane
            .group_order()
            .into_iter()
            .filter_map(|group_id| {
                let group = self.command_pane.find_leaf(group_id)?;
                Some((group_id, group.tab_group.active_session_id()?))
            });
        let mut tabs = Vec::new();
        for (group_id, session_id) in self
            .command_pane
            .focused_group_active_session_id()
            .into_iter()
            .chain(active)
            .chain(self.command_pane.flat_tab_ids())
        {
            let tab = CommandTerminalBodyMountSlotId {
                group_id,
                session_id,
            };
            if idle(group_id, session_id) && !tabs.contains(&tab) {
                tabs.push(tab);
            }
        }
        tabs
    }

    /// Starts the terminal of a tab that has none yet with `command`, and shows it. False when one
    /// is already starting there. Run hands the command over as the new session's startup command;
    /// Paste types it at the new shell's prompt (CDXC:SessionChat 2026-12-03 in
    /// `gpui_type_at_new_shell_prompt`).
    fn start_chat_command_in_new_tab(
        &mut self,
        tab: CommandTerminalBodyMountSlotId,
        command: &str,
        submit: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self
            .command_gxserver_attach_pending
            .contains(&tab.session_id)
            || self
                .command_gpui_engine_terminals
                .contains_key(&tab.session_id)
        {
            return false;
        }
        let Some(title) = self
            .command_pane
            .session(tab.session_id)
            .map(|session| session.title.clone())
        else {
            return false;
        };
        if submit {
            self.start_command_terminal_gxserver_attach_for_slot(
                tab,
                title,
                Some(format!("{command}\r")),
                None,
                None,
                cx,
            );
        } else {
            self.start_new_command_terminal_typing_for_slot(tab, title, command.to_string(), cx);
        }
        self.show_command_pane_tab(tab, window, cx);
        true
    }

    /// Opens the panel on a tab and gives its terminal the focus.
    fn show_command_pane_tab(
        &mut self,
        tab: CommandTerminalBodyMountSlotId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.command_pane.session(tab.session_id).is_none() {
            return;
        }
        if !self.command_pane.is_expanded() {
            self.prepare_hidden_command_pane_open_height_from_shared_settings(window);
        }
        self.command_pane
            .select_session_in_group(tab.group_id, tab.session_id);
        if !self.command_pane.is_expanded() {
            self.open_command_pane_from_shared_settings(window, cx);
        }
        self.command_pane
            .acknowledge_attention_for_focused_session_activation();
        self.focus_command_pane(cx);
        self.request_command_terminal_text_focus_handoff(tab);
        self.scroll_focused_command_active_tab();
        self.persist_shell_layout_state();
        self.refresh_sidebar_command_pane_sessions_if_changed(cx);
        cx.notify();
    }
}
