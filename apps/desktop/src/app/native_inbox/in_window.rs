//! The window around a Live page that has it to itself (run/full_page.rs, which has the user's
//! decision): no rail, no sidebar and no frame, and the window's own buttons only while the
//! pointer has brought the Inbox's top row back.

use ghostex_islands_core::metrics::HEADER_H;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div,
};

use super::page::InFlow;
use crate::GhostexGpuiApp;
use crate::app::helpers::{WORK_AREA_FRAME_MARGIN, mac_lights_tab_right};

impl GhostexGpuiApp {
    /// Whether the Inbox on screen has a Live page alone in the window, and whether its top row lies
    /// over it.
    fn inbox_full_page(&self, cx: &gpui::App) -> Option<bool> {
        if !self.inbox_showing() || self.inbox_run_floats() {
            return None;
        }
        let run = self.inbox_run()?;
        let page = self
            .islands_inbox()
            .or(self.inbox_takeover.as_ref())?
            .read(cx);
        page.is_full_page(&run).then(|| page.full_page_peeks())
    }

    /// The Live page alone in the window, in place of everything in it. Asked for before anything
    /// lays out from the window's lights.
    pub(crate) fn render_inbox_in_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let full = self.inbox_full_page(cx);
        self.window_lights_away = full == Some(false);
        let peeks = full?;
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let (caption, buttons) = (
            self.islands_caption_width(window),
            peeks
                .then(|| self.render_islands_caption(window, cx))
                .flatten(),
        );
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let (caption, buttons) = (0.0, None::<AnyElement>);
        let _ = peeks;
        let row = InFlow {
            height: WORK_AREA_FRAME_MARGIN + HEADER_H,
            past_lights: match self.window_controls_reserved() {
                true => mac_lights_tab_right(),
                false => 0.0,
            },
            caption: match caption > 0.0 {
                true => caption + WORK_AREA_FRAME_MARGIN,
                false => 0.0,
            },
        };
        let page = self
            .islands_inbox()
            .or(self.inbox_takeover.as_ref())?
            .clone();
        page.update(cx, |page, _| page.stand_in_window(Some(row)));
        let page = self.render_inbox_page(window, cx);
        Some(
            div()
                .id("inbox-in-window")
                .relative()
                .flex_1()
                .h_full()
                .min_w_0()
                .child(page)
                // They are placed for a page that starts under the frame's margin.
                .child(
                    div()
                        .absolute()
                        .top(gpui::px(WORK_AREA_FRAME_MARGIN))
                        .right_0()
                        .children(buttons),
                )
                .into_any_element(),
        )
    }
}
