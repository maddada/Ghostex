// C1 wave-4 deferred split: apps/desktop/src/app/os_integration.rs (~3.6k
// lines) further divided into responsibility-scoped submodules, pure move
// (the only edit from the original app/os_integration.rs body is wrapping
// each group of `impl GhostexGpuiApp` methods in its own impl block;
// multiple impl blocks for the same type across files is the established
// pattern used by every sibling file in apps/desktop/src/app/). This file holds app toast scheduling/removal/window sync and the sidebar/remote/settings status dispatch task runners.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: updater, first-run onboarding, gxserver bootstrap, OS shells, keep-awake

use std::collections::HashSet;

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use crate::app::core::*;
use crate::app::helpers::agents_hub::agent_hook_status::*;
use crate::app::helpers::agents_hub::workspace_agent_actions::*;
use crate::app::helpers::os_cli::cli_settings_actions::*;
use crate::app::helpers::os_cli::cli_status::*;
use crate::app::helpers::remote::types::*;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::toast::*;

/// The widest a notice beside a sidebar row gets while the window shows Ghostex Flow.
const LANES_TOAST_WIDTH: f32 = 520.0;

impl GhostexGpuiApp {
    pub(crate) fn schedule_gpui_app_toast_auto_dismiss(
        &mut self,
        toast_id: String,
        epoch: u64,
        duration_ms: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let timer = (toast_id, epoch, duration_ms);
        self.app_toast_times.start(&timer);
        cx.spawn(async move |this, cx| {
            let (toast_id, epoch, duration_ms) = timer;
            cx.background_executor()
                .timer(std::time::Duration::from_millis(duration_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                if (this.app_toast_times).leaves(&this.app_toasts, &toast_id, epoch) {
                    this.remove_gpui_app_toast(&toast_id, cx);
                } else {
                    this.sync_gpui_app_toast_window(cx);
                }
            });
        })
        .detach();
    }

    /// A toast was opened to its whole text, or closed.
    pub(crate) fn set_app_toast_open(
        &mut self,
        toast_id: &str,
        open: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let timer = (self.app_toast_times).set_open(
            toast_id,
            open,
            &mut self.app_toasts,
            &mut self.app_toast_epoch,
        );
        if let Some((toast_id, epoch, duration_ms)) = timer {
            self.schedule_gpui_app_toast_auto_dismiss(toast_id, epoch, duration_ms, cx);
        }
        self.sync_gpui_app_toast_window(cx);
    }

    /// The pointer came onto the toast stack `stack` or left it.
    pub(crate) fn hold_app_toasts(
        &mut self,
        stack: gpui::EntityId,
        held: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if held {
            if self.app_toast_times.hold(stack) {
                self.pause_gpui_switch_request_toast(cx);
                // The countdowns stand still from here on.
                self.sync_gpui_app_toast_window(cx);
            }
            return;
        }
        let timers = (self.app_toast_times).release(
            stack,
            &mut self.app_toasts,
            &self.sidebar_toast_ids,
            &mut self.app_toast_epoch,
        );
        if self.app_toast_times.is_held() {
            return;
        }
        for (toast_id, epoch, duration_ms) in timers {
            self.schedule_gpui_app_toast_auto_dismiss(toast_id, epoch, duration_ms, cx);
        }
        self.resume_gpui_switch_request_toast(cx);
        self.sync_gpui_app_toast_window(cx);
    }

    pub(crate) fn remove_gpui_app_toast(&mut self, toast_id: &str, cx: &mut gpui::Context<Self>) {
        self.app_notice_remove(toast_id, cx);
        let previous_len = self.app_toasts.len();
        self.app_toasts.retain(|toast| toast.id != toast_id);
        if self.app_toasts.len() != previous_len {
            self.sync_gpui_app_toast_window(cx);
        }
    }

    pub(crate) fn sync_gpui_app_toast_window(&mut self, cx: &mut gpui::Context<Self>) {
        // A toast given a button after it was raised (the daemon's start failure gets its Copy
        // details once the report is read) moves to the notice modal: toasts never carry buttons.
        if self.app_toasts.iter().any(GpuiAppToast::has_buttons) {
            let (notices, toasts) = std::mem::take(&mut self.app_toasts)
                .into_iter()
                .partition(GpuiAppToast::has_buttons);
            self.app_toasts = toasts;
            for notice in notices {
                self.app_notice_insert(notice, cx);
            }
        }
        // Keep sidebar toast ids in sync with live toasts.
        self.sidebar_toast_ids
            .retain(|id| self.app_toasts.iter().any(|toast| &toast.id == id));
        let (sidebar, main): (Vec<_>, Vec<_>) = self
            .app_toasts
            .iter()
            .cloned()
            .partition(|toast| self.sidebar_toast_ids.contains(&toast.id));
        GpuiAppToastWindow::sync_view(&mut self.sidebar_toast_view, sidebar, cx);
        GpuiAppToastWindow::sync_view(&mut self.app_toast_view, main, cx);
        let stacks = [&self.sidebar_toast_view, &self.app_toast_view]
            .map(|stack| stack.as_ref().map(gpui::Entity::entity_id));
        if let Some(gone) = self.app_toast_times.sync(&self.app_toasts, &stacks) {
            self.hold_app_toasts(gone, false, cx);
        }
        self.hand_toasts_to_settings(self.app_toast_view.clone(), cx);
    }

    /// Whether the sidebar's own bottom is out of sight, so sidebar toasts float beside the bottom
    /// of the rail instead (CDXC:AppModal 2026-12-30 DECISION, Q3865 A). Stays false while the
    /// docked sidebar is still sliding shut so both hosts never mount the same toast view in one
    /// frame.
    pub(crate) fn sidebar_toasts_on_rail(&self) -> bool {
        let floating = self.floating_reveal.panel.as_ref();
        self.sidebar_layout_collapsed()
            && !self.docked_sidebar_sliding()
            && !floating.is_some_and(|panel| panel.content.sidebar)
    }

    /// The sidebar's toast stack while it draws inside the sidebar (mutually exclusive with
    /// `sidebar_toasts_on_rail`).
    pub(crate) fn native_sidebar_toast_view(&self) -> Option<gpui::Entity<GpuiAppToastWindow>> {
        (!self.sidebar_toasts_on_rail())
            .then(|| self.sidebar_toast_view.clone())
            .flatten()
    }

    /// The sidebar's outer edge this frame, from the window content's left: where the work area
    /// starts (render/root.rs), past the docked sidebar (sliding or at rest) or beside the rail
    /// while it is hidden, or the right end of the floating sidebar while that is out.
    pub(crate) fn sidebar_outer_edge(&self) -> f32 {
        let docked = self.panel_motion.sidebar.frame().extent;
        let gutter =
            self.work_area_frame_left_gutter(docked > 0.0 || !self.sidebar_layout_collapsed());
        // Ghostex Flow's strip starts past the macOS lights, where the card steps around them.
        let lights = match self.islands_on() && (gutter == 0.0 || !self.sidebar_layout_collapsed())
        {
            true => self.work_area_card_notch().map_or(0.0, |notch| notch.width),
            false => 0.0,
        };
        let card = self.sidebar_rail_width() + docked + gutter + lights;
        match &self.floating_reveal.panel {
            Some(panel) if panel.content.sidebar => {
                card.max(self.floating_reveal_left_inset() + panel.width)
            }
            _ => card,
        }
    }

    /// The window's toasts (window/toast/placement.rs): sidebar toasts beside the bottom of the
    /// rail while the sidebar is hidden (when visible, `native_sidebar/toasts.rs` draws them above
    /// the sidebar's bottom items), and every other toast above the controls of the chat it came
    /// from or the focused chat, or at the bottom centre with no chat on screen.
    pub(crate) fn render_in_window_app_toasts(&self, _cx: &gpui::App) -> Option<gpui::AnyElement> {
        let beside = self
            .sidebar_toasts_on_rail()
            .then(|| self.sidebar_toast_view.clone())
            .flatten()
            .map(|view| BesideSidebar {
                view,
                edge: self.sidebar_outer_edge(),
                // A change to Ghostex Flow's lanes names two of them.
                widest: match self.islands_on() {
                    true => LANES_TOAST_WIDTH,
                    false => GPUI_APP_TOAST_WIDTH,
                },
            });
        let mut chats: Vec<_> = self.focused_native_chat().into_iter().collect();
        if self.islands_on() {
            chats.extend(self.island_chat_views().cloned());
        } else {
            chats.extend(self.native_chat_views.values().cloned());
        }
        ToastPlacement {
            main: self.toasts_for_main_window(&self.app_toast_view),
            beside,
            chats,
        }
        .into_overlay()
    }

    pub(crate) fn dispatch_gpui_remote_machine_status(
        &mut self,
        remote_machine_id: &str,
        state: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_gpui_remote_machine_status_with_message(remote_machine_id, state, None, cx);
    }

    /*
    CDXC:RemoteMachines 2026-07-12:
    Failure states may carry the already-sanitized connect failure summary
    (the same text shown in the toast) so the sidebar can explain why the
    connect failed inline. Only Rust-authored sanitized messages may pass
    through here — never raw SSH stderr, tokens, hosts, or daemon bodies.
    */
    pub(crate) fn dispatch_gpui_remote_machine_status_with_message(
        &mut self,
        remote_machine_id: &str,
        state: &str,
        message: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        debug_assert!(gpui_remote_gxserver_status_state_is_known(state));
        let had_connection = self
            .remote_gxserver_connections
            .contains_key(remote_machine_id);
        let state_unchanged = self
            .remote_machine_connect_states
            .get(remote_machine_id)
            .map(String::as_str)
            == Some(state);
        let trimmed_message = message.map(str::trim).filter(|message| !message.is_empty());
        let message_unchanged = if let Some(msg) = trimmed_message {
            self.remote_machine_status_messages
                .get(remote_machine_id)
                .map(String::as_str)
                == Some(msg)
        } else if state == GpuiRemoteGxserverConnectState::Connected.wire_status_state()
            || gpui_remote_gxserver_status_state_is_connect_progress(state)
        {
            !self
                .remote_machine_status_messages
                .contains_key(remote_machine_id)
        } else {
            true
        };
        if state_unchanged
            && message_unchanged
            && !had_connection
            && state != GpuiRemoteGxserverConnectState::Connected.wire_status_state()
        {
            // Repeated failure on a background reconnect retry: nothing visible changed, so skip
            // the full sidebar rebuild and endpoint republish while still advancing the retry ladder.
            self.remote_reconnect_on_status(remote_machine_id, state, cx);
            return;
        }
        if gpui_remote_gxserver_status_state_is_broken(state) {
            self.stop_gpui_remote_gxserver_connection(remote_machine_id);
        }
        /*
        CDXC:RemoteMachines 2026-08-07:
        Every connect transition funnels through here, so this is where the
        render tree learns a machine's reachability. The terminal body draws a
        status overlay for remote sessions whose machine is not connected, and
        the workspace re-arms restored remote tabs on the connected edge. Only
        the bounded wire state slug is retained — never hosts, tokens, or the
        sanitized message text.
        */
        self.remote_machine_connect_states
            .insert(remote_machine_id.to_string(), state.to_string());
        // The sanitized summary of THIS transition, which the machine tab and the sidebar's
        // machine notice draw (gx_store/remote_clients.rs). A transition without a message leaves
        // the last failure's standing, but a new attempt or a connection clears it so a later
        // failure never explains itself with an earlier one's reason.
        if let Some(message) = trimmed_message {
            self.remote_machine_status_messages
                .insert(remote_machine_id.to_string(), message.to_string());
        } else if state == GpuiRemoteGxserverConnectState::Connected.wire_status_state()
            || gpui_remote_gxserver_status_state_is_connect_progress(state)
        {
            self.remote_machine_status_messages
                .remove(remote_machine_id);
        }
        // Settings > Devices counts connected machines on its Remote machines tab, and draws each
        // failing machine's reason on its tile, so this goes out after the reason is updated.
        self.publish_remote_machine_connect_states(cx);
        // Every connect transition funnels through here, so this is also where the store learns
        // whether it still has a daemon to subscribe to on that machine: a client starts on the
        // connected edge and is retired on every other one, which leaves the machine's rows on
        // screen as stale rather than dropping them.
        self.gx_store_sync_remote_clients(true, cx);
        self.gx_store_poll_menu_host(true, cx);
        self.remote_reconnect_on_status(remote_machine_id, state, cx);
        if state == GpuiRemoteGxserverConnectState::Connected.wire_status_state() {
            self.note_gpui_remote_link_connected(remote_machine_id);
            self.note_remote_contact(remote_machine_id, cx);
            self.attach_surfaced_remote_workspace_terminals(remote_machine_id, cx);
            self.open_kept_click_of(remote_machine_id, cx);
        }
        self.refresh_session_chat_runtime_endpoints(false, cx);
    }

    pub(crate) fn dispatch_gpui_settings_action_status(
        &mut self,
        action: &str,
        available: bool,
        message: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_open_gpui_app_modal_sidebar_state_payload(
            gpui_settings_action_status_message(action, available, message),
            cx,
        );
    }

    /// A setup step that failed: its plain reason, with Retry and Copy details (CDXC:Onboarding
    /// 2026-12-08 in helpers/os_cli/setup_failure.rs). While the onboarding is open it shows the
    /// card itself; otherwise it waits in the notice modal until the user answers it.
    pub(crate) fn dispatch_gpui_setup_failure(
        &mut self,
        title: &str,
        reason: &str,
        details: Option<String>,
        retry: Option<&'static str>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::Onboarding) {
            self.show_gpui_onboarding_setup_failure(title, reason, details, retry, cx);
            return;
        }
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                // One card per step: a second failure of the same step replaces the first.
                id: format!("setup-failure:{}", retry.unwrap_or(title)),
                level: GpuiAppToastLevel::Warning,
                title: title.to_string(),
                description: Some(reason.to_string()),
                copy_text: details,
                action: retry.map(|command| GpuiAppToastAction::RetrySetupStep {
                    command: command.to_string(),
                }),
                loading: false,
                persistent: true,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }

    pub(crate) fn run_gpui_app_modal_sidebar_status_task<F>(
        &mut self,
        task: F,
        cx: &mut gpui::Context<Self>,
    ) where
        F: FnOnce() -> serde_json::Value + Send + 'static,
    {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let payload = background.spawn(async move { task() }).await;
            let _ = this.update(cx, |this, cx| {
                this.dispatch_open_gpui_app_modal_sidebar_state_payload(payload, cx);
            });
        })
        .detach();
    }

    pub(crate) fn run_gpui_app_modal_and_titlebar_status_task<F>(
        &mut self,
        task: F,
        cx: &mut gpui::Context<Self>,
    ) where
        F: FnOnce() -> serde_json::Value + Send + 'static,
    {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let payload = background.spawn(async move { task() }).await;
            let _ = this.update(cx, |this, cx| {
                this.dispatch_open_gpui_app_modal_sidebar_state_payload(payload.clone(), cx);
            });
        })
        .detach();
    }

    pub(crate) fn run_gpui_progressive_agent_hook_status_task(
        &mut self,
        requested_agent_ids: Option<Vec<String>>,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        macOS parity: hook-status probes run per provider in priority order
        (codex, claude, opencode, pi first) and every partial result posts
        immediately, so Settings/Tips hook warnings populate progressively
        instead of waiting behind the slowest provider probe. Install and
        uninstall stay single batched calls like macOS. One status request
        runs at a time; overlapping requests drop like the macOS in-flight
        guard, and a failed provider probe posts the error payload and stops
        the walk like the macOS catch path.
        */
        if self.agent_hook_status_request_in_flight {
            /*
            CDXC:Onboarding 2026-11-03 WHY:
            A rescan asked for while a walk runs used to be dropped, so the rescan the Install guide
            asks for when an install finishes was lost whenever the panel's own scan (or Settings')
            was still walking: that walk had probed before the install, and the new agent never
            showed as installed. The request now waits and runs once the walk ends.
            */
            self.agent_hook_status_request_queued = Some(merge_queued_agent_hook_status_request(
                self.agent_hook_status_request_queued.take(),
                requested_agent_ids,
            ));
            return;
        }
        self.agent_hook_status_request_in_flight = true;
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut merged: Option<serde_json::Value> = None;
            let agent_ids = gpui_ordered_agent_hook_status_agent_ids(requested_agent_ids);
            let last_index = agent_ids.len().saturating_sub(1);
            for (index, agent_id) in agent_ids.into_iter().enumerate() {
                let payload = background
                    .spawn(async move {
                        gpui_agent_hook_status_message(
                            "/api/readAgentHookStatus",
                            Some(HashSet::from([agent_id])),
                            "Unable to inspect agent hook status.",
                        )
                    })
                    .await;
                let is_error = payload
                    .get("errorMessage")
                    .and_then(serde_json::Value::as_str)
                    .is_some();
                let mut next = if is_error {
                    payload
                } else {
                    match merged.as_ref() {
                        Some(previous) => gpui_merge_agent_hook_status_messages(previous, &payload),
                        None => payload,
                    }
                };
                /*
                CDXC:Onboarding 2026-09-11 WHY:
                Every partial post looks like a full `agentHookStatus` reply, so
                the modal host cleared its loading marker after the first
                provider and the onboarding scan log printed "Scan complete."
                while later providers were still being probed. `complete` marks
                the walk's final post (the last provider or the error that stops
                it); hosts treat a payload without the field as complete because
                the single-shot install/uninstall replies never carry it.
                */
                next["complete"] = serde_json::Value::Bool(is_error || index == last_index);
                let dispatched = this.update(cx, |this, cx| {
                    this.dispatch_open_gpui_app_modal_sidebar_state_payload(next.clone(), cx);
                });
                if dispatched.is_err() {
                    return;
                }
                if is_error {
                    break;
                }
                merged = Some(next);
            }
            let _ = this.update(cx, |this, cx| {
                this.agent_hook_status_request_in_flight = false;
                if let Some(queued) = this.agent_hook_status_request_queued.take() {
                    this.run_gpui_progressive_agent_hook_status_task(queued, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn run_gpui_ghostex_cli_settings_action(
        &mut self,
        action: GpuiGhostexCliSettingsAction,
        cx: &mut gpui::Context<Self>,
    ) {
        self.run_gpui_ghostex_cli_settings_action_with_toast(action, true, cx);
    }

    /// The same action without the app's toast: the onboarding reports the outcome itself, in its
    /// own words, from the `settingsActionStatus` it receives.
    pub(crate) fn run_gpui_ghostex_cli_settings_action_quietly(
        &mut self,
        action: GpuiGhostexCliSettingsAction,
        cx: &mut gpui::Context<Self>,
    ) {
        self.run_gpui_ghostex_cli_settings_action_with_toast(action, false, cx);
    }

    fn run_gpui_ghostex_cli_settings_action_with_toast(
        &mut self,
        action: GpuiGhostexCliSettingsAction,
        toast: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Cli 2026-06-24-12:56:
        Settings integration actions in GPUI must mutate only bounded local install targets and then refresh the shared `ghostexCliStatus` contract. CLI repair uses packaged app resources only; skill install/uninstall actions use fixed Ghostex-owned command or directory targets and never accept React-provided shell text, paths, stdout, stderr, URLs, tokens, or environment data.
        */
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            // The status message probe runs `cua-driver check_permissions`
            // (5s timeout plus an unbounded pipe-reader join) — it must run
            // in the same background task as the action, never inside the
            // main-thread completion update (CDXC:Cli
            // 2026-07-11: previously stalled the UI up to 5s per action).
            let (result, status_message) = background
                .spawn(async move {
                    let result = gpui_run_ghostex_cli_settings_action(action);
                    let status_message =
                        gpui_ghostex_cli_status_message(Some(result.message.as_str()));
                    (result, status_message)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.dispatch_open_gpui_app_modal_sidebar_state_payload(status_message, cx);
                // The onboarding reads `details` and `retry` for its own failure card.
                let mut status = gpui_settings_action_status_message(
                    result.action_id,
                    result.available,
                    result.message.as_str(),
                );
                status["details"] = serde_json::json!(result.details);
                status["retry"] = serde_json::json!(result.retry);
                this.dispatch_open_gpui_app_modal_sidebar_state_payload(status, cx);
                if toast && !result.available {
                    this.dispatch_gpui_setup_failure(
                        result.toast_title,
                        &result.message,
                        result.details.clone(),
                        result.retry,
                        cx,
                    );
                } else if toast {
                    this.dispatch_gpui_app_modal_toast(
                        result.toast_level,
                        result.toast_title,
                        result.message.as_str(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}

/// Folds a status request into the one already waiting: every agent wins, otherwise the ids add up.
fn merge_queued_agent_hook_status_request(
    queued: Option<Option<Vec<String>>>,
    requested: Option<Vec<String>>,
) -> Option<Vec<String>> {
    match (queued, requested) {
        (None, requested) => requested,
        (Some(None), _) | (_, None) => None,
        (Some(Some(mut ids)), Some(more)) => {
            for id in more {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            Some(ids)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::merge_queued_agent_hook_status_request as merge;

    #[test]
    fn a_rescan_asked_for_during_a_walk_is_kept_not_dropped() {
        assert_eq!(merge(None, None), None);
        assert_eq!(
            merge(None, Some(vec!["kiro".into()])),
            Some(vec!["kiro".into()])
        );
        assert_eq!(merge(Some(Some(vec!["kiro".into()])), None), None);
        assert_eq!(merge(Some(None), Some(vec!["kiro".into()])), None);
        assert_eq!(
            merge(
                Some(Some(vec!["kiro".into()])),
                Some(vec!["amp".into(), "kiro".into()])
            ),
            Some(vec!["kiro".into(), "amp".into()])
        );
    }
}
