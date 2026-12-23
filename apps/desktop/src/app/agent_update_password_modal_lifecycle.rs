//! Open and close for the password popup of an agent CLI update that needs sudo, shared by the
//! desktop and the GPUI web build (symlinked there). A computer whose Ghostex or sudo can't take the
//! password from the popup gets the terminal that asks for it instead
//! (gx_store/create/shown_command_terminal.rs).
//! SEE-ALSO: apps/desktop/src/app/window/agent_update_password_modal.rs (the dialog and its gxserver
//! calls), server/src/agent_cli/password_prompt.rs (CDXC:Updates 2026-12-22, the user's decision).
use crate::app::window::*;
use crate::*;
use std::sync::Mutex;

/// Update all asks one computer after the other: the popups still to open (`machine_id`, agent ids).
static WAITING: Mutex<Vec<(Option<String>, Vec<String>)>> = Mutex::new(Vec::new());

fn waiting() -> std::sync::MutexGuard<'static, Vec<(Option<String>, Vec<String>)>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

impl GhostexGpuiApp {
    /// Opens the popup for each computer's agents, one at a time. Popups still waiting from an
    /// earlier click are dropped: the newest click is what the user wants now.
    pub(crate) fn open_agent_update_password_popups(
        &mut self,
        by_computer: Vec<(Option<String>, Vec<String>)>,
        cx: &mut gpui::Context<Self>,
    ) {
        *waiting() = by_computer;
        self.open_next_agent_update_password_popup(cx);
    }

    fn open_next_agent_update_password_popup(&mut self, cx: &mut gpui::Context<Self>) {
        let next = {
            let mut waiting = waiting();
            (!waiting.is_empty()).then(|| waiting.remove(0))
        };
        let Some((machine_id, agent_ids)) = next else {
            return;
        };
        let remote = match machine_id.as_deref() {
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    self.gx_store_create_toast(
                        "warning",
                        "Could not start the update",
                        Some("That computer is not connected."),
                        cx,
                    );
                    self.open_next_agent_update_password_popup(cx);
                    return;
                }
            },
            None => None,
        };
        let config = AgentUpdatePasswordConfig {
            agent_ids: agent_ids.clone(),
            remote,
            palette: self.gpui_native_dialog_palette(),
        };
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.agent_update_password_command(command, machine_id.clone(), &agent_ids, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::AgentUpdatePassword,
            AGENT_UPDATE_PASSWORD_MODAL_WIDTH,
            AGENT_UPDATE_PASSWORD_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiAgentUpdatePasswordModalWindow::new(config, host, window, cx))
            },
            cx,
        );
    }

    /// Settings would cover the terminal that opens. Docs, which has the same slot, stays: the update
    /// wasn't started from it, and closing it loses the page and search the user had open.
    fn close_settings_over_terminal(&mut self, cx: &mut gpui::Context<Self>) {
        let docs = self
            .settings_window
            .as_ref()
            .is_some_and(|modal| modal.kind == GpuiAppModalKind::Docs);
        if !docs {
            self.remove_settings_window(cx);
        }
    }

    fn agent_update_password_command(
        &mut self,
        command: AgentUpdatePasswordCommand,
        machine_id: Option<String>,
        agent_ids: &[String],
        cx: &mut gpui::Context<Self>,
    ) {
        match command {
            // The rows of Updates follow it; a page has no Updates list of its own.
            AgentUpdatePasswordCommand::Updating(ids) => {
                #[cfg(not(ghostex_web))]
                self.password_popup_updating(machine_id.as_deref(), &ids, cx);
                #[cfg(ghostex_web)]
                let _ = ids;
            }
            AgentUpdatePasswordCommand::Ended => {
                #[cfg(not(ghostex_web))]
                self.password_popup_ended(machine_id.as_deref(), cx);
            }
            AgentUpdatePasswordCommand::OpenTerminal => {
                self.release_native_app_modal_window(GpuiAppModalKind::AgentUpdatePassword, cx);
                self.close_settings_over_terminal(cx);
                let command_id = format!("agentSystemUpdate:{}", agent_ids.join(","));
                self.gx_store_open_shown_command_terminal_now(machine_id, command_id, None, cx);
                self.open_next_agent_update_password_popup(cx);
            }
            AgentUpdatePasswordCommand::OpenSwitch(agent_id) => {
                self.release_native_app_modal_window(GpuiAppModalKind::AgentUpdatePassword, cx);
                self.close_settings_over_terminal(cx);
                let command_id = format!("agentSwitchInstall:{agent_id}");
                self.gx_store_open_shown_command_terminal_now(machine_id, command_id, None, cx);
                self.open_next_agent_update_password_popup(cx);
            }
            AgentUpdatePasswordCommand::Closed { running } => {
                self.release_native_app_modal_window(GpuiAppModalKind::AgentUpdatePassword, cx);
                #[cfg(not(ghostex_web))]
                self.password_popup_left_running(machine_id.as_deref(), &running);
                #[cfg(ghostex_web)]
                let _ = running;
                self.open_next_agent_update_password_popup(cx);
            }
        }
    }
}
