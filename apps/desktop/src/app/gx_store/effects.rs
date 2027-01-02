use futures::StreamExt as _;
use futures::channel::mpsc;
use ghostex_gx_core::{Effect, MachineId};

use super::host::GxStoreHost;
use crate::GhostexGpuiApp;

/// The effects that need the app, not only the store: reads through `gx_rpc` whose answers land in
/// app state. `run_effects` has no `cx`, so it hands them to one task the app runs for its whole
/// life, in the order the core asked for them.
///
/// CDXC:Sidebar 2026-09-25 WHY:
/// Before the app runtime port these effects were dropped here because the QuickJS runtime made the
/// same reads on its own socket; performing them as well would have read everything twice. Each
/// one is performed here from the commit that deleted the runtime's copy.
#[derive(Default)]
pub(crate) struct AppEffectQueue {
    sender: Option<mpsc::UnboundedSender<Effect>>,
    /// What the core asked for before the task started: the first snapshot can land before it.
    held: Vec<Effect>,
}

impl AppEffectQueue {
    fn push(&mut self, effect: Effect) {
        match &self.sender {
            Some(sender) => {
                if let Err(error) = sender.unbounded_send(effect) {
                    self.held.push(error.into_inner());
                }
            }
            None => self.held.push(effect),
        }
    }
}

impl GxStoreHost {
    /// Performs what the core asked for: the requests that keep the store itself correct, and
    /// what focus ownership needs. The reads whose answers land outside the store go to the app's
    /// effect task (`AppEffectQueue`).
    pub(super) fn run_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                // Routed by machine: a remote machine's snapshot has to be asked of that
                // machine's client, and asking the local one would resubscribe the wrong daemon
                // while the machine that needs a snapshot waits for ever.
                Effect::ResubscribePresentation { machine, reason } => {
                    self.counters.resubscribes_requested += 1;
                    self.diagnostics.resubscribe_requested(&reason);
                    let client = match machine.remote_id() {
                        None => self.client.as_ref(),
                        Some(machine_id) => self.remote.client(machine_id),
                    };
                    if let Some(client) = client {
                        client.request_resubscribe();
                    }
                }
                Effect::ReportSkippedRows {
                    projects,
                    groups,
                    sessions,
                    first_error,
                    ..
                } => {
                    self.counters.skipped_row_reports += 1;
                    self.diagnostics
                        .skipped_rows(projects, groups, sessions, &first_error);
                }
                // Kept newest per project and written to client storage (`projectLastSession`) when
                // the selection finishes (gx_store/focus_perform.rs), local and remote alike.
                Effect::RememberProjectSession { session, .. } => {
                    self.local_focus.remember(session);
                }
                // Every computer's feed: the bell shows remote computers' rows too
                // (gx_store/notifications/feeds.rs).
                effect @ Effect::RefetchNotificationFeed { .. } => self.app_effects.push(effect),
                // Every computer's Inbox (gx_store/inbox/).
                effect @ Effect::RefetchInbox { .. } => self.app_effects.push(effect),
                // This computer's settings sync notes: the "changed on X · Undo" toast
                // (gx_store/settings_sync.rs).
                effect @ Effect::SettingsSyncNote { .. } => self.app_effects.push(effect),
                // Agent-initiated view switch requests from this computer or any connected remote
                // computer become clickable toasts (app/switch_requests.rs).
                effect @ Effect::SwitchRequest { .. } => self.app_effects.push(effect),
                // Approval requests made, answered or expired on this computer or any connected
                // computer raise or dismiss the approval card (app/owner_security/ui.rs).
                effect @ Effect::ApprovalRequestsChanged { .. } => self.app_effects.push(effect),
                effect @ Effect::AccountMetersChanged { .. } => self.app_effects.push(effect),
                // Connectors are this computer's (their sign-ins never leave it).
                Effect::ConnectorsChanged { machine } if machine.is_local() => {
                    self.app_effects.push(Effect::ConnectorsChanged { machine });
                }
                effect @ Effect::FlowLanesChanged => self.app_effects.push(effect),
                // A stream that went live reads that computer's notification feed and the HUD
                // (gx_store/hud/); the HUD is read again when its announcements say so.
                effect @ (Effect::MachineLive { .. }
                | Effect::RefetchSidebarHud { .. }
                | Effect::DomainProjectChanged { .. }) => self.app_effects.push(effect),
                // Every computer's Remote screen status (app/remote_screen_state.rs).
                effect @ Effect::RemoteScreenChanged { .. } => self.app_effects.push(effect),
                // Home gxserver's box registry is read again (gx_store/cloud_boxes.rs).
                effect @ Effect::RefetchCloudBoxes => self.app_effects.push(effect),
                // Attention: the acknowledgement timer, the report to the session's daemon and the
                // completion sound (gx_store/attention/).
                effect @ (Effect::ArmAttentionAcknowledge { .. }
                | Effect::ReportAgentActivity { .. }
                | Effect::AcknowledgeCoordinatorThreads { .. }
                | Effect::SessionAttentionRaised { .. }
                | Effect::SessionStuckRaised { .. }
                | Effect::SessionBlockedRaised { .. }) => self.app_effects.push(effect),
                // The core's effect list grows with each milestone; a new one is wired when the
                // milestone that introduces it lands.
                _ => {}
            }
        }
    }
}

impl GhostexGpuiApp {
    /// Starts the task that performs the app-level effects. Idempotent: the task lives as long as
    /// the app.
    pub(crate) fn gx_store_start_app_effects(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.app_effects.sender.is_some() {
            return;
        }
        // The first HUD, from the settings alone, before any read answers: the runtime posted the
        // same at its start, so the list never waits for one (gx_store/hud/).
        self.gx_store_compose_hud(cx);
        let (sender, mut effects) = mpsc::unbounded::<Effect>();
        for effect in std::mem::take(&mut self.gx_store.app_effects.held) {
            let _ = sender.unbounded_send(effect);
        }
        self.gx_store.app_effects.sender = Some(sender);
        cx.spawn(async move |this, cx| {
            while let Some(effect) = effects.next().await {
                if this
                    .update(cx, |this, cx| this.gx_store_perform_app_effect(effect, cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }

    fn gx_store_perform_app_effect(&mut self, effect: Effect, cx: &mut gpui::Context<Self>) {
        match effect {
            Effect::RefetchNotificationFeed { machine } => {
                self.gx_store_refresh_notification_feed(machine, cx)
            }
            Effect::RefetchInbox { machine } => self.gx_store_refresh_inbox(machine, cx),
            Effect::AccountMetersChanged { machine } => {
                // The agents say whether Grok Build has several accounts there (`grokAccounts`).
                match machine.remote_id() {
                    None => self.gx_store_perform_hud_effect(
                        Effect::RefetchSidebarHud {
                            machine: MachineId::Local,
                        },
                        cx,
                    ),
                    Some(machine_id) => self.gx_store_read_remote_sidebar_hud(machine_id, cx),
                }
                self.titlebar_accounts_revision = self.titlebar_accounts_revision.wrapping_add(1);
                self.refresh_titlebar_accounts(cx);
                self.flow_space_read_accounts(cx);
            }
            // An open Settings › Connectors page reads the connectors again.
            Effect::ConnectorsChanged { machine } => {
                self.receive_native_settings_modal_payload(
                    &serde_json::json!({ "type": "connectorsChanged" }),
                    cx,
                );
                if machine.is_local() {
                    self.flow_space_connectors_changed(cx);
                }
            }
            // Where a chat was put changed here or on another computer.
            Effect::FlowLanesChanged => self.gx_store_read_chat_places(cx),
            effect @ (Effect::ArmAttentionAcknowledge { .. }
            | Effect::ReportAgentActivity { .. }
            | Effect::AcknowledgeCoordinatorThreads { .. }
            | Effect::SessionAttentionRaised { .. }
            | Effect::SessionStuckRaised { .. }
            | Effect::SessionBlockedRaised { .. }) => {
                self.gx_store_perform_attention_effect(effect, cx)
            }
            Effect::MachineLive { machine } => {
                self.gx_store
                    .notifications
                    .mark_awaiting_live_feed(machine.clone());
                self.gx_store_refresh_notification_feed(machine.clone(), cx);
                self.gx_store_refresh_inbox(machine.clone(), cx);
                self.owner_security_show_pending_requests(
                    machine.remote_id().map(str::to_string),
                    cx,
                );
                self.remote_screen_refresh_status(machine.clone(), cx);
                if machine.is_local() {
                    self.navigation_history_refresh(cx);
                    self.gx_store_refresh_cloud_boxes(cx);
                    self.gx_store_read_chat_places(cx);
                    self.gx_store_check_security_upgrade_notice(cx);
                    self.check_easy_connect_helper_notice(cx);
                }
                self.gx_store_perform_hud_effect(Effect::MachineLive { machine }, cx);
            }
            effect @ (Effect::RefetchSidebarHud { .. } | Effect::DomainProjectChanged { .. }) => {
                self.gx_store_perform_hud_effect(effect, cx)
            }
            Effect::RefetchCloudBoxes => self.gx_store_refresh_cloud_boxes(cx),
            Effect::RemoteScreenChanged { machine, status } => {
                self.remote_screen_apply_status(machine, *status, cx)
            }
            Effect::SettingsSyncNote { note } => self.gx_store_show_settings_sync_note(&note, cx),
            Effect::SwitchRequest { machine, request } => {
                if !self.auto_press_agent_show(&machine, &request, cx) {
                    self.show_gpui_switch_request_toast(machine, *request, cx)
                }
            }
            Effect::ApprovalRequestsChanged {
                machine,
                change,
                request,
            } => self.owner_security_on_approval_change(
                machine.remote_id().map(str::to_string),
                &change,
                request,
                cx,
            ),
            _ => {}
        }
    }
}
