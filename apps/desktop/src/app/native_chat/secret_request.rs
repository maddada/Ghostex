//! The private secret request cards (`secretRequests` in the chat core's document,
//! `extras/secret_requests.rs`): an agent's `ghostex secret request`, answered in a masked field this
//! view owns. Its row in the Inbox's Pings opens it on the floating card every row of the Inbox
//! opens (secret_panel.rs), from the same parts.
//!
//! CDXC:Secrets 2026-11-02 WHY:
//! The typed value stays in the view's own masked `InputState` until Save, then crosses once in the `answerSecretRequest` action; it is never echoed through the core's document or the composer draft the way the question cards' text boxes are, and the field is dropped as soon as its card closes.
//!
//! CDXC:Secrets 2026-11-18 WHY:
//! #648: a secret typed into the card went to the chat box and was sent as a chat message. The card's field was missing from the chat's list of its own text fields (`chat_text_field_focused`), so every keystroke typed in it was taken by the chat's background typing (`composer_background_key`), which moves the keyboard to the chat box and types the key there, and every queued chat box focus (the pane frame queues one on each press inside the chat) took the keyboard back from it. The field is now in that list, background typing goes to the oldest open card instead of the chat box (`secret_card_key`), a queued chat box focus goes to the card when no field of the chat holds the keyboard, and a card opening while the chat box holds the keyboard takes it.
//!
//! CDXC:Secrets 2026-11-19 DECISION:
//! User: "keep the chat box usable while a secret card is open. Typed text goes to the chat as normal; the secret is only ever taken from the card's own field." Supersedes the part of the 2026-11-18 fix that locked the chat box for as long as a card was open. Keystrokes still go only where the user put focus: the card's field has the keyboard by default, and the chat box takes typing only after the user clicks into it (`composer_chosen`). A focus the user did not click into the box for (a hotkey, a handoff, a queued focus, a dropped file) still moves on to the card, and a key that reaches the box before that move is typed into the card. A second card opening while the user types in the chat box they clicked into leaves the keyboard there. Text in the chat box that looks like a key gets a warning and a second Send instead (`secret_send_warning.rs`).
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/SecretRequestCard.tsx (the phone's card), packages/gx-chat-core/src/extras/secret_requests.rs.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use super::tone_card::{ToneButton, ToneCardParts, ToneLook, tone_look};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::ElementExt as _;
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};

/// The masked field of each open card, by request id.
#[derive(Default)]
pub(super) struct SecretRequestInputs {
    name: Option<Entity<InputState>>,
    /// A pasted key on its way into a card that is still opening, with the card's id.
    pending_paste: Option<(String, String)>,
    pasted_into: Option<String>,
    fields: HashMap<String, (Entity<InputState>, Subscription)>,
    /// The window each field was made in: a field is one window's.
    made_in: HashMap<String, gpui::WindowId>,
    /// The request on its own floating card (secret_panel.rs).
    pub(super) panel: super::secret_panel::SecretPanel,
    /// The user clicked into the chat box while a card was open, and it still has the keyboard:
    /// the chat box takes their typing until it loses focus or the last card closes.
    pub(super) composer_chosen: bool,
    /// The private field has the keyboard in the floating card being drawn.
    pub(super) field_focused: bool,
    /// When the last press on the chat box began, so the focus it gives the box counts as chosen.
    pub(super) composer_pressed_at: Option<web_time::Instant>,
    /// The chat's window going inactive and active again (`watch_window_for_secret_cards`), and
    /// since when it is inactive.
    window_activation: Option<Subscription>,
    inactive_since: Option<web_time::Instant>,
    /// Who has the keyboard while a card is open over the chat, and the first look at each key
    /// (secret_keyboard.rs).
    pub(super) keyboard: super::secret_keyboard::PrivateFieldKeyboard,
    pub(super) key_watch: Option<Subscription>,
    /// The last press on the chat box, kept after `composer_pressed_at` is spent: a window that
    /// becomes active through a click on the chat box is the user choosing it.
    last_composer_press: Option<web_time::Instant>,
    /// Where each open card's Keep button was drawn, for its menu.
    keep_triggers: HashMap<String, Rc<Cell<Bounds<Pixels>>>>,
    /// The open cards the Inbox draws at this draw (`prepare_secret_requests`): the others stand
    /// between it and the chat box.
    in_inbox: Vec<String>,
    /// The open cards on screen at this draw. Only these ever have the keyboard: the field of a
    /// closed one keeps what was typed until its card is opened again.
    on_screen: Vec<String>,
}

/// What an open request's card holds (`open_secret_parts`).
pub(super) struct SecretParts {
    pub(super) body: Vec<AnyElement>,
    pub(super) keep: Option<AnyElement>,
    pub(super) answers: Vec<AnyElement>,
}

/// The chat menu trigger of every card's Keep button: one chat menu shows at a time.
const KEEP_MENU_TRIGGER: &str = "secret-request-keep";
/// The Keep menu's width (unscaled).
const KEEP_MENU_WIDTH: f32 = 180.0;

/// Cmd+C while a card's masked field has the keyboard copies the text selected in the window (the
/// card's reason, a message) instead.
///
/// CDXC:Secrets 2026-11-25 WHY:
/// #752: selecting the reason hands the keyboard back to the masked field (CDXC:Secrets 2026-11-19 above), and the masked field swallows Copy without copying, so the selection could never be copied. The field never copies its own value, so this can only copy text already on screen.
///
/// The selection is mapped back to its real text inside `card` while Broadcast mode masks it.
fn copy_selection_over_secret_field(card: &Value, window: &mut Window, cx: &mut gpui::App) {
    let selection = gpui_component::TextSelection::selected_text(window, cx)
        .trim()
        .to_owned();
    if selection.is_empty() {
        return;
    }
    cx.stop_propagation();
    let copied = crate::app::screenshot_mode::real_selection_in(card, &selection);
    crate::app::helpers::gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(copied), cx);
}

/// How long the chat's window must have been inactive for its return to count as coming back to
/// the app: the chat's own popup windows (the suggestions list) take the key window for a moment.
const AWAY_AT_LEAST: std::time::Duration = std::time::Duration::from_millis(300);

impl NativeChatView {
    pub(super) fn can_attach_secret(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        if !web_sys::window().is_some_and(|w| w.is_secure_context()) {
            return false;
        }
        self.snapshot["canAttachSecret"] == true
    }

    pub(super) fn offer_private_paste(
        &mut self,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_attach_secret()
            || !ghostex_gx_chat_core::composer::secret_like::private_paste(value)
        {
            return false;
        }
        let typed = |id: &str| {
            (self.secret_request_inputs.fields.get(id))
                .is_some_and(|(field, _)| !field.read(cx).value().is_empty())
        };
        let id = self.snapshot["secretRequests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["open"] == true && row["busy"] != true)
            // A second paste updates the same private offer.
            .find(|row| row["attachment"] == true || !typed(&text(row, "id")))
            .map(|row| text(row, "id"));
        if let Some(id) = id {
            if self.floating_secret().as_ref() == Some(&id) {
                // Its floating card takes the key as it draws (`floating_secret_field`).
                self.secret_request_inputs.pending_paste = Some((id, value.to_owned()));
                self.raise_floating_secret(cx);
            } else if self.secret_request_inputs.on_screen.contains(&id)
                && let Some((field, _)) = self.secret_request_inputs.fields.get(&id)
            {
                field.clone().update(cx, |field, cx| {
                    field.set_masked(true, window, cx);
                    field.set_value(value.to_string(), window, cx)
                });
                self.secret_request_inputs.pasted_into = Some(id);
            } else {
                // Its card opens with the key in it (`prepare_secret_requests`).
                let row = ghostex_gx_chat_core::extras::secret_requests::ROW_KEY.to_string() + &id;
                self.secret_request_inputs.pending_paste = Some((id, value.to_owned()));
                self.open_dock_ask_modal_cx(&row, cx);
            }
            cx.notify();
        } else if !self
            .secret_request_inputs
            .fields
            .contains_key("composer-secret")
        {
            self.secret_request_inputs.composer_chosen = true;
            self.secret_request_inputs.pending_paste =
                Some(("composer-secret".to_owned(), value.to_owned()));
            self.invoke(
                json!({"type":"answerSecretRequest","requestId":"composer-secret","open":true}),
                cx,
            );
        }
        true
    }

    fn secret_request_field(
        &mut self,
        id: &str,
        placeholder: String,
        forwarded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let here = window.window_handle().window_id();
        let made_here = self.secret_request_inputs.made_in.get(id) == Some(&here);
        // Drawn in another window now (Catch up and the floating card), it is made again there,
        // with what was typed.
        let typed = match self.secret_request_inputs.fields.get(id) {
            Some((input, _)) if made_here => return input.clone(),
            Some((input, _)) => input.read(cx).value().to_string(),
            None => String::new(),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(placeholder)
        });
        if !typed.is_empty() {
            input.update(cx, |field, cx| field.set_value(typed, window, cx));
        }
        (self.secret_request_inputs.made_in).insert(id.to_string(), here);
        // A card that opens while the chat box holds the keyboard takes it, so the next keystroke
        // lands in the card. A field already being typed in (another card's) keeps it, and so does
        // the chat box the user clicked into while a card was already open. A background worker's
        // forwarded card never yanks focus mid-sentence when the coordinator composer already has
        // draft text.
        if !self.secret_request_inputs.composer_chosen
            && let Some(composer) = self.input.as_ref()
            && composer.read(cx).focus_handle(cx).is_focused(window)
        {
            if forwarded && !composer.read(cx).value().is_empty() {
                self.secret_request_inputs.composer_chosen = true;
            } else {
                let field = input.read(cx).focus_handle(cx);
                self.focus_private_field(field, window, cx);
            }
        }
        let request_id = id.to_string();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                    // An Enter meant for what was there before a floating card came up.
                    let floats = this.secret_on_card().as_ref() == Some(&request_id);
                    if !floats || this.card_armed() {
                        this.save_secret_request(&request_id, cx);
                    }
                }
            },
        );
        self.secret_request_inputs
            .fields
            .insert(id.to_string(), (input.clone(), subscription));
        input
    }

    /// Whether a secret request of this chat is open (unanswered) and its card is on screen.
    pub(super) fn secret_request_open(&self) -> bool {
        self.open_secret_field().is_some()
    }

    /// Whether a secret request of this chat waits, its card on screen or not.
    pub(crate) fn secret_request_waits(&self) -> bool {
        self.snapshot["secretRequests"]
            .as_array()
            .is_some_and(|cards| cards.iter().any(|card| card["open"] == true))
    }

    /// The masked field of the oldest open card on screen, once it has been drawn: where the chat
    /// box's keyboard goes while a card is open.
    pub(super) fn open_secret_field(&self) -> Option<Entity<InputState>> {
        self.snapshot["secretRequests"]
            .as_array()?
            .iter()
            .filter(|card| card["open"] == true)
            .filter_map(|card| card["id"].as_str())
            .filter(|id| {
                (self.secret_request_inputs.on_screen.iter()).any(|shown| shown.as_str() == *id)
            })
            .find_map(|id| self.secret_request_inputs.fields.get(id))
            .map(|(input, _)| input.clone())
    }

    /// A press on the chat box began: the focus it gives the box is the user's choice. The press
    /// itself chooses the box while a card is open, so a box that still held the keyboard (and so
    /// reports no focus gain) is chosen too.
    pub(super) fn note_composer_press(&mut self) {
        self.secret_request_inputs.composer_pressed_at = Some(web_time::Instant::now());
        self.secret_request_inputs.last_composer_press = Some(web_time::Instant::now());
        if self.secret_request_open() || self.floating_secret().is_some() {
            self.secret_request_inputs.composer_chosen = true;
        }
    }

    /// The chat box gained the keyboard. Answers whether it keeps it: always with no card open,
    /// and with a card open only when the user clicked into it.
    pub(super) fn composer_focus_chosen(&mut self) -> bool {
        let pressed = self
            .secret_request_inputs
            .composer_pressed_at
            .take()
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1));
        if !self.secret_request_open() && self.floating_secret().is_none() {
            self.secret_request_inputs.composer_chosen = false;
            return true;
        }
        // A choice the press already made stands (`note_composer_press`): a focus report that
        // arrives late, after the press was spent, must not move typing to the card mid-message.
        let chosen = self.secret_request_inputs.composer_chosen || pressed;
        self.secret_request_inputs.composer_chosen = chosen;
        chosen
    }

    /// The chat box keeps the keyboard only until a message leaves it or the user comes back to the
    /// window: while a card is open it goes back to the card then (CDXC:Secrets 2026-11-19 below).
    ///
    /// CDXC:Secrets 2026-11-19 WHY:
    /// The chat box the user clicked into kept the keyboard through Send and app switches for as long as a card was open, so "send 'one sec', copy the key from a password manager, come back, Cmd+V" pasted the key into the chat box. The keyboard now goes back to the card after a Send from the chat box and when the window becomes active again after the user was away; the chat box takes typing again after another click.
    pub(super) fn return_keyboard_to_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let floats = self.floating_secret().is_some();
        if !(self.secret_request_open() || floats) || !self.secret_request_inputs.composer_chosen {
            return;
        }
        self.secret_request_inputs.composer_chosen = false;
        if floats {
            // Off the chat box at the next draw (state.rs `ensure_input`), and onto its card.
            self.raise_floating_secret(cx);
        }
        // At once, not at the next draw: a paste (GPUI's own shortcut on the field) can come before
        // it. Only off a chat box that holds the keyboard; state.rs `ensure_input` checks again.
        let composer_focused = self
            .input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if composer_focused && let Some(secret) = self.open_secret_field() {
            let field = secret.read(cx).focus_handle(cx);
            self.focus_private_field(field, window, cx);
        }
        cx.notify();
    }

    /// The chat is drawn in `window` from now on (the main window or the floating sessions
    /// panel's): a choice of the chat box made in another window does not carry over, and the
    /// window coming back after the user was away hands the keyboard back to the card.
    pub(super) fn watch_window_for_secret_cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.secret_request_inputs.composer_chosen = false;
        self.secret_request_inputs.composer_pressed_at = None;
        self.secret_request_inputs.inactive_since = None;
        self.watch_keys_for_secret_cards(cx);
        self.secret_request_inputs.window_activation =
            Some(cx.observe_window_activation(window, |this, window, cx| {
                this.settle_private_field(window, cx);
                if !window.is_window_active() {
                    this.secret_request_inputs.inactive_since = Some(web_time::Instant::now());
                    return;
                }
                let away = this
                    .secret_request_inputs
                    .inactive_since
                    .take()
                    .is_some_and(|since| since.elapsed() >= AWAY_AT_LEAST);
                // Coming back with a click on the chat box chooses it, whichever of the two
                // events arrives first.
                let clicked_in = this
                    .secret_request_inputs
                    .last_composer_press
                    .is_some_and(|at| at.elapsed() < AWAY_AT_LEAST);
                if away && !clicked_in {
                    this.return_keyboard_to_card(window, cx);
                }
            }));
    }

    /// The chat box lost the keyboard: the next focus it gets must be chosen again.
    pub(super) fn composer_focus_released(&mut self) {
        self.secret_request_inputs.composer_chosen = false;
        self.secret_request_inputs.composer_pressed_at = None;
    }

    /// Whether a card's field has the keyboard: Dictate stays off then (dictation.rs).
    ///
    /// CDXC:Secrets 2026-11-19 WHY:
    /// Dictate typed into the chat box even with the caret in a card's field, so words meant for the card were posted to the chat. Typing them into the card instead still left a plain copy: gxserver keeps every dictation's audio and words in Dictation history, and the words are transcribed by an outside service. So the microphone and its hotkey do nothing while a card's field has the keyboard; the secret is typed or pasted.
    pub(super) fn secret_field_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.secret_fields()
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// The masked field of every open card.
    pub(super) fn secret_fields(&self) -> impl Iterator<Item = &Entity<InputState>> {
        self.secret_request_inputs
            .fields
            .values()
            .map(|(input, _)| input)
            .chain(self.secret_request_inputs.name.iter())
    }

    fn save_secret_request(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((input, _)) = self.secret_request_inputs.fields.get(id) else {
            return;
        };
        let secret = input.read(cx).value().to_string();
        if secret.trim().is_empty() {
            return;
        }
        let name = self
            .secret_request_inputs
            .name
            .as_ref()
            .map(|field| field.read(cx).value().to_string());
        self.invoke(
            json!({"type":"answerSecretRequest","requestId":id,"secret":secret,"name":name}),
            cx,
        );
    }

    fn decline_secret_request(&mut self, id: &str, cx: &mut Context<Self>) {
        self.invoke(
            json!({"type":"answerSecretRequest","requestId":id,"decline":true}),
            cx,
        );
    }

    /// Opens (or, pressed again, closes) the card's Keep menu: the core's `keepMenu` rows, whose
    /// commands pick the choice (CDXC:Secrets 2026-12-05 in the chat core's secret_requests.rs).
    fn toggle_secret_keep_menu(
        &mut self,
        mut rows: Vec<Value>,
        trigger: Bounds<Pixels>,
        floating: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for row in &mut rows {
            row["label"] = json!(tr(&text(row, "label")));
        }
        self.menu_toggle.arm(KEEP_MENU_TRIGGER);
        if floating {
            let card = Bounds::new(gpui::Point::default(), window.viewport_size());
            self.show_chat_menu_under(rows, trigger, card, KEEP_MENU_WIDTH, true, window, cx);
            return;
        }
        self.menu_side = Some(super::option_menu::MenuSide::Left);
        self.show_chat_menu(rows, trigger, KEEP_MENU_WIDTH, window, cx);
    }

    fn dismiss_secret_request(&mut self, id: &str, cx: &mut Context<Self>) {
        self.invoke(
            json!({"type":"answerSecretRequest","requestId":id,"dismiss":true}),
            cx,
        );
    }

    /// The cards' fields for this draw, made before anything draws a card. `inbox_shown` is false
    /// where the Inbox is not drawn at all (a maximized chat box, a question in the box's place):
    /// every card stands above the chat box then, so none is ever open without being on screen.
    ///
    /// CDXC:Secrets 2026-12-26 WHY:
    /// A request in the Inbox is one row, and its field is on the floating card that row opens. The
    /// field is made when the card first shows and lives as long as the request, so what was typed
    /// is there when the card is opened again; closed, it never has the keyboard, or keys would go
    /// into a field nobody sees.
    pub(super) fn prepare_secret_requests(
        &mut self,
        inbox_shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cards = self.snapshot["secretRequests"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        // A field outlives its card only until the next draw: a closed card's text is dropped.
        let open: Vec<String> = cards
            .iter()
            .filter(|card| card["open"] == true)
            .map(|card| text(card, "id"))
            .collect();
        self.secret_request_inputs
            .fields
            .retain(|id, _| open.contains(id));
        self.secret_request_inputs
            .made_in
            .retain(|id, _| open.contains(id));
        self.secret_request_inputs
            .keep_triggers
            .retain(|id, _| open.contains(id));
        if !open.iter().any(|id| id == "composer-secret") {
            self.secret_request_inputs.name = None;
        }
        if self
            .secret_request_inputs
            .pasted_into
            .as_ref()
            .is_some_and(|id| !open.contains(id))
        {
            self.secret_request_inputs.pasted_into = None;
        }
        if (self.secret_request_inputs.pending_paste.as_ref())
            .is_some_and(|(id, _)| id != "composer-secret" && !open.contains(id))
        {
            self.secret_request_inputs.pending_paste = None;
        }
        let requests = |rows: &[Value]| -> Vec<String> {
            rows.iter()
                .filter(|row| row["kind"] == "secret")
                .map(|row| text(row, "requestId"))
                .collect()
        };
        self.secret_request_inputs.in_inbox = if inbox_shown {
            // A snoozed one waits in the Inbox too, under Snoozed.
            ["rows", "snoozed"]
                .iter()
                .filter_map(|list| self.snapshot["workDock"][*list].as_array())
                .flat_map(|rows| requests(rows))
                .collect()
        } else {
            Vec::new()
        };
        let in_run = requests(std::slice::from_ref(&self.inbox_catch_up()["ask"]["row"]));
        // The one on its floating card is in that card's window, never in this one.
        let floats = self.floating_secret();
        self.secret_request_inputs.on_screen = open
            .iter()
            .filter(|id| floats.as_ref() != Some(*id))
            .filter(|id| in_run.contains(id) || !self.secret_request_inputs.in_inbox.contains(id))
            .cloned()
            .collect();
        if self.secret_request_inputs.on_screen.is_empty() && floats.is_none() {
            self.secret_request_inputs.composer_chosen = false;
        }
        for card in cards.iter().filter(|card| card["open"] == true) {
            let id = text(card, "id");
            if !self.secret_request_inputs.on_screen.contains(&id) {
                continue;
            }
            let forwarded = card["fromThread"].is_object();
            self.secret_request_field(&id, text(card, "placeholder"), forwarded, window, cx);
            self.ready_secret_field(&id, window, cx);
            if card["attachment"] == true {
                self.secret_request_inputs.name.get_or_insert_with(|| {
                    cx.new(|cx| InputState::new(window, cx).placeholder("Name, e.g. API_TOKEN"))
                });
            }
        }
    }

    /// What the field of a card about to be drawn needs: a place for its Keep menu, and the key
    /// that was pasted for it.
    fn ready_secret_field(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.secret_request_inputs
            .keep_triggers
            .entry(id.to_string())
            .or_default();
        let Some(input) = self.secret_field_of(id).cloned() else {
            return;
        };
        if let Some((_, value)) =
            (self.secret_request_inputs.pending_paste).take_if(|(target, _)| target == id)
        {
            input.update(cx, |field, cx| {
                field.set_masked(true, window, cx);
                field.set_value(value, window, cx)
            });
            self.secret_request_inputs.pasted_into = Some(id.to_string());
        }
    }

    /// The private field of `card` in the floating card's `window`.
    pub(super) fn floating_secret_field(
        &mut self,
        card: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let id = text(card, "id");
        let field = self.secret_request_field(&id, text(card, "placeholder"), false, window, cx);
        self.ready_secret_field(&id, window, cx);
        field
    }

    pub(super) fn secret_field_of(&self, id: &str) -> Option<&Entity<InputState>> {
        (self.secret_request_inputs.fields.get(id)).map(|(field, _)| field)
    }

    /// Gives the keyboard to the private field of the request `id`, whose card just came up in
    /// Catch up or on its own (inbox_catch_up/keys.rs). Whether it has one.
    pub(super) fn focus_secret_card(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(field) = self.secret_field_of(id) else {
            return false;
        };
        let field = field.read(cx).focus_handle(cx);
        self.secret_request_inputs.composer_chosen = false;
        self.focus_private_field(field, window, cx);
        true
    }

    /// The cards the Inbox does not draw, oldest first, or `None` when there is none: a private
    /// attachment of the chat box, and every card where there is no Inbox.
    pub(super) fn render_secret_requests(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cards: Vec<AnyElement> = self.snapshot["secretRequests"]
            .as_array()?
            .iter()
            .filter(|card| {
                let id = text(card, "id");
                !self.secret_request_inputs.in_inbox.contains(&id)
                    && (card["open"] != true || self.floating_secret() != Some(id))
            })
            .filter_map(|card| {
                let dismiss = card["dismiss"].is_object().then(|| {
                    self.dismiss_card_button(&text(card, "id"), card["dismiss"].clone(), p, cx)
                });
                self.secret_request_card(card, true, dismiss.into_iter().collect(), p, cx)
            })
            .collect();
        (!cards.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0 * p.scale))
                .w_full()
                .children(cards)
                .into_any_element()
        })
    }

    /// The card of the Inbox row Catch up is on (`requestId`), whose bar has the Reply.
    pub(super) fn secret_request_row(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = text(row, "requestId");
        let card = self.snapshot["secretRequests"]
            .as_array()?
            .iter()
            .find(|card| card["id"] == id.as_str())?;
        self.secret_request_card(card, false, Vec::new(), p, cx)
    }

    /// Whether `words` hold what is typed in a card's private field.
    pub(super) fn holds_typed_secret(&self, words: &str, cx: &gpui::App) -> bool {
        self.secret_request_inputs
            .fields
            .values()
            .any(|(field, _)| {
                let typed = field.read(cx).value();
                let typed = typed.trim();
                // A letter or two typed so far is in any sentence.
                typed.chars().count() >= 4 && words.contains(typed)
            })
    }

    /// `None` for an open card whose field is not made yet (`prepare_secret_requests`).
    fn secret_request_card(
        &self,
        card: &Value,
        reply: bool,
        header_end: Vec<AnyElement>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = text(card, "id");
        let mut look = ToneLook {
            icon: "titlebar/lock.svg".to_string(),
            icon_on_title: true,
            ..tone_look("approval", p)
        };
        let label = text(card, "label");
        if card["open"] != true {
            // CDXC:Secrets 2026-11-30 DECISION (packages/gx-chat-core/src/extras/secret_requests.rs): a saved card's lock wears the done check's green, and "Got it" in its header row closes it.
            if card["saved"] == true {
                look.hue = Some(super::cards::SINGLE_LINE_CARD.check_green(p));
            }
            let busy = card["busy"] == true;
            let mut trailing = Vec::new();
            if card["dismissible"] == true {
                let close_id = id.clone();
                trailing.push(
                    self.tone_button(
                        gpui::SharedString::from(format!("secret-request-close:{id}")),
                        &text(card, "closeLabel"),
                        None,
                        ToneButton::Secondary,
                        None,
                        busy,
                        p,
                    )
                    .when(!busy, |button| {
                        button.on_click(cx.listener(move |this, _, _, cx| {
                            this.dismiss_secret_request(&close_id, cx)
                        }))
                    })
                    .into_any_element(),
                );
            }
            // A refused Got it says why, as an open card's refused Save does.
            let error = text(card, "error");
            let body = if error.is_empty() {
                Vec::new()
            } else {
                vec![
                    div()
                        .text_size(px(12.5 * p.scale))
                        .text_color(gpui::rgb(0xef9999))
                        .child(error)
                        .into_any_element(),
                ]
            };
            return Some(self.tone_card(
                ToneCardParts {
                    look,
                    title: label,
                    detail: tr(&text(card, "closedLabel")).to_owned(),
                    trailing,
                    body,
                    footer_start: Vec::new(),
                    footer_note: None,
                    footer_end: Vec::new(),
                },
                None,
                None,
                p,
            ));
        }
        let parts = self.open_secret_parts(card, false, p, cx)?;
        let busy = card["busy"] == true;
        // The Inbox's own Reply box, beside the answers and never one of them.
        let write = card["reply"].clone();
        let write = (reply && write.is_object()).then(|| {
            self.tone_button(
                gpui::SharedString::from(format!("secret-request-reply:{id}")),
                "Reply",
                Some("titlebar/arrow-back-up.svg"),
                ToneButton::Secondary,
                None,
                busy,
                p,
            )
            .when(!busy, |button| {
                button.on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let at = event.position();
                        let command = json!({
                            "question": write.clone(),
                            "at": [f32::from(at.x), f32::from(at.y)],
                        });
                        this.open_row_reply(&command, window, cx);
                    }),
                )
            })
            .into_any_element()
        });
        Some(self.tone_card(
            ToneCardParts {
                look,
                title: label,
                // In Catch up, whose line above says who asks, and whose bar has the Reply.
                detail: if reply {
                    text(card, "title")
                } else {
                    String::new()
                },
                trailing: header_end,
                body: parts.body,
                footer_start: parts.keep.into_iter().collect(),
                footer_note: None,
                footer_end: write.into_iter().chain(parts.answers).collect(),
            },
            None,
            None,
            p,
        ))
    }

    /// What an open request's card holds, wherever it is drawn: why the agent asks, the private
    /// field and the notes, the Keep button, then Decline and Save. `floating`: on the Inbox's
    /// card, whose buttons are the question card's and take a press as a notice's answers do
    /// (notice_card.rs). `None` while its field is not made yet.
    pub(super) fn open_secret_parts(
        &self,
        card: &Value,
        floating: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<SecretParts> {
        let s = p.scale;
        let id = text(card, "id");
        let busy = card["busy"] == true;
        let input = self.secret_request_inputs.fields.get(&id)?.0.clone();
        let attachment = card["attachment"] == true;
        let has_text = !input.read(cx).value().trim().is_empty();
        let error = text(card, "error");
        // On the floating card a press counts only as an answer to it (notice_card.rs).
        let counts = move |this: &Self| !floating || this.secret_click_counts();
        let mut body = vec![
            // CDXC:Secrets 2026-11-25 WHY:
            // #752: the reason was plain text, so it could not be selected or copied and a web address in it could not be clicked. It is drawn by the chat's own message text view (`text_view_look`), which selects, copies and opens links the way a message does; the masked field below is unchanged.
            div()
                .w_full()
                .min_w_0()
                .child(self.text_view_look_real(
                    format!("secret-request-reason:{id}"),
                    text(card, "reason"),
                    card["realReason"].as_str(),
                    &Value::Null,
                    p,
                    super::rich_markdown::TextLook {
                        color: p.foreground,
                        semibold: false,
                        size: 14.0,
                        line_height: 21.0,
                        arrow: false,
                        quiet_links: false,
                    },
                    cx,
                ))
                .into_any_element(),
            div()
                .id(gpui::SharedString::from(format!(
                    "secret-request-field:{id}"
                )))
                .w_full()
                .capture_action({
                    let card = card.clone();
                    move |_: &gpui_component::input::Copy, window, cx| {
                        copy_selection_over_secret_field(&card, window, cx)
                    }
                })
                .child(
                    div()
                        .when(floating, |_| {
                            let focused = self.secret_request_inputs.field_focused;
                            super::floating_card::card_text_box(focused, p)
                        })
                        .w_full()
                        .child(
                            Input::new(&input)
                                .mask_toggle()
                                .disabled(busy)
                                .when(floating, |field| {
                                    field
                                        .appearance(false)
                                        .bordered(false)
                                        .focus_bordered(false)
                                })
                                .caret_color(p.foreground)
                                .w_full()
                                .text_size(px(14.0 * s)),
                        ),
                )
                .into_any_element(),
        ];
        if attachment && let Some(name) = &self.secret_request_inputs.name {
            body.insert(
                1,
                Input::new(name).disabled(busy).w_full().into_any_element(),
            );
        }
        if !busy && self.secret_request_inputs.pasted_into.as_ref() == Some(&id) {
            let target = id.clone();
            body.push(
                self.tone_button(
                    "private-paste-text",
                    "Paste as text",
                    None,
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !counts(this) {
                        return;
                    }
                    if let Some((field, _)) = this.secret_request_inputs.fields.get(&target) {
                        let value = field.read(cx).value().to_string();
                        field.update(cx, |f, cx| f.set_value(String::new(), window, cx));
                        this.secret_request_inputs.pasted_into = None;
                        if attachment {
                            this.decline_secret_request(&target, cx);
                        }
                        if floating {
                            // The chat box is in the chat's window.
                            this.close_dock_ask_modal(cx);
                            let chat = cx.weak_entity();
                            if let Some(main) = this.open_main_window(cx) {
                                cx.defer(move |cx| {
                                    let _ = main.update(cx, |_, window, cx| {
                                        chat.update(cx, |chat, cx| {
                                            chat.insert_composer_drop_text(&value, window, cx)
                                        })
                                    });
                                });
                            }
                            return;
                        }
                        this.insert_composer_drop_text(&value, window, cx);
                    }
                }))
                .into_any_element(),
            );
        }
        if !error.is_empty() {
            body.push(
                div()
                    .text_size(px(12.5 * s))
                    .text_color(gpui::rgb(0xef9999))
                    .child(tr(&error).to_owned())
                    .into_any_element(),
            );
        }
        let replied = text(card, "replied");
        if !replied.is_empty() {
            body.push(
                div()
                    .text_size(px(12.5 * s))
                    .line_height(px(17.0 * s))
                    .line_clamp(3)
                    .text_color(p.muted)
                    .child(crate::app::screenshot_mode::masked_string(replied))
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(6.0 * s))
                .text_size(px(12.0 * s))
                .line_height(px(16.0 * s))
                .text_color(p.muted)
                .child(
                    gpui::svg()
                        .path("titlebar/shield-check.svg")
                        .size(px(13.0 * s))
                        .mt(px(1.5 * s))
                        .flex_shrink_0()
                        .text_color(p.muted),
                )
                // A bare text child of a row never gets narrower than its line, so it was cut off.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(tr(&text(card, "note")).to_owned()),
                )
                .into_any_element(),
        );
        // The Keep menu, when gxserver keeps the file for the time picked.
        let button = |id: String, label: &str, icon: Option<&'static str>, kind, disabled| {
            let id = gpui::SharedString::from(id);
            if floating {
                self.dock_tone_button(id, label, icon, ToneButton::Secondary, None, disabled, p)
            } else {
                self.tone_button(id, label, icon, kind, None, disabled, p)
            }
        };
        let mut keep = None;
        if card["keepChoice"] == true
            && let Some(rows) = card["keepMenu"].as_array().cloned()
        {
            let bounds = self
                .secret_request_inputs
                .keep_triggers
                .get(&id)
                .cloned()
                .unwrap_or_default();
            let painted = bounds.clone();
            let label = format!(
                "{}: {}",
                tr(&text(card, "keepLabel")),
                tr(&text(card, "keepValueLabel"))
            );
            let pressed = self.chat_menu_is_open(KEEP_MENU_TRIGGER);
            keep = Some(
                div()
                    .on_prepaint(move |at, _, _| painted.set(at))
                    .child(
                        button(
                            format!("secret-request-keep:{id}"),
                            &label,
                            None,
                            ToneButton::Secondary,
                            busy,
                        )
                        .aria_expanded(pressed)
                        .child(
                            gpui::svg()
                                .path("titlebar/chevron-down.svg")
                                .size(px(13.0 * s))
                                .text_color(p.muted)
                                .flex_shrink_0(),
                        )
                        .when(!busy, |button| {
                            button.on_click(cx.listener(move |this, _, window, cx| {
                                let at = bounds.get();
                                this.toggle_secret_keep_menu(rows.clone(), at, floating, window, cx)
                            }))
                        }),
                    )
                    .into_any_element(),
            );
        }
        let decline_id = id.clone();
        let save_id = id.clone();
        let decline = button(
            format!("secret-request-decline:{id}"),
            &text(card, "declineLabel"),
            None,
            ToneButton::Secondary,
            busy,
        )
        .when(!busy, |button| {
            button.on_click(cx.listener(move |this, _, _, cx| {
                if counts(this) {
                    this.decline_secret_request(&decline_id, cx)
                }
            }))
        })
        .into_any_element();
        let save = button(
            format!("secret-request-save:{id}"),
            &text(card, "saveLabel"),
            Some("titlebar/lock.svg"),
            ToneButton::Primary,
            busy || !has_text,
        )
        .when(!busy && has_text, |button| {
            button.on_click(cx.listener(move |this, _, _, cx| {
                if counts(this) {
                    this.save_secret_request(&save_id, cx)
                }
            }))
        })
        .into_any_element();
        Some(SecretParts {
            body,
            keep,
            answers: vec![decline, save],
        })
    }
}
