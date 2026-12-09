//! Agent replies in a bubble (`chatAgentReplyBubble`, `chatLook.agentBubble` in the chat
//! document): a turn's final reply draws its words inside a bubble shaped like your message bubble,
//! on a neutral grey so it reads apart from your bubble's blue.
//!
//! CDXC:SessionChat 2026-12-09 SEE-ALSO:
//! packages/gx-chat-core/src/transcript/chat_look.rs (the user decision), packages/gx-chat-core/visual/agent-reply-bubble.json (the tones), apps/mobile/app/src/chat/native/transcript/agentReplyBubble.tsx (the phone draws the same bubble).

use super::appearance::ChatAppearance;
use gpui::{AnyElement, Hsla, IntoElement, ParentElement as _, Rgba, Styled as _, div, px};
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Pair {
    dark: f32,
    light: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BubbleVisual {
    padding: f32,
    /// How far the fill steps off the chat background: toward white in dark mode, toward black in
    /// light mode.
    lift: Pair,
    /// Over window glass or a theme's artwork: a white (dark) or black (light) wash at this alpha.
    glass_wash: Pair,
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

    /// The agent reply bubble's fill.
    fn agent_bubble_fill(&self) -> Hsla {
        let v = &*VISUAL;
        if self.window_glass {
            let (white, alpha) = if self.light {
                (0.0, v.glass_wash.light)
            } else {
                (1.0, v.glass_wash.dark)
            };
            return Hsla::from(Rgba {
                r: white,
                g: white,
                b: white,
                a: alpha,
            });
        }
        let (target, amount) = if self.light {
            (0.0, v.lift.light)
        } else {
            (1.0, v.lift.dark)
        };
        let base = self.background.to_rgb();
        let mix = |channel: f32| channel + (target - channel) * amount;
        Hsla::from(Rgba {
            r: mix(base.r),
            g: mix(base.g),
            b: mix(base.b),
            a: 1.0,
        })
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
