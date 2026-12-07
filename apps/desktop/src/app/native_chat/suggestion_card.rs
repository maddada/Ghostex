//! A coordinator suggestion's floating card foot (dock_ask_modal.rs): Not now as plain text at the
//! left, Reply and Do it at the right in the card's neutral button look. Reply turns the foot into
//! a text box with Send (Enter sends, Escape goes back to the buttons). The buttons and what they
//! send are the chat core's (gx-chat-core extras/inbox_statuses.rs `suggestion_actions`). The GPUI
//! web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-07 SEE-ALSO: the user's decision lives in
//! server/src/session_needs_you/suggestion_answers.rs; the phone draws the same foot
//! (apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx).

use super::{
    appearance::ChatAppearance, chat_text_look::PROSE_SIZE, state::NativeChatView,
    tone_card::ToneButton, transcript::text,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::{
    AnyElement, AppContext as _, Context, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};

impl NativeChatView {
    /// The suggestion card's foot for row `key`: what goes at its left and what at its right.
    pub(super) fn suggestion_foot(
        &mut self,
        key: &str,
        actions: &Value,
        busy: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let s = p.scale;
        let reply = actions["reply"].clone();
        let open_input = self
            .board
            .suggestion_reply
            .as_ref()
            .filter(|(row, _, _)| row == key)
            .map(|(_, input, _)| input.clone());
        if let Some(input) = open_input {
            let send = {
                let input = input.clone();
                let command = reply["command"].clone();
                cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.send_suggestion_reply(&input, &command, window, cx);
                })
            };
            let field = div()
                .id(gpui::SharedString::from(format!("suggestion-reply:{key}")))
                .flex_1()
                .min_w_0()
                .px(px(10.0 * s))
                .py(px(5.0 * s))
                .rounded(px(7.0 * s))
                .border_1()
                .border_color(p.foreground.opacity(0.1))
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" && !event.is_held {
                        this.board.suggestion_reply = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(
                    Input::new(&input)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .w_full()
                        .p_0()
                        .text_size(px(PROSE_SIZE * s))
                        .text_color(p.foreground)
                        .placeholder_color(p.muted.opacity(0.7))
                        .caret_color(p.foreground),
                );
            let send_button = self
                .dock_tone_button(
                    gpui::SharedString::from(format!("suggestion-send:{key}")),
                    &text(&reply, "send"),
                    None,
                    ToneButton::Secondary,
                    None,
                    busy,
                    p,
                )
                .on_click(send);
            return (
                Vec::new(),
                vec![field.into_any_element(), send_button.into_any_element()],
            );
        }
        let not_now = actions["notNow"]["command"].clone();
        let not_now_button = div()
            .id(gpui::SharedString::from(format!(
                "suggestion-not-now:{key}"
            )))
            .role(gpui::Role::Button)
            .px(px(4.0 * s))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(|style| style.text_color(p.foreground))
            .child(text(&actions["notNow"], "label"))
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                this.invoke(not_now.clone(), cx);
            }))
            .into_any_element();
        let reply_key = key.to_string();
        let placeholder = text(&reply, "placeholder");
        let reply_button = self
            .dock_tone_button(
                gpui::SharedString::from(format!("suggestion-reply-open:{key}")),
                &text(&reply, "label"),
                None,
                ToneButton::Secondary,
                None,
                busy,
                p,
            )
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_suggestion_reply(&reply_key, &placeholder, &reply["command"], window, cx);
            }))
            .into_any_element();
        let do_it = actions["doIt"]["command"].clone();
        let do_it_button = self
            .dock_tone_button(
                gpui::SharedString::from(format!("suggestion-do-it:{key}")),
                &text(&actions["doIt"], "label"),
                None,
                ToneButton::Secondary,
                None,
                busy,
                p,
            )
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                this.invoke(do_it.clone(), cx);
            }))
            .into_any_element();
        (
            vec![self.closes_panel(not_now_button, cx)],
            vec![reply_button, self.closes_panel(do_it_button, cx)],
        )
    }

    /// Reply's box, made in the card's own window and focused; its Enter sends.
    fn open_suggestion_reply(
        &mut self,
        key: &str,
        placeholder: &str,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.to_string();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let command = command.clone();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => {
                    this.send_suggestion_reply(input, &command, window, cx);
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.board.suggestion_reply = Some((key.to_string(), input, vec![subscription]));
        cx.notify();
    }

    /// Sends the box's words as the suggestion's Reply; the card then leaves the Inbox, which closes
    /// it. An empty box sends nothing.
    fn send_suggestion_reply(
        &mut self,
        input: &gpui::Entity<InputState>,
        command: &Value,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let words = input.read(cx).value().trim().to_string();
        if words.is_empty() || !command.is_object() {
            return;
        }
        let mut command = command.clone();
        command["text"] = json!(words);
        self.board.suggestion_reply = None;
        self.invoke(command, cx);
    }
}
