//! Who has the keyboard while Catch up is open.

use super::*;
use gpui::{FocusHandle, Focusable as _, Window};

/// The same for a notice that floats on its own (solo.rs).
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User: "whn i hit hotkey like right arrow i need to tap on the card above to use right arrow key again or it doesn't respond". A click on a card's text gave that text the keyboard, and it left with its card, so the next key reached nothing. Catch up covers the whole window, so it has a place of its own for the keyboard: it takes it when it opens and with every card that comes, whatever had it on the last one (its text, its page, a button), and hands it to the chat box when it closes. Only a box the reader types in keeps it.
#[derive(Default)]
pub(in crate::app::native_chat) struct CatchUpKeys {
    focus: Option<FocusHandle>,
    /// The card the keyboard was last taken for.
    card: Option<String>,
}

impl NativeChatView {
    pub(super) fn catch_up_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.board
            .catch_up_keys
            .focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(false))
            .clone()
    }

    /// Whether Catch up, or anything in it, has the keyboard.
    pub(in crate::app::native_chat) fn catch_up_has_keys(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> bool {
        (self.board.catch_up_keys.focus.as_ref())
            .is_some_and(|focus| focus.contains_focused(window, cx))
    }

    /// Whether a key that is none of Catch up's stays here instead of going on to the chat it
    /// covers: an up arrow moved the keyboard to the hidden chat box, and the next key with it.
    pub(in crate::app::native_chat) fn catch_up_keeps_keys(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> bool {
        self.catch_up_has_keys(window, cx) && !self.catch_up_writes(window, cx)
    }

    /// Another card came, or Catch up opened or closed: the keyboard goes where it belongs now.
    /// From the chat's draw.
    pub(in crate::app::native_chat) fn settle_catch_up_keys(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.inbox_catch_up();
        let card = value.is_object().then(|| {
            let phase = text(value, "phase");
            let key = text(&value["card"], "key");
            format!("{phase} {key} {}", text(&value["ask"], "seq"))
        });
        if card == self.board.catch_up_keys.card {
            return;
        }
        let open = card.is_some();
        self.board.catch_up_keys.card = card;
        if open {
            // Windows tells the window of a focus change at once, which a window being drawn
            // can't hear.
            cx.defer_in(window, |this, window, cx| {
                this.take_catch_up_keys(window, cx)
            });
        } else {
            // Closed from inside its page, which holds the keyboard natively.
            let from_page = self.catch_up_page_has_keyboard(cx);
            if !from_page && !self.catch_up_has_keys(window, cx) {
                return;
            }
            // After this draw: until then a closed card's private field still counts as on screen
            // and would take what is meant for the chat box.
            cx.defer_in(window, move |this, window, cx| {
                if from_page {
                    crate::app::native_chat::focus::reclaim_keyboard_focus(window);
                }
                this.surface_focus.clone().focus(window, cx);
                this.focus_requested = true;
                cx.notify();
            });
        }
    }

    /// The keyboard comes back to Catch up at the next draw, as with a new card.
    #[cfg(not(ghostex_web))]
    pub(in crate::app::native_chat) fn ask_catch_up_keys_back(&mut self, cx: &mut Context<Self>) {
        self.board.catch_up_keys.card = None;
        cx.notify();
    }

    pub(in crate::app::native_chat) fn take_catch_up_keys(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.inbox_catch_up().is_object() || self.catch_up_writes(window, cx) {
            return;
        }
        // The last card's page may still hold it natively. Another window, such as Reply's, keeps
        // its own.
        if self.catch_up_page_has_keyboard(cx) || window.is_window_active() {
            crate::app::native_chat::focus::reclaim_keyboard_focus(window);
        }
        // A secret's card is there to be typed in.
        let secret = text(&self.inbox_catch_up()["ask"]["row"], "requestId");
        if !self.focus_secret_card(&secret, window, cx) {
            let focus = self.catch_up_focus(cx);
            window.focus(&focus, cx);
        }
    }

    /// A press in Catch up, or on a notice that floats on its own, leaves the keys with it. Its
    /// text, a page and a field take a click's keyboard themselves.
    pub(super) fn catch_up_pressed(
        &mut self,
        _: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if !window.default_prevented() {
            self.take_catch_up_keys(window, cx);
            window.prevent_default();
        }
    }

    /// A box in Catch up is being typed in: its page's change box or find bar, or the private field
    /// of the card on screen (one of an earlier card can still have the keyboard).
    fn catch_up_writes(&self, window: &Window, cx: &gpui::App) -> bool {
        self.catch_up_page_writes(window, cx) || {
            let secret = text(&self.inbox_catch_up()["ask"]["row"], "requestId");
            self.secret_field_of(&secret)
                .is_some_and(|field| field.focus_handle(cx).is_focused(window))
        }
    }
}
