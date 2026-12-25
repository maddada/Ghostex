//! What the header's arrows do in a page: they walk the chats this tab had open. The desktop walks
//! a trail gxserver keeps (`navigation_history/controller.rs`); a page keeps its own, so trying
//! something in a browser never moves the desktop app's Back and Forward.

use ghostex_gx_core::SessionKey;
use gpui::Context;

use super::header::arrows::GpuiNavigationHistoryState;
use crate::GhostexGpuiApp;

/// The chats this page opened, in order, and which one it is on.
#[derive(Default)]
pub(crate) struct WebPageHistory {
    entries: Vec<SessionKey>,
    index: usize,
}

/// The part of the desktop's focus state the reveal button reads.
#[derive(Default)]
pub(crate) struct WebPresentationFocus {
    pub(crate) focused_session_id: Option<String>,
    pub(crate) active_project_id: Option<String>,
}

const MAX_ENTRIES: usize = 50;

impl GhostexGpuiApp {
    /// A chat was opened, by a click or by the arrows themselves.
    pub(crate) fn web_page_history_visit(&mut self, session: &SessionKey) {
        let history = &mut self.page_history;
        if history.entries.get(history.index) != Some(session) {
            history.entries.truncate(history.index + 1);
            history.entries.push(session.clone());
            if history.entries.len() > MAX_ENTRIES {
                history.entries.remove(0);
            }
            history.index = history.entries.len() - 1;
        }
        self.sidebar_gxserver_presentation_focus_state = WebPresentationFocus {
            focused_session_id: Some(session.session_id.clone()),
            active_project_id: Some(session.project_id.clone()),
        };
        self.web_page_history_sync();
    }

    /// A draft moved to another project on its first send: its entry follows it.
    pub(crate) fn web_page_history_moved(&mut self, from: &SessionKey, to: &SessionKey) {
        for entry in &mut self.page_history.entries {
            if entry == from {
                *entry = to.clone();
            }
        }
        self.web_page_history_visit(to);
    }

    fn web_page_history_sync(&mut self) {
        let history = &self.page_history;
        self.navigation_history_state = GpuiNavigationHistoryState {
            can_go_back: history.index > 0,
            can_go_forward: history.index + 1 < history.entries.len(),
        };
    }

    /// One arrow click. A chat closed since is dropped and the walk goes on.
    pub(crate) fn request_navigation_history_navigation(
        &mut self,
        direction: &'static str,
        cx: &mut Context<Self>,
    ) {
        let back = direction == "back";
        loop {
            let history = &mut self.page_history;
            let next = if back {
                history.index.checked_sub(1)
            } else {
                Some(history.index + 1).filter(|next| *next < history.entries.len())
            };
            let Some(next) = next else {
                break;
            };
            let session = history.entries[next].clone();
            if self
                .gx_store
                .core
                .presentation()
                .session(&session)
                .is_some()
            {
                self.page_history.index = next;
                let terminal = self.show_terminal;
                self.web_open_session_in_work_area(session, terminal, cx);
                break;
            }
            history.entries.remove(next);
            if back {
                history.index = next;
            }
        }
        self.web_page_history_sync();
        cx.notify();
    }

    pub(crate) fn active_sidebar_session_reveal_id(&self) -> Option<String> {
        self.web_visible_session()
            .map(SessionKey::to_sidebar_session_id)
    }

    /// Unfolds what hides the open chat's row, floating the sidebar out when it is hidden.
    pub(crate) fn reveal_sidebar_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.web_open_floating_reveal(cx);
        self.web_hold_narrow_sidebar();
        if let Some(session) = SessionKey::parse_sidebar_session_id(session_id) {
            self.gx_store_unified_reveal_session(&session, cx);
        }
        // The Project sidebar's own headings, as `gx_store_apply_sidebar_reveal` opens them.
        let now_ms = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or_default();
        let plan = {
            let store = &self.gx_store;
            ghostex_gx_core::reveal_plan(
                &store.core,
                &store.sidebar_list.last_inputs,
                store.sidebar_list.view(),
                session_id,
                now_ms,
            )
        };
        if let Some(plan) = plan {
            for intent in plan.intents(self.gx_store.sidebar_ui.state()) {
                self.gx_store_apply_sidebar_ui_intent(intent, cx);
            }
        }
        cx.notify();
    }
}
