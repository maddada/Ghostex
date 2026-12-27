//! System notifications for a computer short of memory or disk: each computer's gxserver writes
//! one `computerLoad` row (`sessionId` "computer:load") while it is low and deletes it once there
//! is room again, and the lead window turns each new row, from this computer or a connected one,
//! into a system notification once. A click starts the same fix as the sidebar's row
//! (CDXC:Resources 2026-12-16 in app/computer_load_warning.rs).

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app::core::*;
use crate::app::helpers::os_cli::attention_and_menu_bar::*;
use crate::app::helpers::os_cli::notifications::*;

use super::GpuiNotificationFeedState;

/// The banner's id prefix, followed by the computer's machine id: a click on a banner with it
/// starts that computer's fix agent, not a session.
pub(crate) const COMPUTER_LOAD_BANNER_PREFIX: &str = "computer-load:";
/// On the first feed this process reads, only rows this recent are announced; older ones were
/// announced before a restart.
const FIRST_READ_RECENT_SECS: i64 = 15 * 60;

/// Feed rows already considered (by `GpuiNotificationFeedItem::key`), process-wide so a second
/// window never announces them again. `None` until the first feed arrives.
static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

impl GhostexGpuiApp {
    pub(crate) fn deliver_computer_load_banners(
        &mut self,
        state: &GpuiNotificationFeedState,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.is_lead_window() {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64);
        let fresh = {
            let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            let first_read = seen.is_none();
            let seen = seen.get_or_insert_with(HashSet::new);
            let mut fresh = Vec::new();
            for item in state.items.iter() {
                if item.kind != super::GpuiNotificationFeedKind::ComputerLoad
                    || !seen.insert(item.key())
                    || item.read
                {
                    continue;
                }
                if first_read
                    && !item
                        .created_at_epoch_secs
                        .is_some_and(|at| now - at <= FIRST_READ_RECENT_SECS)
                {
                    continue;
                }
                let machine_id = item
                    .machine
                    .remote_id()
                    .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
                fresh.push(GpuiSessionAttentionNotificationCandidate {
                    session_id: format!("{COMPUTER_LOAD_BANNER_PREFIX}{machine_id}"),
                    title: item.title.clone(),
                    subtitle: None,
                    body: item.body.clone(),
                    icon_data_url: None,
                });
            }
            seen.retain(|key| state.items.iter().any(|item| &item.key() == key));
            fresh
        };
        if fresh.is_empty() || !gpui_macos_attention_notifications_enabled() {
            return;
        }
        for candidate in fresh {
            self.deliver_gpui_macos_session_attention_notification(candidate, cx);
        }
    }
}
