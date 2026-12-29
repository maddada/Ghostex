//! The page's side of Live pages (the desktop's `app/native_live_pages/`, compiled here unchanged):
//! the rail's button puts it in the work area column until pressed again.

use gpui::{AnyElement, Context, IntoElement, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn render_web_live_pages(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.live_pages_open
            .then(|| self.live_pages_takeover_view(window, cx).into_any_element())
    }

    pub(crate) fn web_toggle_live_pages(&mut self, cx: &mut Context<Self>) {
        if self.live_pages_open {
            self.leave_live_pages_place(cx);
        } else {
            self.show_live_pages_place(cx);
        }
    }

    pub(crate) fn show_live_pages_place(&mut self, cx: &mut Context<Self>) {
        if !self.live_pages_open {
            self.close_web_hub_pages();
            self.live_pages_open = true;
        }
        cx.notify();
    }

    pub(crate) fn leave_live_pages_place(&mut self, cx: &mut Context<Self>) {
        if self.live_pages_open {
            self.live_pages_open = false;
            self.live_pages_takeover = None;
            cx.notify();
        }
    }
}
