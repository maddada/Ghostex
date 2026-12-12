//! The chats this window shows, reported to the gxserver that runs each session so it holds the
//! session's chat grid claim (`server/src/session_chat_grid_claim.rs`). Only a session whose pane
//! shows Chat View counts: a session shown as a terminal, or not shown, is never reported, so a
//! Terminal-default user's sessions keep exactly the grid their terminals claim.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/terminal_lifecycle/shown_sessions.rs (the same lease
//! shape for keep-awake), apps/desktop/src/app/terminal_sync/gpui_engine_terminal_viewers.rs,
//! apps/gpui-web/src/app/gx_store/terminal_lifecycle/chat_grid_claims.rs (the web page's twin).

use std::collections::HashSet;
use std::time::Duration;

use super::shown_sessions_report::{
    CHAT_GRID_RENEW_MS, HoldCall, ShownSessions, ShownSessionsReport, send_chat_grid_call,
};
use crate::GhostexGpuiApp;
use crate::app::helpers::GpuiWorkspaceTerminalSessionKey;

/// Retry interval when a local chat grid claim RPC failed or returned unconfirmed (e.g. while a
/// newly launched session's zmx daemon is still coming up).
const LOCAL_CLAIM_RETRY_DELAY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct ChatGridClaimsHost {
    report: ShownSessionsReport,
    holder_id: Option<String>,
    renewing: bool,
    /// Local `(projectId, sessionId)` pairs for which local gxserver confirmed a live `ChatClaim`
    /// connection is open. Existing local PTY viewers wait for this confirmation before detaching.
    confirmed_local_claims: HashSet<(String, String)>,
    /// Local `(projectId, sessionId)` pairs whose hold RPC is currently in flight.
    in_flight_local_claims: HashSet<(String, String)>,
    /// Bumped on local gxserver disconnect/reconnect so stale RPC replies cannot mark claims
    /// confirmed after a daemon restart.
    local_claims_generation: u64,
    retry_scheduled: bool,
}

impl GhostexGpuiApp {
    /// True once local gxserver has confirmed an open `ChatClaim` connection for this local
    /// session under the current daemon connection generation.
    pub(crate) fn gx_store_local_chat_grid_claim_confirmed(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> bool {
        self.gx_store
            .chat_grid_claims
            .confirmed_local_claims
            .iter()
            .any(|(p, s)| p == project_id && s == session_id)
    }

    /// True while a local `/api/holdSessionChatGrid` RPC covering this session is in flight.
    pub(crate) fn gx_store_local_chat_grid_claim_in_flight(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> bool {
        self.gx_store
            .chat_grid_claims
            .in_flight_local_claims
            .iter()
            .any(|(p, s)| p == project_id && s == session_id)
    }

    /// Clears confirmed local chat grid claims when the local gxserver disconnects or reloads, and
    /// optionally re-reports the currently shown local chats immediately.
    pub(crate) fn gx_store_invalidate_local_chat_grid_claims(
        &mut self,
        re_report: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.chat_grid_claims;
        host.local_claims_generation = host.local_claims_generation.wrapping_add(1);
        host.confirmed_local_claims.clear();
        host.in_flight_local_claims.clear();
        host.report.forget_machine(&None);
        if re_report {
            self.gx_store_report_chat_grid_claims(cx);
        } else {
            self.release_unused_agents_gpui_terminal_viewers(false, &HashSet::new(), cx);
        }
    }

    /// Reports the chats on screen when they changed; called with the shown-sessions report.
    pub(crate) fn gx_store_report_chat_grid_claims(&mut self, cx: &mut gpui::Context<Self>) {
        let shown = self.gx_store_chat_grid_sessions();
        let calls = self.gx_store.chat_grid_claims.report.changes(shown);
        self.gx_store_send_chat_grid_calls(calls, cx);
        if !self.gx_store.chat_grid_claims.renewing {
            self.gx_store.chat_grid_claims.renewing = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(CHAT_GRID_RENEW_MS))
                        .await;
                    let alive = this.update(cx, |this, cx| {
                        let calls = this.gx_store.chat_grid_claims.report.renewal();
                        this.gx_store_send_chat_grid_calls(calls, cx);
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    fn gx_store_schedule_local_chat_grid_retry(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.chat_grid_claims.retry_scheduled {
            return;
        }
        self.gx_store.chat_grid_claims.retry_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(LOCAL_CLAIM_RETRY_DELAY)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store.chat_grid_claims.retry_scheduled = false;
                let shown = this.gx_store_chat_grid_sessions();
                let Some(local_shown) = shown.get(&None) else {
                    return;
                };
                let unconfirmed = local_shown.iter().any(|key| {
                    !this
                        .gx_store
                        .chat_grid_claims
                        .confirmed_local_claims
                        .contains(key)
                        && !this
                            .gx_store
                            .chat_grid_claims
                            .in_flight_local_claims
                            .contains(key)
                });
                if !unconfirmed {
                    return;
                }
                let call = HoldCall {
                    machine: None,
                    sessions: local_shown.iter().cloned().collect(),
                    release: false,
                };
                this.gx_store_send_chat_grid_calls(vec![call], cx);
            });
        })
        .detach();
    }

    fn gx_store_send_chat_grid_calls(
        &mut self,
        calls: Vec<HoldCall>,
        cx: &mut gpui::Context<Self>,
    ) {
        if calls.is_empty() {
            return;
        }
        let holder_id = self
            .gx_store
            .chat_grid_claims
            .holder_id
            .get_or_insert_with(|| {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_nanos())
                    .unwrap_or_default();
                format!("desktop-chat-{:x}{:x}", std::process::id(), nanos)
            })
            .clone();
        for call in calls {
            let remote = match call.machine.as_deref() {
                None => None,
                Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                    Some(target) => Some(target),
                    None => continue,
                },
            };
            if remote.is_some() {
                let holder_id = holder_id.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = send_chat_grid_call(remote, holder_id, call).await;
                    })
                    .detach();
                continue;
            }
            if call.release {
                for key in &call.sessions {
                    self.gx_store
                        .chat_grid_claims
                        .confirmed_local_claims
                        .remove(key);
                    self.gx_store
                        .chat_grid_claims
                        .in_flight_local_claims
                        .remove(key);
                }
                let holder_id = holder_id.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = send_chat_grid_call(None, holder_id, call).await;
                    })
                    .detach();
                continue;
            }
            let generation = self.gx_store.chat_grid_claims.local_claims_generation;
            let requested_sessions = call.sessions.clone();
            for key in &requested_sessions {
                self.gx_store
                    .chat_grid_claims
                    .in_flight_local_claims
                    .insert(key.clone());
            }
            let holder_id = holder_id.clone();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(send_chat_grid_call(None, holder_id, call))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.gx_store.chat_grid_claims.local_claims_generation != generation {
                        return;
                    }
                    for key in &requested_sessions {
                        this.gx_store
                            .chat_grid_claims
                            .in_flight_local_claims
                            .remove(key);
                    }
                    let shown = this.gx_store_chat_grid_sessions();
                    let local_shown = shown.get(&None);
                    let mut needs_retry = false;
                    match result {
                        Ok(claimed) => {
                            let claimed_set: HashSet<(String, String)> =
                                claimed.into_iter().collect();
                            for key in &requested_sessions {
                                let still_shown =
                                    local_shown.is_some_and(|sessions| sessions.contains(key));
                                if still_shown && claimed_set.contains(key) {
                                    this.gx_store
                                        .chat_grid_claims
                                        .confirmed_local_claims
                                        .insert(key.clone());
                                } else {
                                    this.gx_store
                                        .chat_grid_claims
                                        .confirmed_local_claims
                                        .remove(key);
                                    if still_shown {
                                        needs_retry = true;
                                    }
                                }
                            }
                        }
                        Err(()) => {
                            for key in &requested_sessions {
                                this.gx_store
                                    .chat_grid_claims
                                    .confirmed_local_claims
                                    .remove(key);
                                if local_shown.is_some_and(|sessions| sessions.contains(key)) {
                                    needs_retry = true;
                                }
                            }
                            this.gx_store
                                .chat_grid_claims
                                .report
                                .forget_sessions(&None, &requested_sessions);
                        }
                    }
                    if needs_retry {
                        this.gx_store_schedule_local_chat_grid_retry(cx);
                    }
                    this.release_unused_agents_gpui_terminal_viewers(false, &HashSet::new(), cx);
                });
            })
            .detach();
        }
    }

    fn gx_store_chat_grid_sessions(&self) -> ShownSessions {
        let mut shown = ShownSessions::new();
        // A side chat in the view panel is a chat on screen too (app/side_chat_panel/).
        let side_chat = self.side_panel_chat_shown_key().map(|key| match key {
            GpuiWorkspaceTerminalSessionKey::Local(key) => (None, key.project_id, key.session_id),
            GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                (Some(key.remote_machine_id), key.project_id, key.session_id)
            }
        });
        if let Some((machine, project_id, session_id)) = side_chat {
            shown
                .entry(machine)
                .or_default()
                .insert((project_id, session_id));
        }
        // A chat popped out into its own window is on screen whatever its pane shows.
        for &shell_session_id in &self.agents_chat_mode_sessions {
            if !self.session_popup_shows(shell_session_id) {
                continue;
            }
            let (machine, project_id, session_id) =
                match self.workspace_terminal_key_for_shell_session(shell_session_id) {
                    Some(GpuiWorkspaceTerminalSessionKey::Local(key)) => {
                        (None, key.project_id, key.session_id)
                    }
                    Some(GpuiWorkspaceTerminalSessionKey::Remote(key)) => (
                        Some(key.remote_machine_id.clone()),
                        key.project_id,
                        key.session_id,
                    ),
                    None => continue,
                };
            shown
                .entry(machine)
                .or_default()
                .insert((project_id, session_id));
        }
        if !self.agents_workspace_visible() {
            return shown;
        }
        for pane_id in self.agents_workspace.rendered_leaf_order() {
            let Some(shell_session_id) = self.agents_workspace.active_session_in_pane(pane_id)
            else {
                continue;
            };
            if !self.agents_chat_mode_sessions.contains(&shell_session_id) {
                continue;
            }
            let (machine, project_id, session_id) =
                match self.workspace_terminal_key_for_shell_session(shell_session_id) {
                    Some(GpuiWorkspaceTerminalSessionKey::Local(key)) => {
                        (None, key.project_id, key.session_id)
                    }
                    Some(GpuiWorkspaceTerminalSessionKey::Remote(key)) => (
                        Some(key.remote_machine_id.clone()),
                        key.project_id,
                        key.session_id,
                    ),
                    None => continue,
                };
            shown
                .entry(machine)
                .or_default()
                .insert((project_id, session_id));
        }
        shown
    }
}
