//! Who has the keyboard while a secret request waits and a card opens over the chat.
//!
//! CDXC:Secrets 2026-12-25 WHY:
//! Every card (a question's panel, the Reply box, a menu, a preview, an app dialog) is a window of
//! its own, so the private field behind it kept the keyboard until the desktop handed it over: the
//! first words typed for the card went into the field, and Enter saved them as the secret. The field
//! now gives the keyboard up the moment a card is open and takes keys again only once the user
//! clicks or tabs into it, or when the last card closes. Keys that arrive in between go into an
//! opening Reply box and are dropped otherwise, never into the chat box (#648, secret_request.rs).

use super::edit_shortcuts::typed_text;
use super::state::NativeChatView;
use crate::app::helpers::menu_letters::key_comes_again;
use gpui::{Context, FocusHandle, Focusable as _, Keystroke, Window};

/// The field that gave the keyboard up to a card.
#[derive(Default)]
pub(super) struct PrivateFieldKeyboard {
    pub(super) under_card: bool,
    yielded: Option<FocusHandle>,
}

impl NativeChatView {
    /// Whether one of the chat's own cards, menus or previews, or an app dialog, is open. Each opens
    /// in the turn it was asked for, so before the next key. The maximized chat box draws the
    /// private field itself, so it is no card over it once it holds the chat's fields.
    fn card_window_open(&self, cx: &gpui::App) -> bool {
        let handles = [
            self.board
                .dock_modal_window
                .map(|handle| handle.window_id()),
            self.reply_popover_window(),
            self.image_viewer.handle.map(|handle| handle.window_id()),
            self.table_preview.handle.map(|handle| handle.window_id()),
            self.save_markdown_window
                .handle
                .map(|handle| handle.window_id()),
            self.rewind_window.handle.map(|handle| handle.window_id()),
            self.context_editor_window
                .handle
                .map(|handle| handle.window_id()),
            self.maximized_window.map(|handle| handle.window_id()),
            self.draft_project_picker_window(),
        ];
        self.option_menu.is_some()
            || cx
                .try_global::<super::frosted_overlay_window::AppModalOverChat>()
                .is_some_and(|over| over.0)
            || handles.iter().any(Option::is_some)
                && cx.windows().iter().any(|window| {
                    let window = Some(window.window_id());
                    window != self.input_window && handles.contains(&window)
                })
    }

    /// Takes the keyboard off the private field when a card opened, and gives it back when the last
    /// one closed. Runs at every draw (whatever opens a card redraws the chat once its window is
    /// there, so a click into the field after that counts as the user's) and before every key.
    pub(super) fn settle_private_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_window != Some(window.window_handle().window_id()) {
            return;
        }
        let under_card = self.secret_request_open() && self.card_window_open(cx);
        if under_card == self.secret_request_inputs.keyboard.under_card {
            return;
        }
        self.secret_request_inputs.keyboard.under_card = under_card;
        // The field drops or shows its caret and ring even when this ran inside a draw.
        window.defer(cx, |window, _| window.refresh());
        if under_card {
            let held = self
                .secret_fields()
                .map(|field| field.focus_handle(cx))
                .find(|field| field.is_focused(window));
            if let Some(field) = held {
                self.focus_private_field(field, window, cx);
            }
        } else if let Some(field) = self.secret_request_inputs.keyboard.yielded.take()
            && self.surface_focus.is_focused(window)
            && self
                .secret_fields()
                .any(|open| open.focus_handle(cx) == field)
        {
            field.focus(window, cx);
        }
    }

    /// Hands a private field the keyboard without the user having clicked into it: at once, or once
    /// the card over the chat closes.
    pub(super) fn focus_private_field(
        &mut self,
        field: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.secret_request_inputs.keyboard.under_card {
            self.secret_request_inputs.keyboard.yielded = Some(field);
            self.surface_focus.clone().focus(window, cx);
        } else {
            field.focus(window, cx);
        }
    }

    /// A key that reached the chat while a card is open over a waiting secret request and none of
    /// the chat's fields has the keyboard. True when it was used up here; shortcuts, Tab and an
    /// Escape with no card to close pass on.
    pub(super) fn key_under_card(
        &mut self,
        keystroke: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.secret_request_inputs.keyboard.under_card
            || self.chat_text_field_focused(window, cx)
        {
            return false;
        }
        let modifiers = keystroke.modifiers;
        let chord = modifiers.platform || modifiers.control;
        if keystroke.key == "escape" && !modifiers.modified() {
            if self.reply_popover_window().is_some() {
                self.close_reply_popover(cx);
            } else if self.option_menu.is_some() {
                self.close_own_menu(cx);
            } else if self.board.dock_modal_window.is_some() {
                self.close_dock_ask_modal(cx);
            } else {
                return false;
            }
            cx.notify();
            return true;
        }
        if let Some(text) = typed_text(keystroke) {
            self.type_into_reply(text, cx);
            return true;
        }
        match keystroke.key.as_str() {
            "enter" => !super::keyboard::is_question_step_keystroke(keystroke),
            "v" => chord,
            "backspace" | "delete" | "insert" => true,
            "up" | "down" | "left" | "right" | "home" | "end" => !modifiers.modified(),
            _ => false,
        }
    }

    /// Sees every key of the chat's window before its shortcuts do: a field's own Enter and Paste
    /// run before the chat's key handler.
    pub(super) fn watch_keys_for_secret_cards(&mut self, cx: &mut Context<Self>) {
        let chat = cx.weak_entity();
        self.secret_request_inputs.key_watch =
            Some(cx.intercept_keystrokes(move |event, window, cx| {
                let taken = chat.update(cx, |chat, cx| {
                    if chat.pane_hidden || key_comes_again() {
                        return false;
                    }
                    if chat.key_for_floating_secret(&event.keystroke, window, cx) {
                        return true;
                    }
                    if !chat.secret_request_open() {
                        return false;
                    }
                    chat.settle_private_field(window, cx);
                    chat.input_window == Some(window.window_handle().window_id())
                        && chat.surface_focus.is_focused(window)
                        && chat.key_under_card(&event.keystroke, window, cx)
                });
                if taken.unwrap_or(false) {
                    cx.stop_propagation();
                }
            }));
    }
}
