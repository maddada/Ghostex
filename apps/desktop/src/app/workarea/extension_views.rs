//! Extension-provided views: the process-wide runtime state of each extension's server, the
//! placeholder it shows while that server starts, and the bridge events its page sends.
//! Moved verbatim out of `app/workarea.rs` on 2026-09-20.

use crate::app::core::*;
use crate::app::extensions::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::titlebar::mode_switcher::*;
use crate::app::model::project_editor_placeholders::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::cef;
use crate::prelude::*;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Clone)]
enum ExtensionViewRuntimeState {
    Starting,
    Ready(ProjectWorkareaRealRuntimeUrl),
    Failed(String),
}

fn extension_view_runtime_states() -> &'static Mutex<HashMap<ExtensionId, ExtensionViewRuntimeState>>
{
    static STATES: OnceLock<Mutex<HashMap<ExtensionId, ExtensionViewRuntimeState>>> =
        OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn extension_view_runtime_state(id: ExtensionId) -> Option<ExtensionViewRuntimeState> {
    extension_view_runtime_states()
        .lock()
        .ok()?
        .get(&id)
        .cloned()
}

fn set_extension_view_runtime_state(id: ExtensionId, state: ExtensionViewRuntimeState) {
    if let Ok(mut states) = extension_view_runtime_states().lock() {
        states.insert(id, state);
    }
}

/// A pane opens this extension anew, so a server that could not start is tried once more.
pub(crate) fn forget_failed_extension_start(id: ExtensionId) {
    if let Ok(mut states) = extension_view_runtime_states().lock()
        && matches!(states.get(&id), Some(ExtensionViewRuntimeState::Failed(_)))
    {
        states.remove(&id);
    }
}

impl GhostexGpuiApp {
    /// CDXC:Extensions 2026-12-10 WHY:
    /// Each extension view's server address was kept for the life of the app, so once gxserver stopped that server (reinstall, update, switched off and on) the view's tab kept loading the dead address and said "refused to connect" until the app restarted. After every read of the installed extensions, an address is forgotten when its extension is gone, off, or has no server running at it, and a view on screen starts its server again and loads the new address. A failed start is forgotten only when the extension is gone or off, so a server that cannot start is not retried in a loop.
    pub(crate) fn forget_stopped_extension_view_runtimes(&mut self, cx: &mut gpui::Context<Self>) {
        let mut forgotten = Vec::new();
        if let Ok(mut states) = extension_view_runtime_states().lock() {
            states.retain(|id, state| {
                let extension = self
                    .extensions_snapshot
                    .installed
                    .get(id.as_str())
                    .filter(|extension| extension.enabled);
                let keep = match state {
                    ExtensionViewRuntimeState::Ready(url) => extension.is_some_and(|extension| {
                        extension.runtime_url.as_deref() == Some(url.value.as_str())
                    }),
                    ExtensionViewRuntimeState::Failed(_) => extension.is_some(),
                    ExtensionViewRuntimeState::Starting => true,
                };
                if !keep {
                    forgotten.push(*id);
                }
                keep
            });
        }
        if forgotten.is_empty() {
            return;
        }
        let on_screen: Vec<ExtensionId> = forgotten
            .into_iter()
            .filter(|id| {
                self.active_mode == TitlebarMode::Extension(*id)
                    || self
                        .web_place_page_on_screen()
                        .is_some_and(|place| place.view_id() == *id)
            })
            .collect();
        for id in &on_screen {
            self.ensure_extension_view_runtime_for_current_context(*id, cx);
        }
        if !on_screen.is_empty() {
            self.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
        }
        self.island_view_pages_due(cx);
    }

    pub(crate) fn installed_extension_view(
        &self,
        id: ExtensionId,
    ) -> Option<&GpuiInstalledExtension> {
        self.extensions_snapshot
            .installed
            .get(id.as_str())
            .filter(|extension| {
                extension.enabled
                    && extension.placements.contains(&GpuiExtensionPlacement::View)
                    && extension.placement == Some(GpuiExtensionPlacement::View)
            })
    }

    /// The address of the page a pane of Ghostex Flow still shows of an extension that is off now.
    /// Turning it off stopped its server, so the page can't be loaded again.
    pub(crate) fn page_of_extension_turned_off(
        &self,
        id: ExtensionId,
    ) -> Option<&ProjectWorkareaRealRuntimeUrl> {
        let slot = ProjectWorkareaCefSurfaceSlotKey::Extension(id);
        let page = self.project_workarea_runtime_cef_surfaces.get(&slot)?;
        let installed = self.extensions_snapshot.installed.get(id.as_str())?;
        let off = self.in_own_pane(TitlebarMode::Extension(id)) && !installed.enabled;
        off.then_some(&page.runtime_url)
    }

    pub(crate) fn extension_view_runtime_url(
        &self,
        id: ExtensionId,
    ) -> Option<ProjectWorkareaRealRuntimeUrl> {
        // The built-in Canvas shows the Files embed page on the open drawing (app/canvas/).
        if TitlebarMode::Extension(id).is_canvas() {
            return self.canvas_page_url();
        }
        if let Some(custom_view) = gpui_custom_view(id) {
            if !custom_view.enabled && !self.in_own_pane(TitlebarMode::Extension(id)) {
                return None;
            }
            if custom_view.definition.get("source").is_some() {
                return self.custom_project_view_url(id);
            }
            return ProjectWorkareaRealRuntimeUrl::from_authorized_runtime_url(custom_view.url);
        }
        if let Some(url) = self.page_of_extension_turned_off(id) {
            return Some(url.clone());
        }
        let extension = self.installed_extension_view(id)?;
        let presentation = gpui_extension_view_presentation(id)?;
        if presentation.server_is_static {
            return extension
                .runtime_url
                .clone()
                .and_then(ProjectWorkareaRealRuntimeUrl::from_authorized_runtime_url);
        }
        match extension_view_runtime_state(id) {
            Some(ExtensionViewRuntimeState::Ready(url)) => Some(url),
            Some(ExtensionViewRuntimeState::Starting | ExtensionViewRuntimeState::Failed(_))
            | None => None,
        }
    }

    pub(crate) fn extension_view_placeholder_signature(
        &self,
        id: ExtensionId,
    ) -> ProjectEditorPlaceholderSignature {
        let mode = TitlebarMode::Extension(id);
        let title = gpui_extension_view_presentation(id)
            .map(|presentation| presentation.title)
            .unwrap_or_else(|| id.as_str().to_string());
        if gpui_custom_view(id).is_some_and(|v| v.definition.get("source").is_some()) {
            return self.custom_project_view_placeholder(id);
        }
        if gpui_custom_view(id).is_some() {
            return ProjectEditorPlaceholderSignature {
                mode,
                title: Some(format!("Opening {title}…")),
                message: String::new(),
                actions: Vec::new(),
            };
        }
        let (title, message) = match extension_view_runtime_state(id) {
            Some(ExtensionViewRuntimeState::Failed(error)) => {
                (Some(format!("{title} could not start")), error)
            }
            Some(ExtensionViewRuntimeState::Starting) => {
                (Some(format!("Starting {title}…")), String::new())
            }
            Some(ExtensionViewRuntimeState::Ready(_)) => {
                (Some(format!("Opening {title}…")), String::new())
            }
            None if self.installed_extension_view(id).is_none() => (
                Some("Extension unavailable".to_string()),
                "This extension is no longer installed, enabled, or assigned to View.".to_string(),
            ),
            None => (Some(format!("Preparing {title}…")), String::new()),
        };
        ProjectEditorPlaceholderSignature {
            mode,
            title,
            message,
            actions: Vec::new(),
        }
    }

    /// A pane of Ghostex Flow shows this extension, and its server was not asked for yet. One that
    /// could not start is left alone, for this is asked again and again.
    pub(crate) fn start_extension_of_pane(
        &mut self,
        id: ExtensionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if gpui_custom_view(id).is_none() && extension_view_runtime_state(id).is_none() {
            self.ensure_extension_view_runtime_for_current_context(id, cx);
        }
    }

    pub(crate) fn ensure_extension_view_runtime_for_current_context(
        &mut self,
        id: ExtensionId,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if gpui_custom_view(id).is_some() {
            self.ensure_custom_project_views(cx);
            return false;
        }
        if self.installed_extension_view(id).is_none()
            || gpui_extension_view_presentation(id).is_some_and(|value| value.server_is_static)
            || matches!(
                extension_view_runtime_state(id),
                Some(ExtensionViewRuntimeState::Starting | ExtensionViewRuntimeState::Ready(_))
            )
        {
            return false;
        }
        let Some(snapshot) = self.latest_sidebar_project_snapshot.as_ref() else {
            return false;
        };
        let session_id = self
            .active_extension_session_details()
            .and_then(|details| details.get("sessionId").cloned())
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default();
        let project_id = snapshot.active_project_id.as_ref().map(|id| id.0.as_str());
        let project = project_id.and_then(|id| self.extension_projects.get(id));
        let params = serde_json::json!({
            "id": id.as_str(),
            "context": {
                "sessionId": session_id,
                "projectPath": project
                    .and_then(|project| project.path.as_deref())
                    .or_else(|| snapshot.in_memory_project_path.as_deref().and_then(|path| path.to_str()))
                    .unwrap_or(""),
                "projectName": project
                    .map(|project| project.name.as_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or(snapshot.display_name.as_str()),
                "worktree": project.is_some_and(|project| project.is_worktree),
                "worktreeBranch": project
                    .and_then(|project| project.worktree_branch.as_deref())
                    .unwrap_or(""),
            },
        });
        set_extension_view_runtime_state(id, ExtensionViewRuntimeState::Starting);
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
            let next_state = match result {
                Ok(result) => {
                    let status = result.get("status").and_then(serde_json::Value::as_object);
                    match status
                        .and_then(|status| status.get("state"))
                        .and_then(serde_json::Value::as_str)
                    {
                        Some("ready") => status
                            .and_then(|status| status.get("url"))
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                            .and_then(ProjectWorkareaRealRuntimeUrl::from_authorized_runtime_url)
                            .map(ExtensionViewRuntimeState::Ready)
                            .unwrap_or_else(|| {
                                ExtensionViewRuntimeState::Failed(
                                    "The extension did not provide a runtime URL.".to_string(),
                                )
                            }),
                        Some("failed") => ExtensionViewRuntimeState::Failed(
                            status
                                .and_then(|status| status.get("error"))
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("The extension failed to launch.")
                                .to_string(),
                        ),
                        _ => ExtensionViewRuntimeState::Failed(
                            "The extension did not reach its ready state.".to_string(),
                        ),
                    }
                }
                Err(error) => ExtensionViewRuntimeState::Failed(error),
            };
            set_extension_view_runtime_state(id, next_state);
            let _ = this.update(cx, |this, cx| {
                this.refresh_extensions_in_background(cx);
                this.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    pub(crate) fn extension_view_bridge_event_handler(
        &self,
        slot_key: ProjectWorkareaCefSurfaceSlotKey,
        loaded: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cx: &mut gpui::Context<Self>,
    ) -> cef::ExtensionBridgeEventHandler {
        let app = cx.entity().downgrade();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        Rc::new(move |event: cef::ExtensionBridgeEvent| {
            let app = app.clone();
            let loaded = loaded.clone();
            let mut async_cx = async_cx.clone();
            let foreground = foreground.clone();
            foreground
                .clone()
                .spawn(async move {
                    let _ = app.update_in(&mut async_cx, |this, _window, cx| {
                        let response_app = cx.entity().downgrade();
                        let response_async_cx = cx.to_async();
                        let response_foreground = cx.foreground_executor().clone();
                        let page = loaded.clone();
                        let responder: GpuiExtensionBridgeResponder = Rc::new(move |payload| {
                            let response_app = response_app.clone();
                            let mut response_async_cx = response_async_cx.clone();
                            let page = page.clone();
                            response_foreground
                                .spawn(async move {
                                    let _ = response_app.update_in(
                                        &mut response_async_cx,
                                        |this, _window, cx| {
                                            let Some((_, surface)) =
                                                this.extension_page(slot_key, &page)
                                            else {
                                                return;
                                            };
                                            surface.update(cx, |surface, _| {
                                                surface.dispatch_extension_bridge_message(&payload);
                                            });
                                        },
                                    );
                                })
                                .detach();
                        });
                        let close_app = cx.entity().downgrade();
                        let close_async_cx = cx.to_async();
                        let close_foreground = cx.foreground_executor().clone();
                        let page = loaded.clone();
                        let close_handler: GpuiExtensionCloseHandler = Rc::new(move || {
                            let close_app = close_app.clone();
                            let mut close_async_cx = close_async_cx.clone();
                            let page = page.clone();
                            close_foreground
                                .spawn(async move {
                                    let _ = close_app.update_in(
                                        &mut close_async_cx,
                                        |this, window, cx| {
                                            if this.close_extension_page(slot_key, &page, cx) {
                                                return;
                                            }
                                            if this.set_active_mode(
                                                TitlebarMode::Agents,
                                                window,
                                                cx,
                                            ) {
                                                cx.notify();
                                            }
                                        },
                                    );
                                })
                                .detach();
                        });
                        this.for_extension_page(slot_key, &loaded, |this| {
                            this.handle_extension_bridge_event(
                                event,
                                this.extension_view_context(),
                                responder,
                                Some(close_handler),
                                cx,
                            );
                        });
                    });
                })
                .detach();
        })
    }
}
