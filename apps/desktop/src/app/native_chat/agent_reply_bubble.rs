//! Agent replies in a bubble (`chatAgentReplyBubble`, `chatLook.agentBubble` in the chat
//! document): a turn's final reply draws its words inside a bubble shaped like your message bubble,
//! filled with your message bubble's own colour.
//!
//! CDXC:SessionChat 2026-12-09 SEE-ALSO:
//! packages/gx-chat-core/src/transcript/chat_look.rs (the user decision), packages/gx-chat-core/visual/agent-reply-bubble.json (the tones), apps/mobile/app/src/chat/native/transcript/agentReplyBubble.tsx (the phone draws the same bubble).

use super::appearance::ChatAppearance;
use gpui::{AnyElement, Hsla, IntoElement, ParentElement as _, Styled as _, div, px};
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BubbleVisual {
    padding: f32,
}

static VISUAL: LazyLock<BubbleVisual> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../packages/gx-chat-core/visual/agent-reply-bubble.json"
    ))
    .expect("shared agent reply bubble")
});

impl ChatAppearance {
    /// Agent replies in a bubble is on.
    pub(crate) fn agent_bubble(&self) -> bool {
        self.chat_look.agent_bubble
    }

    /// The agent reply bubble's fill: exactly your message bubble's, with and without glass or art.
    ///
    /// CDXC:SessionChat 2026-12-10 DECISION: User: "please make the bg color of agent chat bubble match the user's message bg". Supersedes the neutral grey lift of 2026-12-09.
    fn agent_bubble_fill(&self) -> Hsla {
        self.user_message
    }

    /// `words` inside the agent reply bubble, across the reply's column.
    pub(super) fn agent_reply_bubble(&self, words: impl IntoElement) -> AnyElement {
        let s = self.scale;
        div()
            .w_full()
            .min_w_0()
            .rounded(px(super::chat_text_look::USER_BUBBLE_RADIUS * s))
            .p(px(VISUAL.padding * s))
            .bg(self.agent_bubble_fill())
            .child(words)
            .into_any_element()
    }
}
