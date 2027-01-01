use crate::app::core::*;
use crate::app::helpers::titlebar::mode_switcher::*;
use crate::app::model::app_modal_kind::*;
use crate::app::model::runtime_state::*;
use crate::cef;

use super::{GpuiExtensionPlacement, GpuiExtensionSurfaceContext};

impl GhostexGpuiApp {
    pub(crate) fn extension_launch_context_value(&self) -> serde_json::Value {
        let snapshot = self.view_project_snapshot();
        let project_id = snapshot
            .and_then(|snapshot| snapshot.active_project_id.as_ref())
            .map(|id| id.0.as_str());
        let project = project_id.and_then(|id| self.extension_projects.get(id));
        serde_json::json!({
            "sessionId": self.active_extension_session_details()
                .and_then(|details| details.get("sessionId").cloned())
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default(),
            "projectPath": project
                .and_then(|project| project.path.as_deref())
                .or_else(|| snapshot.and_then(|snapshot| snapshot.in_memory_project_path.as_deref()).and_then(|path| path.to_str()))
                .unwrap_or(""),
            "projectName": project
                .map(|project| project.name.as_str())
                .filter(|name| !name.is_empty())
                .or_else(|| snapshot.map(|snapshot| snapshot.display_name.as_str()))
                .unwrap_or(""),
            "worktree": project.is_some_and(|project| project.is_worktree),
            "worktreeBranch": project
                .and_then(|project| project.worktree_branch.as_deref())
                .unwrap_or(""),
        })
    }

    pub(crate) fn extension_surface_context(
        &self,
        placement: GpuiExtensionPlacement,
    ) -> GpuiExtensionSurfaceContext {
        GpuiExtensionSurfaceContext {
            placement,
            start_session: self.active_extension_session_details(),
            is_view: false,
            is_sidebar_page: false,
        }
    }

    pub(crate) fn extension_view_context(&self) -> GpuiExtensionSurfaceContext {
        GpuiExtensionSurfaceContext {
            is_view: true,
            ..self.extension_surface_context(GpuiExtensionPlacement::View)
        }
    }

    /// The project an extension's page is told of, and runs its commands in. A view's is the one of
    /// its pane (`in_view_scope`), and Classic's own while its page has no pane: such a page can go
    /// on working out of sight while Flow shows another project. Any other page goes by the project
    /// on screen.
    pub(super) fn extension_page_project(
        &self,
        surface: &GpuiExtensionSurfaceContext,
    ) -> Option<&GpuiProjectSnapshot> {
        if surface.is_view {
            self.latest_sidebar_project_snapshot.as_ref()
        } else {
            self.view_project_snapshot()
        }
    }

    pub(crate) fn extension_context_payload(
        &self,
        surface: &GpuiExtensionSurfaceContext,
    ) -> serde_json::Value {
        let active_session = self.active_extension_session_details();
        let snapshot = self.extension_page_project(surface);
        let project_id = snapshot
            .and_then(|snapshot| snapshot.active_project_id.as_ref())
            .map(|id| id.0.as_str());
        let project_metadata = project_id.and_then(|id| self.extension_projects.get(id));
        let active_space_id = self
            .gx_store
            .sidebar_list
            .view()
            .spaces
            .iter()
            .find(|space| space.selected)
            .map(|space| space.id.as_str());
        serde_json::json!({
            "activeSession": active_session,
            "activeSpaceId": active_space_id,
            "startSession": surface.start_session,
            "project": {
                "name": project_metadata
                    .map(|project| project.name.as_str())
                    .filter(|name| !name.is_empty())
                    .or_else(|| snapshot.map(|snapshot| snapshot.display_name.as_str()))
                    .unwrap_or(""),
                "path": project_metadata
                    .and_then(|project| project.path.as_deref())
                    .or_else(|| snapshot.and_then(|snapshot| snapshot.in_memory_project_path.as_deref()).and_then(|path| path.to_str())),
            },
            "worktree": {
                "isWorktree": project_metadata.is_some_and(|project| project.is_worktree),
                "branch": project_metadata.and_then(|project| project.worktree_branch.as_deref()),
            },
            "placement": surface.placement.as_str(),
        })
    }

    pub(crate) fn active_extension_session_details(&self) -> Option<serde_json::Value> {
        self.sidebar_gxserver_presentation_focus_state
            .focused_session_id
            .as_deref()
            .and_then(|id| self.extension_session_details.get(id))
            .cloned()
    }

    pub(crate) fn send_context_to_extension_views(&mut self, cx: &mut gpui::Context<Self>) {
        let view_message = cef::sidebar_bridge_manifest::extension_bridge_context_changed_message(
            self.extension_context_payload(&self.extension_view_context()),
        );
        let view_surfaces = self
            .project_workarea_runtime_cef_surfaces
            .iter()
            .filter_map(|(slot, owned)| {
                let ProjectWorkareaCefSurfaceSlotKey::Extension(id) = slot else {
                    return None;
                };
                if gpui_custom_view(*id).is_some() {
                    return None;
                }
                self.extensions_snapshot
                    .installed
                    .contains_key(id.as_str())
                    .then(|| owned.surface.clone())
            })
            .collect::<Vec<_>>();
        for surface in view_surfaces {
            surface.update(cx, |surface, _| {
                surface.dispatch_extension_bridge_message(&view_message);
            });
        }
    }

    pub(crate) fn broadcast_extension_context_changes(&mut self, cx: &mut gpui::Context<Self>) {
        self.send_context_to_extension_views(cx);
        self.send_context_to_extension_web_blocks(cx);
        // Each pane of Flow hears of its own project.
        self.for_each_extension_pane(|app, _| app.send_context_to_extension_views(cx));

        if let Some(panel) = self
            .titlebar_extension_popup
            .as_ref()
            .and_then(|state| state.panel.clone())
        {
            let popup_message =
                cef::sidebar_bridge_manifest::extension_bridge_context_changed_message(
                    self.extension_context_payload(
                        &self.extension_surface_context(GpuiExtensionPlacement::Popup),
                    ),
                );
            panel.update(cx, |panel, cx| {
                panel.dispatch_bridge_message(&popup_message, cx);
            });
        }

        if let Some(handle) = self.app_modal_window {
            let modal_message =
                cef::sidebar_bridge_manifest::extension_bridge_context_changed_message(
                    self.extension_context_payload(
                        &self.extension_surface_context(GpuiExtensionPlacement::Modal),
                    ),
                );
            let _ = handle.update(cx, |host, _window, cx| {
                if !matches!(host.current_modal, GpuiAppModalKind::Extension(_)) {
                    return;
                }
                if let Some(surface) = host.surface.clone() {
                    surface.update(cx, |surface, _| {
                        surface.dispatch_extension_bridge_message(&modal_message);
                    });
                }
            });
        }
    }
}
