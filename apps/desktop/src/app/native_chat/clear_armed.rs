//! The line on top of the chat box while a typed `/clear` waits for the next message, with Keep
//! this session to take it back. gx-chat-core decides when it shows and what the next message
//! does (`packages/gx-chat-core/src/composer/clear_arm.rs`, where the user's Q5400 pick is
//! quoted); this file draws it in the worktree tray's place and look (`worktree_tray.rs`): the
//! chat box's own fill and border, inset by its corner radius, attached to its top edge. In a chat
//! with an Inbox it is a line of its own above that, as wide as the Inbox.
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::json;

/// The chat box's corner radius and the gap its footer leaves (`worktree_tray.rs`).
const FOOTER_GAP: f32 = 8.0;
const LINE_HEIGHT: f32 = 24.0;

impl NativeChatView {
    pub(super) fn render_clear_armed(
        &self,
        on_box: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let line = &self.snapshot["clearArmed"];
        if !line.is_object() {
            return None;
        }
        let s = p.scale;
        let keep_label = text(line, "keepLabel");
        Some(
            div()
                .w_full()
                .relative()
                .when(on_box, |this| {
                    this.px(px(super::composer_rows::COMPOSER_RADIUS * s))
                        .mb(px(-FOOTER_GAP * s))
                })
                .child(
                    div()
                        .id("chat-clear-armed")
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .px(px(14.0 * s))
                        .pt(px(5.0 * s))
                        .pb(px(6.0 * s))
                        .rounded_t(px(12.0 * s))
                        .border_1()
                        .map(|this| match on_box {
                            true => this.border_b_0(),
                            false => this.rounded_b(px(12.0 * s)),
                        })
                        .border_color(p.composer_border)
                        .bg(p.composer_background)
                        .text_size(px(12.5 * s))
                        .text_color(p.muted)
                        .child(
                            svg()
                                .path("titlebar/alert-triangle.svg")
                                .size(px(13.0 * s))
                                .flex_shrink_0()
                                .text_color(p.muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(text(line, "text")),
                        )
                        .child(
                            div()
                                .id("chat-clear-keep")
                                .role(gpui::Role::Button)
                                .aria_label(keep_label.clone())
                                .flex_shrink_0()
                                .h(px(LINE_HEIGHT * s))
                                .px(px(8.0 * s))
                                .flex()
                                .items_center()
                                .rounded(px(6.0 * s))
                                .text_color(p.primary)
                                .chat_cursor_pointer()
                                .hover(|style| style.bg(p.border))
                                .child(keep_label)
                                .on_click(cx.listener(|chat, _, _, cx| {
                                    cx.stop_propagation();
                                    chat.invoke(json!({"type": "clearKeep"}), cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}
