//! Open, commands and answers for the native Agents Hub.
//!
//! CDXC:AgentLauncher 2026-12-21 WHY:
//! The library (what it lists, file reads and saves, skill modes, adds and fixes) is gxserver's (server/src/agents_hub/), so the phone and the web build show and change the same thing; the app only passes the Hub's calls to gxserver on the background executor and hands the answers back. Agent Sync still runs in-process through the shared ghostex-agent-sync crate, the code `ghostex agent-sync` runs.
//! SEE-ALSO: apps/desktop/src/app/window/agents_hub/ (the window), apps/desktop/src/app/native_app_modal_lifecycle.rs (the shared window path), apps/desktop/src/app/delayed_send/app_modal_sidebar_command/agents_hub.rs (the React bridge arms, dead since the React Hub was deleted).
use crate::app::core::*;
use crate::app::helpers::agents_hub::sync::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::remote::attach::gpui_remote_project_reference_from_project_id;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::helpers::settings_backdrop::*;
use crate::app::model::app_modal_kind::*;
use crate::app::remote_conn::settings_rpc::machine_name;
use crate::app::window::agents_hub::*;
use crate::prelude::*;
use ghostex_gx_core::MachineId;

/// Which Hub a command came from and its answers go to: its own window, or the rail's takeover
/// drawn in the main window's sessions column (claude_web/place.rs `TakeoverPage::AgentsHub`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentsHubTarget {
    Window,
    Takeover,
}

/// Where the Hub opens when nothing asks for another place: the library's Home.
const AGENTS_HUB_FIRST_TAB: AgentsHubTab = AgentsHubTab::Skills;

impl GhostexGpuiApp {
    /// Opens the Hub for the `agentsHub` modal's open message. `initialTab` picks where it opens
    /// (Home when it is missing, see [`AGENTS_HUB_FIRST_TAB`]), `initialSkill` a skill's page, and
    /// `initialAgent` an agent's card under Sharing between agents.
    pub(crate) fn open_gpui_agents_hub_modal(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let initial_tab = message
            .get("initialTab")
            .and_then(serde_json::Value::as_str)
            .and_then(AgentsHubTab::from_id)
            .unwrap_or(AGENTS_HUB_FIRST_TAB);
        let config = AgentsHubModalConfig {
            palette: self.gpui_native_panel_palette(),
            initial_tab,
            initial_skill: message
                .get("initialSkill")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|skill| !skill.is_empty())
                .map(str::to_string),
            initial_skill_path: message
                .get("initialSkillPath")
                .and_then(serde_json::Value::as_str)
                .filter(|path| !path.is_empty())
                .map(str::to_string),
            initial_agent: message
                .get("initialAgent")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|agent| !agent.is_empty())
                .map(str::to_string),
            word_wrap: crate::app::native_docs::storage::read_word_wrap(),
            embedded: false,
            backdrop: None,
        };
        let host: AgentsHubModalHost = self.native_app_modal_host(cx, |app, command, cx| {
            app.handle_gpui_agents_hub_modal_command(command, AgentsHubTarget::Window, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::AgentsHub,
            AGENTS_HUB_MODAL_WIDTH,
            AGENTS_HUB_MODAL_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiAgentsHubModalWindow::new(config, host, window, cx)),
            cx,
        );
    }

    /// The Hub drawn in the sessions column while the rail's Agents Hub takeover is on, made in the
    /// main window the first time it draws (the window's inputs belong to it).
    pub(crate) fn agents_hub_takeover_view(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Entity<GpuiAgentsHubModalWindow> {
        if let Some(view) = self.agents_hub_takeover.clone() {
            return view;
        }
        let config = AgentsHubModalConfig {
            palette: self.gpui_native_panel_palette(),
            initial_tab: AGENTS_HUB_FIRST_TAB,
            initial_skill: None,
            initial_skill_path: None,
            initial_agent: None,
            word_wrap: crate::app::native_docs::storage::read_word_wrap(),
            embedded: true,
            backdrop: Some(SettingsBackdrop::current()),
        };
        let host: AgentsHubModalHost = self.native_app_modal_host(cx, |app, command, cx| {
            app.handle_gpui_agents_hub_modal_command(command, AgentsHubTarget::Takeover, cx);
        });
        let view = cx.new(|cx| GpuiAgentsHubModalWindow::new(config, host, window, cx));
        self.agents_hub_takeover = Some(view.clone());
        view
    }

    /// Runs `update` against the Hub `target` names: its window while it is open, or the
    /// takeover's Hub in the main window.
    fn update_agents_hub<R>(
        &mut self,
        target: AgentsHubTarget,
        cx: &mut gpui::Context<Self>,
        update: impl FnOnce(
            &mut GpuiAgentsHubModalWindow,
            &mut Window,
            &mut gpui::Context<GpuiAgentsHubModalWindow>,
        ) -> R,
    ) -> Option<R> {
        match target {
            AgentsHubTarget::Window => {
                self.update_native_app_modal(GpuiAppModalKind::AgentsHub, cx, update)
            }
            AgentsHubTarget::Takeover => {
                let view = self.agents_hub_takeover.clone()?;
                let main = self.main_window_handle?;
                main.update(cx, |_, window, cx| {
                    view.update(cx, |modal, cx| update(modal, window, cx))
                })
                .ok()
            }
        }
    }

    fn handle_gpui_agents_hub_modal_command(
        &mut self,
        command: AgentsHubModalCommand,
        target: AgentsHubTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        match command {
            AgentsHubModalCommand::Rpc {
                path,
                params,
                request_id,
                machine_id,
            } => match machine_id {
                Some(machine_id) => self.run_gpui_agents_hub_remote_rpc(
                    machine_id, path, params, request_id, target, cx,
                ),
                None => self.run_gpui_agents_hub_rpc(path, params, request_id, target, cx),
            },
            AgentsHubModalCommand::ReadOtherComputer { request_id } => {
                self.read_other_computers_agents_hub(request_id, target, cx);
            }
            AgentsHubModalCommand::NewChat {
                machine_id,
                project_path,
                draft,
            } => self.start_agents_hub_chat(machine_id, &project_path, &draft, cx),
            AgentsHubModalCommand::OpenConnectors => {
                self.open_gpui_settings_tab("connectors", None, cx);
            }
            AgentsHubModalCommand::Toast { tone, title, body } => {
                self.dispatch_gpui_app_modal_toast(tone, &title, &body, cx);
            }
            AgentsHubModalCommand::OpenPath { path } => {
                self.open_gpui_agents_hub_path(path, cx);
            }
            AgentsHubModalCommand::OpenInBuiltInEditor { file_path } => {
                self.open_gpui_agents_hub_file_path_in_built_in_editor(file_path, cx);
            }
            AgentsHubModalCommand::Copied => gpui_play_copy_sound(),
            AgentsHubModalCommand::SetWordWrap { wrap } => {
                self.set_gpui_agents_hub_word_wrap(wrap, cx);
            }
            AgentsHubModalCommand::RequestSyncReport => {
                /*
                CDXC:AgentSync 2026-09-16 WHY:
                Agent Sync scans, plans, and applies through the shared ghostex-agent-sync crate on the background executor, the same code `ghostex agent-sync` runs.
                */
                self.run_gpui_agents_hub_task(
                    target,
                    || SyncReport::from_json(gpui_agent_sync_report_message()),
                    |modal, report, _window, cx| {
                        if let Some(report) = report {
                            modal.receive_sync_report(report, cx);
                        }
                    },
                    cx,
                );
            }
            AgentsHubModalCommand::RequestSyncPlan {
                scope,
                seed_main_from,
                pointer_policy,
            } => {
                self.run_gpui_agents_hub_task(
                    target,
                    move || {
                        SyncPlan::from_json(gpui_agent_sync_plan_message(
                            scope,
                            seed_main_from,
                            pointer_policy,
                        ))
                    },
                    |modal, plan, _window, cx| {
                        if let Some(plan) = plan {
                            modal.receive_sync_plan(plan, cx);
                        }
                    },
                    cx,
                );
            }
            AgentsHubModalCommand::ApplySyncPlan {
                scope,
                groups,
                seed_main_from,
                pointer_policy,
            } => {
                self.run_gpui_agents_hub_task(
                    target,
                    move || {
                        SyncApplyResult::from_json(gpui_agent_sync_apply_message(
                            scope,
                            groups,
                            seed_main_from,
                            pointer_policy,
                        ))
                    },
                    |modal, result, _window, cx| {
                        if let Some(result) = result {
                            modal.receive_sync_apply_result(result, cx);
                        }
                    },
                    cx,
                );
            }
            AgentsHubModalCommand::Close => match target {
                AgentsHubTarget::Window => {
                    if self.native_app_modal_kind() == Some(GpuiAppModalKind::AgentsHub) {
                        self.close_native_app_modal_from_bridge(cx);
                    }
                }
                // The takeover's Hub closes the way its rail icon does.
                AgentsHubTarget::Takeover => {
                    if self.takeover_page_on()
                        == Some(crate::app::claude_web::TakeoverPage::AgentsHub)
                    {
                        self.turn_claude_off(cx);
                    }
                }
            },
        }
    }

    /// The Hub's wrap toggle is the Files view's: a Files view already set up follows it at once
    /// (its toggle needs the main window to rewrap its editors), otherwise the stored choice is
    /// what the Files view reads when it starts.
    fn set_gpui_agents_hub_word_wrap(&mut self, wrap: bool, cx: &mut gpui::Context<Self>) {
        let files_started = self.native_docs.focus.is_some();
        if !files_started {
            self.native_docs.word_wrap = wrap;
            self.native_docs_persist_word_wrap(cx);
            return;
        }
        if self.native_docs.word_wrap == wrap {
            return;
        }
        let Some(main) = self.main_window_handle else {
            return;
        };
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                let _ = app.update(cx, |app, cx| {
                    if app.native_docs.word_wrap != wrap {
                        app.native_docs_toggle_word_wrap(window, cx);
                    }
                });
            });
        });
    }

    /// Runs `task` on the background executor and hands its answer to the open Hub.
    fn run_gpui_agents_hub_task<T: Send + 'static>(
        &mut self,
        target: AgentsHubTarget,
        task: impl FnOnce() -> T + Send + 'static,
        deliver: impl FnOnce(
            &mut GpuiAgentsHubModalWindow,
            T,
            &mut Window,
            &mut gpui::Context<GpuiAgentsHubModalWindow>,
        ) + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let answer = background.spawn(async move { task() }).await;
            let _ = this.update(cx, |app, cx| {
                app.update_agents_hub(
                    target,
                    cx,
                    |modal: &mut GpuiAgentsHubModalWindow, window, cx| {
                        deliver(modal, answer, window, cx)
                    },
                );
            });
        })
        .detach();
    }

    /// One of the Hub's gxserver calls (server/src/agents_hub/), answered back to the Hub that
    /// asked. The library opens on the project the window is on: `/api/readAgentsHub` gets that
    /// project's folder when the Hub names none.
    fn run_gpui_agents_hub_rpc(
        &mut self,
        path: String,
        mut params: serde_json::Value,
        request_id: String,
        target: AgentsHubTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        if path == "/api/readAgentsHub"
            && let Some(map) = params.as_object_mut()
            && !map.contains_key("projectPath")
            && let Some(project) = self.agents_hub_project_path()
        {
            map.insert("projectPath".into(), serde_json::Value::String(project));
        }
        // Reading or adding a skill from GitHub takes longer than a local read.
        let timeout = match path.as_str() {
            "/api/searchAgentsHubSkills"
            | "/api/previewAgentsHubSkill"
            | "/api/addAgentsHubSkill" => std::time::Duration::from_secs(60),
            _ => std::time::Duration::from_secs(20),
        };
        self.run_gpui_agents_hub_task(
            target,
            move || gpui_gxserver_rpc_result_waiting_out_restart(&path, &params, timeout),
            move |modal, result, window, cx| modal.receive_rpc(&request_id, result, window, cx),
            cx,
        );
    }

    /// One of the Hub's gxserver calls on another computer.
    fn run_gpui_agents_hub_remote_rpc(
        &mut self,
        machine_id: String,
        path: String,
        params: serde_json::Value,
        request_id: String,
        target: AgentsHubTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        let connection = self.gpui_remote_gxserver_request_target(&machine_id);
        self.run_gpui_agents_hub_task(
            target,
            move || {
                let name = machine_name(&machine_id);
                let Some(connection) = connection else {
                    return Err(format!("{name} is not connected. Connect to it first."));
                };
                gpui_remote_gxserver_rpc_result(
                    &connection,
                    &path,
                    &params,
                    std::time::Duration::from_secs(20),
                )
            },
            move |modal, result, window, cx| modal.receive_rpc(&request_id, result, window, cx),
            cx,
        );
    }

    /// What needs attention in the open project when it is on another computer (`HubElsewhere`).
    fn read_other_computers_agents_hub(
        &mut self,
        request_id: String,
        target: AgentsHubTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        let asked = self
            .view_project_id()
            .and_then(gpui_remote_project_reference_from_project_id)
            .and_then(|project| {
                let connection =
                    self.gpui_remote_gxserver_request_target(&project.remote_machine_id)?;
                let machine = MachineId::Remote(project.remote_machine_id.clone());
                let path = self
                    .gx_store
                    .core
                    .presentation()
                    .loaded(&machine)?
                    .projects()
                    .iter()
                    .find(|row| row.project_id == project.project_id)?
                    .path
                    .clone()?;
                Some((project.remote_machine_id, connection, path))
            });
        self.run_gpui_agents_hub_task(
            target,
            move || {
                let Some((machine_id, connection, path)) = asked else {
                    return Ok(serde_json::Value::Null);
                };
                let answer = gpui_remote_gxserver_rpc_result(
                    &connection,
                    "/api/readAgentsHub",
                    &serde_json::json!({ "projectPath": path }),
                    std::time::Duration::from_secs(20),
                )?;
                Ok(serde_json::json!({
                    "place": {
                        "machineName": machine_name(&machine_id),
                        "machineId": machine_id,
                        "projectPath": path,
                    },
                    "attention": answer["attention"],
                }))
            },
            move |modal, result, window, cx| modal.receive_rpc(&request_id, result, window, cx),
            cx,
        );
    }

    /// A new chat with the default prompt agent in the project at `project_path`, with `draft` in
    /// its chat box; only the person's Enter sends it. The Hub steps aside for it.
    fn start_agents_hub_chat(
        &mut self,
        machine_id: Option<String>,
        project_path: &str,
        draft: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = machine_id
            .clone()
            .map_or(MachineId::Local, MachineId::Remote);
        let project_id = self
            .gx_store
            .core
            .presentation()
            .loaded(&machine)
            .and_then(|loaded| {
                loaded.projects().iter().find(|project| {
                    project
                        .path
                        .as_deref()
                        .is_some_and(|path| Path::new(path) == Path::new(project_path))
                })
            })
            .map(|project| project.project_id.clone());
        let Some(project_id) = project_id else {
            self.dispatch_gpui_app_modal_toast(
                "warning",
                "Couldn't start a chat",
                "This project isn't in the sidebar any more. Add it again, then try once more.",
                cx,
            );
            return;
        };
        let agent_id = self.default_prompt_agent_id();
        let group_id = crate::app::gx_store::unified_new_session::group_id_of(
            machine_id
                .as_deref()
                .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID),
            &project_id,
        );
        self.close_gpui_agents_hub_for_navigation(cx);
        self.gx_store_request_agent_launch_with_draft(
            &agent_id,
            Some(&group_id),
            None,
            Some(draft),
            cx,
        );
    }

    /// The active project's folder on this computer, when there is one. A project of another
    /// computer has none, also when a folder of the same path exists here.
    fn agents_hub_project_path(&self) -> Option<String> {
        if self
            .view_project_id()
            .and_then(gpui_remote_project_reference_from_project_id)
            .is_some()
        {
            return None;
        }
        self.view_project_snapshot()
            .filter(|snapshot| !snapshot.is_quick_projectless)
            .and_then(|snapshot| snapshot.in_memory_project_path.clone())
            .filter(|path| path.is_dir())
            .map(|path| path.to_string_lossy().to_string())
    }

    /// The Hub steps aside before "Open in built-in editor" moves to the Code view: the native
    /// Hub when it is open, else the React modal window.
    pub(crate) fn close_gpui_agents_hub_for_navigation(&mut self, cx: &mut gpui::Context<Self>) {
        // The takeover's Hub steps aside the way its rail icon closes it.
        if self.takeover_page_on() == Some(crate::app::claude_web::TakeoverPage::AgentsHub) {
            self.turn_claude_off(cx);
        }
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::AgentsHub) {
            self.close_native_app_modal_from_bridge(cx);
            return;
        }
        self.close_gpui_app_modal_window_and_restore_command_focus(cx);
    }
}
