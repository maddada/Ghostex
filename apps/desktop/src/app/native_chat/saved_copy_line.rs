//! The pill over the transcript's bottom edge while the chat shows its saved copy and Ghostex has
//! not answered yet: "Updating" with a spinner, then "Ghostex is busy, so this may be out of date."
//! with Try now (the core's `savedCopy`, gx-chat-core `extras/saved_copy.rs`, which holds the user's
//! decision on when it shows and what it says).
//!
//! CDXC:SessionChat 2026-12-30 DECISION:
//! User (Q3699): "Let it be floating on top of the bottom of the chat transcript above the chat box shouldn't touch the chat box. That's fine. Doesn't need to shift the text at all. Make it not push the text. Also, please make it match the styling of the scroll-to-bottom button that we have in the same place. It has to be vertically aligned with it, but centered instead of aligned to the right in the chat transcript. Make it float above so it doesn't push text at all." It has the ↓ button's face, height and distance from the edge (`floating_face`, `floating_row` in scroll_bottom.rs) and takes no room of its own. Supersedes its own row above the chat box, which moved the messages when it came and went. The Escape and "Agent was interrupted" toasts have the same place and hide it while they show, as they did the scroll-to-bottom pill (2026-10-01).

use super::{appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView};
use crate::app::helpers::ThrottledAnimationExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};
use std::time::Duration;

const SPIN: Duration = Duration::from_millis(900);

/// Try now's height inside the pill, unscaled.
const ACTION_HEIGHT: f32 = 20.0;

impl NativeChatView {
    /// The pill in its place, or `None` while the chat is live. The enlarged chat box covers the
    /// messages, so it hides the pill too.
    pub(super) fn render_saved_copy_pill(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.maximized_window.is_some() {
            return None;
        }
        let notice = self.snapshot["savedCopy"].as_object()?;
        let text = |key: &str| notice.get(key).and_then(Value::as_str).unwrap_or_default();
        let s = p.scale;
        let title = text("title").to_owned();
        let action = text("action").to_owned();
        let updating = text("stage") == "updating";
        let size = super::scroll_bottom::JUMP_DOWN_SIZE;
        let pill = div()
            .id("chat-saved-copy-pill")
            .role(gpui::Role::Status)
            .aria_label(title.clone())
            .min_w_0()
            .h(px(size * s))
            .pl(px(12.0 * s))
            // Try now sits as far from the pill's end as from its top and bottom.
            .pr(px(s * if action.is_empty() {
                12.0
            } else {
                (size - ACTION_HEIGHT) / 2.0 - 1.0
            }))
            .gap(px(8.0 * s))
            .text_size(px(12.0 * s))
            .line_height(px(16.0 * s))
            .text_color(p.primary)
            // The rows under the pill take no clicks through it.
            .block_mouse_except_scroll();
        let pill = super::scroll_bottom::floating_face(pill, p, None)
            .when(updating, |pill| {
                pill.child(saved_copy_spinner(12.0 * s, p.primary))
            })
            .child(div().relative().min_w_0().truncate().child(title))
            .when(!action.is_empty(), |pill| {
                pill.child(self.saved_copy_action(action, p, cx))
            });
        // Room for the ↓ button at the right, and as much at the left to stay in the middle.
        let sides = px((size + 8.0) * s);
        Some(
            self.floating_row(p, |column| {
                column.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(sides)
                        .flex()
                        .justify_center()
                        .child(pill),
                )
            })
            .into_any_element(),
        )
    }

    /// Try now, a pill inside the pill.
    fn saved_copy_action(
        &self,
        label: String,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let hover = p.foreground.opacity(0.16);
        div()
            .id("saved-copy-retry")
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .tab_index(0)
            .chat_cursor_pointer()
            .relative()
            .flex_shrink_0()
            .h(px(ACTION_HEIGHT * s))
            .px(px(8.0 * s))
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(p.foreground.opacity(0.09))
            .hover(move |style| style.bg(hover))
            .focus_visible(|style| style.border_color(p.ring))
            .child(label)
            .on_click(cx.listener(|chat, _, _, cx| {
                cx.stop_propagation();
                chat.invoke(json!({"type":"retry"}), cx);
            }))
            .into_any_element()
    }
}

/// The loader glyph beside "Updating", still when the system asks for reduced motion.
fn saved_copy_spinner(size: f32, color: gpui::Hsla) -> AnyElement {
    let glyph = gpui::svg()
        .path("titlebar/loader2.svg")
        .size(px(size))
        .flex_shrink_0()
        .text_color(color);
    if crate::app::helpers::gpui_macos_reduce_motion_enabled() {
        return glyph.into_any_element();
    }
    glyph
        .with_throttled_animation("chat-saved-copy-spinner", SPIN, |svg, delta| {
            svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                delta * std::f32::consts::TAU,
            )))
        })
        .into_any_element()
}
