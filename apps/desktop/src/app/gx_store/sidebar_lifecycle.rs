//! Sleep and wake, performed by the store instead of by the old runtime.
//!
//! CDXC:SessionSleep 2026-09-20 WHY:
//! The decision is gx-core's (`sidebar_actions/lifecycle.rs`) and this file is only the two edges
//! it cannot have: the daemon call and the workspace selection. The order is the whole point and
//! it is the TypeScript's order, not a convenience: the call goes first, the answer is read, and
//! only an ACCEPTED answer is allowed to change what the row shows. An optimistic value applied
//! before the call would show a session asleep that the daemon declined to sleep, which is the
//! bug the KeepAwake fix of 2026-08-19 removed from the TypeScript and which this port must not
//! reintroduce.
//!
//! The echo guard is the store's own overlay, not a timer and not a stamp: the patch records the
//! value it predicted FROM, so a daemon row that merely repeats that value leaves the prediction
//! in place, one that agrees retires it, and one that says anything else replaces it at once
//! (`StoredPatch::verdict`).
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_actions/lifecycle.rs.

use std::time::Duration;

use ghostex_gx_core::protocol::{LifecycleState, SessionKind};
use ghostex_gx_core::{
    ActiveGroup, CloseAnswer, CloseFollowUp, CloseRequest, Event, FocusOptions, ForkFollowUp,
    ForkRequest, Intent, LifecycleAnswer, LifecycleCall, LifecycleFollowUp, LifecycleRequest,
    MachineId, SessionKey, SessionPatch, apply_close_answer, apply_fork_answer,
    apply_lifecycle_answer, cascade_close_sessions, close_as_claude_cloud_sleep,
    close_optimistic_follow_ups, failed_sessions_from_response, kept_open_sessions_from_response,
    owns_close_message, owns_fork_message, owns_lifecycle_message, plan_close_request,
    plan_fork_request, plan_lifecycle_request, session_is_restorable_on_close,
};
use serde_json::{Value, json};

use super::AskedFrom;
use super::host::now_ms;
use super::rpc::{gx_rpc_with_timeout, gxserver_rpc_result_task};
use crate::GhostexGpuiApp;
use crate::app::model::{
    GpuiLocalWorkspaceSessionKey, GpuiPreferredAgentInterface,
    GpuiSidebarWorkspaceTerminalFocusMessage,
};
use crate::app::remote_conn::sidebar_rpc::gpui_remote_sidebar_rpc_failure_reason;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastLevel,
};

/// The same bound the app's other wake uses (`session_chat_fork_branches.rs`): a wake starts a
/// provider and can take a while, and a call that times out must read as "no answer" rather than
/// as a refusal.
const LIFECYCLE_RPC_TIMEOUT: Duration = Duration::from_secs(60);

/// The same bound for the sibling action files, so one number covers every sidebar call.
pub(super) fn rpc_timeout() -> Duration {
    LIFECYCLE_RPC_TIMEOUT
}

/// What this app run did with the lifecycle actions the store owns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SidebarLifecycleCounters {
    pub(crate) sleeps: u64,
    pub(crate) wakes: u64,
    pub(crate) accepted: u64,
    pub(crate) declined: u64,
    pub(crate) failed: u64,
    /// An accepted answer whose optimistic value the store had nothing to overlay, because the
    /// daemon row already said it.
    pub(crate) already_agreed: u64,
    pub(crate) focus_follow_ups: u64,
    /// Payloads the store owns but did not answer because the renderer is not drawing its list.
    pub(crate) declined_source: u64,
    pub(crate) closes: u64,
    /// Closes the daemon confirmed.
    pub(crate) closes_accepted: u64,
    /// Closes whose row came back because the daemon never confirmed. Every one of these is a row
    /// the TypeScript would have left missing for the rest of the run.
    pub(crate) closes_restored: u64,
    pub(crate) forks: u64,
    pub(crate) forks_placed: u64,
    pub(crate) forks_failed: u64,
    /// Forks whose SOURCE row sits in a user-made group, so the group was activated before the
    /// call, and of those the ones whose answer really moved the new session into that group. The
    /// second is lower than the first whenever the group was deleted while the call was in flight.
    pub(crate) forks_from_group: u64,
    pub(crate) forks_joined_group: u64,
    /// Full Reloads answered here, and the legs they ran.
    pub(crate) reloads: u64,
    pub(crate) reload_legs: u64,
    /// Full Reloads whose sleep call failed, so the wake was never asked for.
    pub(crate) reloads_stopped: u64,
    /// Set reloads (a project's Full Reload, a user-made group's Full Reload), the rows they
    /// planned, and the ones a failed row stopped before their end.
    pub(crate) reload_sets: u64,
    pub(crate) reload_set_rows: u64,
    pub(crate) reload_sets_stopped: u64,
    /// Wakes that asked the workspace to tear the dead terminal down first, which is the leg that
    /// makes a Full Reload a reload rather than a sleep and a wake.
    pub(crate) remounts: u64,
}

/// The sidebar action a failure toast names (a Close has `gx_store_say_close_failed`).
#[derive(Clone, Copy)]
pub(super) enum FailedStep {
    Sleep,
    Wake,
    Reload,
}

/// Keeps what a failed call said in the support log; the toasts say it in plain words.
pub(super) fn log_failed_call(path: &str, error: &str) {
    crate::support_logs::append_always(
        crate::support_logs::GpuiSupportLog::SidebarRefresh,
        "sidebarActionFailed",
        serde_json::json!({ "path": path, "error": error }),
    );
}

/// A Close that did not happen.
struct CloseFailure {
    session: SessionKey,
    terminal: bool,
    last_at: web_time::Instant,
}

/// Failed Closes of one computer this close together are one notice with their number: closing a
/// group of chats of a computer that is off is one failure to the user, not twenty.
const CLOSE_FAILURES_TOGETHER: Duration = Duration::from_millis(GPUI_APP_TOAST_DEFAULT_DURATION_MS);

thread_local! {
    static CLOSE_FAILURES: std::cell::RefCell<Vec<CloseFailure>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A Close that worked at the second try is no longer one that failed.
pub(super) fn close_went_through(session: &SessionKey) {
    CLOSE_FAILURES.with(|failures| {
        failures
            .borrow_mut()
            .retain(|failure| failure.session != *session);
    });
}

/// Closes a session of this computer. One it no longer has is closed.
pub(super) async fn close_local_session(params: Value) -> Result<Value, String> {
    const PATH: &str = "/api/transitionSession";
    match gx_rpc_with_timeout(None, PATH, params, LIFECYCLE_RPC_TIMEOUT).await {
        Ok(value) => Ok(value),
        Err(error) if error.code.as_deref() == Some("notFound") => Ok(Value::Null),
        Err(error) => {
            log_failed_call(PATH, &error.message);
            Err(error.message)
        }
    }
}

/// Closes a batch of sessions on this computer atomically in one `presentation_write` transaction.
pub(super) async fn close_local_sessions_batch(params: Value) -> Result<Value, String> {
    const PATH: &str = "/api/closeSessions";
    match gx_rpc_with_timeout(None, PATH, params, LIFECYCLE_RPC_TIMEOUT).await {
        Ok(value) => Ok(value),
        Err(error) => {
            log_failed_call(PATH, &error.message);
            Err(error.message)
        }
    }
}

impl GhostexGpuiApp {
    /// Answers a `setSessionSleeping` command in Rust when the store owns it. Returns whether it
    /// did, in which case the command must NOT also be sent to the old runtime, which would call
    /// the daemon a second time.
    pub(crate) fn gx_store_run_sidebar_lifecycle(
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
        if !owns_lifecycle_message(message) {
            return false;
        }
        if !self.gx_store_sidebar_list_ready() {
            self.gx_store.sidebar_lifecycle.declined_source += 1;
            return false;
        }
        match self.gx_store_start_lifecycle(message, cx) {
            Some(task) => {
                let step = match message.get("sleeping").and_then(Value::as_bool) {
                    Some(true) => FailedStep::Sleep,
                    _ => FailedStep::Wake,
                };
                let session = message
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .and_then(SessionKey::parse_sidebar_session_id);
                let task = self.gx_store_say_sleep_or_wake(message, task, cx);
                cx.spawn(async move |this, cx| {
                    if task.await == LifecycleAnswer::Failed {
                        let _ = this.update(cx, |this, cx| {
                            this.gx_store_show_lifecycle_failure(step, session.as_ref(), cx);
                        });
                    }
                })
                .detach();
                true
            }
            None => false,
        }
    }

    pub(super) fn gx_store_show_lifecycle_failure(
        &mut self,
        step: FailedStep,
        session: Option<&SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        let terminal = session
            .and_then(|key| self.gx_store.core.presentation().session(key))
            .is_some_and(|row| row.kind == SessionKind::Terminal);
        let title = match (step, terminal) {
            (FailedStep::Sleep, false) => ghostex_i18n::tr("Couldn't put the chat to sleep"),
            (FailedStep::Sleep, true) => ghostex_i18n::tr("Couldn't put the terminal to sleep"),
            (FailedStep::Wake, false) => ghostex_i18n::tr("Couldn't wake the chat"),
            (FailedStep::Wake, true) => ghostex_i18n::tr("Couldn't wake the terminal"),
            (FailedStep::Reload, false) => ghostex_i18n::tr("Couldn't reload the chat"),
            (FailedStep::Reload, true) => ghostex_i18n::tr("Couldn't reload the terminal"),
        };
        let description = match step {
            FailedStep::Reload => ghostex_i18n::tr(
                "It may be asleep now. Click it in the sidebar to wake it, then try again.",
            ),
            FailedStep::Sleep | FailedStep::Wake => {
                ghostex_i18n::tr("Try again. If it keeps happening, restart Ghostex.")
            }
        };
        self.dispatch_gpui_app_modal_toast("error", title, description, cx);
    }

    /// Says that a Close did not happen, once its row is back: which computer did not do it and why.
    /// `reached` is whether there was a connection to send it over.
    ///
    /// CDXC:Sessions 2026-12-30 WHY:
    /// User, on a terminal of another computer: "i cant close this terminal keeps opening by itself". Its Close never got there. A Close from a tab or a Flow pane put the row back without a word, and the sidebar's said "Closed" with an Undo while the row stayed. Every Close that fails, on this computer or another, ends here now.
    pub(super) fn gx_store_say_close_failed(
        &mut self,
        session: &SessionKey,
        reached: bool,
        error: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.sidebar_undo_drop_close(session, cx);
        let terminal = (self.gx_store.core.presentation().session(session))
            .is_some_and(|row| row.kind == SessionKind::Terminal);
        let failed = CLOSE_FAILURES.with(|failures| {
            let mut failures = failures.borrow_mut();
            failures.retain(|failure| failure.last_at.elapsed() < CLOSE_FAILURES_TOGETHER);
            failures.retain(|failure| failure.session != *session);
            failures.push(CloseFailure {
                session: session.clone(),
                terminal,
                last_at: web_time::Instant::now(),
            });
            let mut here = 0;
            let mut terminals = 0;
            for failure in failures.iter_mut() {
                if failure.session.machine == session.machine {
                    failure.last_at = web_time::Instant::now();
                    here += 1;
                    terminals += usize::from(failure.terminal);
                }
            }
            (here, terminals)
        });
        let title = match failed {
            (1, 1) => ghostex_i18n::tr("Couldn't close the terminal").to_string(),
            (1, _) => ghostex_i18n::tr("Couldn't close the chat").to_string(),
            (count, terminals) if count == terminals => ghostex_i18n::tr_args(
                "Couldn't close {count} terminals",
                &[("count", &count.to_string())],
            ),
            (count, _) => ghostex_i18n::tr_args(
                "Couldn't close {count} chats",
                &[("count", &count.to_string())],
            ),
        };
        let description = match session.machine.remote_id() {
            None if failed.0 == 1 => ghostex_i18n::tr(
                "It's back in the sidebar. Try again, or restart Ghostex if it keeps happening.",
            )
            .to_string(),
            None => ghostex_i18n::tr(
                "They're back in the sidebar. Try again, or restart Ghostex if it keeps happening.",
            )
            .to_string(),
            Some(machine_id) => {
                log_failed_call("/api/killSession", error);
                let machines = &self.gx_store.sidebar_list.last_inputs.host.machines;
                let computer = machines
                    .iter()
                    .find(|tab| tab.machine_id == machine_id)
                    .map(|tab| tab.label.clone())
                    .unwrap_or_else(|| ghostex_i18n::tr("The other computer").to_string());
                if reached {
                    // Its own reason when it refused, else there was no answer.
                    let silent = ghostex_i18n::tr_args(
                        "{who} didn't answer. Try again in a moment.",
                        &[("who", &computer)],
                    );
                    gpui_remote_sidebar_rpc_failure_reason(error, &silent)
                } else {
                    ghostex_i18n::tr_args(
                        "{computer} isn't connected right now. Try again once it is.",
                        &[("computer", &computer)],
                    )
                }
            }
        };
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                // One notice per computer, whose count grows.
                id: format!("close-failed-{:?}", session.machine),
                level: GpuiAppToastLevel::Error,
                title,
                description: Some(description),
                copy_text: None,
                action: None,
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// A Close that did not happen: the row shows again as it was, and a notice says why.
    /// `showed_asleep` is a Claude cloud row, which Close leaves in the list asleep.
    pub(crate) fn gx_store_take_back_close(
        &mut self,
        session: &SessionKey,
        showed_asleep: bool,
        reached: bool,
        error: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let session_key = session.clone();
        let intent = if showed_asleep {
            // Its time is not compared: only the value it showed goes.
            Intent::TakeBackSessionPatch {
                session: session_key,
                refused: SessionPatch::lifecycle(LifecycleState::Sleeping, 0),
            }
        } else {
            Intent::UnhideSession {
                session: session_key,
            }
        };
        self.gx_store_tab_lifecycle_intent(intent, cx);
        self.gx_store_say_close_failed(session, reached, error, cx);
    }

    pub(crate) fn gx_store_tab_lifecycle_intent(
        &mut self,
        intent: Intent,
        cx: &mut gpui::Context<Self>,
    ) {
        let output = self.gx_store.core.handle(Event::Intent(intent), now_ms());
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
    }

    /// The same sleep or wake, as a task the caller can WAIT for, which resolves to the answer.
    ///
    /// Full Reload needs the sleep to have come home before the wake goes out, which is what the
    /// TypeScript's two awaits do and which issuing both at once would race, and it needs the
    /// ANSWER, because a sleep whose call failed stops the reload (`reload_continues_after`). The
    /// paced bulk sleep waits on it too. Rather than a second copy of the call, the single-session
    /// path hands back its task and the composition awaits it (`gx_store/sidebar_reload.rs`,
    /// `gx_store/sidebar_bulk.rs`). `None` means this path does not own the message, which is the
    /// same answer the boolean above reports.
    pub(super) fn gx_store_start_lifecycle(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Task<LifecycleAnswer>> {
        // A browser row, a remote row and the bulk payloads are refused inside the planner and
        // stay the old runtime's, each one for a reason written down there.
        let request = plan_lifecycle_request(&self.gx_store.core, message)?;
        match request.call {
            LifecycleCall::Sleep => self.gx_store.sidebar_lifecycle.sleeps += 1,
            LifecycleCall::Wake => self.gx_store.sidebar_lifecycle.wakes += 1,
        }
        // The Quick Automations row: the TypeScript returned before the call, so this is answered
        // and nothing happens. It resolves as accepted because the TypeScript's `await` of it
        // resolved: a reload of that row goes on to its wake, which returns early the same way.
        if request.rpc_path.is_empty() {
            self.gx_store.diagnostics.sidebar_lifecycle_ran(
                &request,
                "quick",
                0,
                self.gx_store.sidebar_lifecycle,
            );
            return Some(gpui::Task::ready(LifecycleAnswer::Accepted));
        }
        let path = request.rpc_path;
        let params = request.rpc_params.clone();
        let background = cx.background_executor().clone();
        Some(cx.spawn(async move |this, cx| {
            let started = web_time::Instant::now();
            let result =
                gxserver_rpc_result_task(&background, path, params, LIFECYCLE_RPC_TIMEOUT).await;
            let round_trip_ms = started.elapsed().as_millis() as u64;
            this.update(cx, |this, cx| {
                this.gx_store_apply_lifecycle_answer(&request, result, round_trip_ms, cx)
            })
            // The app is gone, so nothing waits on this answer any more.
            .unwrap_or(LifecycleAnswer::Failed)
        }))
    }

    /// Fork for a session's own chat or terminal controls, run as the same store fork its sidebar
    /// row's Fork runs. `false` when the store does not own that fork (a chat project's session, a
    /// row it does not hold yet); the caller used to hand those to the runtime, which was deleted on
    /// 2026-09-25.
    pub(crate) fn gx_store_run_workspace_session_fork(
        &mut self,
        project_id: &str,
        session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.gx_store_run_workspace_session_fork_at(project_id, session_id, None, cx)
    }

    /// The same fork, ending at `message_id` when a chat message's Fork from here names one
    /// (#362): the new session opens beside the old one like any fork.
    pub(crate) fn gx_store_run_workspace_session_fork_at(
        &mut self,
        project_id: &str,
        session_id: &str,
        message_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let session = SessionKey::local(project_id, session_id);
        let mut message = serde_json::json!({
            "type": "forkSession",
            "sessionId": session.to_sidebar_session_id(),
        });
        if let Some(message_id) = message_id {
            message["messageId"] = serde_json::json!(message_id);
        }
        self.gx_store_run_sidebar_fork(
            &serde_json::json!({ "type": "command", "message": message }),
            cx,
        )
    }

    /// Answers a `forkSession` command in Rust when the store owns it.
    ///
    /// The copy's row shows at once, marked as being made (gx_store/row_work.rs), and goes again
    /// when the daemon could not make it. No pane moves before the daemon has made the session, so
    /// a failed fork leaves the user looking at the row they clicked
    /// (packages/gx-core/src/sidebar_actions/fork.rs).
    ///
    /// The source group is the ROW's, so a fork from inside a user-made group activates that group
    /// and the new session joins it once the daemon answers. That makes this a reader of the
    /// workspace session groups document, which is why the stored copy has to be in hand first,
    /// exactly as the order writes demand it.
    pub(crate) fn gx_store_run_sidebar_fork(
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
        if !owns_fork_message(message) {
            return false;
        }
        if !self.gx_store_sidebar_list_ready() {
            self.gx_store.sidebar_lifecycle.declined_source += 1;
            return false;
        }
        if !self.gx_store_restore_workspace_groups(cx) {
            self.gx_store.sidebar_lifecycle.declined_source += 1;
            return false;
        }
        let Some(request) = plan_fork_request(&self.gx_store.core, message) else {
            return false;
        };
        self.gx_store.sidebar_lifecycle.forks += 1;
        if let Some(group) = request.activate.clone() {
            let intent = match group {
                ActiveGroup::Subgroup { project, group_id } => {
                    self.gx_store.sidebar_lifecycle.forks_from_group += 1;
                    Intent::FocusSubgroup { project, group_id }
                }
                ActiveGroup::Project(project) => Intent::FocusProject { project },
            };
            let output = self.gx_store.core.handle(Event::Intent(intent), now_ms());
            if !output.changes.is_empty() {
                self.gx_store.sidebar_list.note_changes(&output.changes);
                self.gx_store_update_sidebar_list(cx);
            }
        }
        let asked = self.gx_store_asked_from();
        let copy = self.gx_store_show_copy_being_made(&request.session, cx);
        let path = request.rpc_path;
        let params = request.rpc_params.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let started = web_time::Instant::now();
            let result =
                gxserver_rpc_result_task(&background, path, params, LIFECYCLE_RPC_TIMEOUT).await;
            let round_trip_ms = started.elapsed().as_millis() as u64;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_apply_fork_answer(&request, copy, asked, result, round_trip_ms, cx);
            });
        })
        .detach();
        true
    }

    fn gx_store_apply_fork_answer(
        &mut self,
        request: &ForkRequest,
        copy: Option<SessionKey>,
        asked: AskedFrom,
        result: Result<Value, String>,
        round_trip_ms: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let follow_ups = {
            let document = self.gx_store.workspace_groups.sync.document();
            apply_fork_answer(document, request, result.as_ref().map_err(String::as_str))
        };
        let made = follow_ups.iter().find_map(|follow_up| match follow_up {
            ForkFollowUp::PlacePane { session, .. } => Some(session.clone()),
            _ => None,
        });
        let asked = self.gx_store_asked_for_row(copy.as_ref(), asked);
        if self.gx_store_chat_was_made(copy, made.as_ref(), cx) {
            return;
        }
        let mut placed = false;
        for follow_up in follow_ups {
            match follow_up {
                ForkFollowUp::EditDocument { document } => {
                    self.gx_store.sidebar_lifecycle.forks_joined_group += 1;
                    self.gx_store_edit_workspace_groups(document, cx);
                }
                ForkFollowUp::PlacePane {
                    session,
                    placement_target,
                } => {
                    // It waits in the sidebar for a user who went elsewhere (create/asked_from.rs).
                    if !self.gx_store_still_where_asked(&asked, &session) {
                        continue;
                    }
                    self.gx_store_opens_where_asked(&asked, &session);
                    placed = true;
                    self.gx_store.sidebar_lifecycle.forks_placed += 1;
                    self.gx_store_place_local_workspace_session(
                        &session,
                        Some(&placement_target),
                        cx,
                    );
                }
                ForkFollowUp::Toast { level, title, .. } => {
                    self.gx_store.sidebar_lifecycle.forks_failed += 1;
                    // The description is the failure text, which is the daemon's or the
                    // transport's. It reaches the user and never a log line.
                    let description = result.as_ref().err().cloned().unwrap_or_else(|| {
                        "gxserver did not return the forked session.".to_string()
                    });
                    self.dispatch_gpui_app_modal_toast(level.as_str(), &title, &description, cx);
                }
            }
        }
        self.gx_store.diagnostics.sidebar_fork_ran(
            placed,
            round_trip_ms,
            self.gx_store.sidebar_lifecycle,
        );
    }

    /// Answers a `closeSession` command in Rust when the store owns it.
    ///
    /// The row goes at once, before the call, which is the TypeScript's order and the reason the
    /// click feels instant. What is NOT the TypeScript's is the answer: a call that does not come
    /// home puts the row back instead of leaving it missing (packages/gx-core/src/sidebar_actions/close.rs).
    pub(crate) fn gx_store_run_sidebar_close(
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
        if !owns_close_message(message) {
            return false;
        }
        if !self.gx_store_sidebar_list_ready() {
            self.gx_store.sidebar_lifecycle.declined_source += 1;
            return false;
        }
        // An awake Claude cloud row is put to sleep instead and stays listed ("Keep it listed,
        // asleep", gx-core `close_as_claude_cloud_sleep`).
        if let Some(sleep) = close_as_claude_cloud_sleep(&self.gx_store.core, message) {
            return match self.gx_store_start_lifecycle(&sleep, cx) {
                Some(task) => {
                    let session = (sleep["sessionId"].as_str())
                        .and_then(SessionKey::parse_sidebar_session_id);
                    let task = self.gx_store_say_sleep_or_wake(&sleep, task, cx);
                    cx.spawn(async move |this, cx| {
                        if task.await == LifecycleAnswer::Failed {
                            let _ = this.update(cx, |this, cx| {
                                this.gx_store_show_lifecycle_failure(
                                    FailedStep::Sleep,
                                    session.as_ref(),
                                    cx,
                                );
                            });
                        }
                    })
                    .detach();
                    true
                }
                None => false,
            };
        }
        let Some(request) = plan_close_request(&self.gx_store.core, message) else {
            return false;
        };
        if ghostex_gx_core::is_pending_session_id(&request.session.session_id) {
            self.gx_store_close_pending_session_from_sidebar(&request.session, cx);
            return true;
        }
        self.gx_store_untrack_untouched_draft(&request.session);
        let restorable = session_is_restorable_on_close(&self.gx_store.core, &request.session);
        let cross_machine_cascade: Vec<SessionKey> = request
            .cascade_sessions
            .iter()
            .filter(|key| key.machine != request.session.machine)
            .cloned()
            .collect();
        self.gx_store.sidebar_lifecycle.closes += 1;
        self.gx_store_run_close_follow_ups(close_optimistic_follow_ups(&request), cx);
        let params = request.rpc_params.clone();
        cx.spawn(async move |this, cx| {
            let started = web_time::Instant::now();
            let result = close_local_session(params).await;
            let elapsed = started.elapsed();
            // A call that spent the whole timeout and came back with an error never answered; the
            // distinction changes no follow-up and is kept because it is the one case the two
            // clients could not both reach (the TypeScript's `fetch` had no timeout at all).
            let answer = match (
                CloseAnswer::read(result.as_ref().map_err(String::as_str)),
                elapsed >= LIFECYCLE_RPC_TIMEOUT,
            ) {
                (CloseAnswer::Failed, true) => CloseAnswer::NeverAnswered,
                (answer, _) => answer,
            };
            let mut kept_open = result
                .as_ref()
                .ok()
                .map(|response| {
                    kept_open_sessions_from_response(&request.session.machine, response)
                })
                .unwrap_or_default();
            if let Ok(response) = result.as_ref() {
                for (failed_key, _) in
                    failed_sessions_from_response(&request.session.machine, response)
                {
                    if !kept_open.contains(&failed_key) {
                        kept_open.push(failed_key);
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                if answer == CloseAnswer::Accepted && restorable {
                    this.gx_store_record_closed_session(request.session.clone());
                }
                this.gx_store_apply_close_answer(
                    &request,
                    answer,
                    &kept_open,
                    elapsed.as_millis() as u64,
                    cx,
                );
                if answer == CloseAnswer::Accepted && !cross_machine_cascade.is_empty() {
                    this.gx_store_schedule_remote_cascade_unhide(cross_machine_cascade, cx);
                }
            });
        })
        .detach();
        true
    }

    /// Safety net for cross-machine remote threads optimistically hidden when a coordinator closes:
    /// if the remote computer closed them, its removal delta already cleared `hidden_sessions`; if
    /// it did not (e.g. `agent_access` off or disconnected), unhide them after 3 s so no hidden ID
    /// is ever leaked.
    pub(crate) fn gx_store_schedule_remote_cascade_unhide(
        &mut self,
        remote_sessions: Vec<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        if remote_sessions.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_unhide_sessions_atomically(&remote_sessions, cx);
            });
        })
        .detach();
    }

    /// Hides `sessions` in one pass and rebuilds the sidebar once so parent and children vanish
    /// together on the same frame. Returns whether any session changed visibility.
    pub(crate) fn gx_store_hide_sessions_atomically(
        &mut self,
        sessions: &[SessionKey],
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let now = now_ms();
        let mut moved = false;
        for session in sessions {
            let output = self.gx_store.core.handle(
                Event::Intent(Intent::HideSession {
                    session: session.clone(),
                }),
                now,
            );
            if !output.changes.is_empty() {
                moved = true;
                self.gx_store.sidebar_list.note_changes(&output.changes);
            }
        }
        if moved {
            self.gx_store_update_sidebar_list(cx);
            #[cfg(not(ghostex_web))]
            self.gx_store_publish_workspace_focus(cx);
        }
        moved
    }

    /// Unhides `sessions` in one pass and rebuilds the sidebar once.
    pub(crate) fn gx_store_unhide_sessions_atomically(
        &mut self,
        sessions: &[SessionKey],
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let now = now_ms();
        let mut moved = false;
        for session in sessions {
            let output = self.gx_store.core.handle(
                Event::Intent(Intent::UnhideSession {
                    session: session.clone(),
                }),
                now,
            );
            if !output.changes.is_empty() {
                moved = true;
                self.gx_store.sidebar_list.note_changes(&output.changes);
            }
        }
        if moved {
            self.gx_store_update_sidebar_list(cx);
            #[cfg(not(ghostex_web))]
            self.gx_store_publish_workspace_focus(cx);
        }
        moved
    }

    /// Closes a batch of `closeSession` messages atomically: hides every closing session and its
    /// cascade-closing children in one sidebar rebuild, then sends one `/api/closeSessions` RPC
    /// per machine so gxserver commits and broadcasts all removals together (leaves first).
    pub(crate) fn gx_store_run_batch_close(
        &mut self,
        messages: Vec<Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        if messages.is_empty() {
            return;
        }
        if messages.len() == 1 {
            self.dispatch_native_sidebar_command(messages.into_iter().next().unwrap(), cx);
            return;
        }

        let mut local_targets: Vec<(SessionKey, bool)> = Vec::new();
        #[cfg_attr(ghostex_web, allow(unused_mut))]
        let mut remote_targets: std::collections::BTreeMap<
            String,
            Vec<(SessionKey, bool)>,
        > = std::collections::BTreeMap::new();
        let mut passthrough: Vec<Value> = Vec::new();
        let mut close_door = "multipleSessions".to_string();

        for message in messages {
            if message.get("type").and_then(Value::as_str) != Some("closeSession") {
                passthrough.push(message);
                continue;
            }
            if let Some(source) = message
                .get("closeSource")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                close_door = source.to_string();
            }
            let Some(sidebar_id) = message.get("sessionId").and_then(Value::as_str) else {
                passthrough.push(message);
                continue;
            };
            if sidebar_id.starts_with("gpui-browser:") {
                passthrough.push(message);
                continue;
            }
            let Some(key) = SessionKey::parse_sidebar_session_id(sidebar_id) else {
                passthrough.push(message);
                continue;
            };
            if key.project_id == ghostex_gx_core::QUICK_AUTOMATIONS_PROJECT_ID
                || ghostex_gx_core::is_pending_session_id(&key.session_id)
                || ghostex_gx_core::close_keeps_claude_cloud_row(&self.gx_store.core, &key)
            {
                passthrough.push(message);
                continue;
            }
            let restorable = session_is_restorable_on_close(&self.gx_store.core, &key);
            match &key.machine {
                MachineId::Local => {
                    if !local_targets.iter().any(|(existing, _)| existing == &key) {
                        local_targets.push((key, restorable));
                    }
                }
                MachineId::Remote(machine_id) => {
                    #[cfg(not(ghostex_web))]
                    {
                        let list = remote_targets.entry(machine_id.clone()).or_default();
                        if !list.iter().any(|(existing, _)| existing == &key) {
                            list.push((key, restorable));
                        }
                    }
                    #[cfg(ghostex_web)]
                    {
                        let _ = machine_id;
                        passthrough.push(message);
                    }
                }
            }
        }

        // Collect all sessions to hide atomically (targets + all cascade descendants).
        let mut all_hide: Vec<SessionKey> = Vec::new();
        let mut cross_machine_cascade: Vec<SessionKey> = Vec::new();
        let mut local_hide: Vec<SessionKey> = Vec::new();
        #[cfg_attr(ghostex_web, allow(unused_mut))]
        let mut remote_hide_by_machine: std::collections::BTreeMap<
            String,
            Vec<SessionKey>,
        > = std::collections::BTreeMap::new();

        for (target, _) in &local_targets {
            self.gx_store_untrack_untouched_draft(target);
            for child in cascade_close_sessions(&self.gx_store.core, target) {
                if !all_hide.contains(&child) {
                    all_hide.push(child.clone());
                }
                if child.machine != MachineId::Local {
                    if !cross_machine_cascade.contains(&child) {
                        cross_machine_cascade.push(child);
                    }
                } else if !local_hide.contains(&child) {
                    local_hide.push(child);
                }
            }
            if !all_hide.contains(target) {
                all_hide.push(target.clone());
            }
            if !local_hide.contains(target) {
                local_hide.push(target.clone());
            }
        }
        for (machine_id, targets) in &remote_targets {
            let hide_list = remote_hide_by_machine
                .entry(machine_id.clone())
                .or_default();
            for (target, _) in targets {
                self.gx_store_untrack_untouched_draft(target);
                for child in cascade_close_sessions(&self.gx_store.core, target) {
                    if !all_hide.contains(&child) {
                        all_hide.push(child.clone());
                    }
                    if child.machine != target.machine {
                        if !cross_machine_cascade.contains(&child) {
                            cross_machine_cascade.push(child);
                        }
                    } else if !hide_list.contains(&child) {
                        hide_list.push(child);
                    }
                }
                if !all_hide.contains(target) {
                    all_hide.push(target.clone());
                }
                if !hide_list.contains(target) {
                    hide_list.push(target.clone());
                }
            }
        }

        // Resolve replacement focus BEFORE hiding so focus moves cleanly off any closing row.
        let replacement_local = self
            .gx_store
            .core
            .focus()
            .focused_session
            .clone()
            .filter(|focused| focused.machine.is_local() && all_hide.contains(focused))
            .and_then(|focused| {
                // Find the first running local row in the same project not in `all_hide`.
                let loaded = self
                    .gx_store
                    .core
                    .presentation()
                    .loaded(&MachineId::Local)?;
                loaded
                    .server_sessions()
                    .filter(|row| {
                        row.project_id == focused.project_id
                            && row.lifecycle_state == LifecycleState::Running
                            && row.listed_in_sidebar()
                    })
                    .map(|row| SessionKey::local(&row.project_id, &row.session_id))
                    .find(|candidate| !all_hide.contains(candidate))
            });

        // Hide everything in ONE pass before rebuilding the sidebar once.
        if !all_hide.is_empty() {
            self.gx_store_hide_sessions_atomically(&all_hide, cx);
        }
        if let Some(replacement) = replacement_local {
            self.gx_store_focus_replacement_session(&replacement, cx);
        }

        // Run any non-batchable items (Claude cloud sleep, browser tabs, pending rows) normally.
        for message in passthrough {
            self.dispatch_native_sidebar_command(message, cx);
        }

        let client_prefix = if cfg!(ghostex_web) { "web" } else { "desktop" };
        let close_source_label = format!("{client_prefix}.{close_door}");

        // Local batch: one `/api/closeSessions` RPC.
        if !local_targets.is_empty() {
            self.gx_store.sidebar_lifecycle.closes += local_targets.len() as u64;
            let sessions_json: Vec<Value> = local_targets
                .iter()
                .map(|(key, _)| json!({ "projectId": key.project_id, "sessionId": key.session_id }))
                .collect();
            let params = json!({
                "sessions": sessions_json,
                "reason": "gpui-sidebar",
                "closeSource": close_source_label,
                "respectClaudeCloudSleep": true,
            });
            let cross = cross_machine_cascade.clone();
            cx.spawn(async move |this, cx| {
                let result = close_local_sessions_batch(params).await;
                let _ = this.update(cx, |this, cx| match result {
                    Ok(response) => {
                        let kept = kept_open_sessions_from_response(&MachineId::Local, &response);
                        let failed = failed_sessions_from_response(&MachineId::Local, &response);
                        let failed_keys: Vec<SessionKey> =
                            failed.iter().map(|(key, _)| key.clone()).collect();
                        let mut to_unhide = kept.clone();
                        for key in &failed_keys {
                            if !to_unhide.contains(key) {
                                to_unhide.push(key.clone());
                            }
                        }
                        let mut accepted_count = 0u64;
                        let mut restored_count = 0u64;
                        for (key, restorable) in &local_targets {
                            if failed_keys.contains(key) {
                                restored_count += 1;
                            } else if !kept.contains(key) {
                                accepted_count += 1;
                                close_went_through(key);
                                if *restorable {
                                    this.gx_store_record_closed_session(key.clone());
                                }
                            }
                        }
                        this.gx_store.sidebar_lifecycle.closes_accepted += accepted_count;
                        this.gx_store.sidebar_lifecycle.closes_restored += restored_count;
                        if !to_unhide.is_empty() {
                            this.gx_store_unhide_sessions_atomically(&to_unhide, cx);
                        }
                        if let Some((first_failed, err)) = failed.first() {
                            this.gx_store_say_close_failed(first_failed, true, err, cx);
                        }
                        if !cross.is_empty() {
                            this.gx_store_schedule_remote_cascade_unhide(cross, cx);
                        }
                    }
                    Err(error) => {
                        this.gx_store.sidebar_lifecycle.closes_restored +=
                            local_targets.len() as u64;
                        this.gx_store_unhide_sessions_atomically(&local_hide, cx);
                        if !cross.is_empty() {
                            this.gx_store_unhide_sessions_atomically(&cross, cx);
                        }
                        if let Some((first, _)) = local_targets.first() {
                            this.gx_store_say_close_failed(first, true, &error, cx);
                        }
                    }
                });
            })
            .detach();
        }

        // Remote batches: one `/api/closeSessions` RPC per remote machine, falling back to
        // children-first `/api/killSession` for older remote daemons that predate `/api/closeSessions`.
        #[cfg(not(ghostex_web))]
        for (machine_id, targets) in remote_targets {
            use crate::app::helpers::gpui_normalize_remote_machine_id;
            use crate::app::remote_conn::sidebar_rpc::GpuiRemoteSidebarRpcMode;
            let hide_list = remote_hide_by_machine
                .remove(&machine_id)
                .unwrap_or_default();
            let Some(normalized) = gpui_normalize_remote_machine_id(&machine_id) else {
                self.gx_store_unhide_sessions_atomically(&hide_list, cx);
                continue;
            };
            let reached = self.gpui_remote_gxserver_chat_target(&normalized).is_some();
            let ordered_keys = ghostex_gx_core::sort_sessions_children_first(
                &self.gx_store.core,
                &targets.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
            );
            let sessions_json: Vec<Value> = ordered_keys
                .iter()
                .map(|key| json!({ "projectId": key.project_id, "sessionId": key.session_id }))
                .collect();
            let params = json!({
                "sessions": sessions_json,
                "reason": "gpui-sidebar",
                "closeSource": close_source_label,
                "respectClaudeCloudSleep": true,
            });
            let timeout = Duration::from_millis(ghostex_gx_core::REMOTE_AWAITED_TIMEOUT_MS);
            let batch_task = self.start_gpui_remote_sidebar_rpc(
                normalized.as_str(),
                "/api/closeSessions",
                Some(params),
                timeout,
                GpuiRemoteSidebarRpcMode::Awaited,
                cx,
            );
            let close_source_for_fallback = close_source_label.clone();
            let cross = cross_machine_cascade.clone();
            cx.spawn(async move |this, cx| {
                let batch_result = batch_task.await;
                match batch_result {
                    Ok(response) => {
                        let _ = this.update(cx, |this, cx| {
                            let machine = MachineId::Remote(machine_id.clone());
                            let kept = kept_open_sessions_from_response(&machine, &response);
                            let failed = failed_sessions_from_response(&machine, &response);
                            let failed_keys: Vec<SessionKey> =
                                failed.iter().map(|(key, _)| key.clone()).collect();
                            let mut to_unhide = kept.clone();
                            for key in &failed_keys {
                                if !to_unhide.contains(key) {
                                    to_unhide.push(key.clone());
                                }
                            }
                            for (key, restorable) in &targets {
                                if !kept.contains(key) && !failed_keys.contains(key) {
                                    close_went_through(key);
                                    if *restorable {
                                        this.gx_store_record_closed_session(key.clone());
                                    }
                                }
                            }
                            if !to_unhide.is_empty() {
                                this.gx_store_unhide_sessions_atomically(&to_unhide, cx);
                            }
                            if let Some((first_failed, err)) = failed.first() {
                                this.gx_store_say_close_failed(first_failed, reached, err, cx);
                            }
                            if !cross.is_empty() {
                                this.gx_store_schedule_remote_cascade_unhide(cross, cx);
                            }
                        });
                    }
                    Err(error)
                        if error
                            == crate::app::remote_conn::sidebar_rpc::GPUI_REMOTE_CLOSE_SESSIONS_UNSUPPORTED =>
                    {
                        // Older remote gxserver without `/api/closeSessions` (HTTP 404/426): fall
                        // back to children-first `/api/killSession` calls so workers still never
                        // pop out. Refusals and transport/timeout errors take the arm below so we
                        // never bypass batch refusals or queue N sequential timeouts.
                        let mut any_ok = false;
                        let mut failed_keys: Vec<SessionKey> = Vec::new();
                        let mut last_error = error;
                        for key in &ordered_keys {
                            let kill_params = json!({
                                "projectId": key.project_id,
                                "sessionId": key.session_id,
                                "reason": "gpui-sidebar",
                                "closeSource": close_source_for_fallback,
                            });
                            let sent = this.update(cx, |this, cx| {
                                this.start_gpui_remote_sidebar_rpc(
                                    normalized.as_str(),
                                    "/api/killSession",
                                    Some(kill_params),
                                    timeout,
                                    GpuiRemoteSidebarRpcMode::Awaited,
                                    cx,
                                )
                            });
                            let Ok(task) = sent else {
                                return;
                            };
                            match task.await {
                                Ok(_) => {
                                    any_ok = true;
                                    close_went_through(key);
                                }
                                Err(err) => {
                                    last_error = err;
                                    failed_keys.push(key.clone());
                                }
                            }
                        }
                        let _ = this.update(cx, |this, cx| {
                            for (key, restorable) in &targets {
                                if *restorable && !failed_keys.contains(key) {
                                    this.gx_store_record_closed_session(key.clone());
                                }
                            }
                            if !failed_keys.is_empty() {
                                let to_unhide = if any_ok {
                                    failed_keys.clone()
                                } else {
                                    hide_list.clone()
                                };
                                this.gx_store_unhide_sessions_atomically(&to_unhide, cx);
                                if let Some(first) = failed_keys.first() {
                                    this.gx_store_say_close_failed(first, reached, &last_error, cx);
                                }
                            }
                            if !cross.is_empty() {
                                if any_ok {
                                    this.gx_store_schedule_remote_cascade_unhide(cross, cx);
                                } else {
                                    this.gx_store_unhide_sessions_atomically(&cross, cx);
                                }
                            }
                        });
                    }
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.gx_store_unhide_sessions_atomically(&hide_list, cx);
                            if !cross.is_empty() {
                                this.gx_store_unhide_sessions_atomically(&cross, cx);
                            }
                            if let Some((first, _)) = targets.first() {
                                this.gx_store_say_close_failed(first, reached, &error, cx);
                            }
                        });
                    }
                }
            })
            .detach();
        }
        #[cfg(ghostex_web)]
        let _ = (remote_targets, remote_hide_by_machine);
    }

    fn gx_store_apply_close_answer(
        &mut self,
        request: &CloseRequest,
        answer: CloseAnswer,
        kept_open: &[SessionKey],
        round_trip_ms: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        match answer {
            CloseAnswer::Accepted => {
                self.gx_store.sidebar_lifecycle.closes_accepted += 1;
                close_went_through(&request.session);
            }
            _ => self.gx_store.sidebar_lifecycle.closes_restored += 1,
        }
        let mut follow_ups = apply_close_answer(request, answer);
        if answer == CloseAnswer::Accepted {
            for session in kept_open {
                follow_ups.push(CloseFollowUp::Unhide {
                    session: session.clone(),
                });
            }
        }
        self.gx_store_run_close_follow_ups(follow_ups, cx);
        if answer != CloseAnswer::Accepted {
            // The row came back; without a word that looks like a click that did nothing.
            self.gx_store_say_close_failed(&request.session, true, "", cx);
        }
        self.gx_store.diagnostics.sidebar_close_ran(
            answer.as_str(),
            round_trip_ms,
            self.gx_store.sidebar_lifecycle,
        );
    }

    fn gx_store_run_close_follow_ups(
        &mut self,
        follow_ups: Vec<CloseFollowUp>,
        cx: &mut gpui::Context<Self>,
    ) {
        let now = now_ms();
        let mut moved = false;
        let mut focus_target: Option<SessionKey> = None;
        for follow_up in follow_ups {
            match follow_up {
                CloseFollowUp::Hide { session } => {
                    let output = self
                        .gx_store
                        .core
                        .handle(Event::Intent(Intent::HideSession { session }), now);
                    if !output.changes.is_empty() {
                        moved = true;
                        self.gx_store.sidebar_list.note_changes(&output.changes);
                    }
                }
                CloseFollowUp::Unhide { session } => {
                    let output = self
                        .gx_store
                        .core
                        .handle(Event::Intent(Intent::UnhideSession { session }), now);
                    if !output.changes.is_empty() {
                        moved = true;
                        self.gx_store.sidebar_list.note_changes(&output.changes);
                    }
                }
                CloseFollowUp::Focus { session } => {
                    self.gx_store.sidebar_lifecycle.focus_follow_ups += 1;
                    focus_target = Some(session);
                }
            }
        }
        if moved {
            self.gx_store_update_sidebar_list(cx);
            #[cfg(not(ghostex_web))]
            if focus_target.is_none() {
                self.gx_store_publish_workspace_focus(cx);
            }
        }
        if let Some(session) = focus_target {
            self.gx_store_focus_replacement_session(&session, cx);
        }
    }

    /// The half after the round trip. Runs on the UI thread, so the focus it reads is the focus
    /// the user has now and not the one the call left with.
    fn gx_store_apply_lifecycle_answer(
        &mut self,
        request: &LifecycleRequest,
        result: Result<Value, String>,
        round_trip_ms: u64,
        cx: &mut gpui::Context<Self>,
    ) -> LifecycleAnswer {
        if let Err(error) = &result {
            log_failed_call(request.rpc_path, error);
        }
        let answer = LifecycleAnswer::read(result.as_ref().map_err(String::as_str));
        match answer {
            LifecycleAnswer::Accepted => self.gx_store.sidebar_lifecycle.accepted += 1,
            LifecycleAnswer::Declined => self.gx_store.sidebar_lifecycle.declined += 1,
            LifecycleAnswer::Failed => self.gx_store.sidebar_lifecycle.failed += 1,
        }
        let now = now_ms();
        let focused_now = self.gx_store.core.focus().focused_session.clone();
        let follow_ups = apply_lifecycle_answer(request, answer, focused_now.as_ref(), now);
        let mut moved = false;
        let mut focus_target: Option<(SessionKey, FocusOptions)> = None;
        for follow_up in follow_ups {
            match follow_up {
                LifecycleFollowUp::Patch { session, patch } => {
                    let output = self.gx_store.core.handle(
                        Event::Intent(Intent::PatchSession {
                            session: session.clone(),
                            patch,
                        }),
                        now,
                    );
                    if output.changes.is_empty() {
                        // The daemon row already says what the call asked for, so the overlay had
                        // nothing to do and was not stored. Not an error, and worth counting: a
                        // run where every accepted answer lands here means the daemon is ahead of
                        // us and the optimistic value is never on screen at all.
                        self.gx_store.sidebar_lifecycle.already_agreed += 1;
                    } else {
                        moved = true;
                        self.gx_store.sidebar_list.note_changes(&output.changes);
                    }
                }
                LifecycleFollowUp::Focus { session, options } => {
                    self.gx_store.sidebar_lifecycle.focus_follow_ups += 1;
                    if options.force_remount {
                        self.gx_store.sidebar_lifecycle.remounts += 1;
                    }
                    focus_target = Some((session, options));
                }
            }
        }
        if moved {
            self.gx_store_update_sidebar_list(cx);
        }
        if let Some((session, options)) = focus_target {
            if session == request.session {
                self.gx_store_select_local_workspace_session(&session, None, options, cx);
            } else {
                self.gx_store_focus_replacement_session(&session, cx);
            }
        }
        self.gx_store.diagnostics.sidebar_lifecycle_ran(
            request,
            answer.as_str(),
            round_trip_ms,
            self.gx_store.sidebar_lifecycle,
        );
        answer
    }

    /// Whether the session picked to follow a closed or sleeping one, or a closed project, is
    /// selected.
    ///
    /// CDXC:Islands 2026-12-23 WHY:
    /// Not in Ghostex Flow. The strip goes to its own next island when one closes and stays where it is when one sleeps; selecting the sidebar's neighbour opened a chat nobody asked for.
    pub(super) fn gx_store_close_goes_on_elsewhere(&self) -> bool {
        #[cfg(not(ghostex_web))]
        return !self.islands_on();
        #[cfg(ghostex_web)]
        true
    }

    /// Hands the focus of a session that closed or went to sleep to the one picked to follow it:
    /// the ordinary selection, never a remount and never a wake intent.
    pub(super) fn gx_store_focus_replacement_session(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.gx_store_close_goes_on_elsewhere() {
            let options = FocusOptions::default();
            self.gx_store_select_local_workspace_session(session, None, options, cx);
        }
    }

    /// The same selection with a placement target, which is what a fork sends: the new pane is
    /// appended beside the row it was forked from rather than beside whichever pane happens to be
    /// focused when the call comes back.
    ///
    /// CDXC:SessionFork 2026-09-24 DECISION:
    /// User: forking a session from its sidebar row's Fork or from the chat's More actions > Fork switches to the forked session.
    /// Its attach completes as `GpuiLocalWorkspaceAttachOrigin::Fork`, which lands the fork unless the user selected something else meanwhile. It must not use the ordinary sidebar-focus check that the published focus names the session: the store cannot take the fork as a local selection while its row has not arrived, so a routine publish in between (still naming the source) dropped the ready attach with the source left on screen. Setting that copy by hand before the attach was tried and lost the same race. A fork from another project's row takes that project's workspace first, as a row click does.
    fn gx_store_place_local_workspace_session(
        &mut self,
        session: &SessionKey,
        placement_target: Option<&SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.swap_agents_workspace_to_project_id(Some(session.project_id.clone()), cx);
        // The store's focus takes the fork (held until its row arrives), so no publish before the
        // attach returns pulls the workspace back to the source's project (focus_publish.rs).
        self.gx_store_select_opened_session(session, cx);
        // The fork opens in its agent's Default Agent View (`CDXC:SessionChat 2026-09-30 DECISION`
        // in session_chat_launch.rs).
        self.arm_local_default_view_chat_launch_intent(GpuiLocalWorkspaceSessionKey {
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
        });
        self.gx_store_select_local_workspace_session(
            session,
            placement_target,
            FocusOptions::default(),
            cx,
        );
    }

    /// The one workspace selection every sidebar action goes through.
    ///
    /// The option is the caller's, not the row's: Full Reload's second leg asks for the remount
    /// that tears down the terminal its own sleep killed. It is carried as data from gx-core rather
    /// than decided here, so the gate can compare which leg asked for what.
    ///
    /// CDXC:FocusRouting 2026-10-10 WHY:
    /// The store's selection moves first, as a row click's does (the old runtime's
    /// `focusLocalWorkspaceSession` set its focus copy before posting). Without it the neighbour a
    /// close or sleep hands the focus to kept the closed session as the store's selection, so a
    /// neighbour that needed an attach (a Chat View session has no terminal viewer) was dropped by
    /// the attach completion's "the store names this session" check: nothing was shown or focused,
    /// and keys and hotkeys went nowhere until the user clicked the window.
    pub(super) fn gx_store_select_local_workspace_session(
        &mut self,
        session: &SessionKey,
        placement_target: Option<&SessionKey>,
        options: FocusOptions,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = GpuiLocalWorkspaceSessionKey {
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
        };
        if !self.gx_store_selection_names_local_session(&key) {
            self.gx_store_select_local_session(&key, false, false, cx);
        }
        self.focus_local_workspace_terminal_from_message(
            &GpuiSidebarWorkspaceTerminalFocusMessage {
                force_remount: options.force_remount,
                placement_target_session_id: placement_target
                    .map(|target| target.session_id.clone()),
                preferred_interface: GpuiPreferredAgentInterface::Terminal,
                project_id: session.project_id.clone(),
                session_id: session.session_id.clone(),
                startup_restore: false,
                keep_view: false,
                wake_sleeping: false,
                keep_sleeping: false,
            },
            cx,
        );
    }
}
