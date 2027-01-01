//! The page's side of the Inbox (the desktop's `app/native_inbox/`, compiled here unchanged). The
//! desktop shows it as a takeover of the work area (claude_web/place.rs `TakeoverPage::Inbox`);
//! the page has no takeovers, so the sidebar's Inbox row puts it in the work area column in place
//! of the header and the chat until pressed again or a chat opens. A page reads only the gxserver
//! it was opened from, so it lists that computer alone.

use ghostex_gx_core::SessionKey;
use gpui::{AnyElement, Context, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The Inbox, while the sidebar's row has it open.
    pub(crate) fn render_web_inbox_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.inbox_open {
            return None;
        }
        Some(self.render_inbox_page(window, cx))
    }

    pub(crate) fn inbox_showing(&self) -> bool {
        self.inbox_open
    }

    pub(crate) fn toggle_inbox_page(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let open = !self.inbox_open;
        self.close_web_hub_pages();
        self.inbox_open = open;
        self.gx_store_join_inbox(cx);
    }

    pub(crate) fn show_inbox_page(&mut self, cx: &mut Context<Self>) {
        self.close_web_hub_pages();
        self.inbox_open = true;
        self.gx_store_join_inbox(cx);
    }

    /// Escape leaves the Inbox the way its row does.
    pub(crate) fn leave_inbox_page(&mut self, cx: &mut Context<Self>) {
        if self.inbox_open {
            self.close_web_hub_pages();
            cx.notify();
        }
    }

    /// Whether one of them fills the work area column in place of the open chat.
    pub(crate) fn web_hub_page_open(&self) -> bool {
        self.inbox_open
            || self.storage_open
            || self.library_open.is_some()
            || self.achievements_open
            || self.live_pages_open
    }

    /// The Inbox, Storage, the Library, Achievements and Live pages share the work area column: one of them shows at a time.
    pub(crate) fn close_web_hub_pages(&mut self) {
        self.inbox_open = false;
        self.inbox_takeover = None;
        self.storage_open = false;
        self.storage_takeover = None;
        self.library_open = None;
        self.library_takeover = None;
        self.achievements_open = false;
        self.achievements_takeover = None;
        self.live_pages_open = false;
        self.live_pages_takeover = None;
        // The page they open, or the chat they leave for, is behind a narrow window's sidebar.
        self.web_put_away_narrow_sidebar();
    }

    pub(crate) fn open_inbox_chat(
        &mut self,
        session: &SessionKey,
        ask: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.web_open_session_in_work_area(session.clone(), false, cx);
        if ask.is_some()
            && let Some((_, chat)) = self.native_chats.get(session).cloned()
        {
            chat.update(cx, |chat, cx| chat.request_open_ask_details(ask, cx));
        }
    }

    pub(crate) fn open_inbox_page(&mut self, _: &SessionKey, url: &str, cx: &mut Context<Self>) {
        crate::app::native_sidebar::getting_started::note_page_opened_from_inbox(cx);
        crate::app::helpers::gpui_open_external_url(url, cx);
    }
}
