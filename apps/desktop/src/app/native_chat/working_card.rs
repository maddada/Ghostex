//! What is left of the working card above the chat box: the line that says a computer can't be
//! reached, the armed Delayed Send items, and a live activity's numbers. The agent's status itself
//! is the chat's last row (status_row.rs).

use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::assets::chat_working::VISUAL;
use gpui::{
    AnyElement, Context, FontFeatures, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, relative, svg,
};
use serde_json::Value;

/// The line's height (unscaled).
const LINE_HEIGHT: f32 = 22.0;

/// How much of the stack's gap the line above the Inbox gives up (unscaled).
const COMPUTER_LINE_PULL: f32 = 5.0;

/// What that line and its gap take above the Inbox (unscaled; the stack's gap is 8).
pub(super) const COMPUTER_LINE_ROOM: f32 = LINE_HEIGHT + 8.0 - COMPUTER_LINE_PULL;

impl NativeChatView {
    /// "Can't reach <computer>" on a line of its own above the Inbox while the Inbox is shut and so
    /// hides its row about it; nothing otherwise. The agent's own status is the chat's last row
    /// (status_row.rs).
    pub(super) fn render_computer_line(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = self.computer_row_while_inbox_shut()?;
        let s = p.scale;
        Some(
            div()
                .id("chat-computer-line")
                .role(gpui::Role::Status)
                .aria_label(text(&row, "title"))
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .h(px(LINE_HEIGHT * s))
                // Closer to the Inbox than the stack's gap, so the two read as one block.
                .mb(px(-COMPUTER_LINE_PULL * s))
                .flex()
                .items_center()
                .overflow_hidden()
                // Its mark stands over the Inbox's icon, inside the card's border.
                .pl(px(1.0 + (12.0 - (VISUAL.spark_box - 14.0) / 2.0) * s))
                .pr(px(12.0 * s))
                .text_color(p.card_muted)
                .child(self.computer_line_in_bar(&row, p, cx))
                .into_any_element(),
        )
    }

    /// CDXC:DelayedSend 2026-09-21 DECISION:
    /// User: clicking an armed Delayed Send or Close After Done indicator on the chat working row opens the Delayed Actions modal so they can be managed there. (2026-10-17: they ride on the working card, Q259; since 2026-10-29 in the chat box's pill strip, pills_strip.rs.)
    pub(super) fn armed_action_items(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        self.armed_actions
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|action| {
                let color = VISUAL.armed_color(action["id"].as_str()?)?;
                let label = action["label"].as_str()?.to_owned();
                let id = action["id"].as_str()?.to_owned();
                Some(
                    div()
                        .id(format!("chat-armed-{id}"))
                        .role(gpui::Role::Button)
                        .aria_label(format!("{label}. Manage delayed actions"))
                        .cursor_pointer()
                        .hover(|style| style.opacity(0.8))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.host(
                                "delayedActions",
                                serde_json::json!({"type": "host", "action": "delayedActions"}),
                                cx,
                            );
                        }))
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .gap(px(VISUAL.armed_icon_gap * s))
                        .child(
                            div()
                                .size(px(VISUAL.spark_box * s))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    svg()
                                        .path("titlebar/clock.svg")
                                        .size(px(VISUAL.spark_size * s))
                                        .text_color(color),
                                ),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(VISUAL.font_size * s))
                                .line_height(relative(1.5))
                                .text_color(p.foreground)
                                .child(label),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }
}

/// A live activity's clock, tokens, percent and a small progress track after its label.
pub(super) fn activity_trailing(activity: &Value, p: &ChatAppearance) -> Vec<AnyElement> {
    let s = p.scale;
    let numbers = |value: String| {
        div()
            .flex_shrink_0()
            .text_size(px(VISUAL.font_size * s))
            .text_color(p.muted)
            .font_features(FontFeatures(vec![("tnum".into(), 1)].into()))
            .child(value)
            .into_any_element()
    };
    let mut parts = Vec::new();
    let percent = activity["percent"].as_f64();
    if percent.is_some() || activity["indeterminate"] == true {
        let primary = p.control_primary;
        let track = div()
            .relative()
            .w(px(48.0 * s))
            .h(px(4.0 * s))
            .flex_shrink_0()
            .rounded_full()
            .overflow_hidden()
            .bg(p.foreground.opacity(0.1));
        let fill = div().h_full().rounded_full().bg(primary);
        parts.push(if let Some(percent) = percent {
            track
                .child(fill.w(relative(percent as f32 / 100.0)))
                .into_any_element()
        } else {
            track
                .flex()
                .justify_center()
                .child(fill.w(relative(0.35)))
                .into_any_element()
        });
    }
    if let Some(elapsed) = activity["elapsedLabel"].as_str() {
        parts.push(numbers(elapsed.to_owned()));
    }
    if let Some(tokens) = activity["tokens"].as_str() {
        parts.push(numbers(tokens.to_owned()));
    }
    if let Some(percent) = percent {
        parts.push(numbers(format!("{percent}%")));
    }
    parts
}
