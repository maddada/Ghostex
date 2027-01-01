//! The Main Hub card on the desktop: drawn inside the main window beside the sidebar, over the
//! work area, level with the Main Hub row the pointer rests on. It only explains, so it takes no
//! input: it opens after the tooltip delay and closes when the pointer leaves the row
//! (native_sidebar/chief.rs `hover_main_hub_row`). The web build draws the same card in its page
//! (apps/gpui-web/src/app/web_host/main_hub_card.rs).
//!
//! SEE-ALSO: the Q1991 DECISION on `main_hub_tooltip_content` in
//! apps/desktop/src/app/native_sidebar/chief_row_view.rs.
//!
//! CDXC:Chief 2026-12-06 WHY:
//! User: the Ghostex AI header's card stayed "stuck on screen", floating over another app's window after the pointer had left Ghostex. The card was a pop-up window of its own at the pop-up level, not attached to the main window, opened from a task after the hover delay: a pointer that left in between, a switch to another app while it waited or a row that scrolled away left it open, and as a window of its own it then sat above every other app. It is drawn inside the main window now (AGENTS.md: floating pieces draw inside their window; a web page under it shows its picture, `page_cover`), and it closes when the pointer leaves the sidebar, when the window stops being active (workspace_windows/open.rs), and on any frame where its row is no longer under the pointer at the place it opened (a scroll, the row gone, a hover-out that never came).

use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, anchored, deferred,
    point, px,
};

use crate::GhostexGpuiApp;
use crate::app::helpers::floating_glass::*;
use crate::app::helpers::window_glass::*;
use crate::app::native_sidebar::chief_row_view::MAIN_HUB_TOOLTIP_WIDTH;

/// The gap between the sidebar's edge and the card.
const CARD_GAP: f32 = 6.0;
/// The card's padding around its text column and its border (tooltips.rs `main_hub_card`).
const CARD_CHROME_X: f32 = 2.0 * 12.0 + 2.0;

impl GhostexGpuiApp {
    /// Opens the card for the Main Hub row `key` whose top is `top` in the main window, unless
    /// Ghostex is in the background or the pointer already left the sidebar.
    pub(crate) fn open_main_hub_card(&mut self, key: String, top: f32, cx: &mut Context<Self>) {
        if !crate::app::window_activation::may_take_keyboard(cx)
            || !self.native_sidebar.pointer_inside
        {
            return;
        }
        self.native_sidebar.main_hub_card_open = Some((key, top));
        cx.notify();
    }

    /// Closes the card.
    pub(crate) fn close_main_hub_card(&mut self, cx: &mut Context<Self>) {
        if self.native_sidebar.main_hub_card_open.take().is_some() {
            cx.notify();
        }
    }

    /// The card beside the sidebar, over the work area, while it is open.
    pub(crate) fn render_main_hub_page_card(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, top) = self.native_sidebar.main_hub_card_open.as_ref()?;
        let top = *top;
        let sidebar = self.native_sidebar.bounds;
        let width = MAIN_HUB_TOOLTIP_WIDTH + CARD_CHROME_X;
        // Beside the sidebar, on the work area's side.
        let sidebar_on_right =
            sidebar.left().as_f32() > window.viewport_size().width.as_f32() / 2.0;
        let left = if sidebar_on_right {
            sidebar.left().as_f32() - CARD_GAP - width
        } else {
            sidebar.right().as_f32() + CARD_GAP
        };
        let glass = window_glass_active_in(window);
        let art = floating_glass_active(window);
        let row = self.native_sidebar.main_hub_card_row.clone();
        let app = cx.entity();
        // Laid out after every row (the card is deferred): unless its row reported itself under
        // the pointer at the card's place this frame, the card closes.
        let watch = gpui::canvas(
            move |_, _, cx| {
                if !row.get() {
                    let app = app.clone();
                    cx.defer(move |cx| app.update(cx, |app, cx| app.dismiss_main_hub_card(cx)));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        Some(
            deferred(
                anchored()
                    .position(point(px(left), px(top)))
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        crate::app::native_sidebar::tooltips::main_hub_card(1.0, glass, art)
                            .w(px(width))
                            .child(crate::app::element::page_cover())
                            .child(watch),
                    ),
            )
            .with_priority(30)
            .into_any_element(),
        )
    }
}
