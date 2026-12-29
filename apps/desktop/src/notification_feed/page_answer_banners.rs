//! Sound and system notification for a visitor's answers to a shared Live page, as the user's
//! settings have them for a question filed into the Inbox (coordinator_ask_banners.rs): nothing of
//! its own to switch on. The card itself is native_sidebar/page_answers_notice.rs.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ghostex_gx_core::MachineId;

use super::GpuiNotificationFeedState;
use crate::app::core::*;
use crate::app::helpers::os_cli::attention_and_menu_bar::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::native_sidebar::page_answers_notice::page_key;

/// The banner's id prefix, followed by `page_key`.
pub(crate) const PAGE_ANSWER_BANNER_PREFIX: &str = "page-answers:";
/// Several answers to one page within this time make one sound: a visitor may send many.
const QUIET_FOR: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Told {
    /// When its latest answer came.
    at: i64,
    sounded: Option<Instant>,
}

/// What was told of each computer, process-wide so a second window never does it again. A computer
/// is missing until its first feed arrives: what already waited there is not announced.
static TOLD: Mutex<BTreeMap<MachineId, HashMap<String, Told>>> = Mutex::new(BTreeMap::new());

impl GhostexGpuiApp {
    pub(crate) fn deliver_page_answer_banners(
        &mut self,
        state: &GpuiNotificationFeedState,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.is_lead_window() {
            return;
        }
        let mut came = false;
        let mut loud = Vec::new();
        {
            let mut told = TOLD.lock().unwrap_or_else(|error| error.into_inner());
            for machine in self.gx_store_notification_shown_machines() {
                let silent = !told.contains_key(&machine)
                    || self.gx_store_notification_machine_awaiting_live_feed(&machine);
                let pages = told.entry(machine.clone()).or_default();
                for notice in &state.page_answers {
                    if notice.machine != machine {
                        continue;
                    }
                    let page = pages.entry(notice.page_id.clone()).or_default();
                    if notice.at <= page.at {
                        continue;
                    }
                    page.at = notice.at;
                    if silent || notice.closed {
                        continue;
                    }
                    came = true;
                    if page.sounded.is_none_or(|at| at.elapsed() >= QUIET_FOR) {
                        page.sounded = Some(Instant::now());
                        loud.push(notice.clone());
                    }
                }
            }
        }
        if came {
            self.show_page_answers_beside_rail(cx);
        }
        let Some(first) = loud.first() else {
            return;
        };
        crate::app::gx_store::play_alert_sound(
            crate::app::gx_store::AlertSoundKind::PageAnswer,
            &first.machine,
            crate::app::gx_store::attention_sound_choice(true),
        );
        if !gpui_macos_attention_notifications_enabled() {
            return;
        }
        for notice in loud {
            let candidate = GpuiSessionAttentionNotificationCandidate {
                session_id: format!("{PAGE_ANSWER_BANNER_PREFIX}{}", page_key(&notice)),
                title: format!("{} answered", notice.who),
                subtitle: None,
                body: notice.title.clone(),
                icon_data_url: None,
            };
            self.deliver_gpui_macos_session_attention_notification(candidate, cx);
        }
    }
}
