//! The page's side of the Beads view (the desktop's `app/native_beads/`, compiled here unchanged):
//! a view of the side panel (`side_panel.rs`), as on the desktop.

use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn render_web_beads_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.render_beads_view(window, cx).unwrap_or_else(|| {
            div()
                .p(px(16.0))
                .text_color(gpui::rgb(0x8a8a8a))
                .child("Pick a project to see its beads.")
                .into_any_element()
        });
        // The Board's own poll runs only while the Board is what the panel shows.
        self.native_kanban_shown = self.native_beads.as_ref().is_some_and(|view| {
            view.read(cx).layout == crate::app::native_beads::BeadsLayout::Board
        });
        view
    }
}
