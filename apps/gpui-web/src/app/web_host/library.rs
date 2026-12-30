//! The page's side of the Library (the desktop's `app/native_library/`, compiled here unchanged):
//! its two rail buttons, Library and Media Gen, put it in the work area column until pressed again.

use gpui::{AnyElement, Context, IntoElement, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn render_web_library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let media = self.library_open?;
        Some(
            self.library_takeover_view(media, window, cx)
                .into_any_element(),
        )
    }

    /// `media`: the Media Gen button.
    pub(crate) fn web_toggle_library(&mut self, media: bool, cx: &mut Context<Self>) {
        match self.library_open {
            Some(open) if open == media => self.leave_library(cx),
            Some(_) => self.library_media_switched(media, cx),
            None => {
                self.close_web_hub_pages();
                self.library_open = Some(media);
                cx.notify();
            }
        }
    }

    /// The page's own Media Gen button, and the other rail button while it is open.
    pub(crate) fn library_media_switched(&mut self, media: bool, cx: &mut Context<Self>) {
        if self.library_open.is_some() {
            self.library_open = Some(media);
            cx.notify();
        }
    }

    pub(crate) fn leave_library(&mut self, cx: &mut Context<Self>) {
        if self.library_open.take().is_some() {
            self.library_takeover = None;
            cx.notify();
        }
    }
}
