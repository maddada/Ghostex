//! Opening a project from outside its sidebar rows: the menu bar's project rows, a Quick Access
//! project row, the Automate board's Focus Project, a finished Add Project or folder pick, a
//! restored Recent Project, a new worktree, `ghostex switch-project` and `focus-group`.
//!
//! CDXC:Projects 2026-09-25 WHY:
//! This was the app runtime's `activateGpuiProject`, reached through `onMenuBarProjectActivation`.
//! It reads the project's machine afresh (`/api/readPresentationSnapshot`, as the runtime's
//! refresh did), lands on the remembered session or the first agent or terminal
//! (gx-core `plan_project_activation`), and creates the default agent (or a terminal) in a project
//! that has none, through the store's own create paths. Two rapid activations settle on the newer
//! one; the runtime ran both in turn and ended on the same project.
//!
//! SEE-ALSO: packages/gx-core/src/project_activation.rs, apps/desktop/src/app/gx_store/focus_perform.rs.

use ghostex_gx_core::protocol::PresentationSnapshot;
use ghostex_gx_core::{Intent, ProjectActivation, ProjectKey, plan_project_activation};
use serde_json::json;

use super::NewProjectStart;
use super::focus_perform::RowFocusOptions;
use super::gx_rpc;
use crate::GhostexGpuiApp;
use crate::app::model::GpuiPreferredAgentInterface;

/// What this app run activated. Memory only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectActivationCounters {
    pub(crate) requests: u64,
    pub(crate) focused: u64,
    pub(crate) created: u64,
    pub(crate) failed: u64,
    /// Overtaken by a newer activation before its read came back.
    pub(crate) superseded: u64,
    /// Planned from the machine's streamed rows, without reading its snapshot again.
    pub(crate) from_live_rows: u64,
}

#[derive(Default)]
pub(crate) struct ProjectActivationHost {
    pub(crate) counters: ProjectActivationCounters,
    /// Bumped by every activation, so a late answer can tell it is no longer the newest.
    generation: u64,
}

impl GhostexGpuiApp {
    /// `activateGpuiProject(projectId)` for a workspace project id (machine-scoped for a remote
    /// project). Returns whether the id named a project at all.
    pub(crate) fn gx_store_activate_project(
        &mut self,
        project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.gx_store_activate_project_starting(project_id, NewProjectStart::Default, cx)
    }

    /// Whether opening the project goes to a session it already has, instead of starting one.
    pub(crate) fn gx_store_project_has_a_session(&self, project: &ProjectKey) -> bool {
        let remembered = Self::gx_store_read_remembered_session(project);
        let machine = self.gx_store.core.presentation().machine(&project.machine);
        machine
            .and_then(|machine| machine.to_snapshot())
            .and_then(|snapshot| plan_project_activation(&snapshot, project, remembered.as_deref()))
            .is_some_and(|plan| !matches!(plan, ProjectActivation::Empty))
    }

    /// A project Add Project's New project form just made: opened like any added project, and
    /// started with what the form's Start picked instead of the default agent.
    pub(crate) fn gx_store_activate_new_project(
        &mut self,
        project_id: &str,
        start: NewProjectStart,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !crate::app::helpers::gpui_status_bridge_id_allowed(project_id) {
            return false;
        }
        self.gx_store_flush_local_selection(cx);
        self.gx_store_activate_project_starting(project_id, start, cx)
    }

    fn gx_store_activate_project_starting(
        &mut self,
        project_id: &str,
        start: NewProjectStart,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(project) = ProjectKey::parse_workspace_project_id(project_id.trim()) else {
            return false;
        };
        // A project of another workspace opens in the window that shows it
        // (workspace_windows/session_routing.rs); with none, the focus below switches this one.
        if project.machine.is_local()
            && let Some(app) = self.other_window_for_local_project(&project.project_id, cx)
        {
            let project_id = project_id.trim().to_string();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    app.gx_store_activate_project_starting(&project_id, start, cx)
                });
            });
            return true;
        }
        let host = &mut self.gx_store.project_activation;
        host.counters.requests += 1;
        host.generation += 1;
        let generation = host.generation;
        let remote = match project.machine.remote_id() {
            None => None,
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    self.gx_store_project_activation_failed(cx);
                    return true;
                }
            },
        };
        let remembered = Self::gx_store_read_remembered_session(&project);
        /*
        CDXC:Projects 2026-11-05 DECISION:
        User (Q1244): the app's own readers take what its live store already holds. The plan is
        made from the machine's streamed rows when they list the project; only a project they do not
        list yet (restored from Recent Projects or added a moment ago, which `plan_project_activation`
        exists for) reads the machine's snapshot again, about 0.9 MB on a Mac with 45 sessions.
        */
        let presentation = self.gx_store.core.presentation();
        let live_plan = presentation
            .loaded_live(&project.machine)
            .and_then(|_| presentation.machine(&project.machine)?.to_snapshot())
            .and_then(|snapshot| {
                plan_project_activation(&snapshot, &project, remembered.as_deref())
            });
        if let Some(plan) = live_plan {
            self.gx_store.project_activation.counters.from_live_rows += 1;
            self.gx_store_perform_project_activation(&project, plan, start, cx);
            return true;
        }
        cx.spawn(async move |this, cx| {
            let read = gx_rpc(
                remote,
                "/api/readPresentationSnapshot",
                json!({ "probe": true, "iconRefs": true }),
            )
            .await;
            // The answer is `{ snapshot }`, as the runtime's `fetchPresentationSnapshot` read it.
            let snapshot = read
                .ok()
                .and_then(|mut value| value.get_mut("snapshot").map(serde_json::Value::take))
                .and_then(|value| serde_json::from_value::<PresentationSnapshot>(value).ok());
            let _ = this.update(cx, |this, cx| {
                if this.gx_store.project_activation.generation != generation {
                    this.gx_store.project_activation.counters.superseded += 1;
                    return;
                }
                let plan = snapshot.as_ref().and_then(|snapshot| {
                    plan_project_activation(snapshot, &project, remembered.as_deref())
                });
                match plan {
                    Some(plan) => {
                        this.gx_store_perform_project_activation(&project, plan, start, cx)
                    }
                    None => this.gx_store_project_activation_failed(cx),
                }
            });
        })
        .detach();
        true
    }

    fn gx_store_perform_project_activation(
        &mut self,
        project: &ProjectKey,
        plan: ProjectActivation,
        start: NewProjectStart,
        cx: &mut gpui::Context<Self>,
    ) {
        crate::app::helpers::telemetry::record_gpui_project_opened_telemetry();
        match plan {
            ProjectActivation::Focus { session, is_agent } => {
                self.gx_store.project_activation.counters.focused += 1;
                let row_id = session.to_sidebar_session_id();
                self.gx_store_focus_session_row(
                    &row_id,
                    RowFocusOptions {
                        keep_view: false,
                        keep_sleeping: true,
                        preferred_interface: Some(match is_agent {
                            true => GpuiPreferredAgentInterface::Chat,
                            false => GpuiPreferredAgentInterface::Terminal,
                        }),
                        ..RowFocusOptions::default()
                    },
                    cx,
                );
                // The landing row is scrolled into view, as the runtime's pending reveal did.
                let request_id = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_micros() as u64);
                self.gx_store_note_local_sidebar_reveal(&row_id, request_id);
                self.gx_store_note_sidebar_reveal(&row_id, request_id, cx);
                self.gx_store_sidebar_state_changed(cx);
            }
            ProjectActivation::Empty => {
                self.gx_store.project_activation.counters.created += 1;
                let group_id = project.to_sidebar_group_id();
                if project.machine.is_local() {
                    // The project's group focus, which also switches this window to the
                    // project's workspace when it shows another one.
                    self.gx_store_focus_group_row(&group_id, cx);
                } else {
                    self.gx_store_focus_intent(
                        Intent::FocusProject {
                            project: project.clone(),
                        },
                        cx,
                    );
                    self.gx_store_publish_workspace_focus(cx);
                }
                match start {
                    NewProjectStart::Default => {
                        let agent_id = self.git_default_prompt_agent_id(None);
                        if self.gx_store_preferred_interface(&agent_id) == "chat" {
                            self.gx_store_request_agent_launch(
                                &agent_id,
                                Some(&group_id),
                                None,
                                cx,
                            );
                        } else {
                            self.gx_store_create_terminal(Some(&group_id), cx).detach();
                        }
                    }
                    // The launcher's own launch, so the pick is remembered for the project and its
                    // Space as a launch from its header would be.
                    NewProjectStart::Agent(agent_id) => {
                        self.gx_store_run_sidebar_agent_message(
                            &json!({ "agentId": agent_id, "groupId": group_id }),
                            cx,
                        );
                    }
                    NewProjectStart::Terminal => {
                        self.gx_store_create_terminal(Some(&group_id), cx).detach();
                    }
                    NewProjectStart::Nothing => {}
                    NewProjectStart::Coordinator(Some(request)) => {
                        self.gx_store_start_first_coordinator(&group_id, request, cx);
                    }
                    NewProjectStart::Coordinator(None) => {
                        self.start_new_coordinator_draft(Some(group_id), cx);
                    }
                }
            }
        }
    }

    fn gx_store_project_activation_failed(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store.project_activation.counters.failed += 1;
        self.receive_gpui_sidebar_toast_bridge_message(
            &json!({
                "level": "warning",
                "title": "The project didn't open. Click it again in the sidebar.",
                "type": "toast",
            }),
            cx,
        );
    }
}
