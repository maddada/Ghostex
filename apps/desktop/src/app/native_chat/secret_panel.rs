//! A secret request on the card its Inbox row opens (notice_card.rs): the same private field and
//! answers as on its card in the chat (secret_request.rs), in the question card's window. The
//! field belongs to that window, so the keyboard is in it as soon as the card is up.
//!
//! CDXC:Secrets 2026-12-28 WHY:
//! The card is a window of its own now, and the chat's window can still have the keyboard for a
//! moment after the row was clicked: a key or a paste made then went to the chat box, from where
//! it could be sent (#648). From the click on, as long as the card is up and the user has not
//! clicked into the chat box, what is typed or pasted in the chat's window goes into the card's
//! field and brings the card forward (`key_for_floating_secret`); it waits in memory only until
//! the field is drawn, and is dropped when the card closes. Enter there saves nothing. The other
//! way round, keys meant for the Reply box or a menu opened from the card never reach the field.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::edit_shortcuts::typed_text;
use super::floating_card::{
    CARD_PAD_X, CARD_TITLE_LINE, CARD_TITLE_SIZE, CARD_TITLE_WEIGHT, CardFrame, CardHeights,
};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::{
    AnyElement, Context, EntityInputHandler as _, Focusable as _, InteractiveElement as _,
    IntoElement as _, Keystroke, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use serde_json::Value;

/// How long a click on a request's row waits for its card.
const OPENING: std::time::Duration = std::time::Duration::from_secs(2);

/// The request whose card is up or on its way, beside the fields of secret_request.rs.
#[derive(Default)]
pub(super) struct SecretPanel {
    opening: Option<(String, web_time::Instant)>,
    /// What was typed or pasted for it before its field took it, with the request's id.
    early: Option<(String, String)>,
    /// What had the card's keyboard was last settled for: the request, and whether a Reply box or
    /// a menu is over the card.
    settled: Option<(String, bool)>,
}

impl NativeChatView {
    /// The secret request whose card floats over the chat, or is about to.
    ///
    /// A row clicked beside the card of another request comes first: what is typed from then on is
    /// for the clicked one, also while the old card is still up.
    pub(super) fn floating_secret(&self) -> Option<String> {
        self.secret_request_inputs
            .panel
            .opening
            .as_ref()
            .filter(|(_, at)| at.elapsed() < OPENING)
            .map(|(id, _)| id.clone())
            .or_else(|| self.secret_on_card())
    }

    /// The request the card shows now.
    pub(super) fn secret_on_card(&self) -> Option<String> {
        let row = &self.floating_notice()["ask"]["row"];
        (row["kind"] == "secret").then(|| text(row, "requestId"))
    }

    /// A row that is no request was clicked, or the clicked request's card is up.
    pub(super) fn forget_secret_opening(&mut self) {
        self.secret_request_inputs.panel.opening = None;
    }

    /// The row of the request `id` was clicked.
    pub(super) fn note_secret_opening(&mut self, id: String) {
        // In an open Catch up it is the run's next card instead.
        if !self.inbox_catch_up().is_object() {
            self.secret_request_inputs.composer_chosen = false;
            self.secret_request_inputs.panel.opening = Some((id, web_time::Instant::now()));
        }
    }

    pub(super) fn drop_early_secret(&mut self) {
        self.secret_request_inputs.panel = SecretPanel::default();
    }

    /// Nothing floats any more: what was typed for it goes.
    pub(super) fn expire_early_secret(&mut self) {
        if self.floating_secret().is_none() {
            self.drop_early_secret();
        }
    }

    /// Brings the card with the private field forward, to be typed in.
    pub(super) fn raise_floating_secret(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.board.dock_modal_window
            && self.board.notice.shown
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    crate::app::window_activation::activate_window_if_frontmost(
                        window,
                        cx,
                        "secret request card",
                    );
                });
            });
        }
    }

    /// Whether the chat box holds back from the keyboard for the card: always while it is up,
    /// until the user clicks into the box.
    pub(super) fn secret_floats_over_box(&self) -> bool {
        !self.secret_request_inputs.composer_chosen && self.floating_secret().is_some()
    }

    /// A key that reached the chat's window while the card is up, before the window's shortcuts
    /// see it. True when it was the card's; shortcuts and Tab pass on.
    pub(super) fn key_for_floating_secret(
        &mut self,
        keystroke: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.input_window != Some(window.window_handle().window_id())
            || !self.secret_floats_over_box()
        {
            return false;
        }
        let Some(id) = self.floating_secret() else {
            return false;
        };
        let composer = self
            .input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        // Another field of the chat, a terminal or a page keeps its keys. Those that reach the chat
        // itself with none of them focused come by `secret_card_key`.
        if !composer && !self.surface_focus.is_focused(window) {
            return false;
        }
        self.give_key_to_card(id, keystroke, cx)
    }

    /// The same for a key the chat's own handler has: a message the user clicked, or nothing, has
    /// the keyboard, and the key would go on to the chat box.
    pub(super) fn background_key_for_card(
        &mut self,
        keystroke: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.secret_floats_over_box() {
            return false;
        }
        let composer = self
            .input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if !composer && self.chat_text_field_focused(window, cx) {
            return false;
        }
        let Some(id) = self.floating_secret() else {
            return false;
        };
        self.give_key_to_card(id, keystroke, cx)
    }

    fn give_key_to_card(
        &mut self,
        id: String,
        keystroke: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = keystroke.modifiers;
        if keystroke.key == "escape" && !modifiers.modified() {
            if self.reply_popover_window().is_some() {
                self.close_reply_popover(cx);
            } else if self.option_menu.is_some() {
                self.close_own_menu(cx);
            } else {
                self.board.notice.note_escape();
                self.close_dock_ask_modal(cx);
            }
            cx.notify();
            return true;
        }
        if self.type_on_card(id.clone(), keystroke, cx) {
            return true;
        }
        if keystroke.key == "backspace" {
            self.erase_early_secret(&id);
        }
        match keystroke.key.as_str() {
            "enter" => !super::keyboard::is_question_step_keystroke(keystroke),
            "backspace" | "delete" | "insert" => true,
            "up" | "down" | "left" | "right" | "home" | "end" => !modifiers.modified(),
            _ => false,
        }
    }

    /// Text or a paste for the card, whichever window heard it: the Reply box's while that opens
    /// or is open, nobody's under a menu, else the private field's.
    fn type_on_card(&mut self, id: String, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(typed) = typed_text(keystroke) {
            if !self.type_into_reply(typed, cx) && !self.card_is_covered() {
                self.type_for_floating_secret(id, typed, cx);
            }
            return true;
        }
        let modifiers = keystroke.modifiers;
        if keystroke.key != "v" || !(modifiers.platform || modifiers.control) {
            return false;
        }
        if !self.card_is_covered()
            && let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text())
        {
            self.type_for_floating_secret(id, &pasted, cx);
        }
        true
    }

    /// Backspace before the field took what was typed: it takes the last character back. False when
    /// nothing waits for the field.
    fn erase_early_secret(&mut self, id: &str) -> bool {
        match &mut self.secret_request_inputs.panel.early {
            Some((of, typed)) if of == id => typed.pop().is_some(),
            _ => false,
        }
    }

    fn type_for_floating_secret(&mut self, id: String, words: &str, cx: &mut Context<Self>) {
        let early = &mut self.secret_request_inputs.panel.early;
        match early {
            Some((of, typed)) if *of == id => typed.push_str(words),
            _ => *early = Some((id, words.to_owned())),
        }
        // Until its own card is up, the one on screen may be another request's: that must not get
        // the keyboard now.
        if self.secret_on_card() == self.floating_secret() {
            self.raise_floating_secret(cx);
        }
        cx.notify();
    }

    /// Whether a Reply box or a menu opened from the card is over it.
    fn card_is_covered(&self) -> bool {
        self.option_menu.is_some()
            || self.reply_popover.opening
            || self.reply_popover_window().is_some()
    }

    /// Gives the keyboard of the card's window to the private field, or to the card itself while
    /// something opened from it is over it.
    pub(super) fn settle_secret_panel_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.board.notice.shown && self.floating_secret().is_some() {
            self.secret_request_inputs.panel.settled = None;
            cx.notify();
            window.refresh();
        }
    }

    /// A key in the card's window. The private field has its own once it has the keyboard; one
    /// that arrives before goes into the Reply box that is opening, or into the field.
    pub(super) fn secret_panel_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.board.notice.shown || self.chat_text_field_focused(window, cx) {
            return false;
        }
        let Some(id) = self.secret_on_card() else {
            return false;
        };
        if keystroke.key == "backspace" && self.erase_early_secret(&id) {
            return true;
        }
        self.type_on_card(id, keystroke, cx) || keystroke.key == "enter"
    }

    /// The request's card, drawn in the panel's window. `None` closes it.
    pub(super) fn secret_panel(
        &mut self,
        row: &Value,
        band: gpui::Div,
        p: &ChatAppearance,
        heights: CardHeights,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = text(row, "requestId");
        let opening = &self.secret_request_inputs.panel.opening;
        if opening.as_ref().is_some_and(|(of, _)| *of == id) {
            self.forget_secret_opening();
        }
        let card = self.snapshot["secretRequests"]
            .as_array()?
            .iter()
            .find(|card| card["id"] == id.as_str() && card["open"] == true)?
            .clone();
        let field = self.floating_secret_field(&card, window, cx);
        if let Some((_, early)) =
            (self.secret_request_inputs.panel.early).take_if(|(of, _)| *of == id)
        {
            field.update(cx, |field, cx| {
                field.replace_text_in_range(None, &early, window, cx)
            });
        }
        let covered = self.card_is_covered();
        let settled = Some((id.clone(), covered));
        if self.secret_request_inputs.panel.settled != settled {
            self.secret_request_inputs.panel.settled = settled;
            let place = match covered {
                true => self.board.dock_modal_focus.clone(),
                false => Some(field.read(cx).focus_handle(cx)),
            };
            if let Some(place) = place {
                // Not while its window is being drawn.
                cx.defer_in(window, move |_, window, cx| place.focus(window, cx));
            }
        }
        let s = p.scale;
        self.secret_request_inputs.field_focused =
            field.read(cx).focus_handle(cx).is_focused(window);
        let parts = self.open_secret_parts(&card, true, p, cx)?;
        let title = text(&card, "label");
        let head = div()
            .id("secret-panel-title")
            .role(gpui::Role::Heading)
            .flex_shrink_0()
            .px(px(CARD_PAD_X * s))
            .pb(px(10.0 * s))
            .text_size(px(CARD_TITLE_SIZE * s))
            .line_height(px(CARD_TITLE_LINE * s))
            .font_weight(CARD_TITLE_WEIGHT)
            .text_color(p.strengthened(p.prose))
            .child(title.clone());
        let head = self.head_with_sender(head, row, p, cx);
        let busy = card["busy"] == true;
        let mut buttons = parts.answers;
        if card["reply"].is_object() {
            buttons.push(super::work_cards::answers_divider(p));
            buttons.push(self.dock_reply_icon(
                &format!("secret-panel:{id}"),
                &Self::reply_answer(&card["reply"], "", busy),
                busy,
                p,
                cx,
            ));
        }
        Some(
            CardFrame::new("secret-panel", title, band, head)
                .body(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(10.0 * s))
                        .children(parts.body),
                )
                .on_text_menu(cx.listener(Self::panel_text_menu))
                .foot(parts.keep.into_iter().collect(), buttons, false)
                .draw(Some(heights), p)
                .into_any_element(),
        )
    }
}
