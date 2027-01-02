//! The desktop half of attention: every door that means "the user saw this session" or "Escape in
//! its terminal" becomes a store intent here, and the store's attention effects are performed here.
//!
//! Doors: a terminal the user typed or clicked in, a tab a held key stopped on (queued with the
//! selection tell, gx_store/burst.rs), a remote row click
//! (gx_store/sidebar_remote_focus.rs), the store's own focus paths (gx_store/focus_perform.rs,
//! which replaced the old runtime's facts channel `attentionAcknowledge`), and Escape
//! (terminal_sync/workspace_terminal_dispatch.rs).
//!
//! CDXC:Notifications 2026-09-25 WHY:
//! These all reached the QuickJS runtime's attention tracker, which kept its own copy of the rows.
//! One tracker now, in the store, so the minimum visible window and the local clear are decided
//! once whichever door the user came through.
//!
//! SEE-ALSO: packages/gx-core/src/attention.rs.

use std::collections::BTreeSet;
use std::time::Duration;

use ghostex_gx_core::protocol::AttentionKind;
use ghostex_gx_core::{AttentionAlerts, Effect, Event, Intent, SessionKey};

use super::report::{acknowledge_coordinator_threads, report_agent_activity};
use super::sound::{
    AlertSoundKind, attention_sound_choice, log_alert_sound_skipped, not_moving_sound_choice,
    play_alert_sound,
};
use crate::GhostexGpuiApp;
use crate::app::gx_store::host::now_ms;
use crate::app::helpers::SoundVolume;

impl GhostexGpuiApp {
    /// The user saw the session: acknowledge its attention now, or once it has been on screen for
    /// the minimum time.
    pub(crate) fn gx_store_acknowledge_attention(
        &mut self,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_attention_intent(Intent::AcknowledgeAttention { session }, cx);
    }

    /// Escape in the session's terminal: no completion sound for a while, the attention cleared,
    /// the daemon told.
    pub(crate) fn gx_store_terminal_escape(
        &mut self,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_attention_intent(Intent::TerminalEscape { session }, cx);
    }

    /// Marks an idle session unread: sets the unseen dot locally and reports `markUnread` to the
    /// session's daemon (Q5425).
    pub(crate) fn gx_store_mark_session_unread(
        &mut self,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_attention_intent(Intent::MarkSessionUnread { session }, cx);
    }

    fn gx_store_attention_intent(&mut self, intent: Intent, cx: &mut gpui::Context<Self>) {
        let output = self.gx_store.core.handle(Event::Intent(intent), now_ms());
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
        self.gx_store.run_effects(output.effects);
    }

    /// Performs one attention effect (effects.rs hands them over).
    pub(in crate::app::gx_store) fn gx_store_perform_attention_effect(
        &mut self,
        effect: Effect,
        cx: &mut gpui::Context<Self>,
    ) {
        match effect {
            Effect::ArmAttentionAcknowledge {
                session,
                delay_ms,
                entered_at_ms,
            } => {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(delay_ms))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_attention_intent(
                            Intent::AttentionAcknowledgeDue {
                                session,
                                entered_at_ms,
                            },
                            cx,
                        );
                    });
                })
                .detach();
            }
            Effect::ReportAgentActivity {
                session,
                report,
                agent_name,
            } => {
                // A remote session is reported down its machine's tunnel; a machine that is not
                // connected any more has nobody to tell, as the old runtime's request would have
                // failed there too.
                let remote = match session.machine.remote_id() {
                    None => None,
                    Some(machine_id) => match self.remote_gxserver_connections.get(machine_id) {
                        Some(connection) => Some(connection.request_target()),
                        None => return,
                    },
                };
                cx.background_executor()
                    .spawn(report_agent_activity(remote, session, report, agent_name))
                    .detach();
            }
            Effect::AcknowledgeCoordinatorThreads { session, on_screen } => {
                if on_screen && !crate::app::gx_store::client_presence::user_is_at_ghostex(cx) {
                    return;
                }
                let remote = match session.machine.remote_id() {
                    None => None,
                    Some(machine_id) => match self.remote_gxserver_connections.get(machine_id) {
                        Some(connection) => Some(connection.request_target()),
                        None => return,
                    },
                };
                cx.background_executor()
                    .spawn(acknowledge_coordinator_threads(remote, session))
                    .detach();
            }
            Effect::SessionAttentionRaised { session, needs_you } => {
                let kind = if needs_you {
                    AlertSoundKind::NeedsYou
                } else {
                    AlertSoundKind::Finished
                };
                // Every window's store raises it; one sound plays, from the lead window
                // (app/workspace_windows/).
                if !self.is_lead_window() {
                    log_alert_sound_skipped(
                        kind,
                        &session.machine,
                        "notLeadWindow",
                        None,
                        SoundVolume::from_settings().percent(),
                    );
                    return;
                }
                if let Some(reason) = self.gx_store_attention_alert_skip_reason(&session, cx) {
                    log_alert_sound_skipped(
                        kind,
                        &session.machine,
                        reason,
                        None,
                        SoundVolume::from_settings().percent(),
                    );
                    return;
                }
                let choice = attention_sound_choice(needs_you);
                if choice.is_ok() {
                    self.flash_session_completion(session.to_sidebar_session_id(), cx);
                }
                play_alert_sound(kind, &session.machine, choice);
            }
            // A session that became stuck with nobody healing it: the not-moving sound and one
            // banner, from the lead window (server/src/coordinators/stall.rs; gx-core decides
            // whether it alerts, alert_rule.rs).
            Effect::SessionStuckRaised { session } => self.gx_store_red_dot_alert(
                &session,
                AlertSoundKind::Stuck,
                "Not moving: no progress for a while. It may be stuck.".to_string(),
                cx,
            ),
            // A session that became blocked (out of usage, an error recovery could not get past):
            // the same sound and a banner saying why.
            Effect::SessionBlockedRaised { session, reason } => {
                self.gx_store_red_dot_alert(&session, AlertSoundKind::Blocked, reason, cx)
            }
            _ => {}
        }
    }

    /// The red dot's alert: the not-moving sound and one banner, from the lead window.
    fn gx_store_red_dot_alert(
        &mut self,
        session: &SessionKey,
        kind: AlertSoundKind,
        body: String,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.is_lead_window() {
            log_alert_sound_skipped(
                kind,
                &session.machine,
                "notLeadWindow",
                None,
                SoundVolume::from_settings().percent(),
            );
            return;
        }
        play_alert_sound(kind, &session.machine, not_moving_sound_choice());
        let title = self
            .gx_store
            .core
            .presentation()
            .session(session)
            .map(|row| {
                row.display_title
                    .clone()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| row.title.clone())
            })
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "Agent session".to_string());
        self.deliver_gpui_session_attention_notifications(
            vec![
                crate::app::helpers::GpuiSessionAttentionNotificationCandidate {
                    body,
                    icon_data_url: None,
                    session_id: session.to_sidebar_session_id(),
                    subtitle: None,
                    title,
                },
            ],
            cx,
        );
    }
}

impl GhostexGpuiApp {
    /// Reports whether this workspace (or detached side-panel) window is focused and which
    /// sessions are currently visible inside it, so gxserver and the desktop notification gate
    /// stay quiet for finished replies in a chat the user is actively viewing (GitHub #1312).
    pub(crate) fn sync_client_viewed_sessions(&self, window: &gpui::Window, cx: &gpui::App) {
        let window_id = gpui::Window::window_handle(window).window_id();
        if !window.is_window_active() {
            crate::app::gx_store::client_presence::clear_window_viewed_sessions(window_id, cx);
            return;
        }
        let mut visible = BTreeSet::new();
        if self.side_panel_instance.is_none() && self.agents_workspace_visible() {
            for pane_id in self.agents_workspace.rendered_leaf_order() {
                let Some(shell_session_id) = self.agents_workspace.active_session_in_pane(pane_id)
                else {
                    continue;
                };
                // A popped-out session draws only a placeholder card here; its popup window
                // reports it when the popup itself is focused.
                if self.session_popup_shows(shell_session_id) {
                    continue;
                }
                if let Some(key) = self.workspace_terminal_session_key(shell_session_id) {
                    visible.insert(key);
                }
            }
        }
        if let Some(side_key) = self.side_panel_chat_shown_key() {
            let key = match side_key {
                crate::app::helpers::GpuiWorkspaceTerminalSessionKey::Local(key) => {
                    SessionKey::local(key.project_id, key.session_id)
                }
                crate::app::helpers::GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                    SessionKey::remote(key.remote_machine_id, key.project_id, key.session_id)
                }
            };
            visible.insert(key);
        }
        visible.extend(self.island_keys_read(cx));
        crate::app::gx_store::client_presence::update_window_viewed_sessions(
            window_id, true, visible, cx,
        );
        self.gx_store_report_updates_read(cx);
    }

    /// Whether the session's attention plays the finished sound and shows a system notification
    /// under Alert me for (`attentionAlertsFor`, gx-core `AttentionAlerts`). A session the store no
    /// longer holds alerts as before.
    pub(crate) fn gx_store_attention_alerts(&self, session: &SessionKey, cx: &gpui::App) -> bool {
        self.gx_store_attention_alert_skip_reason(session, cx)
            .is_none()
    }

    /// Why `session`'s attention does not alert right now, or `None` when it should alert.
    fn gx_store_attention_alert_skip_reason(
        &self,
        session: &SessionKey,
        cx: &gpui::App,
    ) -> Option<&'static str> {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let alerts = AttentionAlerts::from_setting(
            settings
                .object()
                .get("attentionAlertsFor")
                .and_then(serde_json::Value::as_str),
        );
        let row = self.gx_store.core.presentation().session(session)?;
        if !alerts.alerts(&row) {
            return Some("alertMeFor");
        }
        // CDXC:Notifications 2026-12-07 (GitHub #1312): gxserver already stamps
        // `attention.alerts = false` when a finished reply lands in a chat visible in a
        // focused local window; checking the live focused window here too covers remote
        // sessions and any sub-millisecond race right after switching into a chat.
        let is_plain_finished = row
            .attention
            .as_ref()
            .is_some_and(|attention| attention.kind == Some(AttentionKind::Finished))
            && !row.awaiting_approval
            && !row.has_question();
        if is_plain_finished
            && crate::app::gx_store::client_presence::is_session_viewed_in_focused_window(
                session, cx,
            )
        {
            return Some("viewedInFocusedWindow");
        }
        None
    }
}
