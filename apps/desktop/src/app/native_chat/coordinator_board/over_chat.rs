//! The Work panel as a card over the chat, where the pane has no room for it beside the chat: the
//! same list as the docked column (`render_coordinator_board_dock_body`), under the header's button.
//!
//! CDXC:Coordinators 2027-01-02 DECISION:
//! User, of the card that listed only In progress and For the agent: "when work is shown as a dropdown it's not showing the stuff in inbox like to review and pings pls fix should show like it does in the work items side panel we added". The card holds the whole Inbox and the groups under it, as the docked panel does, and the chat's own Inbox stays shut meanwhile. Supersedes 2026-12-30's "the floating card lies over the chat and keeps its own" (work_cards/panel_inbox.rs).
//!
//! CDXC:Coordinators 2027-01-02 WHY:
//! It was one of the chat's menus, which shows one at a time: Choices, Snooze or a row's ⋯ would have taken its place. Drawn in the chat's pane, those open over it.

use super::*;
use crate::app::helpers::{
    floating_glass_backdrop, titlebar_popup_menu_background, titlebar_popup_menu_border_color,
};
use crate::app::window::menu_press::MenuClosed;
use gpui::{Bounds, Pixels};

/// The card's corners, its distance from the button and from the pane's edges (unscaled).
const CARD_RADIUS: f32 = 12.0;
const CARD_OFFSET: f32 = 4.0;
const CARD_MARGIN: f32 = 12.0;
/// The most of the pane's height it takes, and the least it asks for.
const CARD_SHARE: f32 = 0.7;
const CARD_MIN_HEIGHT: f32 = 220.0;

/// How wide the card is in a pane `pane` wide (unscaled, both; `pane` is 0 before its first paint).
pub(super) fn card_width(pane: f32) -> f32 {
    if pane > 0.0 {
        BOARD_WIDTH.min((pane - 2.0 * CARD_MARGIN).max(0.0))
    } else {
        BOARD_WIDTH
    }
}

impl NativeChatView {
    /// The Work panel lies over the chat as a card.
    pub(in crate::app::native_chat) fn work_card_open(&self) -> bool {
        self.board.card.is_some()
    }

    /// The Work panel is on screen, beside the chat or over it.
    pub(in crate::app::native_chat) fn board_on_screen(&self) -> bool {
        self.board.docked || self.work_card_open()
    }

    /// The press going on now closed the card: the click it ends in opens nothing.
    pub(in crate::app::native_chat) fn work_card_just_closed(&self) -> bool {
        self.board
            .card_closed
            .is_some_and(MenuClosed::by_this_press)
    }

    pub(in crate::app::native_chat) fn open_work_card_under(
        &mut self,
        anchor: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.board_value().is_none() {
            return;
        }
        self.board.card = Some(anchor);
        self.board.card_focus_pending = true;
        self.board.card_closed = None;
        self.board.inbox_hold = None;
        cx.notify();
    }

    pub(in crate::app::native_chat) fn close_work_card(&mut self, cx: &mut Context<Self>) {
        if self.board.card.take().is_some() {
            self.close_board_card_menu(cx);
            // The Inbox goes back to the chat box, where no pointer holds it yet (inbox_hold.rs).
            self.board.inbox_hold = None;
            cx.notify();
        }
    }

    /// A menu or an ask's own panel opened from a row lies over the card: a press in it is not one
    /// beside the card, and it closes before the card does.
    fn work_card_covered(&self) -> bool {
        self.board.menu.is_some() || self.option_menu.is_some() || self.board.dock_modal.is_some()
    }

    /// Escape closes the card, unless something opened from it lies over it, which closes first.
    pub(in crate::app::native_chat) fn work_card_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.work_card_open()
            || event.keystroke.key != "escape"
            || event.keystroke.modifiers.modified()
        {
            return false;
        }
        if self.board.menu.is_some() {
            self.close_board_card_menu(cx);
        } else if self.work_card_covered() {
            return false;
        } else {
            self.close_work_card(cx);
        }
        true
    }

    fn press_outside_work_card(&mut self, event: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        if self.work_card_covered() {
            return;
        }
        // The chat's Inbox bar closes it by its own click, and opens the Inbox there.
        if self.inbox_in_panel()
            && self.board.dock_top.get().is_some()
            && self.board.dock_bounds.get().contains(&event.position)
        {
            return;
        }
        self.board.card_closed = Some(MenuClosed::now());
        self.close_work_card(cx);
    }

    /// The most the card's content may be tall: what the pane has left under the button.
    pub(super) fn work_card_room(&self, p: &ChatAppearance) -> f32 {
        let pane = self.session_details_pane_bounds().get();
        let below = pane.size.height.as_f32() - self.work_card_top(p) - CARD_MARGIN * p.scale;
        (pane.size.height.as_f32() * CARD_SHARE)
            .max(CARD_MIN_HEIGHT * p.scale)
            .min(below)
            .max(0.0)
    }

    /// Where the card starts in the pane: under its button, and never under the pane's header.
    fn work_card_top(&self, p: &ChatAppearance) -> f32 {
        let pane = self.session_details_pane_bounds().get();
        let button = self.work_card_button().bottom() - pane.top();
        button.as_f32().max(self.header_over_chat()) + CARD_OFFSET * p.scale
    }

    /// The header's button as it is now, else where the card was opened from.
    fn work_card_button(&self) -> Bounds<Pixels> {
        self.work_header_anchor()
            .or(self.board.card)
            .unwrap_or_default()
    }

    pub(in crate::app::native_chat) fn render_work_card(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.work_card_open() {
            return None;
        }
        let s = p.scale;
        let pane = self.session_details_pane_bounds().get();
        let width = self.board_width() * s;
        let margin = CARD_MARGIN * s;
        let most = (pane.size.width.as_f32() - width - margin).max(margin);
        let left = (self.work_card_button().right() - pane.left()).as_f32() - width;
        let backdrop = floating_glass_backdrop(
            gpui::Corners::all(px(CARD_RADIUS * s)),
            titlebar_popup_menu_background(),
            p.light,
        );
        Some(
            div()
                .id("chat-work-card")
                .absolute()
                .top(px(self.work_card_top(p)))
                .left(px(left.clamp(margin, most)))
                .w(px(width))
                .flex()
                .flex_col()
                .rounded(px(CARD_RADIUS * s))
                .border_1()
                .border_color(titlebar_popup_menu_border_color())
                .shadow_lg()
                .occlude()
                .when(backdrop.is_none(), |card| {
                    card.bg(titlebar_popup_menu_background())
                })
                .children(backdrop)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(crate::app::element::page_cover()),
                )
                .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    this.press_outside_work_card(event, cx);
                }))
                .child(gpui::AnyView::from(self.board_dock_host.clone()))
                .into_any_element(),
        )
    }
}
