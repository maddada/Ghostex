//! Minimize, maximize and close where Ghostex draws them itself: Windows, and Linux windows without
//! a title bar of their own (`app_draws_window_caption`). Classic has them in its header, which Flow
//! does not draw, so here they lie over the strip's top right corner. The bar of a pane that reaches
//! under them ends before them (`Place::caption`), so its own buttons stand right beside them.

use ghostex_islands_core::metrics::HEADER_H;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px,
};

use crate::GhostexGpuiApp;
use crate::app::consts::TITLEBAR_WINDOW_BUTTON_WIDTH;
use crate::app::helpers::{
    WORK_AREA_FRAME_BORDER, WORK_AREA_FRAME_MARGIN, app_draws_window_caption,
    window_minimize_available,
};
use crate::app::native_chat::zoom::chat_scale;

impl GhostexGpuiApp {
    /// How far the window's buttons reach into the strip from its right edge.
    pub(super) fn islands_caption_width(&self, window: &Window) -> f32 {
        if !app_draws_window_caption(window) {
            return 0.0;
        }
        let buttons = if window_minimize_available(window) {
            3.0
        } else {
            2.0
        };
        buttons * TITLEBAR_WINDOW_BUTTON_WIDTH + WORK_AREA_FRAME_BORDER
    }

    pub(super) fn render_islands_caption(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        app_draws_window_caption(window).then(|| {
            div()
                .id("islands-window-buttons")
                .absolute()
                .top(px(WORK_AREA_FRAME_BORDER))
                .right(px(WORK_AREA_FRAME_MARGIN + WORK_AREA_FRAME_BORDER))
                // They grow with the whole app, not with the chat's own size (Scale areas separately),
                // but are never lower than a pane's bar, which would leave them over the chat under it.
                .h(px(HEADER_H * chat_scale().min(1.0) - WORK_AREA_FRAME_BORDER))
                .child(self.render_titlebar_window_controls(window, cx))
                .into_any_element()
        })
    }
}
