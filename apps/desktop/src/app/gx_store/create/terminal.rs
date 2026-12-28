//! A terminal create: the empty-sidebar double-click, a project header's Create a Terminal and New
//! Session row, the New Thread picker's Terminal, the Quick Terminal and the second step of the
//! onboarding's first session, performed in Rust (`createSession`, `createProjectTerminal`,
//! `createQuickTerminal` in the old runtime).
//!
//! The calls are the runtime's: `/api/createSession` on this computer or down a remote machine's
//! tunnel, a created session placed into the user-made group the create named, then the session
//! opened. A project whose folder is gone opens the Missing Project Folder dialog instead, before
//! the call and when the daemon refuses with `projectPathUnavailable`.
//!
//! SEE-ALSO: packages/gx-core/src/session_create/ (target and params),
//! apps/desktop/src/app/gx_store/create/focus_created.rs (the open).

use std::time::Duration;

use ghostex_gx_core::{
    ActiveGroup, CreateTarget, MachineId, ProjectKey, SessionKey, created_session,
    terminal_create_params, terminal_create_target,
};
use serde_json::{Value, json};

use super::super::gx_rpc;
use super::start::{Landed, Start, StartProblem};
use crate::GhostexGpuiApp;
use crate::app::remote_conn::sidebar_rpc::GpuiRemoteSidebarRpcMode;

/// `requestRemoteGxserver`'s default timeout.
pub(super) const REMOTE_TIMEOUT: Duration = Duration::from_secs(20);

/// For who waits for the start of a chat or terminal: the user reads it at the project's header.
pub(super) const FOLDER_IS_GONE: &str = "The project's folder is missing.";
pub(super) const NOT_NAMED: &str = "Ghostex server answered without the new session.";

impl GhostexGpuiApp {
    /// The group a create names when the message names none: the runtime's `activeGroupId`, which
    /// the store's focus mirrors.
    pub(crate) fn gx_store_active_group_id(&self) -> Option<String> {
        self.gx_store
            .core
            .focus()
            .active_group
            .as_ref()
            .map(ActiveGroup::to_sidebar_group_id)
    }

    /// `this.activeProjectId`: this computer's active project, never a remote one.
    pub(super) fn gx_store_active_local_project_id(&self) -> Option<String> {
        self.gx_store
            .core
            .focus()
            .active_project
            .as_ref()
            .filter(|project| project.machine.is_local())
            .map(|project| project.project_id.clone())
    }

    /// `createSession(groupId = this.activeGroupId)`. The task resolves when the create has come
    /// back, with the failure a caller that awaited it (the onboarding's first session) reports.
    pub(crate) fn gx_store_create_terminal(
        &mut self,
        group_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        let group_id = group_id
            .map(str::to_string)
            .or_else(|| self.gx_store_active_group_id());
        let active_project = self.gx_store_active_local_project_id();
        self.gx_store.create.counters.terminal_creates += 1;
        match terminal_create_target(group_id.as_deref(), active_project.as_deref()) {
            CreateTarget::Remote { project, subgroup } => {
                self.gx_store_make_terminal(project, subgroup, None, cx)
            }
            CreateTarget::Local {
                project_id: Some(project_id),
                subgroup,
            } => self.gx_store_make_terminal(ProjectKey::local(project_id), subgroup, None, cx),
            CreateTarget::Local {
                project_id: None,
                subgroup,
            } => self.gx_store_create_local_terminal(None, subgroup, None, cx),
        }
    }

    /// `pending` is the row of one that did not start and is tried again (failed_start.rs).
    pub(super) fn gx_store_make_terminal(
        &mut self,
        project: ProjectKey,
        subgroup: Option<String>,
        pending: Option<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        if project.machine.is_local() {
            self.gx_store_create_local_terminal(Some(project.project_id), subgroup, pending, cx)
        } else {
            self.gx_store_create_remote_terminal(project, subgroup, pending, cx);
            gpui::Task::ready(Ok(()))
        }
    }

    fn gx_store_create_local_terminal(
        &mut self,
        project_id: Option<String>,
        subgroup: Option<String>,
        pending: Option<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        if let Some(project_id) = project_id.as_deref()
            && !self.gx_store_ensure_local_project_path_available(project_id, cx)
        {
            self.gx_store_cancel_pending_session(pending.as_ref(), cx);
            return gpui::Task::ready(Err(FOLDER_IS_GONE.to_string()));
        }
        // Without a project gxserver makes it in its home, where nothing stands for it before.
        let project = ProjectKey::local(project_id.as_deref().unwrap_or_default());
        let asked = self.gx_store_asked_from();
        let start = Start::terminal(project, subgroup.clone());
        let pending = pending.or_else(|| self.gx_store_stage_start(&start, true, cx));
        let params = terminal_create_params(project_id.as_deref(), None);
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(None, "/api/createSession", params).await;
            let made = result
                .as_ref()
                .map_err(StartProblem::from)
                .and_then(|answer| {
                    created_session(answer, project_id.as_deref())
                        .ok_or_else(|| StartProblem::says(NOT_NAMED))
                });
            let failure = made.as_ref().err().map(|problem| problem.message.clone());
            let _ = this.update(cx, |this, cx| {
                let (created_project, session_id) = match made {
                    Ok(made) => made,
                    Err(problem) => {
                        if let Some(project_id) = project_id.as_deref()
                            && problem.folder_is_gone()
                        {
                            this.gx_store_cancel_pending_session(pending.as_ref(), cx);
                            this.gx_store_answer_project_path_unavailable(project_id, cx);
                        } else {
                            this.gx_store_start_failed(pending, start, problem, cx);
                        }
                        return;
                    }
                };
                let Some(created_project) = created_project else {
                    this.gx_store_cancel_pending_session(pending.as_ref(), cx);
                    return;
                };
                let real = SessionKey::local(created_project.as_str(), session_id.as_str());
                let asked = this.gx_store_asked_for_row(pending.as_ref(), asked);
                let landed = this.gx_store_finish_pending_create(pending.as_ref(), &real, cx);
                if landed == Landed::Closed {
                    return;
                }
                if let Some(subgroup) = &subgroup
                    && Some(&created_project) == project_id.as_ref()
                {
                    this.gx_store_place_created_session_in_subgroup(
                        &ProjectKey::local(created_project.as_str()),
                        &session_id,
                        subgroup,
                        cx,
                    );
                }
                if landed == Landed::Behind {
                    return;
                }
                // A plain shell has no agent view to follow.
                if this.gx_store_open_created_session(&asked, &real, false, Some("terminal"), cx) {
                    this.show_created_terminal_tab_while_attaching(
                        &created_project,
                        &session_id,
                        cx,
                    );
                }
            });
            failure.map_or(Ok(()), Err)
        })
    }

    fn gx_store_create_remote_terminal(
        &mut self,
        project: ProjectKey,
        subgroup: Option<String>,
        pending: Option<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(machine_id) = project.machine.remote_id().map(str::to_string) else {
            return;
        };
        let asked = self.gx_store_asked_from();
        let start = Start::terminal(project.clone(), subgroup.clone());
        let pending = pending.or_else(|| self.gx_store_stage_start(&start, true, cx));
        let params = terminal_create_params(Some(&project.project_id), None);
        let task = self.start_gpui_remote_sidebar_rpc(
            &machine_id,
            "/api/createSession",
            Some(params),
            REMOTE_TIMEOUT,
            GpuiRemoteSidebarRpcMode::Awaited,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let made = result
                .as_ref()
                .map_err(|error| StartProblem::from_other_computer(error))
                .and_then(|answer| {
                    created_session(answer, Some(&project.project_id))
                        .ok_or_else(|| StartProblem::says(NOT_NAMED))
                });
            let _ = this.update(cx, |this, cx| {
                let (created_project, session_id) = match made {
                    Ok(made) => made,
                    Err(problem) => {
                        this.gx_store_start_failed(pending, start, problem, cx);
                        return;
                    }
                };
                let created_project = created_project.unwrap_or(project.project_id.clone());
                let session = SessionKey::remote(
                    machine_id.as_str(),
                    created_project.clone(),
                    session_id.clone(),
                );
                let asked = this.gx_store_asked_for_row(pending.as_ref(), asked);
                let landed = this.gx_store_finish_pending_create(pending.as_ref(), &session, cx);
                if landed == Landed::Closed {
                    return;
                }
                if let Some(subgroup) = &subgroup {
                    this.gx_store_place_created_session_in_subgroup(
                        &project,
                        &session_id,
                        subgroup,
                        cx,
                    );
                }
                if landed == Landed::Behind {
                    return;
                }
                // `setRemotePresentationSessionFocus` plus `openRemoteSessionTerminal`: the
                // open's own tab selection moves the remote focus marks (sidebar_remote_focus.rs).
                this.gx_store_open_created_session(&asked, &session, false, None, cx);
            });
        })
        .detach();
    }

    /// `moveGpuiWorkspaceSessionToSubgroup` then `persistWorkspaceGroups`, which wrote even when the
    /// group was gone.
    pub(crate) fn gx_store_place_created_session_in_subgroup(
        &mut self,
        project: &ProjectKey,
        session_id: &str,
        subgroup: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.gx_store_restore_workspace_groups(cx) {
            self.gx_store.create.counters.placements_unread += 1;
            return;
        }
        let document = self.gx_store.workspace_groups.sync.document().clone();
        let next = document
            .move_session_to_subgroup(
                &project.to_workspace_project_id(),
                session_id,
                Some(subgroup),
                None,
            )
            .unwrap_or(document);
        self.gx_store_edit_workspace_groups(next, cx);
    }

    /// `createProjectTerminal(message)`: a remote project's heading asks the machine for the
    /// terminal in one host operation, a Windows project's goes through the WSL create-and-attach,
    /// and every other one is an ordinary create.
    ///
    /// CDXC:PlatformSupport 2026-07-26:
    /// The project-heading terminal button is an explicit project-scoped create request. On
    /// Windows, keep the WSL gxserver create and attach sequence in the Rust host by handing it
    /// only the clicked local project id; it reuses the same atomic path as GPUI New Terminal.
    /// Remote project headings also stay host-owned: the bounded project reference lets Rust use
    /// one create/start/attach operation instead of creating a row and then serially waking it
    /// before the native tab can appear. Local macOS/Linux projects and subgroup creation keep
    /// their existing flows.
    pub(super) fn gx_store_create_project_terminal(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let group_id = message.get("groupId").and_then(Value::as_str);
        let project = group_id.and_then(ProjectKey::parse_sidebar_group_id);
        if let Some(project) = project
            .as_ref()
            .filter(|project| !project.machine.is_local())
        {
            self.gx_store.create.counters.terminal_creates += 1;
            // `postRemoteProjectNativeAction('openRemoteProjectTerminal', ...)`.
            self.receive_sidebar_native_project_path_action_payload(
                &json!({
                    "action": "openRemoteProjectTerminal",
                    "projectId": project.to_workspace_project_id(),
                    "type": ghostex_gx_core::NATIVE_PROJECT_PATH_ACTION_MESSAGE_TYPE,
                    "version": ghostex_gx_core::NATIVE_PROJECT_PATH_ACTION_MESSAGE_VERSION,
                })
                .to_string(),
                cx,
            );
            return;
        }
        if !self.gx_store_creates_the_windows_way(None) {
            self.gx_store_create_terminal(group_id, cx).detach();
            return;
        }
        let Some(project) = project.filter(|project| project.machine == MachineId::Local) else {
            self.gx_store_create_toast("warning", "Terminal unavailable", None, cx);
            return;
        };
        self.gx_store.create.counters.terminal_creates += 1;
        self.receive_sidebar_create_project_terminal_payload(
            &json!({
                "projectId": project.project_id,
                "type": "ghostex.gpui.sidebar.createProjectTerminal",
                "version": 1,
            })
            .to_string(),
            cx,
        );
    }

    /// Whether a new chat or terminal is made with its attach plan, into a tab of Classic
    /// (`receive_sidebar_create_project_agent_payload`).
    ///
    /// CDXC:Islands 2026-12-27 WHY:
    /// Windows made every new chat and terminal that way in Flow too, so it opened in a tab of the Classic window nobody sees: New session seemed to do nothing, and a new user looked at "Starting a chat…" for good. Flow attaches what is in its strip itself, on Windows as elsewhere.
    /// `again` is the row of a start that is tried again. That goes on in the tab of its card, which keeps its text until the chat is there; the Windows way opens a tab of its own and had to drop the card first.
    pub(super) fn gx_store_creates_the_windows_way(&self, again: Option<&SessionKey>) -> bool {
        #[cfg(not(ghostex_web))]
        let has_its_place =
            self.islands_on() || again.is_some_and(|row| self.failed_start(row).is_some());
        #[cfg(ghostex_web)]
        let has_its_place = {
            let _ = again;
            false
        };
        cfg!(target_os = "windows") && !has_its_place
    }

    /// `ensureLocalProjectPathAvailable(projectId)`: a folder the daemon reports as gone opens the
    /// Missing Project Folder dialog instead of a create that would fail.
    pub(super) fn gx_store_ensure_local_project_path_available(
        &mut self,
        project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.gx_store_local_project_path_is_available(project_id) {
            return true;
        }
        self.gx_store_present_missing_project_folder(project_id, cx);
        false
    }

    /// The local project's folder is there (or its state is not known yet), without the missing
    /// folder's dialog.
    pub(super) fn gx_store_local_project_path_is_available(&self, project_id: &str) -> bool {
        let state = self
            .gx_store
            .core
            .presentation()
            .project(&ProjectKey::local(project_id))
            .and_then(|project| project.path_state.clone());
        matches!(
            state,
            None | Some(ghostex_gx_core::protocol::PathState::Available)
        )
    }

    /// `presentMissingProjectFolder(projectId)`: the popover under the project's header, beside
    /// its slashed computer (native_sidebar/folder_mark.rs).
    ///
    /// CDXC:Projects 2026-11-20 DECISION: User (Q4242, Q4244): a missing project folder never pops
    /// up a dialog; the project's header wears a mark whose popover fixes it. A new terminal or
    /// agent in such a project opens that popover, which shows as soon as the mark is drawn (a
    /// refused create's fresh snapshot brings it). This replaces the Missing Project Folder dialog.
    pub(super) fn gx_store_present_missing_project_folder(
        &mut self,
        project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.open_folder_popover_for_local_project(project_id, cx)
    }

    /// A create the daemon refused with `projectPathUnavailable`: the popover, and a fresh snapshot so
    /// the row shows the missing folder (the runtime's `refreshDomainPresentationSnapshotFromClient`).
    pub(super) fn gx_store_answer_project_path_unavailable(
        &mut self,
        project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.gx_store_present_missing_project_folder(project_id, cx)
            && let Some(client) = self.gx_store.client.as_ref()
        {
            client.request_resubscribe();
        }
    }
}
