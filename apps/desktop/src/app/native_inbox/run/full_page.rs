//! Full page: the Live page of the item on screen alone in the window, without the list, the rows,
//! the sidebar and the window's frame. The pointer at the top edge brings the top row back over it.
//!
//! CDXC:Inbox 2026-12-28 DECISION:
//! User, of more height for a Live page in Catch up: picked "yes" for "Full page: ⤢ or F gives the page the whole window" (Q3485). It stays on for the pages that come after; an item without a page has its usual place, since its answers stand under it. F, Escape or ⤢ in the top row leave it, and so does the end of the Catch up. Send stands in the page's bottom right corner there, as everywhere (server/src/visual_pages/kit/send_bar.js).

use ghostex_gx_core::InboxRun;
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, MouseMoveEvent, ParentElement as _, Styled as _, div};

use crate::app::element::page_cover;
use crate::app::native_chat::card_deck::CardDeck as _;
#[cfg(not(ghostex_web))]
use crate::app::native_chat::card_deck::RESIZE_WAIT;
use crate::app::native_inbox::page::{InFlow, InboxPage};
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

impl InboxPage {
    /// Whether `run`, which is not a card that floats, has its page alone in the window.
    pub(crate) fn is_full_page(&self, run: &InboxRun) -> bool {
        self.run_view.wants_full && self.run_shows_page(run) && !self.live_page_failed()
    }

    /// Whether the top row lies over the page now.
    pub(crate) fn full_page_peeks(&self) -> bool {
        self.run_view.peeks
    }

    /// The top row's place in the window's own corner, for Full page (`None` without it).
    pub(crate) fn stand_in_window(&mut self, row: Option<InFlow>) {
        self.in_window = row;
    }

    /// Where the top row is at the window's top: what of it the window's buttons take.
    pub(in crate::app::native_inbox) fn top_frame(&self) -> Option<InFlow> {
        self.in_window
            .filter(|_| self.look().is_bare())
            .or(self.in_flow)
    }

    /// F, and ⤢ in the top row.
    pub(super) fn toggle_full_page(&mut self, cx: &mut Context<Self>) {
        self.set_full_page(!self.run_view.wants_full, cx);
    }

    fn set_full_page(&mut self, full: bool, cx: &mut Context<Self>) {
        let go = move |this: &mut Self, cx: &mut Context<Self>| {
            this.run_view.wants_full = full;
            this.run_view.peeks = false;
            #[cfg(not(ghostex_web))]
            {
                this.look_mut().page_resizes();
                // Nothing moves until then, and drawing all the while would keep the browser, which
                // works on the same thread, from it.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(RESIZE_WAIT).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            this.redraw_window(cx);
        };
        // Pressed again while the page takes its new size: the picture of it stays.
        let pictures = !self.look().resizing();
        self.with_page_picture(pictures, go, cx);
    }

    /// Escape. Whether there was a full page to leave.
    pub(super) fn leave_full_page(&mut self, cx: &mut Context<Self>) -> bool {
        let full = self.look().is_bare();
        if full {
            self.set_full_page(false, cx);
        }
        full
    }

    /// The pointer came to the page's top edge.
    #[cfg(not(ghostex_web))]
    pub(super) fn peek_top_row(&mut self, cx: &mut Context<Self>) {
        if self.look().is_bare() && !self.run_view.peeks {
            self.run_view.peeks = true;
            self.redraw_window(cx);
        }
    }

    /// The pointer moved in the Inbox: under the row it leaves again. It stays while the pointer is
    /// past the window's top.
    pub(in crate::app::native_inbox) fn end_peek(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if !self.run_view.peeks {
            return;
        }
        let top = self
            .page_bounds
            .get()
            .map_or(gpui::px(0.0), |page| page.top());
        if event.position.y > top + self.top_height() {
            self.run_view.peeks = false;
            self.redraw_window(cx);
        }
    }

    /// A page took the whole window, or an item without one gave it back.
    pub(in crate::app::native_inbox) fn full_page_changed(&mut self, cx: &mut Context<Self>) {
        self.run_view.peeks = false;
        self.redraw_window(cx);
    }

    /// What stands around the Inbox changes with it.
    fn redraw_window(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.with_app(cx, |_, cx| cx.notify());
    }

    /// The page alone, with the row `top` over it while the pointer asks for it.
    ///
    /// CDXC:Inbox 2026-12-29 WHY:
    /// In the browser build the row stays over the page's room. The page is a frame there that keeps the pointer and, once it was clicked, the keys, so nothing would bring the row back and no key would leave: a reader without a way out.
    pub(in crate::app::native_inbox) fn render_full_page(
        &self,
        page: gpui::Stateful<gpui::Div>,
        top: AnyElement,
        body: AnyElement,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use gpui::InteractiveElement as _;
        if cfg!(ghostex_web) {
            return page.child(top).child(body);
        }
        let peek = self.run_view.peeks.then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .bg(hsla(p.background))
                .shadow_lg()
                .occlude()
                .child(page_cover())
                .child(top)
        });
        page.when(peek.is_some(), |page| {
            page.on_mouse_move(cx.listener(Self::end_peek))
        })
        .child(body)
        .children(peek)
    }
}
