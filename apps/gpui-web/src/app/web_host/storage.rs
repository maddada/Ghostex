//! The page's side of the Storage page (the desktop's `app/native_storage/`, compiled here
//! unchanged). The desktop shows it as a takeover of the work area (claude_web/place.rs
//! `TakeoverPage::Storage`); the page has no takeovers, so the rail's Storage button puts it in
//! the work area column in place of the header and the chat until pressed again. A page reads only
//! the gxserver it was opened from, so it lists that computer alone.

use gpui::{AnyElement, Context, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The Storage page, while the rail's button has it open.
    pub(crate) fn render_web_storage_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.storage_open {
            return None;
        }
        Some(self.render_storage_page(window, cx))
    }

    pub(crate) fn web_toggle_storage(&mut self, cx: &mut Context<Self>) {
        self.storage_open = !self.storage_open;
        if self.storage_open {
            self.inbox_open = false;
            self.inbox_takeover = None;
            self.media_gen_open = false;
            self.media_gen_takeover = None;
            self.achievements_open = false;
            self.achievements_takeover = None;
            self.live_pages_open = false;
            self.live_pages_takeover = None;
        } else {
            self.storage_takeover = None;
        }
        cx.notify();
    }

    /// Escape on the page's top folder leaves Storage the way its rail button does.
    pub(crate) fn leave_storage_page(&mut self, cx: &mut Context<Self>) {
        if self.storage_open {
            self.web_toggle_storage(cx);
        }
    }
}
