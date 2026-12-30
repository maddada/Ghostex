//! Media Gen: unified gallery (from your main computer) and quick generator for images,
//! image edits, video, and sound across OpenRouter, Google AI Studio, fal.ai, Antigravity, and Codex.
//!
//! Opened from the rail's Media Gen button as a takeover of the work area (`TakeoverPage::MediaGen`),
//! keeping the sidebar like Usage and Storage; Escape or the button leave it again.
//! The web build compiles these same files unchanged via `apps/gpui-web/src/app/native_media_gen`.

mod bar;
mod file_actions;
mod layout;
mod menus;
mod model;
mod render;
mod sound;

pub(crate) use model::MediaGenPage;

use gpui::{AppContext as _, Context, Entity, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The Media Gen page in the work area while its takeover is on, created on first draw.
    pub(crate) fn media_gen_takeover_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<MediaGenPage> {
        if let Some(view) = self.media_gen_takeover.clone() {
            return view;
        }
        let weak = cx.entity().downgrade();
        let view = cx.new(|cx| MediaGenPage::new(weak, window, cx));
        let first_load = view.downgrade();
        cx.defer(move |cx| {
            let _ = first_load.update(cx, |page, cx| page.reload(cx));
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.media_gen_takeover = Some(view.clone());
        view
    }

    #[cfg(not(ghostex_web))]
    pub(crate) fn leave_media_gen_page(&mut self, cx: &mut Context<Self>) {
        if self.takeover_page_on() == Some(crate::app::claude_web::TakeoverPage::MediaGen) {
            self.turn_claude_off(cx);
        }
    }
}
