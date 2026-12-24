//! Settings in the page: the desktop's own Settings window (`app/window/settings_modal/`, linked whole) opened as an overlay canvas over the page, with the browser's answers to what it asks the app for. The desktop's lifecycle is `apps/desktop/src/app/settings_modal_lifecycle.rs`; this file answers the same commands.
//!
//! CDXC:WebGpui 2026-12-08 DECISION: User: "make the web build draw just like the dekstop app in terms of the layout of stuff please so we can use it for testing later". Settings opens here with the desktop's pages and saves through gxserver's `updateSettingsPatch`, the write the CLI and the phone use, so a Settings change can be tested in a browser. What a page cannot do (the system colour panel, a capture of the app window, a remote computer's tunnel, Touch ID) answers with a sentence instead.
use gpui::{AppContext as _, Context};
use serde_json::{Map, Value, json};

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::settings_modal::{
    GpuiSettingsModalWindow, GpuiThemeEditorWindow, SETTINGS_MODAL_HEIGHT, SETTINGS_MODAL_WIDTH,
    SettingsModalCommand, SettingsModalConfig, SettingsOpenRequest, THEME_EDITOR_HEIGHT,
    THEME_EDITOR_WIDTH, model::SettingsTabId, store::SETTINGS_WINDOW_MEMORY_KEYS,
};

/// The sentence a command answers with when only the app can do it.
const ONLY_IN_THE_APP: &str = "Open Settings in the Ghostex app for this.";

impl GhostexGpuiApp {
    pub(crate) fn make_remote_store(
        &self,
        mut request: SettingsOpenRequest,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Entity<crate::app::window::settings_modal::store::SettingsStore> {
        use crate::app::window::settings_modal::{
            palette::SettingsPalette, restore::OpenFormMemory, store::SettingsStore,
        };
        use gpui::AppContext as _;
        let kind = GpuiAppModalKind::Settings;
        request.gxserver_rpc_available = true;
        let state = self.web_settings_sidebar_state();
        let palette = SettingsPalette::resolve(&self.gpui_native_panel_palette());

        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_web_settings_modal_command(kind, command, cx)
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

    /// The page's sidebar state in the shape Settings reads (`hud.settings` holds the saved settings).
    fn web_settings_sidebar_state(&self) -> Value {
        let mut hud = (*self.gx_store_sidebar_hud_value()).clone();
        if !hud.is_object() {
            hud = json!({});
        }
        hud["settings"] = Value::Object(
            crate::shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .clone(),
        );
        if hud.get("projectSettingsProjects").is_none() {
            hud["projectSettingsProjects"] = Value::Array(self.web_project_settings_projects());
        }
        json!({ "hud": hud })
    }

    /// Settings > Projects' list from the page's own presentation: the rows the desktop builds from
    /// `/api/listProjects` (helpers/project/project_settings.rs, which the page does not compile),
    /// with the name, folder, icon and the project a worktree came from.
    fn web_project_settings_projects(&self) -> Vec<Value> {
        let Some(loaded) = self
            .gx_store
            .core
            .presentation()
            .loaded(&ghostex_gx_core::MachineId::Local)
        else {
            return Vec::new();
        };
        loaded
            .projects()
            .iter()
            .filter(|project| !project.is_no_project && !project.is_home && !project.is_help_home)
            .filter_map(|project| {
                let path = project
                    .path
                    .clone()
                    .filter(|path| !path.trim().is_empty())?;
                let mut item = json!({
                    "projectId": project.project_id,
                    "name": project.title,
                    "path": path,
                });
                if let Some(parent) = project
                    .worktree
                    .as_ref()
                    .and_then(|worktree| worktree.get("parentProjectId"))
                    .and_then(Value::as_str)
                    .filter(|parent| !parent.trim().is_empty())
                {
                    item["worktreeParentProjectId"] = json!(parent);
                }
                if let Some(icon) = project.discovered_icon_data_url.as_ref() {
                    item["iconDataUrl"] = json!(icon);
                }
                Some(item)
            })
            .collect()
    }

    /// Opens Settings on the page `kind` (or the `open` message) names, as the desktop's
    /// `open_gpui_settings_modal` does.
    pub(crate) fn open_gpui_settings_modal(
        &mut self,
        kind: GpuiAppModalKind,
        open_message: &Value,
        cx: &mut Context<Self>,
    ) {
        crate::app::window::settings_modal::tabs::theme::role_defaults::set_role_default_resolver(
            crate::app::helpers::theme_role_defaults::theme_role_default_rgba,
        );
        let mut request = SettingsOpenRequest::from_open_message(kind.modal_id(), open_message);
        // A new Settings window starts Devices fresh: its graph reloads when it shows.
        self.close_device_checks(cx);
        if request.preview_state.is_none()
            && (request.initial_tab
                == Some(crate::app::window::settings_modal::model::SettingsTabId::Remote)
                || request.initial_remote_section.is_some()
                || request.initial_remote_machine_id.is_some()
                || (request.initial_tab.is_none()
                    && request.initial_section.as_deref().is_some_and(|section| {
                        matches!(
                            section,
                            "remoteMachines"
                                | "easyConnect"
                                | "currentMachine"
                                | "remoteAdvanced"
                                | "remoteScreen"
                                | "tailscale"
                        )
                    })))
        {
            // Settings opens on Devices, whose page the app draws on what was asked.
            self.prepare_devices(request.clone(), cx);
            request.initial_tab =
                Some(crate::app::window::settings_modal::model::SettingsTabId::Remote);
        }
        request.account_launch_group = self.local_account_launch_group();
        if !self.show_terminal
            && let Some(key) = self.open_session.as_ref()
            && let Some((_, view)) = self.native_chats.get(key)
            && let Some(row) = self
                .gx_store
                .core
                .presentation()
                .loaded(&key.machine)
                .and_then(|loaded| loaded.server_session(&key.project_id, &key.session_id))
        {
            request.bind_account_chat(view, row);
        }
        request.gxserver_rpc_available = true;
        let config = SettingsModalConfig {
            palette: self.gpui_native_panel_palette(),
            request,
            sidebar_state: self.web_settings_sidebar_state(),
            open_forms: Value::Null,
            devices_page: Some(self.devices_page(cx)),
        };
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_web_settings_modal_command(kind, command, cx);
        });
        self.open_native_app_modal(
            kind,
            SETTINGS_MODAL_WIDTH,
            SETTINGS_MODAL_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiSettingsModalWindow::new(config, host, window, cx)),
            cx,
        );
    }

    /// The compact Theme Editor, which takes Settings' place as on the desktop.
    pub(crate) fn open_web_theme_editor_modal(&mut self, cx: &mut Context<Self>) {
        self.remove_settings_window(cx);
        let kind = GpuiAppModalKind::ThemeEditor;
        let mut request = SettingsOpenRequest::from_open_message("settings", &Value::Null);
        request.initial_tab = Some(SettingsTabId::Theme);
        request.gxserver_rpc_available = true;
        let config = SettingsModalConfig {
            palette: self.gpui_native_panel_palette(),
            request,
            sidebar_state: self.web_settings_sidebar_state(),
            open_forms: Value::Null,
            devices_page: None,
        };
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_web_settings_modal_command(kind, command, cx);
        });
        self.open_native_app_modal(
            kind,
            THEME_EDITOR_WIDTH,
            THEME_EDITOR_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiThemeEditorWindow::new(config, host, window, cx)),
            cx,
        );
    }

    /// Sends the newly read settings to an open Settings window, as the desktop's
    /// `refresh_native_settings_modal_sidebar_state` does after a save anywhere.
    pub(crate) fn refresh_web_settings_window(&mut self, cx: &mut Context<Self>) {
        let state = self.web_settings_sidebar_state();
        self.remote_state_changed(&state, cx);
        let palette = self.gpui_native_panel_palette();
        let Some(kind) = self.settings_window.as_ref().map(|modal| modal.kind) else {
            return;
        };
        self.update_native_app_modal(
            kind,
            cx,
            |settings: &mut GpuiSettingsModalWindow, _window, cx| {
                settings.receive_sidebar_state(state, cx);
                settings.receive_palette(&palette, cx);
            },
        );
    }

    /// A settings change, saved through gxserver; the page shows it at once and the change frame
    /// gxserver sends afterwards reads the saved file back.
    fn save_web_settings_patch(
        &mut self,
        patch: Map<String, Value>,
        source: String,
        cx: &mut Context<Self>,
    ) {
        if patch.contains_key("remoteMachines") {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Manage saved computers on desktop",
                "On the host, open Settings → Devices → Saved computers to make this change.",
                cx,
            );
            self.refresh_web_settings_window(cx);
            return;
        }
        let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        settings.extend(patch.clone());
        crate::shared_settings::install(settings);
        crate::app::helpers::apply_settings_theme_colours();
        // Where Settings was left belongs to the app's own window; gxserver takes no such key from
        // a page and would refuse the real settings saved with it.
        let mut patch = patch;
        patch.retain(|key, _| !SETTINGS_WINDOW_MEMORY_KEYS.contains(&key.as_str()));
        if patch.is_empty() {
            return;
        }
        cx.spawn(async move |_, _| {
            if let Err(error) = crate::app::gx_store::gx_rpc(
                None,
                "/api/dispatchRendererCommand",
                json!({
                    "action": "updateSettingsPatch",
                    "payload": { "patch": patch, "source": source },
                }),
            )
            .await
            {
                log::warn!("could not save the settings: {}", error.message);
            }
        })
        .detach();
    }

    fn handle_web_settings_modal_command(
        &mut self,
        kind: GpuiAppModalKind,
        command: SettingsModalCommand,
        cx: &mut Context<Self>,
    ) {
        match command {
            // A whole-settings save names every key; written as a patch, which gxserver merges.
            SettingsModalCommand::SavePatch { patch, source }
            | SettingsModalCommand::SaveSettings {
                settings: patch,
                source,
            } => {
                self.save_web_settings_patch(patch, source, cx);
                cx.refresh_windows();
            }
            // The desktop's bridge wraps it as `{ type: "sidebarCommand", message }` for its
            // handler, which needs the page's own window.
            SettingsModalCommand::PostMessage(message) => {
                let app = cx.weak_entity();
                cx.defer(move |cx| {
                    let Some(page) = cx.windows().first().copied() else {
                        return;
                    };
                    let _ = page.update(cx, |_, window, cx| {
                        let _ = app.update(cx, |app, cx| {
                            app.handle_gpui_app_modal_sidebar_command(
                                json!({ "message": message, "type": "sidebarCommand" }),
                                window,
                                cx,
                            );
                        });
                    });
                });
            }
            SettingsModalCommand::HostMessage(message) => {
                self.dispatch_gpui_sidebar_host_message(message, cx);
            }
            SettingsModalCommand::Toast {
                level,
                title,
                description,
            } => {
                self.dispatch_gpui_workspace_action_toast(&level, &title, &description, cx);
            }
            SettingsModalCommand::PreviewAppearance(_) => {}
            SettingsModalCommand::GxserverRpc {
                path,
                params,
                timeout,
                reply,
            } => {
                cx.spawn(async move |_, cx| {
                    let result =
                        crate::app::gx_store::gx_rpc_with_timeout(None, &path, params, timeout)
                            .await
                            .map_err(|error| error.message);
                    cx.update(|cx| reply(result, cx));
                })
                .detach();
            }
            SettingsModalCommand::ApproveRequest { reply, .. }
            | SettingsModalCommand::RemoteGxserverRpc { reply, .. } => {
                reply(Err(ONLY_IN_THE_APP.to_string()), cx);
            }
            SettingsModalCommand::HttpGet { reply, .. }
            | SettingsModalCommand::CaptureAppWindow { reply } => {
                reply(Err(ONLY_IN_THE_APP.to_string()), cx);
            }
            SettingsModalCommand::DefaultAgent { action, reply } => {
                let facts = self.gx_store_default_agent(action, cx);
                cx.defer(move |cx| reply(facts, cx));
            }
            SettingsModalCommand::CopyToClipboard(text) => {
                crate::app::helpers::gpui_copy_to_clipboard(
                    gpui::ClipboardItem::new_string(text),
                    cx,
                );
            }
            SettingsModalCommand::CopyImageToClipboard(bytes) => {
                let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
                crate::app::helpers::gpui_copy_picture_to_clipboard(&image, cx);
            }
            SettingsModalCommand::PickSystemColor { .. } => {
                self.dispatch_gpui_workspace_action_toast(
                    "info",
                    "No colour picker in the browser",
                    "Type the colour's hex code instead.",
                    cx,
                );
            }
            SettingsModalCommand::SaveOpenForms(_) => {}
            SettingsModalCommand::Close => {
                self.release_native_app_modal_window(kind, cx);
                self.close_device_checks(cx);
            }
            SettingsModalCommand::OpenThemeEditor => self.open_web_theme_editor_modal(cx),
            SettingsModalCommand::OpenThemeSettings => {
                self.open_gpui_settings_modal(
                    GpuiAppModalKind::Settings,
                    &json!({ "modal": "settings", "initialTab": "theme", "type": "open" }),
                    cx,
                );
            }
            SettingsModalCommand::OpenAccounts => {
                let switched = self.update_native_app_modal::<GpuiSettingsModalWindow, _>(
                    GpuiAppModalKind::Settings,
                    cx,
                    |settings, window, cx| {
                        settings.select_page(SettingsTabId::Accounts, window, cx)
                    },
                );
                if switched.is_none() {
                    self.open_gpui_settings_modal(
                        GpuiAppModalKind::Settings,
                        &json!({ "modal": "settings", "initialTab": "accounts", "type": "open" }),
                        cx,
                    );
                }
            }
        }
    }
}
