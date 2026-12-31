//! A workspace tab's own Close, Sleep and Wake, after the tab has made its local decision: the
//! daemon half and the sidebar half, performed by the store instead of the old runtime
//! (`terminal-lifecycle-queue.ts`, `applyWorkspaceTerminalLifecycleRequest`).
//!
//! CDXC:Workarea 2026-06-26 WHY:
//! GPUI native workspace lifecycle follows macOS ownership: Rust commits Close locally before this runs and uses it only for asynchronous provider cleanup, while Sleep and Wake still wait for the daemon's answer before the tab moves (`finish_local_workspace_lifecycle_request`). A wake answer lets Rust move the reused tab into Mounting; a sleep answer must prove the provider stopped.
//!
//! CDXC:Workarea 2026-07-10 WHY:
//! Close is local-first and hides the sidebar row even when gxserver is disconnected. The provider transition is best-effort cleanup; unlike Sleep and Wake it is not a prerequisite for acknowledging the user's tab close. A close the daemon never confirms puts the sidebar row back, as a sidebar Close does (CDXC:Sessions 2026-09-20 DECISION in gx-core `sidebar_actions/close.rs`), and says why (`gx_store_say_close_failed`).
//!
//! SEE-ALSO: apps/desktop/src/app/workspace_terminals/lifecycle.rs (`request_local_workspace_terminal_lifecycle`,
//! `request_remote_workspace_terminal_lifecycle`), packages/gx-core/src/sidebar_actions/terminal_lifecycle.rs.

use std::time::Duration;

use ghostex_gx_core::protocol::LifecycleState;
use ghostex_gx_core::{
    Intent, LIFECYCLE_PATCH_TTL_MS, REMOTE_AWAITED_TIMEOUT_MS, RowWork, SessionKey, SessionPatch,
    cascade_close_sessions, close_keeps_claude_cloud_row, close_source,
    closed_sessions_from_response, failed_sessions_from_response, kept_open_sessions_from_response,
    open_remote_session_terminal, provider_transition_committed, session_is_restorable_on_close,
    terminal_lifecycle_fallback_focus,
};
use serde_json::{Value, json};

use super::super::host::now_ms;
use super::super::sidebar_lifecycle::{close_local_session, close_went_through};
use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;
use crate::app::helpers::gpui_remote_project_reference_from_project_id;
use crate::app::remote_conn::sidebar_rpc::GpuiRemoteSidebarRpcMode;

/// The request the tab built, read back from the message it used to post to the runtime.
struct TabLifecycleRequest {
    action: String,
    project_id: String,
    request_id: Option<u64>,
    session_id: String,
    replacement_project_id: Option<String>,
    replacement_session_id: Option<String>,
    skip_replacement_fallback: bool,
    keep_sidebar_focus: bool,
    /// `desktop.<door>` for a close, for gxserver's close log (gx-core `close_source`).
    close_source: String,
}

impl TabLifecycleRequest {
    fn read(message: &Value) -> Option<Self> {
        let text = |key: &str| {
            message
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let action = text("action")
            .filter(|action| matches!(action.as_str(), "close" | "sleep" | "wake"))?;
        Some(Self {
            action,
            project_id: text("projectId")?,
            request_id: message.get("requestId").and_then(Value::as_u64),
            session_id: text("sessionId")?,
            replacement_project_id: text("replacementProjectId"),
            replacement_session_id: text("replacementSessionId"),
            skip_replacement_fallback: message.get("skipReplacementFallback")
                == Some(&Value::Bool(true)),
            keep_sidebar_focus: message.get("keepSidebarFocus") == Some(&Value::Bool(true)),
            close_source: close_source(message, "tab"),
        })
    }
}

impl GhostexGpuiApp {
    /// Runs a tab's lifecycle request. Returns whether it was accepted; a Sleep or Wake finishes
    /// later through `finish_local_workspace_lifecycle_request`.
    pub(crate) fn gx_store_run_tab_lifecycle_request(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(request) = TabLifecycleRequest::read(message) else {
            return false;
        };
        if let Some(remote) = gpui_remote_project_reference_from_project_id(&request.project_id) {
            self.gx_store_run_remote_tab_lifecycle(
                request,
                remote.remote_machine_id.to_string(),
                remote.project_id,
                cx,
            );
            return true;
        }
        let session = SessionKey::local(&request.project_id, &request.session_id);
        let explicit_replacement = request.replacement_session_id.as_ref().map(|replacement| {
            SessionKey::local(
                request
                    .replacement_project_id
                    .as_deref()
                    .unwrap_or(&request.project_id),
                replacement,
            )
        });
        // Resolved before anything moves, as the runtime resolved it before the row left its list.
        let replacement = explicit_replacement.or_else(|| {
            (!request.skip_replacement_fallback)
                .then(|| terminal_lifecycle_fallback_focus(&self.gx_store.core, &session))
                .flatten()
        });
        match request.action.as_str() {
            "close" => {
                self.gx_store_close_tab_session(session, replacement, &request.close_source, cx)
            }
            "sleep" => {
                self.gx_store_say_row_work(&session, Some(RowWork::GoingToSleep), cx);
                self.gx_store_sleep_tab_session(request, session, replacement, cx)
            }
            _ => {
                self.gx_store_say_row_work(&session, Some(RowWork::WakingUp), cx);
                self.gx_store_wake_tab_session(request, session, cx)
            }
        }
        true
    }

    fn gx_store_close_tab_session(
        &mut self,
        session: SessionKey,
        replacement: Option<SessionKey>,
        close_source: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        // CDXC:ClaudeCloud 2026-10-23: gxserver puts an awake Claude cloud session to sleep on
        // Close and keeps its row ("Keep it listed, asleep", server/src/claude_cloud/record.rs
        // `close_keeps_session_asleep`), so its row shows asleep instead of leaving the list.
        let keeps_row = close_keeps_claude_cloud_row(&self.gx_store.core, &session);
        let restorable =
            !keeps_row && session_is_restorable_on_close(&self.gx_store.core, &session);
        if !keeps_row {
            self.gx_store_untrack_untouched_draft(&session);
        }
        let cascade_sessions = if !keeps_row {
            cascade_close_sessions(&self.gx_store.core, &session)
        } else {
            Vec::new()
        };
        let cross_machine_cascade: Vec<SessionKey> = cascade_sessions
            .iter()
            .filter(|key| key.machine != session.machine)
            .cloned()
            .collect();
        if keeps_row {
            self.gx_store_patch_tab_lifecycle(&session, LifecycleState::Sleeping, cx);
        } else {
            let mut to_hide = cascade_sessions.clone();
            to_hide.push(session.clone());
            self.gx_store_hide_sessions_atomically(&to_hide, cx);
        }
        if let Some(replacement) = replacement {
            self.gx_store_focus_replacement_session(&replacement, cx);
        }
        let params = json!({
            "action": "close",
            "closeSource": close_source,
            "projectId": session.project_id,
            "reason": "closeTerminal",
            "sessionId": session.session_id,
        });
        cx.spawn(async move |this, cx| {
            let result = close_local_session(params).await;
            match result {
                Ok(response) => {
                    close_went_through(&session);
                    let mut kept = kept_open_sessions_from_response(&session.machine, &response);
                    for (failed_key, _) in
                        failed_sessions_from_response(&session.machine, &response)
                    {
                        if !kept.contains(&failed_key) {
                            kept.push(failed_key);
                        }
                    }
                    let _ = this.update(cx, |this, cx| {
                        if restorable {
                            this.gx_store_record_closed_session(session);
                        }
                        if !kept.is_empty() {
                            this.gx_store_unhide_sessions_atomically(&kept, cx);
                        }
                        if !cross_machine_cascade.is_empty() {
                            this.gx_store_schedule_remote_cascade_unhide(cross_machine_cascade, cx);
                        }
                    });
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        if !cascade_sessions.is_empty() {
                            this.gx_store_unhide_sessions_atomically(&cascade_sessions, cx);
                        }
                        this.gx_store_take_back_close(&session, keeps_row, true, &error, cx);
                    });
                }
            }
        })
        .detach();
    }

    fn gx_store_sleep_tab_session(
        &mut self,
        request: TabLifecycleRequest,
        session: SessionKey,
        replacement: Option<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        let params = json!({
            "action": "sleep",
            "projectId": session.project_id,
            "reason": "sleepSession",
            "sessionId": session.session_id,
        });
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(None, "/api/transitionSession", params).await;
            let _ = this.update(cx, |this, cx| {
                let committed = result
                    .as_ref()
                    .is_ok_and(|result| provider_transition_committed(result, "sleep"));
                if committed {
                    this.gx_store_patch_tab_lifecycle(&session, LifecycleState::Sleeping, cx);
                    if let Some(replacement) = replacement {
                        this.gx_store_focus_replacement_session(&replacement, cx);
                    }
                }
                this.gx_store_say_row_work(&session, None, cx);
                this.gx_store_finish_tab_lifecycle(request.request_id, committed, cx);
            });
        })
        .detach();
    }

    /// A woken tab keeps the focus the selection that asked for the wake already gave the store;
    /// nothing is re-focused from here, which is also what the runtime's `keepSidebarFocus` and
    /// "focus moved elsewhere meanwhile" guards were protecting.
    fn gx_store_wake_tab_session(
        &mut self,
        request: TabLifecycleRequest,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = request.keep_sidebar_focus;
        let params = json!({
            "projectId": session.project_id,
            "reason": "gpui-sidebar",
            "sessionId": session.session_id,
        });
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(None, "/api/wakeSession", params).await;
            let _ = this.update(cx, |this, cx| {
                let ok = result.is_ok();
                if ok {
                    this.gx_store_patch_tab_lifecycle(&session, LifecycleState::Running, cx);
                }
                this.gx_store_say_row_work(&session, None, cx);
                this.gx_store_finish_tab_lifecycle(request.request_id, ok, cx);
            });
        })
        .detach();
    }

    /// A tab of a REMOTE machine. The machine's own presentation stream redraws its rows; the only
    /// local move is the replacement's open, which is a remote session click's open.
    fn gx_store_run_remote_tab_lifecycle(
        &mut self,
        request: TabLifecycleRequest,
        machine_id: String,
        project_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let replacement = request
            .replacement_session_id
            .clone()
            .zip(
                request
                    .replacement_project_id
                    .as_deref()
                    .and_then(gpui_remote_project_reference_from_project_id),
            )
            .filter(|(_, reference)| reference.remote_machine_id == machine_id)
            .map(|(session_id, reference)| SessionKey {
                machine: ghostex_gx_core::MachineId::Remote(machine_id.clone()),
                project_id: reference.project_id,
                session_id,
            });
        let mut params = json!({
            "projectId": project_id,
            "reason": if request.action == "close" { "closeTerminal" } else { "gpui-sidebar" },
            "sessionId": request.session_id,
        });
        if request.action == "close" {
            params["closeSource"] = json!(request.close_source);
        }
        let timeout = Duration::from_millis(REMOTE_AWAITED_TIMEOUT_MS);
        if request.action == "close" {
            let closed_key = SessionKey {
                machine: ghostex_gx_core::MachineId::Remote(machine_id.clone()),
                project_id: project_id.clone(),
                session_id: request.session_id.clone(),
            };
            let keeps_row = close_keeps_claude_cloud_row(&self.gx_store.core, &closed_key);
            let restorable =
                !keeps_row && session_is_restorable_on_close(&self.gx_store.core, &closed_key);
            if !keeps_row {
                self.gx_store_untrack_untouched_draft(&closed_key);
            }
            let replacement = replacement.or_else(|| {
                (!request.skip_replacement_fallback)
                    .then(|| terminal_lifecycle_fallback_focus(&self.gx_store.core, &closed_key))
                    .flatten()
            });
            let cascade_sessions = if !keeps_row {
                cascade_close_sessions(&self.gx_store.core, &closed_key)
            } else {
                Vec::new()
            };
            let same_machine_cascade: Vec<SessionKey> = cascade_sessions
                .iter()
                .filter(|key| key.machine == closed_key.machine)
                .cloned()
                .collect();
            let cross_machine_cascade: Vec<SessionKey> = cascade_sessions
                .iter()
                .filter(|key| key.machine != closed_key.machine)
                .cloned()
                .collect();
            if keeps_row {
                self.gx_store_patch_tab_lifecycle(&closed_key, LifecycleState::Sleeping, cx);
            } else {
                let mut to_hide = cascade_sessions.clone();
                to_hide.push(closed_key.clone());
                self.gx_store_hide_sessions_atomically(&to_hide, cx);
            }
            // CDXC:RemoteMachines 2026-08-08 WHY: a remote direct close focuses its surviving terminal through the same native open as a remote session click; a presentation-only focus update selected the row but never moved keyboard ownership.
            if let Some(replacement) = replacement {
                self.gx_store_focus_remote_replacement(&replacement, cx);
            }
            let reached = self.gpui_remote_gxserver_chat_target(&machine_id).is_some();
            let task = self.start_gpui_remote_sidebar_rpc(
                &machine_id,
                "/api/killSession",
                Some(params),
                timeout,
                GpuiRemoteSidebarRpcMode::Awaited,
                cx,
            );
            cx.spawn(async move |this, cx| {
                let result = task.await;
                match result {
                    Ok(response) => {
                        close_went_through(&closed_key);
                        let mut kept =
                            kept_open_sessions_from_response(&closed_key.machine, &response);
                        for (failed_key, _) in
                            failed_sessions_from_response(&closed_key.machine, &response)
                        {
                            if !kept.contains(&failed_key) {
                                kept.push(failed_key);
                            }
                        }
                        let mut safety_unhide = cross_machine_cascade;
                        if let Some(closed) =
                            closed_sessions_from_response(&closed_key.machine, &response)
                        {
                            for key in &same_machine_cascade {
                                if !closed.contains(key) && !kept.contains(key) {
                                    kept.push(key.clone());
                                }
                            }
                        } else {
                            for key in same_machine_cascade {
                                if !safety_unhide.contains(&key) {
                                    safety_unhide.push(key);
                                }
                            }
                        }
                        let _ = this.update(cx, |this, cx| {
                            if restorable {
                                this.gx_store_record_closed_session(closed_key);
                            }
                            if !kept.is_empty() {
                                this.gx_store_unhide_sessions_atomically(&kept, cx);
                            }
                            if !safety_unhide.is_empty() {
                                this.gx_store_schedule_remote_cascade_unhide(safety_unhide, cx);
                            }
                        });
                    }
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            if !cascade_sessions.is_empty() {
                                this.gx_store_unhide_sessions_atomically(&cascade_sessions, cx);
                            }
                            this.gx_store_take_back_close(
                                &closed_key,
                                keeps_row,
                                reached,
                                &error,
                                cx,
                            );
                        });
                    }
                }
            })
            .detach();
            return;
        }
        let path = if request.action == "wake" {
            "/api/wakeSession"
        } else {
            "/api/sleepSession"
        };
        let task = self.start_gpui_remote_sidebar_rpc(
            &machine_id,
            path,
            Some(params),
            timeout,
            GpuiRemoteSidebarRpcMode::Awaited,
            cx,
        );
        let sleeping = request.action == "sleep";
        let session = SessionKey {
            machine: ghostex_gx_core::MachineId::Remote(machine_id),
            project_id,
            session_id: request.session_id.clone(),
        };
        let work = if sleeping {
            RowWork::GoingToSleep
        } else {
            RowWork::WakingUp
        };
        self.gx_store_say_row_work(&session, Some(work), cx);
        cx.spawn(async move |this, cx| {
            let ok = task.await.is_ok();
            let _ = this.update(cx, |this, cx| {
                this.gx_store_say_row_work(&session, None, cx);
                if ok
                    && sleeping
                    && let Some(replacement) = replacement
                {
                    this.gx_store_focus_remote_replacement(&replacement, cx);
                }
                this.gx_store_finish_tab_lifecycle(request.request_id, ok, cx);
            });
        })
        .detach();
    }

    /// `gx_store_focus_replacement_session` for a session of another computer.
    pub(crate) fn gx_store_focus_remote_replacement(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.islands_on() {
            self.gx_store_open_remote_tab(session, cx);
        }
    }

    fn gx_store_open_remote_tab(&mut self, session: &SessionKey, cx: &mut gpui::Context<Self>) {
        let action = open_remote_session_terminal(&session.to_sidebar_session_id(), false, None);
        self.receive_sidebar_native_project_path_action_payload(&action.to_string(), cx);
    }

    fn gx_store_patch_tab_lifecycle(
        &mut self,
        session: &SessionKey,
        lifecycle: LifecycleState,
        cx: &mut gpui::Context<Self>,
    ) {
        let now = now_ms();
        self.gx_store_tab_lifecycle_intent(
            Intent::PatchSession {
                session: session.clone(),
                patch: SessionPatch::lifecycle(
                    lifecycle,
                    now.saturating_add(LIFECYCLE_PATCH_TTL_MS),
                ),
            },
            cx,
        );
    }

    fn gx_store_finish_tab_lifecycle(
        &mut self,
        request_id: Option<u64>,
        ok: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(request_id) = request_id {
            self.finish_local_workspace_lifecycle_request(request_id, ok, cx);
        }
    }
}
