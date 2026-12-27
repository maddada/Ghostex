//! Open, first-run gating, commands and answers for the native Onboarding.
//!
//! CDXC:Onboarding 2026-09-28 WHY:
//! The React onboarding posted bridge messages (`updateSettings`, `installAgentHooks`,
//! `pickFirstLaunchProjectFolder`, `firstLaunchCreateProjectSession`, `completeFirstLaunchSetup`,
//! ...) through the modal host and read `agentHookStatus` / `ghostexCliStatus` /
//! `settingsActionStatus` back as `sidebarState` JSON; its agent CLI rows called gxserver's
//! `/api/agentCliMaintenance` over HTTP. The native window sends `OnboardingCommand`s that call the
//! same Rust functions directly, and the same status payloads are handed to it as they are
//! produced, so first run no longer needs CEF at all.
//! SEE-ALSO: apps/desktop/src/app/window/onboarding/ (the window), apps/desktop/src/app/modals/modal_window.rs (`open_gpui_first_launch_setup_with_sidebar_state`, `complete_first_launch_setup`), apps/desktop/src/app/os_integration/first_run_onboarding.rs (the first-run pass), apps/desktop/src/app/native_app_modal_lifecycle.rs (the shared window path).
use crate::app::helpers::sidebar::settings_messages_and_width::gpui_app_modal_sidebar_state_message_for_active_project_id;
use crate::app::helpers::*;
use crate::app::window::onboarding::{
    AIR_START_HEIGHT, AIR_START_WIDTH, AgentCliRequest, FinishTarget, GpuiOnboardingWindow,
    ONBOARDING_MODAL_HEIGHT, ONBOARDING_MODAL_WIDTH, OnboardingCommand, OnboardingConfig,
    OnboardingHost, OnboardingSettings, SetupProgress,
};
use crate::*;
use std::collections::HashSet;
use std::time::Duration;

const KIND: GpuiAppModalKind = GpuiAppModalKind::Onboarding;

/// The settings the onboarding shows.
pub(crate) fn gpui_onboarding_settings() -> OnboardingSettings {
    let snapshot = shared_settings::shared_sidebar_settings_snapshot();
    OnboardingSettings::from_object(snapshot.object())
}

pub(crate) fn sidebar_state_has_projects(state: &serde_json::Value) -> bool {
    state
        .get("hud")
        .and_then(|hud| hud.get("projectSettingsProjects"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|projects| !projects.is_empty())
}

fn save_setup_progress(progress: Option<SetupProgress>) {
    update_gpui_first_run_onboarding_state(|state| {
        if progress.is_none() {
            state.complete_setup();
        } else if !state.first_launch_setup_complete {
            state.setup_progress = progress;
        }
    });
}

impl GhostexGpuiApp {
    /// CDXC:Onboarding 2026-10-16 WHY:
    /// The onboarding opened at a fixed 1400x788, so on a 1366x768 screen (Windows issue #237) its top edge and the Ghostex lockup sat above the screen and its footer row reached under the taskbar. It now shrinks, keeping its shape, to the room around the main window's centre on that display; the stage scales to whatever window it gets.
    fn gpui_onboarding_window_size(
        &self,
        (width, height): (f32, f32),
        cx: &gpui::App,
    ) -> (f32, f32) {
        let (fit_width, fit_height) = self
            .gpui_native_modal_size_on_screen(gpui::size(gpui::px(width), gpui::px(height)), cx);
        let scale = (fit_width / width).min(fit_height / height).min(1.0);
        (width * scale, height * scale)
    }

    /// Gx Air's first start (window/onboarding/air.rs), in setup's window.
    pub(crate) fn open_gx_air_first_start(&mut self, cx: &mut gpui::Context<Self>) {
        self.show_gpui_onboarding(
            None,
            false,
            false,
            Some(crate::app::gx_air::draw_first_start_face),
            cx,
        );
    }

    /// Opens the onboarding for the `onboarding` modal's open message (`firstRun` marks the
    /// automatic first-run open).
    pub(crate) fn open_gpui_onboarding_modal(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let first_run = message.get("firstRun").and_then(serde_json::Value::as_bool) == Some(true);
        let has_projects = message
            .get("latestSidebarStateMessage")
            .is_some_and(sidebar_state_has_projects);
        let resume = if first_run {
            let state = load_gpui_first_run_onboarding_state();
            if state.first_launch_setup_complete {
                return;
            }
            state.setup_progress
        } else {
            None
        };
        self.show_gpui_onboarding(resume, first_run, has_projects, None, cx);
    }

    fn show_gpui_onboarding(
        &mut self,
        resume: Option<SetupProgress>,
        first_run: bool,
        has_projects: bool,
        air: Option<crate::app::window::onboarding::DrawAirFace>,
        cx: &mut gpui::Context<Self>,
    ) {
        let size = match air {
            Some(_) => (AIR_START_WIDTH, AIR_START_HEIGHT),
            None => (ONBOARDING_MODAL_WIDTH, ONBOARDING_MODAL_HEIGHT),
        };
        let config = OnboardingConfig {
            resume,
            save_progress: first_run.then_some(save_setup_progress),
            first_run,
            has_projects,
            settings: gpui_onboarding_settings(),
            palette: self.gpui_native_modal_palette(),
            cli_available: true,
            background_notice: first_run && cfg!(target_os = "macos"),
            macos_permissions: cfg!(target_os = "macos"),
            video_popup: cfg!(any(target_os = "macos", target_os = "windows")),
            done_keys: crate::app::window::onboarding::DONE_KEY_ACTIONS
                .iter()
                .map(|(action, _)| crate::app::hotkeys::gpui_configured_hotkey_label(action))
                .collect(),
            air,
        };
        let host: OnboardingHost = self.native_app_modal_host(cx, |app, command, cx| {
            app.handle_gpui_onboarding_command(command, cx);
        });
        let main_window_native_view = self.parent_ns_view;
        let (width, height) = self.gpui_onboarding_window_size(size, cx);
        self.open_native_app_modal(
            KIND,
            width,
            height,
            move |window, cx| {
                /*
                CDXC:Onboarding 2026-09-15 DECISION:
                User: "the modal must stay on top of the main ghostex app and centered on top of it".
                The onboarding window is a child of the main window so it never drops behind the workspace and follows it when it moves.
                */
                attach_gpui_app_modal_window_to_main_window(window, main_window_native_view);
                let view = cx.new(|cx| GpuiOnboardingWindow::new(config, host, window, cx));
                let guard = view.clone();
                // A native close finishes setup once a project exists; before that it leaves setup
                // unfinished and opens Add Project (`GpuiOnboardingWindow::close_from_chrome`).
                window.on_window_should_close(cx, move |_window, cx| {
                    guard.update(cx, |view, cx| view.close_from_chrome(cx));
                    false
                });
                view
            },
            cx,
        );
    }

    /// Whether the open onboarding knows of a project (false when it is not open).
    pub(crate) fn gpui_onboarding_has_projects(&self, cx: &gpui::App) -> bool {
        self.native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == KIND)
            .and_then(|modal| modal.view.clone().downcast::<GpuiOnboardingWindow>().ok())
            .is_some_and(|view| view.read(cx).has_projects())
    }

    /// CDXC:Onboarding 2026-10-28 WHY:
    /// The onboarding opened with the appearance of that moment, which on Linux is before the
    /// desktop portal has answered (GPUI starts as Light), while the main app turned dark a moment
    /// later. The appearance poll pushes every change to the open onboarding, which takes the
    /// modal palette of the new appearance.
    pub(crate) fn sync_gpui_onboarding_system_appearance(
        &mut self,
        _system_light: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.refresh_gpui_onboarding_palette(cx);
    }

    /// CDXC:Onboarding 2026-12-10 WHY:
    /// The setup window took a new palette only when the computer's appearance changed, so picking
    /// Light (or a theme) on the Look screen repainted the app behind it while setup's own card
    /// stayed dark grey (13.0.0 release smoke). Every saved look change repaints it too
    /// (`refresh_open_gpui_app_modals_after_settings_change`), its window frame included.
    pub(crate) fn refresh_gpui_onboarding_palette(&mut self, cx: &mut gpui::Context<Self>) {
        let palette = self.gpui_native_modal_palette();
        if self.update_gpui_onboarding(cx, move |view, cx| view.set_palette(palette, cx)) {
            self.refresh_native_app_modal_frame_palette(KIND, cx);
        }
    }

    pub(crate) fn show_gpui_onboarding_app_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let (level, title, description) = (
            level.to_string(),
            title.to_string(),
            description.to_string(),
        );
        self.update_gpui_onboarding(cx, move |view, cx| {
            view.receive_app_toast(&level, &title, &description, cx)
        });
    }

    /// Closes the onboarding window.
    pub(crate) fn close_gpui_onboarding_window(&mut self, cx: &mut gpui::Context<Self>) {
        crate::app::onboarding_wrap_up::forget_onboarding_hidden_for_settings();
        self.close_native_app_modal_from_bridge(cx);
    }

    /// A failed setup step's card in the onboarding (`dispatch_gpui_setup_failure`).
    pub(crate) fn show_gpui_onboarding_setup_failure(
        &mut self,
        title: &str,
        reason: &str,
        details: Option<String>,
        retry: Option<&'static str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let (title, reason) = (title.to_string(), reason.to_string());
        self.update_gpui_onboarding(cx, move |view, cx| {
            view.receive_setup_failure(&title, &reason, details, retry, cx)
        });
    }

    pub(crate) fn update_gpui_onboarding(
        &mut self,
        cx: &mut gpui::Context<Self>,
        update: impl FnOnce(&mut GpuiOnboardingWindow, &mut gpui::Context<GpuiOnboardingWindow>),
    ) -> bool {
        self.update_native_app_modal(KIND, cx, |view: &mut GpuiOnboardingWindow, _window, cx| {
            update(view, cx)
        })
        .is_some()
    }

    fn handle_gpui_onboarding_command(
        &mut self,
        command: OnboardingCommand,
        cx: &mut gpui::Context<Self>,
    ) {
        match command {
            OnboardingCommand::UpdateSettings(patch) => {
                // A synced preference can arrive between Next and this deferred write.
                if patch.contains_key("sessionTitleGenerationAgent")
                    && gpui_onboarding_settings().quick_tasks_explicit
                {
                    return;
                }
                self.handle_gpui_app_modal_update_settings_patch_message(
                    &serde_json::json!({
                        "patch": patch,
                        "source": "firstLaunch:preferences",
                    }),
                    cx,
                );
                let settings = gpui_onboarding_settings();
                self.update_gpui_onboarding(cx, |view, cx| view.receive_settings(settings, cx));
            }
            OnboardingCommand::ReadProjects => {
                let active_project_id = self.gpui_app_modal_active_project_id();
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let has_projects = background
                        .spawn(async move {
                            sidebar_state_has_projects(
                                &gpui_app_modal_sidebar_state_message_for_active_project_id(
                                    active_project_id.as_deref(),
                                ),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.update_gpui_onboarding(cx, |view, cx| {
                            view.receive_has_projects(has_projects, cx)
                        });
                    });
                })
                .detach();
            }
            OnboardingCommand::RescanAgents => {
                self.run_gpui_progressive_agent_hook_status_task(None, cx);
            }
            OnboardingCommand::ReadAgentRoster => {
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let answer = background
                        .spawn(async move {
                            // At first launch gxserver may still be starting.
                            gpui_gxserver_rpc_result_waiting_out_restart(
                                "/api/readSidebarHud",
                                &serde_json::json!({ "includeAgentRoster": true }),
                                Duration::from_secs(15),
                            )
                            .ok()
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.update_gpui_onboarding(cx, |view, cx| {
                            view.receive_agent_roster(answer, cx)
                        });
                    });
                })
                .detach();
            }
            OnboardingCommand::InstallAgentHooks(agent_ids) => {
                let agent_ids: HashSet<String> = agent_ids.into_iter().collect();
                self.run_gpui_app_modal_sidebar_status_task(
                    move || {
                        gpui_agent_hook_status_message(
                            "/api/installAgentHooks",
                            Some(agent_ids),
                            "Agent hook install failed.",
                        )
                    },
                    cx,
                );
            }
            // CDXC:Onboarding 2026-12-09 WHY: the picked agents are turned on for new chats the way
            // Settings > Agents turns one on, so a computer that had one off still opens a chat
            // with it (the Discord report behind the v2 brief).
            OnboardingCommand::EnableAgents(agent_ids) => {
                cx.background_executor()
                    .spawn(async move {
                        let _ = gpui_apply_sidebar_agent_metadata_write(
                            GpuiSidebarAgentMetadataWrite::SetEnabled {
                                agent_ids,
                                enabled: true,
                            },
                            None,
                        );
                    })
                    .detach();
            }
            OnboardingCommand::DisableAgents(agent_ids) => {
                cx.background_executor()
                    .spawn(async move {
                        let _ = gpui_apply_sidebar_agent_metadata_write(
                            GpuiSidebarAgentMetadataWrite::SetEnabled {
                                agent_ids,
                                enabled: false,
                            },
                            None,
                        );
                    })
                    .detach();
            }
            OnboardingCommand::OpenAccounts => {
                self.open_app_modal_from_bridge(
                    serde_json::json!({
                        "type": "open",
                        "modal": "settings",
                        "initialTab": "accounts",
                    }),
                    cx,
                );
            }
            OnboardingCommand::OpenExternalUrl(url) => {
                if let Err(error) = gpui_open_external_http_url(url.trim()) {
                    self.show_gpui_onboarding_app_toast(
                        "error",
                        "Couldn't open your web browser",
                        &error,
                        cx,
                    );
                }
            }
            OnboardingCommand::OpenShownCommandTerminal(command_id) => {
                self.gx_store_open_shown_command_terminal(None, command_id, None, cx);
            }
            OnboardingCommand::MakeFirstProject(first) => {
                self.gx_air_make_first_project(first, cx);
            }
            OnboardingCommand::ConnectComputer => {
                self.close_gpui_onboarding_window(cx);
                self.open_app_modal_from_bridge(
                    serde_json::json!({
                        "type": "open",
                        "modal": "remoteSetup",
                        "device": "computer",
                    }),
                    cx,
                );
            }
            // Gx Air has its own + for a project.
            OnboardingCommand::Leave if self.gx_air_on() => self.close_gpui_onboarding_window(cx),
            OnboardingCommand::Leave => {
                self.close_gpui_onboarding_window(cx);
                self.open_app_modal_from_bridge(GpuiAppModalKind::AddProject.open_message(), cx);
            }
            OnboardingCommand::Finish(target) => {
                let has_projects = self.gpui_onboarding_has_projects(cx);
                self.complete_first_launch_setup();
                self.close_gpui_onboarding_window(cx);
                // How Ghostex works (onboarding_wrap_up.rs).
                crate::app::onboarding_wrap_up::queue_onboarding_wrap_up();
                // The picked agent is the one new chats start with, wherever the last pick was
                // (CDXC:Onboarding 2026-12-09 in window/onboarding/pick.rs).
                let agent_id = gpui_onboarding_settings().default_agent_id;
                self.gx_store_remember_agent_pick(&agent_id, None, cx);
                match target {
                    // CDXC:Onboarding 2026-12-06 (DECISION in window/onboarding/finish_step.rs):
                    // Start chatting lands in a live Native Chat even when Main Hub already
                    // exists. It opens once the main window has focus again, so the composer the
                    // launch focuses is the one the user types into.
                    FinishTarget::Chat(agent_id) if has_projects => {
                        self.islands_expect_chat();
                        self.defer_in_main_window(cx, move |app, _window, cx| {
                            app.launch_agent_in_group(agent_id, None, None, None, false, cx);
                        });
                    }
                    FinishTarget::None | FinishTarget::Chat(_) => {
                        // CDXC:Onboarding 2026-11-11 WHY: setup never asks for a folder, so it can end with no project; Add Project opens then, so the app is never an empty shell.
                        if !has_projects {
                            self.open_app_modal_from_bridge(
                                GpuiAppModalKind::AddProject.open_message(),
                                cx,
                            );
                        }
                    }
                }
            }
            OnboardingCommand::AgentSignIn {
                agent_id,
                operation,
            } => {
                let params = serde_json::json!({ "agentId": agent_id, "operation": operation });
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let answer = background
                        .spawn(async move {
                            gpui_gxserver_rpc_result(
                                "/api/agentSignIn",
                                &params,
                                Duration::from_secs(30),
                            )
                            .ok()
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.update_gpui_onboarding(cx, |view, cx| {
                            view.receive_agent_sign_in(&agent_id, answer, cx)
                        });
                    });
                })
                .detach();
            }
            // The code crosses once in this request and is kept nowhere (window/onboarding/sign_in.rs).
            OnboardingCommand::AgentSignInCode {
                agent_id,
                sign_in_id,
                code,
            } => {
                let params = serde_json::json!({
                    "agentId": agent_id,
                    "signInId": sign_in_id,
                    "code": code.as_str(),
                });
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let answer = background
                        .spawn(async move {
                            gpui_gxserver_rpc_result(
                                "/api/agentSignInCode",
                                &params,
                                Duration::from_secs(30),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.update_gpui_onboarding(cx, |view, cx| {
                            view.receive_agent_sign_in_code(&agent_id, answer, cx)
                        });
                    });
                })
                .detach();
            }
            OnboardingCommand::AgentCli {
                request_id,
                agent_id,
                request,
            } => {
                let mut params = serde_json::json!({ "agentId": agent_id });
                match request {
                    AgentCliRequest::Read => params["action"] = serde_json::json!("read"),
                    AgentCliRequest::Start { method_id } => {
                        params["action"] = serde_json::json!("start");
                        params["operation"] = serde_json::json!("install");
                        params["methodId"] = serde_json::json!(method_id);
                    }
                    AgentCliRequest::AddToPath => params["action"] = serde_json::json!("addToPath"),
                }
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_gxserver_rpc_result(
                                "/api/agentCliMaintenance",
                                &params,
                                Duration::from_secs(30),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.update_gpui_onboarding(cx, |view, cx| {
                            view.receive_agent_cli_result(request_id, result, cx)
                        });
                    });
                })
                .detach();
            }
            OnboardingCommand::ApplyTheme {
                id,
                background,
                overrides,
            } => self.apply_onboarding_theme(id, background, overrides, cx),
            OnboardingCommand::SetArtwork(changes) => {
                self.set_onboarding_theme_changes(changes, cx)
            }
            OnboardingCommand::ReadMacPermissions(id) => {
                self.read_onboarding_mac_permissions(id, cx)
            }
            OnboardingCommand::GrantMacPermission(permission) => {
                self.grant_onboarding_mac_permission(permission, cx)
            }
            OnboardingCommand::ScanChats(params) => self.onboarding_chats_rpc(
                "/api/scanImportableChats",
                params,
                GpuiOnboardingWindow::receive_chat_scan,
                cx,
            ),
            OnboardingCommand::ImportChats(params) => self.onboarding_chats_rpc(
                "/api/startChatImport",
                params,
                GpuiOnboardingWindow::receive_chat_import,
                cx,
            ),
            OnboardingCommand::TelemetryStep(step, screen) => {
                record_gpui_onboarding_step_telemetry(step, screen);
            }
        }
    }

    /// Status payloads the modal host received as `sidebarState`: the agent scan
    /// (`agentHookStatus`) is the one the onboarding reads.
    pub(crate) fn receive_gpui_onboarding_status_payload(
        &mut self,
        payload: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if payload.get("type").and_then(serde_json::Value::as_str) == Some("agentHookStatus") {
            self.update_gpui_onboarding(cx, |view, cx| view.receive_agent_hook_status(payload, cx));
        }
    }
}
