//! Web build host wrapper for the shared native GPUI Media Gen page.

use gpui::{AnyElement, Context, IntoElement, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn render_web_media_gen_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.media_gen_open {
            return None;
        }
        Some(self.media_gen_takeover_view(window, cx).into_any_element())
    }

    pub(crate) fn web_toggle_media_gen(&mut self, cx: &mut Context<Self>) {
        self.media_gen_open = !self.media_gen_open;
        if self.media_gen_open {
            self.inbox_open = false;
            self.inbox_takeover = None;
            self.storage_open = false;
            self.storage_takeover = None;
            self.achievements_open = false;
            self.achievements_takeover = None;
            self.live_pages_open = false;
            self.live_pages_takeover = None;
        } else {
            self.media_gen_takeover = None;
        }
        cx.notify();
    }

    pub(crate) fn leave_media_gen_page(&mut self, cx: &mut Context<Self>) {
        if self.media_gen_open {
            self.web_toggle_media_gen(cx);
        }
    }
}
