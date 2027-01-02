//! The countdown of a message that waits out its Unsend stands still while the pointer is on it
//! (CDXC:SessionChat 2027-01-02 in packages/gx-chat-core/src/composer/unsend.rs, with the user's
//! words): on its bubble, the buttons beside it or the line under it, and while a menu opened from
//! there is up. The chat core is told every second, and lets the message go by itself when nobody
//! says it any more.

use std::time::Duration;

use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement,
    StatefulInteractiveElement as _, Task,
};
use serde_json::{Value, json};

use super::state::NativeChatView;

/// How often it is looked at again. Also how long the pointer may be off the message, so the gap
/// between the bubble and its buttons does not start the countdown.
const LOOK: Duration = Duration::from_millis(250);
/// The looks between two words to the core, which lets go after three seconds.
const SAY_EVERY: u8 = 4;

#[derive(Default)]
pub(super) struct UnsendHold {
    /// The message and the part of it under the pointer.
    over: Option<(String, &'static str)>,
    /// The message the core holds.
    held: Option<String>,
    task: Option<Task<()>>,
}

impl NativeChatView {
    /// `element`, a `part` of the message `id`: the pointer on it holds the message's countdown while
    /// it waits.
    pub(super) fn holds_unsend(
        &self,
        id: &str,
        part: &'static str,
        element: Div,
        cx: &Context<Self>,
    ) -> AnyElement {
        if self.in_subagent || self.unsending(id).is_none() {
            return element.into_any_element();
        }
        let message = id.to_string();
        element
            .id(gpui::SharedString::from(format!("unsend-hold-{part}:{id}")))
            .on_hover(cx.listener(move |chat, over: &bool, _, cx| {
                let here = (message.clone(), part);
                if *over {
                    chat.unsend_hold.over = Some(here);
                    if chat.unsend_menu_message().is_none() {
                        chat.hold_unsend(&message, cx);
                    }
                } else if chat.unsend_hold.over.as_ref() == Some(&here) {
                    chat.unsend_hold.over = None;
                }
            }))
            .into_any_element()
    }

    /// Holds the countdown of `id` from now until the pointer and the menus are gone from it.
    pub(super) fn hold_unsend(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.unsend_hold.held.as_deref() == Some(id) {
            return;
        }
        self.say_unsend_held(id.to_string(), cx);
        self.unsend_hold.task = Some(cx.spawn(async move |this, cx| {
            let mut looks: u8 = 0;
            loop {
                cx.background_executor().timer(LOOK).await;
                looks = (looks + 1) % SAY_EVERY;
                let on = this.update(cx, |chat, cx| chat.keep_unsend_held(looks == 0, cx));
                if !on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    fn say_unsend_held(&mut self, id: String, cx: &mut Context<Self>) {
        self.invoke(json!({"type":"holdWaiting","messageId":id,"held":true}), cx);
        self.unsend_hold.held = Some(id);
    }

    /// A menu opened elsewhere in the chat must not keep this countdown paused.
    fn unsend_menu_message(&self) -> Option<&str> {
        let id = self.message_menu.as_deref()?;
        (self.chat_menu_is_open(super::unsend::MENU_TRIGGER)
            || self.chat_menu_is_open(super::message_actions::MESSAGE_MENU_TRIGGER))
        .then_some(id)
        .filter(|id| self.unsending(id).is_some())
    }

    /// One look: whether the message is still held. A menu that is up keeps the one it was opened on.
    fn keep_unsend_held(&mut self, say: bool, cx: &mut Context<Self>) -> bool {
        let on = self
            .unsend_menu_message()
            .map(str::to_owned)
            .or_else(|| self.unsend_hold.over.as_ref().map(|(id, _)| id.clone()));
        if let Some(id) = on.filter(|id| self.unsending(id).is_some()) {
            if say || self.unsend_hold.held.as_deref() != Some(&id) {
                self.say_unsend_held(id, cx);
            }
            return true;
        }
        self.unsend_hold.held = None;
        self.invoke(json!({"type":"holdWaiting","held":false}), cx);
        false
    }
}

/// How much of a held message's wait is left, in ms; `None` while it counts down.
pub(super) fn held_ms(waiting: &Value) -> Option<f64> {
    waiting["heldMs"].as_f64()
}
