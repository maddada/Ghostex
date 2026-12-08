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
use crate::app::helpers::*;
use crate::app::window::onboarding::model::{
    COLOURFULNESS_LAST_POSITION, colourfulness_points, js_number,
};
use crate::app::window::onboarding::{
    AgentCliRequest, CatalogAgent, FinishTarget, GpuiOnboardingWindow, InitialPanel,
    ONBOARDING_MODAL_HEIGHT, ONBOARDING_MODAL_WIDTH, OnboardingCommand, OnboardingConfig,
    OnboardingHost, OnboardingSettings, ThemeSwatchPreset, ThemeTable,
};
use crate::*;
use std::collections::HashSet;
use std::time::Duration;

const KIND: GpuiAppModalKind = GpuiAppModalKind::Onboarding;

/// The settings the onboarding shows, read the way `normalizeghostexSettings` reads them.
pub(crate) fn gpui_onboarding_settings() -> OnboardingSettings {
    let snapshot = shared_settings::shared_sidebar_settings_snapshot();
    let object = snapshot.object();
    let mut settings = OnboardingSettings::from_object(object);
    // A settings file saved before the preset dropdowns existed migrates to Custom when its
    // custom chrome was tuned (normalize.ts).
    let dark_preset_known = object
        .get("darkThemePreset")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|preset| {
            preset == "custom"
                || DARK_THEME_PRESET_CONTROLS
                    .iter()
                    .any(|(key, _, _)| *key == preset)
        });
    if !dark_preset_known
        && custom_dark_chrome_controls(object)
            != (
                DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_DARKNESS_PERCENT,
                ghostex_settings_catalog::theme_colours::default_custom_dark_tint_rgb(),
            )
    {
        settings.dark_theme_preset = "custom".to_string();
    }
    settings
}

/// The look card's colour squares and Colourfulness patches, from the same theme math the window
/// paints its chrome with (`presetChromeAtStep`, `colourfulnessPatch` in theme-simple-controls.tsx (deleted 2026-10-01)).
fn gpui_onboarding_theme_table() -> ThemeTable {
    let points: Vec<f64> = (0..=COLOURFULNESS_LAST_POSITION)
        .map(colourfulness_points)
        .collect();
    let dark = DARK_THEME_PRESET_CONTROLS
        .iter()
        .map(|(value, darkness, tint)| ThemeSwatchPreset {
            value: value.to_string(),
            chrome: points
                .iter()
                .map(|points| {
                    ghostex_settings_catalog::theme_colours::sidebar_titlebar_background_toward_full_subtle(
                        clamp_sidebar_titlebar_background_darkness_percent(darkness + points),
                        *tint,
                        ghostex_settings_catalog::dark_chrome::full_colour_fade(*points),
                        ghostex_settings_catalog::dark_chrome::SUBTLE_SIDEBAR_MAX_CHROMA,
                    )
                })
                .collect(),
            accent: accent_color_for_tint(*tint, false),
        })
        .collect();
    let light = LIGHT_THEME_PRESET_CONTROLS
        .iter()
        .map(|(value, lightness, tint)| ThemeSwatchPreset {
            value: value.to_string(),
            chrome: points
                .iter()
                .map(|points| {
                    ghostex_settings_catalog::theme_colours::sidebar_titlebar_light_background_toward_full_subtle(
                        clamp_sidebar_titlebar_light_background_lightness_percent(
                            lightness + points,
                        ),
                        *tint,
                        ghostex_settings_catalog::dark_chrome::full_colour_fade(*points),
                        ghostex_settings_catalog::dark_chrome::SUBTLE_SIDEBAR_MAX_CHROMA,
                    )
                })
                .collect(),
            accent: accent_color_for_tint(*tint, true),
        })
        .collect();
    let colourfulness_patches = points
        .iter()
        .map(|points| {
            let mut patch = serde_json::Map::new();
            patch.insert("themeSidebarContrast".into(), js_number(*points));
            patch.insert("themeWorkAreaContrast".into(), js_number(*points));
            patch.insert(
                "customSidebarTitlebarBackgroundDarknessPercent".into(),
                js_number(clamp_sidebar_titlebar_background_darkness_percent(
                    DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_DARKNESS_PERCENT + points,
                )),
            );
            patch.insert(
                "customSidebarTitlebarLightBackgroundLightnessPercent".into(),
                js_number(clamp_sidebar_titlebar_light_background_lightness_percent(
                    DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_LIGHT_BACKGROUND_LIGHTNESS_PERCENT + points,
                )),
            );
            patch
        })
        .collect();
    ThemeTable {
        dark,
        light,
        colourfulness_patches,
    }
}

fn open_message_has_projects(message: &serde_json::Value) -> bool {
    message
        .get("latestSidebarStateMessage")
        .and_then(|state| state.get("hud"))
        .and_then(|hud| hud.get("projectSettingsProjects"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|projects| !projects.is_empty())
}

impl GhostexGpuiApp {
    /// CDXC:Onboarding 2026-10-16 WHY:
    /// The onboarding opened at a fixed 1400x788, so on a 1366x768 screen (Windows issue #237) its top edge and the Ghostex lockup sat above the screen and its footer row reached under the taskbar. It now shrinks, keeping its shape, to the room around the main window's centre on that display; the stage scales to whatever window it gets.
    fn gpui_onboarding_window_size(&self, cx: &gpui::App) -> (f32, f32) {
        let (fit_width, fit_height) = self.gpui_native_modal_size_on_screen(
            gpui::size(
                gpui::px(ONBOARDING_MODAL_WIDTH),
                gpui::px(ONBOARDING_MODAL_HEIGHT),
            ),
            cx,
        );
        let scale = (fit_width / ONBOARDING_MODAL_WIDTH)
            .min(fit_height / ONBOARDING_MODAL_HEIGHT)
            .min(1.0);
        (
            ONBOARDING_MODAL_WIDTH * scale,
            ONBOARDING_MODAL_HEIGHT * scale,
        )
    }

    /// Opens the onboarding for the `onboarding` modal's open message (`firstRun` marks the
    /// automatic first-run open).
    pub(crate) fn open_gpui_onboarding_modal(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let first_run = message.get("firstRun").and_then(serde_json::Value::as_bool) == Some(true);
        // Only the automatic first run carries `introVideo`; Tips > Setup never opens on the video.
        let intro_video = first_run
            && message
                .get("introVideo")
                .and_then(serde_json::Value::as_bool)
                == Some(true);
        let has_projects = open_message_has_projects(message);
        let catalog = GPUI_DEFAULT_SIDEBAR_AGENTS
            .iter()
            .map(|agent| CatalogAgent {
                agent_id: agent.agent_id.to_string(),
                name: agent.name.to_string(),
                icon: agent.icon.to_string(),
            })
            .collect();
        let config = OnboardingConfig {
            first_run,
            has_projects,
            settings: gpui_onboarding_settings(),
            catalog,
            theme: gpui_onboarding_theme_table(),
            system_light: gpui_system_uses_light_appearance(),
            cli_available: true,
            initial_panel: InitialPanel::Panel(1),
            intro_video,
            background_notice: first_run && cfg!(target_os = "macos"),
            notification_problem: gpui_attention_notification_problem(),
            art_preview: std::rc::Rc::new(|object, light, cx| {
                window_art_style_preview(object, light, cx).map(|preview| {
                    crate::app::window::onboarding::ArtPreview {
                        image: preview.image,
                        base: preview.base,
                        sidebar: preview.sidebar,
                        work_area: preview.work_area,
                    }
                })
            }),
        };
        let host: OnboardingHost = self.native_app_modal_host(cx, |app, command, cx| {
            app.handle_gpui_onboarding_command(command, cx);
        });
        let main_window_native_view = self.parent_ns_view;
        let (width, height) = self.gpui_onboarding_window_size(cx);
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
    /// The onboarding read the system appearance once when it opened, which on Linux is before the
    /// desktop portal has answered (GPUI starts as Light), so "System · Light" showed on a dark
    /// desktop while the main app turned dark a moment later. The appearance poll now pushes every
    /// change to the open onboarding as well.
    pub(crate) fn sync_gpui_onboarding_system_appearance(
        &mut self,
        system_light: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_gpui_onboarding(cx, move |view, cx| view.set_system_light(system_light, cx));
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

    /// Releases the backdrop bitmaps and closes the onboarding window.
    fn close_gpui_onboarding_window(&mut self, cx: &mut gpui::Context<Self>) {
        let modal = self
            .native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == KIND)
            .map(|modal| (modal.window, modal.view.clone()));
        if let Some((window, view)) = modal
            && let Ok(view) = view.downcast::<GpuiOnboardingWindow>()
        {
            let _ = window.update(cx, |_root, window, cx| {
                view.update(cx, |view, cx| view.release_images(window, cx));
            });
        }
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

    fn update_gpui_onboarding(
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
            OnboardingCommand::PickWindowArtImage { light } => {
                let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Choose Image".into()),
                });
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = receiver.await else {
                        return;
                    };
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    let params = serde_json::json!({
                        "op": "setYourImage",
                        "path": path.to_string_lossy(),
                        "light": light,
                    });
                    let result = background
                        .spawn(async move {
                            gpui_gxserver_rpc_result("/api/theme", &params, Duration::from_secs(15))
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| match result {
                        Ok(_) => {
                            let settings = gpui_onboarding_settings();
                            app.update_gpui_onboarding(cx, |view, cx| {
                                view.receive_settings(settings, cx)
                            });
                        }
                        Err(error) => {
                            app.show_gpui_onboarding_app_toast(
                                "error",
                                "Picture not saved",
                                &error,
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            OnboardingCommand::RescanAgents => {
                self.run_gpui_progressive_agent_hook_status_task(None, cx);
            }
            OnboardingCommand::RequestCliStatus => {
                self.run_gpui_app_modal_and_titlebar_status_task(
                    || gpui_ghostex_cli_status_message(None),
                    cx,
                );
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
            OnboardingCommand::InstallComputerUse { install_driver } => {
                // CDXC:AgentSkills 2026-11-20: Computer Use is Cua Driver plus its `cua-driver` skill
                // (the Ghostex wrapper retired, Q4262). A missing driver is installed first, and its
                // install adds the skill once it finishes (cli_install.rs
                // `gpui_finish_desktop_control_setup`); with the driver there, only the skill runs.
                if install_driver {
                    self.defer_in_main_window(cx, |app, window, cx| {
                        app.handle_gpui_cua_driver_install_or_update(window, cx);
                    });
                } else {
                    self.run_gpui_ghostex_cli_settings_action_quietly(
                        GpuiGhostexCliSettingsAction::InstallComputerUseSkill,
                        cx,
                    );
                }
            }
            OnboardingCommand::OpenAccessibilityPreferences => {
                self.open_gpui_macos_system_settings_url(
                    GPUI_MACOS_ACCESSIBILITY_PREFERENCES_URL,
                    "openAccessibilityPreferences",
                    cx,
                );
            }
            OnboardingCommand::OpenScreenRecordingPreferences => {
                self.open_gpui_macos_system_settings_url(
                    GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL,
                    "openScreenRecordingPreferences",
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
            // Retry on a failed setup step's card: the command its Settings button sends.
            OnboardingCommand::RetrySetupStep(command) => {
                let message = serde_json::json!({ "message": { "type": command } });
                self.defer_in_main_window(cx, move |app, window, cx| {
                    app.handle_gpui_app_modal_sidebar_command(message, window, cx);
                });
            }
            OnboardingCommand::IntroVideoSeen => {
                self.persist_gpui_first_run_onboarding_marker(
                    GpuiFirstRunOnboardingMarker::IntroVideoSeen,
                    cx,
                );
            }
            OnboardingCommand::Leave => {
                self.close_gpui_onboarding_window(cx);
                self.open_app_modal_from_bridge(GpuiAppModalKind::AddProject.open_message(), cx);
            }
            OnboardingCommand::Finish(target, after) => {
                let has_projects = self.gpui_onboarding_has_projects(cx);
                self.complete_first_launch_setup();
                self.close_gpui_onboarding_window(cx);
                // "Ghostex in one minute" follows once what opens next has closed
                // (CDXC:ExplainGhostex 2026-12-08 in window/ghostex_tour_modal.rs).
                self.queue_ghostex_tour_after_setup();
                // The devices page's switches: Connect a Device (CDXC:RemotePairing 2026-11-10 in
                // window/connect_device_modal.rs) and Settings > Remote's Add a computer, each waiting
                // for the first reply (os_integration/first_run_onboarding.rs).
                self.queue_after_setup_devices(after);
                match target {
                    // CDXC:Onboarding 2026-12-06 (DECISION in window/onboarding/first_chat.rs):
                    // Start chatting lands in a live Native Chat even when Main Hub already
                    // exists. It opens once the main window has focus again, so the composer the
                    // launch focuses is the one the user types into.
                    FinishTarget::Chat(agent_id) if has_projects => {
                        let open_theme_editor = after.open_theme_editor;
                        self.defer_in_main_window(cx, move |app, _window, cx| {
                            app.launch_agent_in_group(agent_id, None, None, None, cx);
                            if open_theme_editor {
                                app.open_gpui_theme_editor_modal(&serde_json::Value::Null, cx);
                            }
                        });
                    }
                    FinishTarget::Settings(tab) => {
                        let mut message =
                            serde_json::json!({ "modal": "settings", "type": "open" });
                        if let Some(tab) = tab {
                            message["initialTab"] = serde_json::json!(tab);
                        }
                        self.open_app_modal_from_bridge(message, cx);
                        // With no project yet, closing Settings leads on to Add Project, as Open Ghostex does.
                        if !has_projects {
                            self.queue_add_project_after_settings();
                        }
                    }
                    FinishTarget::None | FinishTarget::Chat(_) => {
                        // CDXC:Onboarding 2026-11-11 WHY: setup no longer asks for a folder (DECISION in window/onboarding/get_started.rs), so it can end with no project; Add Project opens then, so the app is never an empty shell.
                        if !has_projects {
                            if after.open_theme_editor {
                                self.queue_theme_editor_after_add_project();
                            }
                            self.open_app_modal_from_bridge(
                                GpuiAppModalKind::AddProject.open_message(),
                                cx,
                            );
                        } else if after.open_theme_editor {
                            self.open_gpui_theme_editor_modal(&serde_json::Value::Null, cx);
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
            OnboardingCommand::TelemetryStep(step) => {
                record_gpui_onboarding_step_telemetry(step);
            }
        }
    }

    /// Status payloads the modal host received as `sidebarState` (`agentHookStatus`,
    /// `ghostexCliStatus`, `settingsActionStatus`), for the open onboarding.
    pub(crate) fn receive_gpui_onboarding_status_payload(
        &mut self,
        payload: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        match payload.get("type").and_then(serde_json::Value::as_str) {
            Some("agentHookStatus") => {
                self.update_gpui_onboarding(cx, |view, cx| {
                    view.receive_agent_hook_status(payload, cx)
                });
            }
            Some("ghostexCliStatus") => {
                self.update_gpui_onboarding(cx, |view, cx| view.receive_cli_status(payload, cx));
            }
            Some("settingsActionStatus") => {
                self.update_gpui_onboarding(cx, |view, cx| {
                    view.receive_settings_action_status(&payload, cx)
                });
            }
            _ => {}
        }
    }
}
