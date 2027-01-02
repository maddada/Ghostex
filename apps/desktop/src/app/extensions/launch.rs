use std::rc::Rc;
use std::time::Duration;

use gpui::Action;
use gpui::{Bounds, Pixels, Window};

use crate::*;

#[derive(Clone, Debug, Eq, PartialEq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct LaunchGpuiExtension {
    pub(crate) extension_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleGpuiExtensionPin {
    pub(crate) extension_id: String,
    pub(crate) pinned: bool,
}

/// CDXC:Extensions 2026-11-08 DECISION:
/// User: right-clicking a pinned extension's icon in the work area header offers "Unpin from header" and "Disable extension" besides "Extension Store". Disable writes the same `enabled: false` the Settings > Extensions page's Enabled switch writes (that switch has no confirmation or undo, so neither does this).
#[derive(Clone, Debug, Eq, PartialEq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct DisableGpuiExtension {
    pub(crate) extension_id: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct BrowseGpuiExtensions;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GpuiExtensionLaunch {
    View(ExtensionId),
    Popup(ExtensionId),
    Modal(ExtensionId),
    TerminalPane(ExtensionId),
}

impl GhostexGpuiApp {
    pub(crate) fn start_pinned_extension_runtimes(
        &mut self,
        ids: Vec<ExtensionId>,
        cx: &mut gpui::Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let context = self.extension_launch_context_value();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let starts = ids.into_iter().map(|id| {
                let background = background.clone();
                let params = serde_json::json!({
                    "id": id.as_str(),
                    "context": context.clone(),
                });
                async move {
                    background
                        .spawn(async move {
                            gpui_gxserver_rpc_result(
                                "/api/startExtension",
                                &params,
                                Duration::from_secs(65),
                            )
                        })
                        .await
                }
            });
            let _ = futures::future::join_all(starts).await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_extensions_in_background(cx);
            });
        })
        .detach();
    }

    pub(crate) fn extension_launch_for_id(&self, id: ExtensionId) -> Option<GpuiExtensionLaunch> {
        let extension = self
            .extensions_snapshot
            .installed
            .get(id.as_str())
            .filter(|extension| extension.enabled)?;
        if extension.terminal_pane {
            return Some(GpuiExtensionLaunch::TerminalPane(id));
        }
        match extension.placement? {
            GpuiExtensionPlacement::View => Some(GpuiExtensionLaunch::View(id)),
            GpuiExtensionPlacement::Popup => Some(GpuiExtensionLaunch::Popup(id)),
            GpuiExtensionPlacement::Modal => Some(GpuiExtensionLaunch::Modal(id)),
        }
    }

    /// The enabled extensions Quick Access lists as "Open <title>" rows, filtered by the current
    /// view's project scope (in Flow, the active strip's project; in Classic, the selected project).
    ///
    /// CDXC:Extensions 2027-01-02 WHY:
    /// Popup extensions are listed alongside terminal-pane, view and modal extensions because in Ghostex Flow (and when unpinned in Classic) they have no header icon on screen to open from.
    pub(crate) fn quick_access_extensions(&self) -> Vec<ghostex_gx_core::QuickAccessExtension> {
        let mut extensions: Vec<ghostex_gx_core::QuickAccessExtension> = self
            .extensions_snapshot
            .installed
            .values()
            .filter_map(|extension| {
                let id = ExtensionId::new(&extension.id)?;
                let launch = self.quick_access_extension_launch(id)?;
                let kind = match launch {
                    GpuiExtensionLaunch::TerminalPane(_) => "terminal",
                    GpuiExtensionLaunch::View(_) => "view",
                    GpuiExtensionLaunch::Modal(_) => "modal",
                    GpuiExtensionLaunch::Popup(_) => "popup",
                };
                Some(ghostex_gx_core::QuickAccessExtension {
                    id: extension.id.clone(),
                    title: extension.title.clone(),
                    description: extension.description.clone(),
                    kind: kind.to_string(),
                })
            })
            .collect();
        extensions.sort_by(|left, right| {
            left.title
                .to_ascii_lowercase()
                .cmp(&right.title.to_ascii_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        extensions
    }

    /// The project or installed extensions can change while the picker is open.
    fn quick_access_extension_launch(&self, id: ExtensionId) -> Option<GpuiExtensionLaunch> {
        if !self.view_scope_allows_in_view(&extension_view_scope_key(id.as_str())) {
            return None;
        }
        let launch = self.extension_launch_for_id(id)?;
        // Only terminal panes work without the built-in browser.
        if !matches!(launch, GpuiExtensionLaunch::TerminalPane(_))
            && crate::app::helpers::web_runtime_removed::web_runtime_removed()
        {
            return None;
        }
        Some(launch)
    }

    /// A Quick Access "Open <title>" row, or Open in Settings: the same launch as the header's
    /// extension list.
    pub(crate) fn launch_extension_from_quick_access(
        &mut self,
        extension_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(id) = ExtensionId::new(extension_id) else {
            return;
        };
        match self.quick_access_extension_launch(id) {
            Some(GpuiExtensionLaunch::Modal(id)) => {
                self.open_gpui_extension_modal(id, Some(window), cx);
            }
            Some(GpuiExtensionLaunch::TerminalPane(id)) => {
                self.launch_terminal_pane_extension(id, cx);
            }
            Some(GpuiExtensionLaunch::Popup(id)) => {
                self.open_extension_popup(id, None, window, cx);
            }
            None if !self.extension_side_panel_offered(id) => {
                self.dispatch_gpui_workspace_action_toast(
                    "warning",
                    "Extension unavailable",
                    "Check its status in Settings > Extensions and make sure it’s visible in this project.",
                    cx,
                );
            }
            // Settings can also open a sidebar extension's native side panel.
            Some(GpuiExtensionLaunch::View(_)) | None => {
                let opened = self.in_strip_project(|app| {
                    app.set_active_mode(TitlebarMode::Extension(id), window, cx)
                });
                if !opened {
                    let title = self.extension_view_title(id);
                    self.dispatch_gpui_workspace_action_toast(
                        "warning",
                        &format!("{title} could not open"),
                        "Open a project that shows it first.",
                        cx,
                    );
                }
            }
        }
    }

    pub(crate) fn launch_extension_from_titlebar(
        &mut self,
        extension_id: &str,
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(id) = ExtensionId::new(extension_id) else {
            return false;
        };
        let Some(launch) = self.extension_launch_for_id(id) else {
            return false;
        };
        match launch {
            GpuiExtensionLaunch::View(id) => {
                self.close_titlebar_extension_popup(window, cx);
                self.set_active_mode(TitlebarMode::Extension(id), window, cx)
            }
            GpuiExtensionLaunch::Popup(id) => {
                self.open_extension_popup(id, Some(trigger_bounds), window, cx)
            }
            GpuiExtensionLaunch::Modal(id) => {
                self.close_titlebar_extension_popup(window, cx);
                self.open_gpui_extension_modal(id, Some(window), cx)
            }
            GpuiExtensionLaunch::TerminalPane(id) => {
                self.close_titlebar_extension_popup(window, cx);
                self.launch_terminal_pane_extension(id, cx)
            }
        }
    }

    pub(crate) fn update_extension_pin(
        &mut self,
        extension_id: String,
        pinned: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_extension_state_patch(
            extension_id,
            serde_json::json!({ "pinned": pinned }),
            "The extension pin state could not be saved.",
            cx,
        );
    }

    /// Turns an extension off the way Settings > Extensions' Enabled switch does.
    pub(crate) fn disable_extension(&mut self, extension_id: String, cx: &mut gpui::Context<Self>) {
        self.set_extension_enabled(extension_id, false, cx);
    }

    /// Settings > Extensions' Enabled switch.
    pub(crate) fn set_extension_enabled(
        &mut self,
        extension_id: String,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_extension_state_patch(
            extension_id,
            serde_json::json!({ "enabled": enabled }),
            if enabled {
                "The extension could not be turned on."
            } else {
                "The extension could not be disabled."
            },
            cx,
        );
    }

    fn update_extension_state_patch(
        &mut self,
        extension_id: String,
        patch: serde_json::Value,
        failure: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        let params = serde_json::json!({
            "id": &extension_id,
            "patch": patch,
        });
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move { extension_rpc_result("/api/updateExtensionState", &params) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    this.refresh_extensions_in_background(cx);
                } else {
                    this.dispatch_gpui_workspace_action_toast("warning", "Extensions", failure, cx);
                    this.sidebar_rail_extensions_answered(Some(&extension_id), cx);
                }
            });
        })
        .detach();
    }

    /// A header button toggles its popup. An Open command without a button keeps it open.
    fn open_extension_popup(
        &mut self,
        id: ExtensionId,
        trigger: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self
            .titlebar_extension_popup
            .as_ref()
            .is_some_and(|state| state.id == id)
        {
            if trigger.is_some() {
                self.close_titlebar_extension_popup(window, cx);
            } else {
                self.titlebar_dropdown_focus_handle.focus(window, cx);
            }
            return true;
        }
        let trigger_bounds = trigger.unwrap_or_else(|| self.sidebar_menu_panel_trigger_bounds());
        let Some(extension) = self
            .extensions_snapshot
            .installed
            .get(id.as_str())
            .filter(|extension| {
                extension.enabled && extension.placement == Some(GpuiExtensionPlacement::Popup)
            })
            .cloned()
        else {
            return false;
        };
        self.close_gpui_titlebar_popup(None, window, cx);
        self.close_titlebar_extension_popup(window, cx);
        self.titlebar_extension_popup_generation =
            self.titlebar_extension_popup_generation.wrapping_add(1);
        let generation = self.titlebar_extension_popup_generation;
        let size = extension.popup_size.unwrap_or(GpuiExtensionPopupSize {
            width: TITLEBAR_EXTENSION_POPUP_DEFAULT_WIDTH,
            height: TITLEBAR_EXTENSION_POPUP_DEFAULT_HEIGHT,
        });
        self.titlebar_dropdown_previous_focus_handle = window.focused(cx);
        self.titlebar_dropdown_focus_handle.focus(window, cx);
        self.titlebar_extension_popup = Some(GpuiTitlebarExtensionPopupState {
            id,
            account: false,
            trigger_bounds,
            size,
            generation,
            panel: None,
            error: None,
            waiting_for_web_runtime: None,
        });
        cx.notify();

        if let Some(url) = extension.runtime_url.clone() {
            self.schedule_titlebar_extension_panel_creation(generation, id, url, cx);
        } else {
            self.start_titlebar_extension_runtime(generation, id, cx);
        }
        true
    }

    pub(crate) fn close_titlebar_extension_popup(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.titlebar_extension_popup_generation =
            self.titlebar_extension_popup_generation.wrapping_add(1);
        if let Some(mut state) = self.titlebar_extension_popup.take()
            && let Some(panel) = state.panel.take()
        {
            panel.update(cx, |panel, cx| panel.set_visible(false, cx));
        }
        if self
            .titlebar_dropdown_focus_handle
            .contains_focused(window, cx)
            && let Some(previous) = self.titlebar_dropdown_previous_focus_handle.take()
        {
            previous.focus(window, cx);
        } else {
            self.titlebar_dropdown_previous_focus_handle = None;
        }
        cx.notify();
    }

    fn start_titlebar_extension_runtime(
        &mut self,
        generation: u64,
        id: ExtensionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let params = serde_json::json!({
            "id": id.as_str(),
            "context": self.extension_launch_context_value(),
        });
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    gpui_gxserver_rpc_result(
                        "/api/startExtension",
                        &params,
                        Duration::from_secs(65),
                    )
                })
                .await;
            let mut ready_url = None;
            let error = match result {
                Ok(result) => {
                    let status = result.get("status").and_then(serde_json::Value::as_object);
                    match status
                        .and_then(|status| status.get("state"))
                        .and_then(serde_json::Value::as_str)
                    {
                        Some("ready") => {
                            ready_url = status
                                .and_then(|status| status.get("url"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string);
                            ready_url
                                .is_none()
                                .then(|| "The extension did not provide a runtime URL.".to_string())
                        }
                        Some("failed") => Some(
                            status
                                .and_then(|status| status.get("error"))
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("The extension failed to launch.")
                                .to_string(),
                        ),
                        _ => Some("The extension did not reach its ready state.".to_string()),
                    }
                }
                Err(error) => Some(error),
            };
            let _ = this.update(cx, |this, cx| {
                let current = this
                    .titlebar_extension_popup
                    .as_ref()
                    .is_some_and(|state| state.generation == generation && state.id == id);
                if !current {
                    return;
                }
                if let Some(error) = error {
                    if let Some(state) = this.titlebar_extension_popup.as_mut() {
                        state.error = Some(error);
                    }
                    cx.notify();
                    return;
                }
                if let Some(url) = ready_url {
                    this.schedule_titlebar_extension_panel_creation(generation, id, url, cx);
                }
                this.refresh_extensions_in_background(cx);
            });
        })
        .detach();
    }

    fn titlebar_extension_bridge_event_handler(
        &self,
        generation: u64,
        id: ExtensionId,
        cx: &mut gpui::Context<Self>,
    ) -> cef::ExtensionBridgeEventHandler {
        let app = cx.entity().downgrade();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        Rc::new(move |event: cef::ExtensionBridgeEvent| {
            let app = app.clone();
            let mut async_cx = async_cx.clone();
            let foreground = foreground.clone();
            foreground
                .clone()
                .spawn(async move {
                    let _ = app.update_in(&mut async_cx, |this, _window, cx| {
                        let response_app = cx.entity().downgrade();
                        let response_async_cx = cx.to_async();
                        let response_foreground = cx.foreground_executor().clone();
                        let responder: GpuiExtensionBridgeResponder = Rc::new(move |payload| {
                            let response_app = response_app.clone();
                            let mut response_async_cx = response_async_cx.clone();
                            response_foreground
                                .spawn(async move {
                                    let _ = response_app.update_in(
                                        &mut response_async_cx,
                                        |this, _window, cx| {
                                            let Some(panel) = this
                                                .titlebar_extension_popup
                                                .as_ref()
                                                .filter(|state| {
                                                    state.generation == generation && state.id == id
                                                })
                                                .and_then(|state| state.panel.clone())
                                            else {
                                                return;
                                            };
                                            panel.update(cx, |panel, cx| {
                                                panel.dispatch_bridge_message(&payload, cx);
                                            });
                                        },
                                    );
                                })
                                .detach();
                        });
                        let close_app = cx.entity().downgrade();
                        let close_async_cx = cx.to_async();
                        let close_foreground = cx.foreground_executor().clone();
                        let close_handler: GpuiExtensionCloseHandler = Rc::new(move || {
                            let close_app = close_app.clone();
                            let mut close_async_cx = close_async_cx.clone();
                            close_foreground
                                .spawn(async move {
                                    let _ = close_app.update_in(
                                        &mut close_async_cx,
                                        |this, window, cx| {
                                            let current = this
                                                .titlebar_extension_popup
                                                .as_ref()
                                                .is_some_and(|state| {
                                                    state.generation == generation && state.id == id
                                                });
                                            if current {
                                                this.close_titlebar_extension_popup(window, cx);
                                            }
                                        },
                                    );
                                })
                                .detach();
                        });
                        this.handle_extension_bridge_event(
                            event,
                            this.extension_surface_context(GpuiExtensionPlacement::Popup),
                            responder,
                            Some(close_handler),
                            cx,
                        );
                    });
                })
                .detach();
        })
    }

    fn schedule_titlebar_extension_panel_creation(
        &mut self,
        generation: u64,
        id: ExtensionId,
        url: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(extension) = self.extensions_snapshot.installed.get(id.as_str()) else {
            return;
        };
        let Some(bridge_surface) = extension.bridge_surface_spec_for_url(&url) else {
            if let Some(state) = self
                .titlebar_extension_popup
                .as_mut()
                .filter(|state| state.generation == generation && state.id == id)
            {
                state.error = Some("The extension returned an invalid runtime URL.".to_string());
                cx.notify();
            }
            return;
        };
        // A page can only be created once CEF runs: the popup shows the web runtime prompt (or
        // its skeleton while CEF starts) and `retry_titlebar_extension_popup_after_cef_ready`
        // creates it then.
        if !cef::context_initialized() {
            if let Some(state) = self
                .titlebar_extension_popup
                .as_mut()
                .filter(|state| state.generation == generation && state.id == id)
            {
                state.waiting_for_web_runtime = Some(url);
                cx.notify();
            }
            if crate::app::helpers::web_runtime::web_runtime_available() {
                cef::request_runtime();
            }
            return;
        }
        if (cef::windowless_pages() || self.islands_on()) && cef::gpu_pages_paused() {
            if let Some(state) = self
                .titlebar_extension_popup
                .as_mut()
                .filter(|state| state.generation == generation && state.id == id)
            {
                state.panel = Some(GpuiTitlebarExtensionPanel::paused(id, cx));
                cx.notify();
            }
            return;
        }
        let parent_ns_view = self.parent_ns_view;
        let event_handler = self.titlebar_extension_bridge_event_handler(generation, id, cx);
        let app = cx.entity().downgrade();
        let foreground = cx.foreground_executor().clone();
        let mut async_cx = cx.to_async();
        foreground
            .spawn(async move {
                let flow_frame = app
                    .update_in(&mut async_cx, |this, window, _| {
                        let bounds = this.titlebar_extension_popup_bounds(window)?;
                        // Inside the border.
                        let inside = bounds.dilate(gpui::px(-1.0));
                        this.islands_on().then(|| (inside, window.scale_factor()))
                    })
                    .ok()
                    .flatten();
                let result = GpuiTitlebarExtensionPanel::create_browser(
                    parent_ns_view,
                    id,
                    &url,
                    Some(bridge_surface),
                    Some(event_handler),
                    None,
                    flow_frame,
                );
                let _ = app.update_in(&mut async_cx, |this, _window, cx| {
                    this.attach_titlebar_extension_panel(generation, id, result, cx);
                });
            })
            .detach();
    }

    /// Creates the open popup's page once CEF is ready (or asks CEF to start after an install).
    pub(crate) fn retry_titlebar_extension_popup_after_cef_ready(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((generation, id, waiting)) =
            self.titlebar_extension_popup.as_ref().and_then(|state| {
                state
                    .waiting_for_web_runtime
                    .clone()
                    .map(|url| (state.generation, state.id, url))
            })
        else {
            return;
        };
        if !cef::context_initialized() {
            if crate::app::helpers::web_runtime::web_runtime_available() {
                cef::request_runtime();
            }
            return;
        }
        if let Some(state) = self.titlebar_extension_popup.as_mut() {
            state.waiting_for_web_runtime = None;
        }
        self.schedule_titlebar_extension_panel_creation(generation, id, waiting, cx);
    }

    pub(crate) fn attach_titlebar_extension_panel(
        &mut self,
        generation: u64,
        id: ExtensionId,
        result: Result<Rc<CefBrowser>, String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let drawn = cef::windowless_pages() || self.islands_on();
        let Some(state) = self
            .titlebar_extension_popup
            .as_mut()
            .filter(|state| state.generation == generation && state.id == id)
        else {
            if let Ok(browser) = result {
                browser.set_visible(false);
            }
            return;
        };
        match result {
            Ok(browser) => {
                let panel = GpuiTitlebarExtensionPanel::from_browser(id, browser, cx);
                panel.update(cx, |panel, cx| panel.set_visible(true, cx));
                state.panel = Some(panel);
            }
            Err(_) if drawn && cef::gpu_pages_paused() => {
                state.panel = Some(GpuiTitlebarExtensionPanel::paused(id, cx));
            }
            Err(error) => {
                state.error = Some(format!("The extension panel could not be created: {error}"));
            }
        }
        cx.notify();
    }
}
