//! Sound and system notifications for worker questions filed directly into a coordinator's Inbox
//! (`coordinatorAsk: true`, `kind: "needsInput"`).
//!
//! CDXC:Notifications 2026-12-23 DECISION (GitHub #2069, Q1126 `all-inbox-questions`, Q1127
//! `alert-from-ask`): firing the desktop Needs You sound, card flash, and system banner directly
//! from the coordinator's unread `needsInput` feed row ensures the alert arrives whether the
//! coordinator is idle, working, sleeping, or already in attention, without mutating its activity
//! or waking it, and coalesces multiple asks filed in one worker turn (same row id -> one alert).
//! Clicking the banner opens the coordinator directly.
//!
//! SEE-ALSO: server/src/notification_feed/worker_ask.rs,
//! apps/desktop/src/app/gx_store/attention/sound.rs (`play_alert_sound`).

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;

use crate::app::core::*;
use crate::app::helpers::os_cli::attention_and_menu_bar::*;
use crate::app::helpers::os_cli::notifications::*;

use super::GpuiNotificationFeedState;

/// The feed rows already observed of each computer (by `GpuiNotificationFeedItem::key`),
/// process-wide so a second window never announces them again. A computer is missing until its first
/// feed arrives, whenever that is: what already waited there is never announced.
static SEEN: Mutex<BTreeMap<ghostex_gx_core::MachineId, HashSet<String>>> =
    Mutex::new(BTreeMap::new());

impl GhostexGpuiApp {
    pub(crate) fn deliver_coordinator_ask_banners(
        &mut self,
        state: &GpuiNotificationFeedState,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.is_lead_window() {
            return;
        }
        let fresh: Vec<(
            ghostex_gx_core::MachineId,
            GpuiSessionAttentionNotificationCandidate,
        )> = {
            let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            let mut fresh = Vec::new();
            // The rows of a computer that is offline are not in `state`: what was seen there stays.
            // A computer that just reconnected re-baselines silently on its first fresh feed so asks
            // that arrived while disconnected never play a sound or pop a banner on reconnect.
            for machine in self.gx_store_notification_shown_machines() {
                let asks = state.items.iter().filter(|item| {
                    item.machine == machine
                        && item.coordinator_ask
                        && item.kind == super::GpuiNotificationFeedKind::NeedsInput
                });
                let now: HashSet<String> = asks.clone().map(|item| item.key()).collect();
                let reconnecting = self.gx_store_notification_machine_awaiting_live_feed(&machine);
                let before = seen.insert(machine.clone(), now);
                if reconnecting {
                    continue;
                }
                if let Some(before) = before {
                    fresh.extend(asks.filter(|item| !item.read && !before.contains(&item.key())));
                }
            }
            let mut candidates = Vec::new();
            for item in fresh {
                let (target_project, target_session) = item.open_target();
                let key = ghostex_gx_core::SessionKey {
                    machine: item.machine.clone(),
                    project_id: target_project.to_string(),
                    session_id: target_session.to_string(),
                };
                let subtitle = (!item.subtitle.trim().is_empty()).then(|| item.subtitle.clone());
                candidates.push((
                    item.machine.clone(),
                    GpuiSessionAttentionNotificationCandidate {
                        session_id: key.to_sidebar_session_id(),
                        title: item.title.clone(),
                        subtitle,
                        body: item.body.clone(),
                        icon_data_url: None,
                    },
                ));
            }
            candidates
        };
        if fresh.is_empty() {
            return;
        }
        // Play the configured Needs You sound once per batch for asks on this or any connected
        // computer (CDXC:Notifications 2026-12-27 in packages/gx-core/src/attention.rs) and flash
        // each coordinator's sidebar card, matching `Effect::SessionAttentionRaised { needs_you: true }`.
        let choice = crate::app::gx_store::attention_sound_choice(true);
        if choice.is_ok() {
            for (_, candidate) in &fresh {
                self.flash_session_completion(candidate.session_id.clone(), cx);
            }
        }
        if let Some((first_machine, _)) = fresh.first() {
            crate::app::gx_store::play_alert_sound(
                crate::app::gx_store::AlertSoundKind::CoordinatorAsk,
                first_machine,
                choice,
            );
        }
        if !gpui_macos_attention_notifications_enabled() {
            return;
        }
        for (_, candidate) in fresh {
            self.deliver_gpui_macos_session_attention_notification(candidate, cx);
        }
    }
}
