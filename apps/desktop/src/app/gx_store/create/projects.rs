//! A project's Remove (Settings > Projects, the missing-folder dialog, a worktree project's menu)
//! and Close (a project's menu), performed in Rust.
//!
//! CDXC:Projects 2026-09-25 WHY:
//! The old runtime resolved the ids and made one call: `/api/removeProject` or
//! `/api/closeProjectToRecent` on this computer, `/api/removeProject` down a remote machine's
//! tunnel. The daemon's presentation drops a removed or parked project for every client
//! (`should_include_presentation_project`), so nothing local has to be edited by hand here: the
//! store hides the project from the press (`gx_store_hide_project`) until the stream says so, as
//! it tells every other client.
//!
//! CDXC:RemoteMachines 2026-09-25 WHY:
//! A remote project's Close now parks it on the REMOTE daemon (`/api/closeProjectToRecent`), the
//! same call Quick Access's Close already made. It used to park a machine-scoped row in this
//! app's client storage (`ghostex-gpui-remote-recent-projects`, the 2026-06-27 "client-local
//! parking" note), which only the runtime's HUD read and nothing could restore once the runtime's
//! Recent Projects arm was gone, while Quick Access showed and restored the machine's own list.
//! One model, the daemon's, is what every client and the web build can share.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/sidebar_close_project.rs (the successor Close names),
//! packages/gx-core/src/sidebar_actions/resolve.rs (`local_project_group_project_id`).

use std::time::Duration;

use ghostex_gx_core::{Event, Intent, ProjectKey, local_project_group_project_id};
use serde_json::{Value, json};

use super::super::gx_rpc;
use super::super::host::now_ms;
use super::super::sidebar_lifecycle::log_failed_call;
use crate::GhostexGpuiApp;
use crate::app::remote_conn::sidebar_rpc::GpuiRemoteSidebarRpcMode;

/// `requestRemoteGxserver`'s default timeout.
const REMOTE_TIMEOUT: Duration = Duration::from_secs(20);

impl GhostexGpuiApp {
    /// `removeProject(projectId)`: a machine-scoped id goes down that machine's tunnel.
    pub(super) fn gx_store_remove_project(
        &mut self,
        project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(project) = ProjectKey::parse_workspace_project_id(project_id) else {
            return;
        };
        self.gx_store.create.counters.project_removes += 1;
        if let Some(machine_id) = project.machine.remote_id() {
            let machine_id = machine_id.to_string();
            self.gx_store_remove_remote_project(&machine_id, project, cx);
            return;
        }
        self.gx_store_hide_project(&project, cx);
        cx.spawn(async move |this, cx| {
            let removed = gx_rpc(
                None,
                "/api/removeProject",
                json!({ "projectId": project.project_id }),
            )
            .await;
            if let Err(error) = removed {
                log_failed_call(&error.path, &error.message);
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_unhide_project(&project, cx);
                    this.gx_store_create_toast(
                        "error",
                        ghostex_i18n::tr("Couldn't remove the project"),
                        Some(ghostex_i18n::tr("It's back in the sidebar. Try again, or restart Ghostex if it keeps happening.")),
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    /// `removeProjectForGroup(groupId)`: a project's own group, on this computer or a machine.
    pub(super) fn gx_store_remove_project_for_group(
        &mut self,
        group_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(project) = ProjectKey::parse_sidebar_group_id(group_id) else {
            return;
        };
        let Some(machine_id) = project.machine.remote_id().map(str::to_string) else {
            self.gx_store_remove_project(&project.project_id, cx);
            return;
        };
        // `resolveRemotePresentationProjectScope`: the machine must be streaming this project.
        if self
            .gx_store
            .core
            .presentation()
            .project(&project)
            .is_none()
        {
            self.gx_store_create_toast(
                "warning",
                "Remote project removal unavailable",
                Some("Reconnect the remote machine before removing the project."),
                cx,
            );
            return;
        }
        self.gx_store.create.counters.project_removes += 1;
        self.gx_store_remove_remote_project(&machine_id, project, cx);
    }

    fn gx_store_remove_remote_project(
        &mut self,
        machine_id: &str,
        project: ProjectKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_hide_project(&project, cx);
        let task = self.start_gpui_remote_sidebar_rpc(
            machine_id,
            "/api/removeProject",
            Some(json!({ "projectId": project.project_id })),
            REMOTE_TIMEOUT,
            GpuiRemoteSidebarRpcMode::Awaited,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_unhide_project(&project, cx);
                    this.gx_store_create_toast(
                        "warning",
                        ghostex_i18n::tr("Couldn't remove the project"),
                        Some(ghostex_i18n::tr("It's back in the sidebar. Check that its computer is on, then try again.")),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// `closeProjectForGroup(groupId, successorSessionId)`. The successor, when the store named one
    /// (sidebar_close_project.rs), is focused first, so the active project moves straight to it.
    ///
    /// CDXC:Projects 2026-09-16 DECISION:
    /// User: closing a project in a Space stays in that Space and selects a non-sleeping session from the next project in the list.
    /// The successor is picked from the Space the user is in; it is focused before the park so the active project moves straight to it and never passes through the "no active project" state, which is what used to let the host land on a project outside the Space.
    pub(super) fn gx_store_close_project_for_group(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(group_id) = message.get("groupId").and_then(Value::as_str) else {
            return;
        };
        if let Some(successor) = message
            .get("successorSessionId")
            .and_then(Value::as_str)
            .filter(|successor| !successor.is_empty())
            .filter(|_| self.gx_store_close_goes_on_elsewhere())
        {
            self.dispatch_native_sidebar_command(
                json!({ "type": "focusSession", "sessionId": successor }),
                cx,
            );
        }
        let Some(project) = ProjectKey::parse_sidebar_group_id(group_id) else {
            return;
        };
        if let Some(machine_id) = project.machine.remote_id().map(str::to_string) {
            if self
                .gx_store
                .core
                .presentation()
                .project(&project)
                .is_none()
            {
                self.gx_store_create_toast(
                    "warning",
                    "Remote project close unavailable",
                    Some("Reconnect the remote machine before closing the project."),
                    cx,
                );
                return;
            }
            self.gx_store.create.counters.project_closes += 1;
            self.gx_store_hide_project(&project, cx);
            let task = self.start_gpui_remote_sidebar_rpc(
                &machine_id,
                "/api/closeProjectToRecent",
                Some(json!({ "projectId": project.project_id })),
                REMOTE_TIMEOUT,
                GpuiRemoteSidebarRpcMode::Awaited,
                cx,
            );
            cx.spawn(async move |this, cx| {
                if task.await.is_err() {
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_unhide_project(&project, cx);
                        this.gx_store_create_toast(
                            "error",
                            ghostex_i18n::tr("Couldn't close the project"),
                            Some(ghostex_i18n::tr("It's back in the sidebar. Check that its computer is on, then try again.")),
                            cx,
                        );
                    });
                }
            })
            .detach();
            return;
        }
        // `resolveProjectIdForGroup`: a project the sidebar has a group for.
        let Some(project_id) = local_project_group_project_id(
            &self.gx_store.core,
            &self.gx_store.sidebar_list.last_inputs,
            group_id,
        ) else {
            return;
        };
        self.gx_store.create.counters.project_closes += 1;
        // CDXC:Projects 2026-06-24-12:38:
        // GPUI reuses SidebarApp's macOS close/remove split. Close must call the gxserver park endpoint with the project id resolved from the live presentation group, then consume gxserver's authoritative parked row; never synthesize a Recent Project row or map Close to hard delete when resolution or the daemon mutation fails.
        let project = ProjectKey {
            project_id: project_id.clone(),
            ..project
        };
        self.gx_store_hide_project(&project, cx);
        cx.spawn(async move |this, cx| {
            let closed = gx_rpc(
                None,
                "/api/closeProjectToRecent",
                json!({ "projectId": project_id }),
            )
            .await;
            if let Err(error) = closed {
                log_failed_call(&error.path, &error.message);
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_unhide_project(&project, cx);
                    this.gx_store_create_toast(
                        "error",
                        ghostex_i18n::tr("Couldn't close the project"),
                        Some(ghostex_i18n::tr("It's back in the sidebar. Try again, or restart Ghostex if it keeps happening.")),
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    /// Close and Remove take the project out of the sidebar on the press.
    ///
    /// CDXC:Projects 2026-12-24 DECISION:
    /// User, on the page "What else can feel instant", picked "Rename or close a project": both show at once. If it fails, the old name or the project is back, and the name that was typed is kept for the next try. Before, each waited for the project's computer to answer.
    fn gx_store_hide_project(&mut self, project: &ProjectKey, cx: &mut gpui::Context<Self>) {
        self.gx_store_run_project_intent(
            Intent::HideProject {
                project: project.clone(),
            },
            cx,
        );
    }

    fn gx_store_unhide_project(&mut self, project: &ProjectKey, cx: &mut gpui::Context<Self>) {
        self.gx_store_run_project_intent(
            Intent::UnhideProject {
                project: project.clone(),
            },
            cx,
        );
    }

    /// One of the sidebar's own project edits, drawn right away.
    pub(crate) fn gx_store_run_project_intent(
        &mut self,
        intent: Intent,
        cx: &mut gpui::Context<Self>,
    ) {
        let output = self.gx_store.core.handle(Event::Intent(intent), now_ms());
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
            #[cfg(not(ghostex_web))]
            self.gx_store_publish_workspace_focus(cx);
        }
    }

    /// Sidebar/create toast shown above the bottom of the sidebar
    /// (CDXC:AppModal 2026-12-30 DECISION, Q3861-Q3865).
    pub(crate) fn gx_store_create_toast(
        &mut self,
        level: &str,
        title: &str,
        description: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut request = json!({ "level": level, "title": title, "type": "toast" });
        if let Some(description) = description {
            request["description"] = json!(description);
        }
        self.receive_gpui_sidebar_toast_bridge_message(&request, cx);
    }
}
