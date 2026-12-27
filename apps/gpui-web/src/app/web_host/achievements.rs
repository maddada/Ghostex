//! The page's side of Achievements (the desktop's `app/native_achievements/`, compiled here
//! unchanged): the rail's button puts it in the work area column until pressed again.

use gpui::{AnyElement, Context, IntoElement, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn render_web_achievements_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.achievements_open.then(|| {
            self.achievements_takeover_view(window, cx)
                .into_any_element()
        })
    }

    pub(crate) fn web_toggle_achievements(&mut self, cx: &mut Context<Self>) {
        if self.achievements_open {
            self.leave_achievements_page(cx);
        } else {
            self.web_show_achievements(cx);
        }
    }

    pub(crate) fn web_show_achievements(&mut self, cx: &mut Context<Self>) {
        if !self.achievements_open {
            self.close_web_hub_pages();
            self.achievements_open = true;
        }
        cx.notify();
    }

    pub(crate) fn leave_achievements_page(&mut self, cx: &mut Context<Self>) {
        if self.achievements_open {
            self.achievements_open = false;
            self.achievements_takeover = None;
            cx.notify();
        }
    }
}
