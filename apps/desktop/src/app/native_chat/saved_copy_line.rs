//! The small line above the chat box while the chat shows its saved copy and Ghostex has not
//! answered yet: "Updating" with a spinner, then "Ghostex is busy, so this may be out of date." with
//! Try now (the core's `savedCopy`, gx-chat-core `extras/saved_copy.rs`, which holds the user's
//! decision).

use super::{
    appearance::{ChatAppearance, ChatFilledButton as _},
    cursor::ChatCursor as _,
    state::NativeChatView,
};
use crate::app::helpers::ThrottledAnimationExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};
use std::time::Duration;

const SPIN: Duration = Duration::from_millis(900);

/// How tall the line is in the room the stack leaves free above the box: 8px of its own and the
/// box's 8px lead-in (composer.rs).
const FLOATING_HEIGHT: f32 = 16.0;

impl NativeChatView {
    /// The line, or `None` while the chat is live. `floating` puts it into the room that is free
    /// above the box (a child of the box).
    ///
    /// CDXC:SessionChat 2026-12-30 WHY:
    /// The line had a row of its own, so the messages moved up by 24px when it came and down again
    /// when Ghostex answered. Loading must not move the page. Under a card or a tray, where no room
    /// is free, it still has its row.
    pub(super) fn render_saved_copy_line(
        &self,
        floating: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let notice = self.snapshot["savedCopy"].as_object()?;
        let text = |key: &str| notice.get(key).and_then(Value::as_str).unwrap_or_default();
        let s = p.scale;
        let title = text("title").to_owned();
        let action = text("action").to_owned();
        let updating = text("stage") == "updating";
        Some(
            div()
                .id("chat-saved-copy-line")
                .role(gpui::Role::Status)
                .aria_label(title.clone())
                .w_full()
                .map(|line| match floating {
                    // One more for the box's border, which a child is placed inside of.
                    true => line
                        .absolute()
                        .left_0()
                        .top(px(-FLOATING_HEIGHT * s - 1.0))
                        .h(px(FLOATING_HEIGHT * s)),
                    false => line.min_h(px(24.0 * s)),
                })
                .px(px(4.0 * s))
                .flex()
                .items_center()
                .gap(px(8.0 * s))
                .text_size(px(12.0 * s))
                .line_height(px(16.0 * s))
                .text_color(p.muted)
                .when(updating, |line| {
                    line.child(saved_copy_spinner(12.0 * s, p.muted))
                })
                .child(div().min_w_0().truncate().child(title))
                .when(!action.is_empty(), |line| {
                    line.child(self.try_now(action, floating, p, cx))
                })
                .into_any_element(),
        )
    }

    /// Try now, as tall as the line when that floats.
    fn try_now(
        &self,
        label: String,
        floating: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let retry = json!({"type":"retry"});
        if !floating {
            return self.chat_button("saved-copy-retry".into(), label, retry, p, cx);
        }
        let s = p.scale;
        div()
            .id("saved-copy-retry")
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .chat_cursor_pointer()
            .flex_shrink_0()
            .h_full()
            .px(px(6.0 * s))
            .flex()
            .items_center()
            .rounded(px(5.0 * s))
            .border_1()
            .chat_filled(p.neutral_button_fills(), true)
            .text_color(p.primary)
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.invoke(retry.clone(), cx)))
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
