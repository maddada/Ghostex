//! Open, save, bridge and hydrate plumbing for the native Settings modal.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/ (the window, its pages and its decision
//! record), apps/desktop/src/app/native_app_modal_lifecycle.rs (the shared window path),
//! docs/2026-09-28/gpui-modals-migration/SETTINGS-ARCH.md.
use crate::app::core::*;
use crate::app::gx_store::{read_preference_value, write_client_document_value};
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::web_bridge_types::{
    AppModalHostBridgeEvent, AppModalHostBridgeEventHandler,
};
use crate::app::model::app_modal_kind::*;
use crate::app::window::settings_modal::catalog::settings_catalog;
use crate::app::window::settings_modal::model::SettingsTabId;
use crate::app::window::settings_modal::restore::OPEN_FORMS_STORAGE_KEY;
use crate::app::window::settings_modal::store::with_list_rows;
use crate::app::window::settings_modal::{
    GpuiSettingsModalWindow, GpuiThemeEditorWindow, SETTINGS_MODAL_HEIGHT, SETTINGS_MODAL_WIDTH,
    SettingsModalCommand, SettingsModalConfig, SettingsOpenRequest, THEME_EDITOR_HEIGHT,
    THEME_EDITOR_WIDTH,
};
use crate::prelude::*;
use crate::shared_settings;

/// The per-dialog prompt-agent overrides (`PROMPT_AGENT_MODAL_STORAGE_KEYS` of the React modal host):
/// the Git Commit review's and Rename's Generate Name agent choices.
const PROMPT_AGENT_OVERRIDE_KEYS: [&str; 2] = [
    "ghostex.promptAgent.gitCommit",
    "ghostex.promptAgent.renameSession",
];

/// `clearPromptAgentModalOverrides` of apps/desktop/views/modal-host.tsx (deleted 2026-10-01), run when a save changes
/// `defaultPromptAgentId` from a set value, so both dialogs show the new default next time.
///
/// CDXC:AgentLauncher 2026-09-28 SEE-ALSO:
/// The React modal host clears these keys whenever the hydrated default prompt agent changes; the native Settings clears them on its own saves (apps/desktop/src/app/git_commit_modal_lifecycle.rs reads the Git Commit key).
fn clear_prompt_agent_overrides_if_default_changed(
    next_settings: &serde_json::Map<String, serde_json::Value>,
    whole: bool,
    cx: &mut gpui::App,
) {
    const KEY: &str = "defaultPromptAgentId";
    // Stored settings leave defaults out; read a missing value as `DEFAULT_ghostex_SETTINGS`'.
    let value = |settings: &serde_json::Map<String, serde_json::Value>| {
        settings
            .get(KEY)
            .or_else(|| settings_catalog().default_value(KEY))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    if !whole && !next_settings.contains_key(KEY) {
        return;
    }
    let snapshot = shared_settings::shared_sidebar_settings_snapshot();
    let Some(previous) = value(snapshot.object()).filter(|previous| !previous.is_empty()) else {
        return;
    };
    if value(next_settings).as_deref() == Some(previous.as_str()) {
        return;
    }
    clear_prompt_agent_overrides(cx);
}

/// Forgets the per-dialog prompt-agent picks, so each dialog shows the new default.
pub(crate) fn clear_prompt_agent_overrides(cx: &mut gpui::App) {
    cx.background_executor()
        .spawn(async move {
            for key in PROMPT_AGENT_OVERRIDE_KEYS {
                let _ = write_client_document_value(key, None);
            }
        })
        .detach();
}

/// The largest body a Settings `HttpGet` reads (an extension README or screenshot).
const SETTINGS_HTTP_GET_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// `fetch(url)` of the React Extensions page: a remote catalog file, or with a leading `/` a
/// gxserver static file (`extensionStaticAssetUrl`, served without a token). Blocking.
fn settings_modal_http_get(url: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let url = if url.starts_with('/') {
        format!(
            "http://{GPUI_GXSERVER_LOCAL_API_HOST}:{}{url}",
            gpui_local_gxserver_api_port()
        )
    } else {
        url.to_string()
    };
    let tls_config = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .http_status_as_error(false)
        .tls_config(tls_config)
        .build();
    let mut response = ghostex_gx_client::loopback_safe_agent(config)
        .get(&url)
        .call()
        .map_err(|error| error.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("The request failed with HTTP {}.", status.as_u16()));
    }
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(SETTINGS_HTTP_GET_MAX_BYTES)
        .read_to_end(&mut body)
        .map_err(|error| error.to_string())?;
    Ok(body)
}

impl GhostexGpuiApp {
    pub(crate) fn make_remote_store(
        &mut self,
        mut request: SettingsOpenRequest,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Entity<crate::app::window::settings_modal::store::SettingsStore> {
        use crate::app::window::settings_modal::{
            palette::SettingsPalette, restore::OpenFormMemory, store::SettingsStore,
        };
        use gpui::AppContext as _;
        let kind = GpuiAppModalKind::Settings;
        request.drawn_by_app = true;
        request.gxserver_rpc_available = read_gpui_gxserver_auth_token().is_ok();
        let state = self.gpui_app_modal_sidebar_state_message_for_open(kind, cx);
        let palette = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        let bridge = self.app_modal_host_bridge_event_handler(cx);
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_gpui_settings_modal_command(kind, command, &bridge, cx)
        });
        cx.new(|_| {
            SettingsStore::new(
                host,
                palette,
                request,
                state,
                OpenFormMemory::from_stored(&serde_json::Value::Null),
            )
        })
    }

    /// Opens the native Settings modal on the page `kind` (or the `open` message) names. The
    /// message carries the same deep links the React host read (`initialTab`, `initialSection`,
    /// `initialSearchQuery`, ...), and its `latestSidebarStateMessage` when the launcher attached one.
    pub(crate) fn open_gpui_settings_modal(
        &mut self,
        kind: GpuiAppModalKind,
        open_message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        crate::app::settings_open_timing::start_if_idle();
        // The colours the theme roles paint while not set, which their rows show.
        crate::app::window::settings_modal::tabs::theme::role_defaults::set_role_default_resolver(
            crate::app::helpers::theme_role_defaults::theme_role_default_rgba,
        );
        let sidebar_state = open_message
            .get("latestSidebarStateMessage")
            .filter(|message| message.is_object())
            .cloned()
            .unwrap_or_else(|| self.gpui_app_modal_sidebar_state_message_for_open(kind, cx));
        let mut request = SettingsOpenRequest::from_open_message(kind.modal_id(), open_message);
        // Words to look for are looked for in Gx Max's settings, which have them all.
        if self.gx_air_on() && request.initial_search_query.is_none() {
            request.show_air();
        }
        // A new Settings window starts Devices fresh: its graph reloads when it shows.
        self.close_device_checks(cx);
        self.native_sidebar.checks.air = request.air;
        if request.preview_state.is_none()
            && let Some(page) = request.devices_page()
        {
            // Settings opens on a Devices page, which the app draws on what was asked.
            self.prepare_devices(request.clone(), cx);
            request.initial_tab = Some(page);
        }
        #[cfg(not(ghostex_web))]
        self.read_group_ahead(cx);
        request.account_launch_group = self.local_account_launch_group();
        request.sidebar_accounts = self.titlebar_accounts.clone();
        if let Some(view) = self.focused_native_chat()
            && let Some(key) = self.gx_store_focused_session()
            && let Some(row) = self
                .gx_store
                .core
                .presentation()
                .loaded(&key.machine)
                .and_then(|loaded| loaded.server_session(&key.project_id, &key.session_id))
        {
            request.bind_account_chat(&view, row);
        }
        // Settings > Projects lists this window's project first, unless the opener named one.
        if request.initial_project_id.is_none() {
            request.initial_project_id = self.active_project_id_for_view_scope();
        }
        // Settings > Browser's sign-in rows act on this window's workspace.
        request.window_workspace_id = self.gx_store_window_non_default_workspace_id();
        request.sidebar_workspaces = (self.gx_store_workspaces_state())
            .and_then(|workspaces| serde_json::to_value(workspaces).ok());
        // The React page got its gxserver RPC from the page bootstrap; here it is the local token.
        request.gxserver_rpc_available = read_gpui_gxserver_auth_token().is_ok();
        let voices_ready = crate::app::read_aloud::voice_options_if_ready();
        let needs_async_voices = voices_ready.is_none();
        request.read_aloud_voices =
            voices_ready.unwrap_or_else(|| vec![(String::new(), "System voice".to_string())]);
        // The dialogs and forms Settings had open when it last closed (settings_modal/restore.rs).
        let open_forms = read_preference_value(OPEN_FORMS_STORAGE_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let air = request.air;
        let config = SettingsModalConfig {
            palette: self.gpui_native_panel_palette(),
            request,
            sidebar_state,
            open_forms,
            devices_page: Some(self.devices_page(cx)),
        };
        let bridge = self.app_modal_host_bridge_event_handler(cx);
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_gpui_settings_modal_command(kind, command, &bridge, cx);
        });
        crate::app::settings_open_timing::mark("openWindow");
        let (width, height) = if air {
            crate::app::window::simple_settings_base_size()
        } else {
            (SETTINGS_MODAL_WIDTH, SETTINGS_MODAL_HEIGHT)
        };
        crate::app::connect_app_lifecycle::offer_calls_to_settings(cx);
        self.open_native_app_modal(
            kind,
            width,
            height,
            move |window, cx| cx.new(|cx| GpuiSettingsModalWindow::new(config, host, window, cx)),
            cx,
        );
        crate::app::settings_open_timing::mark("windowBuilt");
        self.update_native_app_modal(
            kind,
            cx,
            |settings: &mut GpuiSettingsModalWindow, window, cx| {
                let page = settings.store().read(cx).active_tab().id();
                crate::app::settings_open_timing::follow_first_frames(window, Some(page));
            },
        );
        if needs_async_voices {
            cx.spawn(async move |this, cx| {
                let voices = cx
                    .background_executor()
                    .spawn(async move { crate::app::read_aloud::voice_options() })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.update_native_app_modal(
                        kind,
                        cx,
                        |settings: &mut GpuiSettingsModalWindow, _window, cx| {
                            settings
                                .store()
                                .update(cx, |store, cx| store.set_read_aloud_voices(voices, cx));
                        },
                    );
                });
            })
            .detach();
        }
    }

    /// Opens the compact draggable floating Theme Editor window (Q4386), replacing Settings or any
    /// other open app modal so the user sees the main window update live.
    pub(crate) fn open_gpui_theme_editor_modal(
        &mut self,
        open_message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        // The Theme Editor takes the Settings window's place (Q4386), even with Settings in a slot
        // of its own now.
        self.remove_settings_window(cx);
        let kind = GpuiAppModalKind::ThemeEditor;
        crate::app::window::settings_modal::tabs::theme::role_defaults::set_role_default_resolver(
            crate::app::helpers::theme_role_defaults::theme_role_default_rgba,
        );
        let sidebar_state = open_message
            .get("latestSidebarStateMessage")
            .filter(|message| message.is_object())
            .cloned()
            .unwrap_or_else(|| self.gpui_app_modal_sidebar_state_message_for_open(kind, cx));
        let mut request = SettingsOpenRequest::from_open_message("settings", open_message);
        request.initial_tab = Some(SettingsTabId::Theme);
        request.gxserver_rpc_available = read_gpui_gxserver_auth_token().is_ok();
        let config = SettingsModalConfig {
            palette: self.gpui_native_panel_palette(),
            request,
            sidebar_state,
            open_forms: serde_json::Value::Null,
            devices_page: None,
        };
        let bridge = self.app_modal_host_bridge_event_handler(cx);
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_gpui_settings_modal_command(kind, command, &bridge, cx);
        });
        self.open_native_app_modal(
            kind,
            THEME_EDITOR_WIDTH,
            THEME_EDITOR_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiThemeEditorWindow::new(config, host, window, cx)),
            cx,
        );
    }

    /// A save from the Settings window, through the settings service like `updateSettingsPatch` /
    /// `updateSettings`. Other commands are ignored here.
    pub(crate) fn save_gpui_settings_modal_command(
        &mut self,
        command: SettingsModalCommand,
        cx: &mut gpui::Context<Self>,
    ) {
        match command {
            SettingsModalCommand::SavePatch { patch, source } => {
                clear_prompt_agent_overrides_if_default_changed(&patch, false, cx);
                self.handle_gpui_app_modal_update_settings_patch_message(
                    &serde_json::json!({
                        "patch": patch,
                        "source": source,
                        "type": "updateSettingsPatch",
                    }),
                    cx,
                );
            }
            SettingsModalCommand::SaveSettings { settings, source } => {
                clear_prompt_agent_overrides_if_default_changed(&settings, true, cx);
                self.handle_gpui_app_modal_update_settings_message(
                    &serde_json::json!({
                        "settings": settings,
                        "source": source,
                        "type": "updateSettings",
                    }),
                    cx,
                );
            }
            _ => {}
        }
    }

    /// Runs what the modal asked for through the handlers the React Settings modal's messages
    /// reach: saves go to the settings service like `updateSettingsPatch` / `updateSettings`, and a
    /// posted message goes through the same app-modal bridge as the React host's
    /// `{ type: "sidebarCommand", message }`.
    fn handle_gpui_settings_modal_command(
        &mut self,
        kind: GpuiAppModalKind,
        command: SettingsModalCommand,
        bridge: &AppModalHostBridgeEventHandler,
        cx: &mut gpui::Context<Self>,
    ) {
        match command {
            command @ (SettingsModalCommand::SavePatch { .. }
            | SettingsModalCommand::SaveSettings { .. }) => {
                self.save_gpui_settings_modal_command(command, cx);
            }
            SettingsModalCommand::SaveListRows(rows) => {
                let settings = shared_settings::shared_sidebar_settings_snapshot();
                let saved = settings.object().get("settingsModalNavigation");
                let memory = with_list_rows(saved.unwrap_or(&serde_json::Value::Null), &rows);
                self.handle_gpui_app_modal_update_settings_patch_message(
                    &serde_json::json!({
                        "patch": { "settingsModalNavigation": memory },
                        "source": "settings:navigation",
                        "type": "updateSettingsPatch",
                    }),
                    cx,
                );
            }
            SettingsModalCommand::PostMessage(message) => {
                bridge(AppModalHostBridgeEvent::Message(
                    serde_json::json!({ "message": message, "type": "sidebarCommand" }).to_string(),
                ));
            }
            SettingsModalCommand::Toast {
                level,
                title,
                description,
                undo,
            } => {
                self.show_settings_toast(&level, title, description, undo, cx);
            }
            SettingsModalCommand::PreviewAppearance(light) => {
                // Auto draws in the previewed mode until it ends; the settings refresh redraws
                // everything that follows the computer's mode (chrome_colors.rs).
                set_appearance_preview(light);
                self.refresh_sidebar_runtime_settings_if_changed(cx);
                cx.notify();
            }
            SettingsModalCommand::PickSystemColor { key, initial } => {
                self.open_settings_system_color_panel(kind, key, &initial, cx);
            }
            SettingsModalCommand::GxserverRpc {
                path,
                mut params,
                timeout,
                reply,
            } => {
                // A Cloud Boxes status read also refreshes the app's own agentbox cache, so a
                // provider set up there shows in the next launcher and picker (gx_store/agentbox.rs).
                let agentbox_status = path == "/api/agentbox" && params["action"] == "status";
                // The GBots list shows the main computer too.
                let picks_main = path == "/api/setSettingsSyncPrimary";
                if path == "/api/updateInbox" && params["op"] == "mute" {
                    self.gx_store_mute_follows_settings(&params, cx);
                }
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            if path == crate::app::connect_app_lifecycle::OUTSIDE_APPS {
                                crate::app::connect_app_lifecycle::presence_for_more(
                                    &mut params,
                                    timeout,
                                )?;
                            }
                            gpui_gxserver_rpc_result(&path, &params, timeout)
                        })
                        .await;
                    if agentbox_status && let Ok(status) = &result {
                        let _ = this.update(cx, |this, cx| {
                            this.note_agentbox_status_answer(status, cx);
                        });
                    }
                    if picks_main {
                        crate::app::native_sidebar::gbots_space::forget_main_computer();
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }
                    cx.update(|cx| reply(result, cx));
                })
                .detach();
            }
            SettingsModalCommand::ApproveRequest { id, reply } => {
                // The system prompt, then the signed approval; never on the main thread. A server
                // link's link back goes with the same click where this app owns the computer that
                // asked (CDXC:ServerLinks 2026-12-05 in owner_security/server_link_back.rs).
                let candidates: Vec<crate::app::owner_security::Transport> = self
                    .remote_gxserver_connections
                    .values()
                    .map(|connection| {
                        crate::app::owner_security::Transport::Remote(connection.request_target())
                    })
                    .collect();
                let background = cx.background_executor().clone();
                cx.spawn(async move |_, cx| {
                    let result = background
                        .spawn(async move {
                            crate::app::owner_security::approve_local_request_id_and_link_back(
                                &id, candidates,
                            )
                            .map(|()| serde_json::json!({ "approved": true }))
                        })
                        .await;
                    cx.update(|cx| reply(result, cx));
                })
                .detach();
            }
            SettingsModalCommand::RemoteGxserverRpc {
                machine_id,
                path,
                params,
                timeout,
                reply,
            } => {
                self.run_settings_remote_gxserver_rpc(machine_id, path, params, timeout, reply, cx);
            }
            SettingsModalCommand::DefaultAgent { action, reply } => {
                let facts = self.gx_store_default_agent(action, cx);
                cx.defer(move |cx| reply(facts, cx));
            }
            SettingsModalCommand::CopyToClipboard(text) => {
                gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(text), cx);
            }
            SettingsModalCommand::HttpGet { url, reply } => {
                let background = cx.background_executor().clone();
                cx.spawn(async move |_, cx| {
                    let result = background
                        .spawn(async move { settings_modal_http_get(&url) })
                        .await;
                    cx.update(|cx| reply(result, cx));
                })
                .detach();
            }
            SettingsModalCommand::CaptureAppWindow { reply } => {
                let frame =
                    crate::app::helpers::window_glass::main_window_handle(cx).and_then(|handle| {
                        handle
                            .update(cx, |_, window, _| (window.bounds(), window.scale_factor()))
                            .ok()
                    });
                let background = cx.background_executor().clone();
                cx.spawn(async move |_, cx| {
                    let result =
                        match frame {
                            Some((bounds, scale)) => background
                                .spawn(async move {
                                    crate::app::ghostex_capture::window_picture::main_window_png(
                                        bounds, scale,
                                    )
                                })
                                .await,
                            None => Err("The Ghostex window isn\u{2019}t open.".to_string()),
                        };
                    cx.update(|cx| reply(result, cx));
                })
                .detach();
            }
            SettingsModalCommand::CopyImageToClipboard(bytes) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    bytes,
                )));
            }
            SettingsModalCommand::HostMessage(message) => {
                bridge(AppModalHostBridgeEvent::Message(message.to_string()));
            }
            SettingsModalCommand::SaveOpenForms(stored) => {
                cx.background_executor()
                    .spawn(async move {
                        let details = match write_client_document_value(
                            OPEN_FORMS_STORAGE_KEY,
                            stored.as_deref(),
                        ) {
                            Ok(None) => return,
                            Ok(Some(bound)) => serde_json::json!({ "refusedBy": bound }),
                            Err(error) => serde_json::json!({ "error": error }),
                        };
                        crate::support_logs::append(
                            crate::support_logs::GpuiSupportLog::SidebarRefresh,
                            "settingsOpenForms.save.failed",
                            details,
                        );
                    })
                    .detach();
            }
            SettingsModalCommand::Close => {
                self.release_native_app_modal_window(kind, cx);
                self.close_device_checks(cx);
            }
            SettingsModalCommand::OpenThemeEditor => {
                self.open_gpui_theme_editor_modal(&serde_json::Value::Null, cx);
            }
            SettingsModalCommand::SwitchToGxMax => {
                self.defer_in_main_window(cx, |app, window, cx| {
                    app.set_gx_air_on(false, window, cx);
                });
            }
            SettingsModalCommand::OpenThemeSettings => {
                self.open_gpui_settings_modal(
                    GpuiAppModalKind::Settings,
                    &serde_json::json!({
                        "modal": "settings",
                        "initialTab": "theme",
                        "type": "open",
                    }),
                    cx,
                );
            }
            SettingsModalCommand::OpenAccounts => {
                // Settings still open on another page switches to Accounts in place.
                let switched = self.update_native_app_modal::<GpuiSettingsModalWindow, _>(
                    GpuiAppModalKind::Settings,
                    cx,
                    |settings, window, cx| {
                        settings.select_page(SettingsTabId::Accounts, window, cx);
                        crate::app::window_activation::activate_window_if_frontmost(
                            window,
                            cx,
                            "account sign-in finished",
                        );
                    },
                );
                if switched.is_none() {
                    self.open_gpui_settings_accounts_page(None, cx);
                }
            }
        }
    }

    /// `<input type="color">` in CEF: the system colour panel owned by the Settings window
    /// (ChooseColorW on Windows, NSColorPanel on macOS); every colour it reports is saved through
    /// the modal like the input's `onChange`. Where there is no system panel to show, the field
    /// opens the in-app Pick Color dialog instead.
    fn open_settings_system_color_panel(
        &mut self,
        kind: GpuiAppModalKind,
        key: String,
        initial: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let owner = self
            .update_native_app_modal(kind, cx, |_: &mut GpuiSettingsModalWindow, window, _| {
                system_color_panel::owner(window)
            })
            .flatten();
        let Some(mut picked) = system_color_panel::open(owner, initial) else {
            self.update_native_app_modal(kind, cx, |modal: &mut GpuiSettingsModalWindow, _, cx| {
                modal.open_in_app_color_picker(&key, cx);
            });
            return;
        };
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(hex) = picked.next().await {
                let key = key.clone();
                let delivered = this
                    .update(cx, |app, cx| {
                        app.update_native_app_modal(
                            kind,
                            cx,
                            |modal: &mut GpuiSettingsModalWindow, _, cx| {
                                modal.receive_system_color(&key, hex, cx);
                            },
                        )
                        .is_some()
                    })
                    .unwrap_or(false);
                if !delivered {
                    break;
                }
            }
        })
        .detach();
    }

    fn native_settings_modal_kind(&self) -> Option<GpuiAppModalKind> {
        self.settings_window_kind()
    }

    /// A fresh `sidebarState` hydrate (after a save anywhere) for the open native Settings modal
    /// or floating Theme Editor. Returns false when neither is open.
    pub(crate) fn refresh_native_settings_modal_sidebar_state(
        &mut self,
        message: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.remote_state_changed(&message, cx);
        let theme_editor = self.native_app_modal_kind() == Some(GpuiAppModalKind::ThemeEditor) && {
            let message = message.clone();
            self.update_native_app_modal(
                GpuiAppModalKind::ThemeEditor,
                cx,
                move |modal: &mut GpuiThemeEditorWindow, _window, cx| {
                    modal.receive_sidebar_state(message, cx);
                },
            )
            .is_some()
        };
        let Some(kind) = self.native_settings_modal_kind() else {
            return theme_editor;
        };
        self.update_native_app_modal(
            kind,
            cx,
            move |modal: &mut GpuiSettingsModalWindow, _window, cx| {
                modal.receive_sidebar_state(message, cx);
            },
        )
        .is_some()
            || theme_editor
    }

    /// CDXC:Settings 2026-11-05 WHY:
    /// The open Settings window resolved its palette once, at open, so choosing a theme preset or an appearance inside it left the window in the old colours until it was reopened.
    /// Every settings change now hands the open window the current panel palette, and its frame the current modal palette, on the same refresh that hands it the new settings.
    pub(crate) fn refresh_native_settings_modal_palette(&mut self, cx: &mut gpui::Context<Self>) {
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::ThemeEditor) {
            let palette = self.gpui_native_panel_palette();
            self.update_native_app_modal(
                GpuiAppModalKind::ThemeEditor,
                cx,
                move |modal: &mut GpuiThemeEditorWindow, _window, cx| {
                    modal.receive_palette(&palette, cx);
                },
            );
            self.refresh_native_app_modal_frame_palette(GpuiAppModalKind::ThemeEditor, cx);
        }
        let Some(kind) = self.native_settings_modal_kind() else {
            return;
        };
        let palette = self.gpui_native_panel_palette();
        self.update_native_app_modal(
            kind,
            cx,
            move |modal: &mut GpuiSettingsModalWindow, _window, cx| {
                modal.receive_palette(&palette, cx);
            },
        );
        self.refresh_native_app_modal_frame_palette(kind, cx);
    }

    /// A transient payload (`agentHookStatus`, `ghostexCliStatus`, `settingsActionStatus`, ...)
    /// or a modal message for the open native Settings modal or floating Theme Editor.
    pub(crate) fn receive_native_settings_modal_payload(
        &mut self,
        payload: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if let Some(store) = self.remote_store() {
            store.update(cx, |s, cx| s.receive_host_payload(payload.clone(), cx));
        }
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::ThemeEditor) {
            let payload = payload.clone();
            return self
                .update_native_app_modal(
                    GpuiAppModalKind::ThemeEditor,
                    cx,
                    move |modal: &mut GpuiThemeEditorWindow, _window, cx| {
                        modal.receive_host_payload(payload, cx);
                    },
                )
                .is_some();
        }
        // Settings, open in its own slot whatever other dialog is up (`settings_window`).
        let Some(kind) = self.native_settings_modal_kind() else {
            return false;
        };
        let payload = payload.clone();
        self.update_native_app_modal(
            kind,
            cx,
            move |modal: &mut GpuiSettingsModalWindow, _window, cx| {
                modal.receive_host_payload(payload, cx);
            },
        )
        .is_some()
    }
}

/// The system colour panel Chromium showed for `<input type="color">`, reporting `#rrggbb` picks.
mod system_color_panel {
    use futures::channel::mpsc::UnboundedReceiver;

    /// The Settings window's native handle, for owning the panel.
    pub(super) fn owner(window: &gpui::Window) -> Option<isize> {
        #[cfg(target_os = "windows")]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let handle = HasWindowHandle::window_handle(window).ok()?;
            match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = window;
            None
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn rgb_of(hex: &str) -> u32 {
        u32::from_str_radix(hex.trim().trim_start_matches('#'), 16).unwrap_or(0) & 0xff_ffff
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn hex_of(rgb: u32) -> String {
        format!("#{:06x}", rgb & 0xff_ffff)
    }

    /// Opens the panel at `initial`; `None` where this platform has none.
    pub(super) fn open(owner: Option<isize>, initial: &str) -> Option<UnboundedReceiver<String>> {
        #[cfg(target_os = "windows")]
        {
            let (sender, receiver) = futures::channel::mpsc::unbounded();
            let initial = rgb_of(initial);
            // ChooseColorW runs its own modal loop; like GPUI's file dialogs it gets its own
            // thread so the app keeps pumping the owner's messages.
            std::thread::Builder::new()
                .name("settings-color-dialog".into())
                .spawn(move || {
                    if let Some(rgb) = windows::choose_color(owner, initial) {
                        let _ = sender.unbounded_send(hex_of(rgb));
                    }
                })
                .ok()?;
            Some(receiver)
        }
        #[cfg(target_os = "macos")]
        {
            let _ = owner;
            Some(macos::show_color_panel(rgb_of(initial)))
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (owner, initial);
            None
        }
    }

    #[cfg(target_os = "windows")]
    mod windows {
        use std::sync::Mutex;
        use windows_sys::Win32::UI::Controls::Dialogs::{
            CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW,
        };

        /// The dialog's sixteen custom colours, kept for the session like Chromium's
        /// `g_custom_colors`.
        static CUSTOM_COLORS: Mutex<[u32; 16]> = Mutex::new([0; 16]);

        /// COLORREF is 0x00BBGGRR (and swapping back is the same operation).
        fn colorref(rgb: u32) -> u32 {
            ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff)
        }

        /// Chromium's `ColorChooserDialog`: `CC_ANYCOLOR | CC_FULLOPEN | CC_RGBINIT`, owned by the
        /// Settings window. `None` when cancelled.
        pub(super) fn choose_color(owner: Option<isize>, initial: u32) -> Option<u32> {
            let mut custom = CUSTOM_COLORS
                .lock()
                .map(|colors| *colors)
                .unwrap_or([0; 16]);
            let mut dialog = CHOOSECOLORW {
                lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
                hwndOwner: owner.unwrap_or(0) as _,
                rgbResult: colorref(initial),
                lpCustColors: custom.as_mut_ptr(),
                Flags: CC_ANYCOLOR | CC_FULLOPEN | CC_RGBINIT,
                ..Default::default()
            };
            let chosen = unsafe { ChooseColorW(&mut dialog) } != 0;
            if let Ok(mut colors) = CUSTOM_COLORS.lock() {
                *colors = custom;
            }
            chosen.then(|| colorref(dialog.rgbResult))
        }
    }

    #[cfg(target_os = "macos")]
    mod macos {
        use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
        use std::ffi::c_void;

        type Callback = extern "C" fn(context: *mut c_void, rgb: u32, finished: bool);

        unsafe extern "C" {
            /// native/macos/GpuiColorPanel.m
            fn GhostexGpuiShowColorPanel(rgb: u32, context: *mut c_void, callback: Callback);
        }

        extern "C" fn color_panel_event(context: *mut c_void, rgb: u32, finished: bool) {
            if context.is_null() {
                return;
            }
            if finished {
                drop(unsafe { Box::from_raw(context as *mut UnboundedSender<String>) });
                return;
            }
            let sender = unsafe { &*(context as *const UnboundedSender<String>) };
            let _ = sender.unbounded_send(super::hex_of(rgb));
        }

        /// NSColorPanel reports every change while it is open, as Chromium's `ColorPanelCocoa`
        /// did; the stream ends when the panel closes or another field takes it over.
        pub(super) fn show_color_panel(initial: u32) -> UnboundedReceiver<String> {
            let (sender, receiver) = unbounded();
            let context = Box::into_raw(Box::new(sender)) as *mut c_void;
            unsafe { GhostexGpuiShowColorPanel(initial, context, color_panel_event) };
            receiver
        }
    }
}
