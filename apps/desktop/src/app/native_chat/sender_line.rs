//! Show who sent each message (`chatShowMessageSender`, `chatLook.senderNames` in the chat
//! document): a line above each turn's final reply with the agent's logo, name and model
//! ("Claude · Opus 5.5"), and a quiet "You" above each of your messages. Tool calls, thinking and
//! the words between them stay unmarked.
//!
//! CDXC:SessionChat 2026-12-11 SEE-ALSO:
//! packages/gx-chat-core/src/transcript/chat_look.rs (the user decision, `reply_sender`), apps/mobile/app/src/chat/native/transcript/senderLine.tsx (the phone draws the same lines).

use super::{appearance::ChatAppearance, state::NativeChatView};
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement as _, Styled as _, div, px};
use serde_json::json;

/// The line's type size, before the zoom.
const SENDER_SIZE: f32 = 12.0;

impl ChatAppearance {
    /// Show who sent each message is on.
    pub(crate) fn sender_names(&self) -> bool {
        self.chat_look.sender_names
    }
}

impl NativeChatView {
    /// "Claude · Opus 5.5" with the agent's logo, above a final reply; `None` while the setting is
    /// off or the chat's agent is not known yet.
    pub(super) fn reply_sender_line(&self, p: &ChatAppearance) -> Option<AnyElement> {
        if !p.sender_names() {
            return None;
        }
        let sender = &self.snapshot["replySender"];
        let name = sender["name"].as_str().filter(|name| !name.is_empty())?;
        let model = self.snapshot["optionLabels"]["modelDisplay"]
            .as_str()
            .or_else(|| self.snapshot["optionLabels"]["model"].as_str())
            .map(str::trim)
            .filter(|model| !model.is_empty());
        let s = p.scale;
        let logo = self.agent_logo(&json!({ "agentIcon": sender["icon"] }), 13.0 * s, p);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.0 * s))
                .text_size(px(SENDER_SIZE * s))
                .line_height(px(16.0 * s))
                .whitespace_nowrap()
                .child(logo)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.strengthened(p.primary))
                        .child(name.to_string()),
                )
                .children(model.map(|model| div().text_color(p.muted).child(format!("· {model}"))))
                .into_any_element(),
        )
    }

    /// "You" above one of your messages, on the side the message sits.
    pub(super) fn you_sender_line(&self, right: bool, p: &ChatAppearance) -> Option<AnyElement> {
        if !p.sender_names() {
            return None;
        }
        let s = p.scale;
        Some(
            div()
                .w_full()
                .flex()
                .when(right, |line| line.justify_end())
                .text_size(px(SENDER_SIZE * s))
                .line_height(px(16.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child("You")
                .into_any_element(),
        )
    }
}
