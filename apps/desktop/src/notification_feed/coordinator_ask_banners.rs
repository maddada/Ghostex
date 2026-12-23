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
//! apps/desktop/src/app/gx_store/attention/host.rs (`attention_sound`).

use std::collections::HashSet;
use std::sync::Mutex;

use crate::app::helpers::*;
use crate::*;

use super::GpuiNotificationFeedState;

/// Feed rows already observed (by `GpuiNotificationFeedItem::key`), process-wide so a second
/// window never announces them again. `None` until the first feed arrives (startup never replays
/// pre-existing unread rows).
static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

impl GhostexGpuiApp {
    pub(crate) fn deliver_coordinator_ask_banners(
        &mut self,
        state: &GpuiNotificationFeedState,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.is_lead_window() {
            return;
        }
        let fresh: Vec<(bool, GpuiSessionAttentionNotificationCandidate)> = {
            let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            let first_read = seen.is_none();
            let seen = seen.get_or_insert_with(HashSet::new);
            let mut fresh = Vec::new();
            for item in state.items.iter() {
                if !item.coordinator_ask
                    || item.kind != super::GpuiNotificationFeedKind::NeedsInput
                    || !seen.insert(item.key())
                    || item.read
                    || first_read
                {
                    continue;
                }
                let (target_project, target_session) = item.open_target();
                let key = ghostex_gx_core::SessionKey {
                    machine: item.machine.clone(),
                    project_id: target_project.to_string(),
                    session_id: target_session.to_string(),
                };
                let subtitle = (!item.subtitle.trim().is_empty()).then(|| item.subtitle.clone());
                fresh.push((
                    item.machine.is_local(),
                    GpuiSessionAttentionNotificationCandidate {
                        session_id: key.to_sidebar_session_id(),
                        title: item.title.clone(),
                        subtitle,
                        body: item.body.clone(),
                        icon_data_url: None,
                    },
                ));
            }
            seen.retain(|key| state.items.iter().any(|item| &item.key() == key));
            fresh
        };
        if fresh.is_empty() {
            return;
        }
        // Play the configured Needs You sound once per batch for local asks and flash each
        // coordinator's sidebar card, matching `Effect::SessionAttentionRaised { needs_you: true }`.
        let mut played_sound = false;
        for (is_local, candidate) in &fresh {
            if *is_local && !played_sound {
                if let Some(sound) = crate::app::gx_store::attention_sound(true) {
                    self.play_session_completion(sound, Some(candidate.session_id.clone()), cx);
                    played_sound = true;
                }
            }
        }
        if !gpui_macos_attention_notifications_enabled() {
            return;
        }
        for (_, candidate) in fresh {
            self.deliver_gpui_macos_session_attention_notification(candidate, cx);
        }
    }
}
