//! The doors F4's commands arrive through, answered in Rust before they reach the old runtime.
//!
//! CDXC:AgentLauncher 2026-09-25 WHY:
//! Every create and open the sidebar, the New Thread picker, Quick Access and Settings ask for used
//! to go to the QuickJS runtime through one of three doors: a wrapped `{type:'command', message}`
//! at the end of `dispatch_native_sidebar_ui`, the `onSidebarHostMessage` allowlist behind
//! `dispatch_gpui_sidebar_host_message`, or an app modal's `sidebarCommand`. A command answered here
//! returns `true` and must go no further, because the runtime would have performed it a second time. Each
//! type is answered at every door it can arrive through, since a port that closed one door and
//! left another would run the action twice or not at all.
//!
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/actions.rs (`dispatch_native_sidebar_ui`),
//! apps/desktop/src/app/sidebar_dispatch/runtime_settings_and_host_messages.rs (`dispatch_gpui_sidebar_host_message`),
//! apps/desktop/src/app/delayed_send/app_modal_sidebar_command/dispatch.rs (`handle_gpui_app_modal_sidebar_command`),
//! docs/2026-09-25/app-runtime-port/LEDGER.md (the F4 rows).

use ghostex_gx_core::protocol::SessionKind;
use ghostex_gx_core::{
    Event, Intent, MachineId, PENDING_SESSION_ID_PREFIX, ProjectKey, SessionKey,
    build_pending_presentation_session,
};
use serde_json::{Value, json};

use super::super::host::now_ms;
use super::super::sidebar_lifecycle::close_local_session;
use super::start::Landed;
use crate::GhostexGpuiApp;

/// Safety TTL for an optimistically staged pending sidebar row if its create RPC never settles. It
/// outlasts the two calls of a launch, which give up after a minute each: the row says that it
/// failed then (failed_start.rs).
const PENDING_SESSION_TTL_MS: u64 = 150_000;

pub(super) fn pending_row_expires() -> u64 {
    now_ms().saturating_add(PENDING_SESSION_TTL_MS)
}

/// One optimistically staged pending sidebar row whose create RPC is still in flight.
#[derive(Clone, Debug)]
pub(super) struct PendingCreate {
    pub(super) key: SessionKey,
    pub(super) cancelled_by_user: bool,
    pub(super) expires_at_ms: u64,
    /// Where the user was when it was asked for (asked_from.rs), and whether the sidebar went to
    /// the row at once.
    pub(super) asked: super::asked_from::AskedFrom,
    pub(super) selected: bool,
}

/// What this app run did with F4's commands. Memory only.
#[derive(Default)]
pub(crate) struct CreateHost {
    pub(super) counters: CreateCounters,
    /// Browser opens waiting for the project switch each has to follow, oldest first (browser.rs).
    pub(super) pending_browser_opens: Vec<super::browser::PendingBrowserOpen>,
    /// Sessions a create here just made, whose attach is the create's own (focus_created.rs).
    pub(super) created_attaches: super::focus_created::CreatedAttaches,
    /// The Project Board's link availability answers, kept for their TTL (board.rs).
    pub(super) board_link_checks: super::board::LinkChecks,
    /// The Ask Ghostex open being timed (help_chat_timing.rs).
    pub(super) help_chat_timing: super::help_chat_timing::HelpChatTiming,
    /// `(machine_key, hook_agent_id)` pairs already verified as `"installed"` or `"notRequired"`
    /// in this app run, so subsequent launches do not block on `/api/readAgentHookStatus` before
    /// `/api/createAgentSession`. Cleared on hook uninstall or remote reconnect.
    pub(super) verified_hook_agents: std::collections::HashSet<(String, String)>,
    /// Monotonic counter for synthetic pending session ids.
    pub(super) pending_seq: u64,
    /// In-flight optimistic sidebar rows, oldest first.
    pub(super) pending_creates: Vec<PendingCreate>,
    /// The chats and terminals that did not start, oldest first (failed_start.rs).
    #[cfg(not(ghostex_web))]
    pub(super) failed_starts: Vec<super::failed_start::FailedStart>,
    /// The ids of all of this window's that were ever in the file.
    #[cfg(not(ghostex_web))]
    pub(super) failed_starts_saved: std::collections::HashSet<String>,
    #[cfg(not(ghostex_web))]
    pub(super) failed_starts_due: Option<gpui::Task<()>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CreateCounters {
    pub(super) browser_pane_opens: u64,
    pub(super) quick_browser_opens: u64,
    pub(super) find_prompts: u64,
    pub(super) project_removes: u64,
    pub(super) project_closes: u64,
    pub(super) terminal_creates: u64,
    pub(super) agent_launches: u64,
    pub(super) hook_dialogs: u64,
    pub(super) created_focuses: u64,
    /// Created sessions not placed into their user-made group because the groups document had
    /// not been read yet.
    pub(super) placements_unread: u64,
    pub(super) folder_picks: u64,
    pub(super) os_integration_commands: u64,
    pub(super) board_requests: u64,
}

impl GhostexGpuiApp {
    /// A wrapped sidebar command at the end of `dispatch_native_sidebar_ui`. Returns whether it was
    /// answered here.
    pub(crate) fn gx_store_run_sidebar_create(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command.get("type").and_then(Value::as_str) != Some("command") {
            return false;
        }
        let Some(message) = command.get("message") else {
            return false;
        };
        // New Group, Rename and Close Group (gx_store/workspace_groups/group_commands.rs).
        if self.gx_store_run_group_command(command, message, cx) {
            return true;
        }
        // A bot's Edit SOUL and Edit config (bot.rs).
        if message.get("type").and_then(Value::as_str) == Some("openBotFile") {
            self.gx_store_open_bot_file_message(message, cx);
            return true;
        }
        // Close Project carries the successor the store names from the list it draws
        // (sidebar_close_project.rs).
        if message.get("type").and_then(Value::as_str) == Some("closeWorkspaceProjectForGroup") {
            let command = self.gx_store_add_close_project_successor(command.clone());
            self.gx_store_close_project_for_group(&command["message"], cx);
            return true;
        }
        self.gx_store_answer_create_message(message, cx)
    }

    /// A message on the `onSidebarHostMessage` allowlist (`dispatch_gpui_sidebar_host_message`).
    /// Returns whether it was answered here.
    pub(crate) fn gx_store_claim_sidebar_host_message(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        // The host message door also made the launched agent the launcher's highlighted one.
        if message.get("type").and_then(Value::as_str) == Some("runSidebarAgent") {
            self.gx_store_run_sidebar_agent_message(message, cx);
            return true;
        }
        if message.get("type").and_then(Value::as_str) == Some("runSidebarBot") {
            self.gx_store_run_sidebar_bot_message(message, cx);
            return true;
        }
        self.gx_store_answer_create_message(message, cx)
    }

    /// An app modal's `sidebarCommand` whose type `handle_gpui_app_modal_sidebar_command` has no
    /// arm of its own for. Returns whether it was answered here.
    ///
    /// Quick Access "Quick Browser Tab" and the command palette post `openBrowserChat` here, and the
    /// handler used to drop it at `_ => {}`: the row did nothing (ledger H010).
    pub(crate) fn gx_store_run_app_modal_create_command(
        &mut self,
        command_type: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match command_type {
            "openBrowserChat" => {
                self.gx_store_open_quick_browser_tab(cx);
                true
            }
            _ => false,
        }
    }

    /// The one switch every door shares, on the runtime's own message shape.
    fn gx_store_answer_create_message(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match message.get("type").and_then(Value::as_str) {
            Some("openBrowserPaneInGroup") => {
                let group_id = message.get("groupId").and_then(Value::as_str);
                self.gx_store_open_browser_pane_in_group(group_id, cx);
                true
            }
            Some("openBrowserChat") => {
                self.gx_store_open_quick_browser_tab(cx);
                true
            }
            Some("searchPreviousSessionsByText") => {
                self.gx_store_open_find_prompts(cx);
                true
            }
            // The empty-sidebar double-click and the New Thread picker's Terminal name no group:
            // the active one takes it (`createSession(groupId = this.activeGroupId)`).
            Some("createSession") => {
                self.gx_store_create_terminal(None, cx).detach();
                true
            }
            Some("createSessionInGroup") => {
                let group_id = message.get("groupId").and_then(Value::as_str);
                self.gx_store_create_terminal(group_id, cx).detach();
                true
            }
            Some("createProjectTerminal") => {
                self.gx_store_create_project_terminal(message, cx);
                true
            }
            // Every door makes the launched agent the last-used one, as the host message door does.
            Some("runSidebarAgent") => {
                self.gx_store_start_clicked_agent(
                    |this, cx| this.gx_store_run_sidebar_agent_message(message, cx),
                    cx,
                );
                true
            }
            Some("confirmAgentHookLaunch") => {
                self.gx_store_confirm_agent_hook_launch(message, cx);
                true
            }
            Some("updateCustomSessionTags") => {
                self.gx_store_update_custom_session_tags(message, cx);
                true
            }
            Some("removeProject") => {
                if let Some(project_id) = message.get("projectId").and_then(Value::as_str) {
                    self.gx_store_remove_project(project_id, cx);
                }
                true
            }
            Some("removeWorkspaceProjectForGroup") => {
                if let Some(group_id) = message.get("groupId").and_then(Value::as_str) {
                    self.gx_store_remove_project_for_group(group_id, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// Stages an optimistic sidebar row immediately before a create RPC is sent so the sidebar
    /// reflects the new session in the same frame instead of waiting for the daemon round-trip.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn gx_store_stage_pending_session(
        &mut self,
        project: &ProjectKey,
        kind: SessionKind,
        title: &str,
        is_draft: bool,
        agent_id: Option<&str>,
        agent_icon: Option<&str>,
        agent_name: Option<&str>,
        focus: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<SessionKey> {
        let now = now_ms();
        let asked = self.gx_store_asked_from();
        self.gx_store
            .create
            .pending_creates
            .retain(|entry| entry.expires_at_ms > now);
        self.gx_store.create.pending_seq = self.gx_store.create.pending_seq.saturating_add(1);
        // One that does not start keeps its id over a restart, where the count begins again.
        let session_id = format!(
            "{PENDING_SESSION_ID_PREFIX}{now}_{}",
            self.gx_store.create.pending_seq
        );
        let key = SessionKey {
            machine: project.machine.clone(),
            project_id: project.project_id.clone(),
            session_id: session_id.clone(),
        };
        #[cfg(not(ghostex_web))]
        let terminal = kind == SessionKind::Terminal;
        let row = build_pending_presentation_session(
            &project.project_id,
            &session_id,
            kind,
            title,
            is_draft,
            agent_id,
            agent_icon,
            agent_name,
            now,
        );
        let expires_at_ms = now.saturating_add(PENDING_SESSION_TTL_MS);
        let output = self.gx_store.core.handle(
            Event::Intent(Intent::StagePendingSession {
                session: key.clone(),
                row: Box::new(row),
                expires_at_ms,
                focus,
            }),
            now,
        );
        if output.changes.is_empty() {
            return None;
        }
        self.gx_store.create.pending_creates.push(PendingCreate {
            key: key.clone(),
            cancelled_by_user: false,
            expires_at_ms,
            asked,
            selected: focus,
        });
        if focus {
            self.gx_store.unified_sidebar.note_new_session(&key);
        }
        #[cfg(not(ghostex_web))]
        {
            self.gx_store_flow_chat_made();
            if focus {
                self.islands_pick_has_row(&key, terminal, cx);
            }
        }
        self.gx_store.sidebar_list.note_changes(&output.changes);
        self.gx_store_update_sidebar_list(cx);
        Some(key)
    }

    /// The user clicked an agent, and `start` launches it.
    pub(crate) fn gx_store_start_clicked_agent(
        &mut self,
        start: impl FnOnce(&mut Self, &mut gpui::Context<Self>),
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        self.islands_start_agent(start, cx);
        #[cfg(ghostex_web)]
        start(self, cx);
    }

    /// The row put up last for a chat or terminal that is still on its way.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_newest_start(&self) -> Option<&SessionKey> {
        Some(&self.gx_store.create.pending_creates.last()?.key)
    }

    /// Promotes a staged pending row to the real session key returned by gxserver. When the user
    /// already closed that pending row before the create RPC returned, the real session is hidden
    /// immediately and closed in the background.
    pub(crate) fn gx_store_finish_pending_create(
        &mut self,
        pending: Option<&SessionKey>,
        real: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> Landed {
        #[cfg(not(ghostex_web))]
        self.gx_store_flow_chat_made();
        let Some(pending) = pending else {
            return Landed::InFront;
        };
        let unified = &mut self.gx_store.unified_sidebar;
        unified.new_session_landed(pending, real);
        let cancelled = self
            .gx_store
            .create
            .pending_creates
            .iter()
            .position(|entry| &entry.key == pending)
            .map(|index| {
                self.gx_store
                    .create
                    .pending_creates
                    .remove(index)
                    .cancelled_by_user
            })
            .unwrap_or(false);
        let now = now_ms();
        if cancelled {
            let remove = self.gx_store.core.handle(
                Event::Intent(Intent::RemovePendingSession {
                    session: pending.clone(),
                }),
                now,
            );
            if !remove.changes.is_empty() {
                self.gx_store.sidebar_list.note_changes(&remove.changes);
            }
            let hide = self.gx_store.core.handle(
                Event::Intent(Intent::HideSession {
                    session: real.clone(),
                }),
                now,
            );
            if !hide.changes.is_empty() {
                self.gx_store.sidebar_list.note_changes(&hide.changes);
            }
            if !remove.changes.is_empty() || !hide.changes.is_empty() {
                self.gx_store_update_sidebar_list(cx);
            }
            self.gx_store_close_discarded_session_in_background(real, cx);
            return Landed::Closed;
        }
        #[cfg(not(ghostex_web))]
        self.islands_pick_was_made(pending, real, cx);
        #[cfg(not(ghostex_web))]
        let landed = self.failed_start_was_made(pending, real, cx);
        let output = self.gx_store.core.handle(
            Event::Intent(Intent::PromotePendingSession {
                from: pending.clone(),
                to: real.clone(),
            }),
            now,
        );
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
        #[cfg(not(ghostex_web))]
        let landed = landed.unwrap_or(Landed::InFront);
        #[cfg(ghostex_web)]
        let landed = Landed::InFront;
        landed
    }

    /// Removes a staged pending row when its create RPC fails or is refused.
    pub(crate) fn gx_store_cancel_pending_session(
        &mut self,
        pending: Option<&SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        self.islands_pick_ended(pending, cx);
        let Some(pending) = pending else {
            return;
        };
        self.gx_store
            .create
            .pending_creates
            .retain(|entry| &entry.key != pending);
        #[cfg(not(ghostex_web))]
        self.forget_failed_start(pending, cx);
        self.gx_store_remove_pending_row(pending, cx);
    }

    pub(super) fn gx_store_remove_pending_row(
        &mut self,
        pending: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let output = self.gx_store.core.handle(
            Event::Intent(Intent::RemovePendingSession {
                session: pending.clone(),
            }),
            now_ms(),
        );
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
        // It may have been the one in front.
        #[cfg(not(ghostex_web))]
        self.gx_store.refresh_row_focus_cache();
    }

    /// Closes a staged pending row directly from the sidebar (middle-click or Close menu) before
    /// the create RPC returns: removes the row at once, closes any matching placeholder tab, and
    /// marks the in-flight create cancelled so the created session is closed in the background.
    pub(crate) fn gx_store_close_pending_session_from_sidebar(
        &mut self,
        pending: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        if self.failed_start(pending).is_some() {
            self.close_failed_start(pending, cx);
            return;
        }
        #[cfg(not(ghostex_web))]
        self.islands_pick_ended(Some(pending), cx);
        if let Some(entry) = self
            .gx_store
            .create
            .pending_creates
            .iter_mut()
            .find(|entry| &entry.key == pending)
        {
            entry.cancelled_by_user = true;
        }
        let output = self.gx_store.core.handle(
            Event::Intent(Intent::RemovePendingSession {
                session: pending.clone(),
            }),
            now_ms(),
        );
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
        let group_id = pending.project_key().to_sidebar_group_id();
        self.cancel_agent_launch_placeholder_for_group(Some(pending), Some(&group_id), cx);
    }

    /// Marks the in-flight pending sidebar row `row` cancelled when the user closes its unbound
    /// launch placeholder tab (`Cmd+W`) before the create RPC returns.
    pub(crate) fn gx_store_mark_pending_closed(
        &mut self,
        row: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut creates = self.gx_store.create.pending_creates.iter_mut();
        let Some(entry) = creates.find(|entry| !entry.cancelled_by_user && entry.key == *row)
        else {
            return;
        };
        entry.cancelled_by_user = true;
        self.gx_store_remove_pending_row(row, cx);
    }

    /// A terminal that was made and could not be started leaves nothing behind.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_discard_made_terminal(
        &mut self,
        made: &crate::app::model::GpuiLocalWorkspaceSessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let made = SessionKey::local(made.project_id.as_str(), made.session_id.as_str());
        let hide = self.gx_store.core.handle(
            Event::Intent(Intent::HideSession {
                session: made.clone(),
            }),
            now_ms(),
        );
        if !hide.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&hide.changes);
            self.gx_store_update_sidebar_list(cx);
        }
        self.gx_store_close_discarded_session_in_background(&made, cx);
    }

    /// Closes a session whose row is hidden already: its tab was closed before it was made. When
    /// that fails the row comes back, so it doesn't run on unseen.
    pub(crate) fn gx_store_close_discarded_session_in_background(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = session.clone();
        let mut params = json!({
            "closeSource": "desktop.tabCloseBeforeCreate",
            "projectId": session.project_id,
            "reason": "closeTerminal",
            "sessionId": session.session_id,
        });
        let MachineId::Remote(machine_id) = &session.machine else {
            params["action"] = json!("close");
            cx.spawn(async move |this, cx| {
                if let Err(error) = close_local_session(params).await {
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_take_back_close(&session, false, true, &error, cx);
                    });
                }
            })
            .detach();
            return;
        };
        let reached = self.gpui_remote_gxserver_chat_target(machine_id).is_some();
        let task = self.start_gpui_remote_sidebar_rpc(
            machine_id,
            "/api/killSession",
            Some(params),
            std::time::Duration::from_secs(15),
            crate::app::remote_conn::sidebar_rpc::GpuiRemoteSidebarRpcMode::Awaited,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if let Err(error) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_take_back_close(&session, false, reached, &error, cx);
                });
            }
        })
        .detach();
    }
}
