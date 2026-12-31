//! Messages between agents as bubbles, in a coordinator's worker thread only (the document's
//! `agentMessageBubbles`): a message from another agent is a bubble on the left tinted with the
//! theme's colour, the sender's mark and name in its top line; this chat's own send is an
//! outlined bubble on the right with the recipient's mark beside it, "To <name>" above and its
//! time and status under it. A long message shows its first five lines and Show more.
//!
//! CDXC:SessionChat 2026-12-09 SEE-ALSO:
//! packages/gx-chat-core/src/extras/agent_message_bubbles.rs (the user decision and when it applies), packages/gx-chat-core/visual/agent-message-bubble.json (the shared sizes), apps/mobile/app/src/chat/native/transcript/AgentMessageBubble.tsx (the phone draws the same bubbles), inter_agent_message.rs (every other chat's one-line cards).

use super::cards::SINGLE_LINE_CARD;
use super::chat_text_look::{USER_BUBBLE_PADDING, USER_BUBBLE_RADIUS};
use super::cursor::ChatCursor as _;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Pair {
    dark: f32,
    light: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BubbleVisual {
    /// How much of the theme's accent tints a received bubble.
    tint: Pair,
    /// How strong a sent bubble's outline is (the foreground at this alpha).
    outline: Pair,
    max_width: f32,
    logo: f32,
}

static VISUAL: LazyLock<BubbleVisual> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../packages/gx-chat-core/visual/agent-message-bubble.json"
    ))
    .expect("shared agent message bubble")
});

impl NativeChatView {
    /// One message between agents as a bubble: `sent` on the right, outlined, else on the left,
    /// tinted.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn agent_message_bubble(
        &self,
        key: &str,
        card: &Value,
        body: String,
        real_body: Option<&str>,
        references: &Value,
        sent: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let v = &*VISUAL;
        // A long message shows the core's first lines until Show more (gx-chat-core
        // `long_prompt::collapsed_agent_message`); the rest is not laid out until then.
        let preview = text(card, "preview");
        let long = !preview.is_empty();
        let expanded = self.expanded.contains(key);
        // Your messages' text look: the bubble reads like a message, not a card's muted text.
        let mut look = p.clone();
        look.prose = p.strengthened(p.primary);
        look.code_text = p.primary;
        let words = if long && !expanded {
            self.markdown_real(
                format!("{key}:preview"),
                preview,
                card["realPreview"].as_str(),
                &Value::Null,
                &look,
                cx,
            )
        } else {
            self.markdown_real(key.to_string(), body, real_body, references, &look, cx)
        };
        let more = long.then(|| {
            let toggle_key = key.to_string();
            let row = self.current_disclosure_row();
            div()
                .id(SharedString::from(format!("{key}:more")))
                .mt(px(6.0 * s))
                .text_size(px(12.0 * s))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.foreground)
                .role(gpui::Role::Button)
                .aria_expanded(expanded)
                .chat_cursor_pointer()
                .child(if expanded { "Show less" } else { "Show more" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_marker_disclosure(toggle_key.clone(), expanded, row, cx)
                }))
        });
        let bubble = div()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(USER_BUBBLE_RADIUS * s))
            .p(px(USER_BUBBLE_PADDING * s));
        let bubble = if sent {
            let alpha = if p.light {
                v.outline.light
            } else {
                v.outline.dark
            };
            bubble
                .border(px(1.0 * s))
                .border_color(p.foreground.opacity(alpha))
        } else {
            let alpha = if p.light { v.tint.light } else { v.tint.dark };
            bubble
                .bg(p.accent.opacity(alpha))
                .child(self.bubble_sender_line(key, None, card, p, cx))
        };
        let bubble = bubble.child(words).children(more);
        let failure = self.agent_card_failure_note(key, card, sent, p, cx);
        if !sent {
            return div()
                .w_full()
                .flex()
                .justify_start()
                .child(
                    div()
                        .max_w(relative(v.max_width))
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0 * s))
                        .child(bubble)
                        .children(failure),
                )
                .into_any_element();
        }
        let shape = &*SINGLE_LINE_CARD;
        let tile = shape.tile_box(p).flex_shrink_0().child(self.agent_logo(
            card,
            shape.glyph_size() * s,
            p,
        ));
        let time = text(card, "time");
        let status = &card["status"];
        let meta = div()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME * s))
            .text_color(p.muted)
            .when(!time.is_empty(), |meta| meta.child(time))
            .when(status.is_object(), |meta| {
                meta.child(self.agent_card_status(key, status, p))
            });
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.0 * s))
            .child(self.bubble_recipient_line(key, card, p, cx))
            .child(
                div()
                    .max_w(relative(v.max_width))
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(8.0 * s))
                    .child(bubble.flex_shrink(1.0).min_w_0())
                    .child(tile),
            )
            .child(meta)
            .children(failure)
            .into_any_element()
    }

    /// A received bubble's top line: the sender's mark, its name (which opens its session), the
    /// time, and the status while it is not plainly delivered. `lead` is a word before all of it
    /// ("From", over what a thread sent to the Inbox).
    pub(super) fn bubble_sender_line(
        &self,
        key: &str,
        lead: Option<&'static str>,
        card: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let status = &card["status"];
        let time = text(card, "time");
        div()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .mb(px(4.0 * s))
            .min_w_0()
            .text_size(px(12.0 * s))
            .text_color(p.muted)
            .children(lead.map(|lead| div().flex_shrink_0().child(lead)))
            .child(self.agent_logo(card, VISUAL.logo * s, p))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .flex_shrink(1.0)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.foreground)
                    .child(self.bubble_name(key, card, "Message from ", p, cx)),
            )
            .when(!time.is_empty(), |line| {
                line.child(div().flex_shrink_0().whitespace_nowrap().child(time))
            })
            .when(status.is_object() && status["tone"] != "good", |line| {
                line.child(self.agent_card_status(key, status, p))
            })
            .into_any_element()
    }

    /// A sent bubble's line above it: "To" and each recipient's name.
    fn bubble_recipient_line(
        &self,
        key: &str,
        card: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let recipients: Vec<AnyElement> = match card["recipients"].as_array() {
            Some(list) if !list.is_empty() && !card["pill"].is_object() => list
                .iter()
                .enumerate()
                .map(|(index, recipient)| {
                    self.bubble_name(
                        &format!("{key}:recipient:{index}"),
                        recipient,
                        "Message to ",
                        p,
                        cx,
                    )
                })
                .collect(),
            _ => vec![self.bubble_name(key, card, "Message to ", p, cx)],
        };
        div()
            .max_w(relative(VISUAL.max_width))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0 * s))
            .min_w_0()
            .text_size(px(12.0 * s))
            .text_color(p.muted)
            .child("To")
            .children(recipients.into_iter().map(|name| {
                div()
                    .flex()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.foreground)
                    .child(name)
            }))
            .into_any_element()
    }

    /// The other session's name: its pill (which opens the session) when the core gave one, else
    /// the card's sentence without its `prefix`.
    fn bubble_name(
        &self,
        key: &str,
        card: &Value,
        prefix: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        if card["pill"].is_object() {
            return self.session_pill(&format!("{key}:pill"), &card["pill"], p, cx);
        }
        let name = text(card, "name");
        let name = name.strip_prefix(prefix).unwrap_or(&name).to_string();
        div().min_w_0().truncate().child(name).into_any_element()
    }
}
