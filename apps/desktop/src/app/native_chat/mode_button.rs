//! The button right after the model pill in a chat that asks before it acts: the mode's glyph alone,
//! its name in the tooltip and for a screen reader. It opens the mode's own list. Whether it shows
//! is the core's word (`optionLabels.modeButton`, `shows_mode_button` in gx-chat-core
//! menus/options.rs, which holds the DECISION); while it does, the model list has no Mode row.
//! The phone's copy is `ModeButton` in `OptionPills.tsx`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, canvas, div, px, svg,
};
use serde_json::Value;

use super::cursor::ChatCursor as _;
use super::mode_section::{mode_color, mode_icon};
use super::{appearance::ChatAppearance, state::NativeChatView};

const PADDING: f32 = 6.0;
const GLYPH: f32 = 16.0;
const CHEVRON: f32 = 12.0;
const GAP: f32 = 4.0;
/// The button's width (unscaled) without a waiting restart's note.
pub(super) const WIDTH: f32 = PADDING * 2.0 + GLYPH + GAP + CHEVRON;

pub(super) fn mode_button(
    values: &Value,
    open: bool,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let bounds = Rc::new(Cell::new(gpui::Bounds::default()));
    let measured = bounds.clone();
    let value = values["modeValue"].as_str().unwrap_or_default();
    let title = match values["mode"].as_str().filter(|mode| !mode.is_empty()) {
        Some(mode) => format!("When it asks you: {mode}"),
        None => "When it asks you".to_string(),
    };
    div()
        .id("chat-mode-picker")
        .relative()
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        .aria_expanded(open)
        .chat_cursor_pointer()
        .flex_shrink_0()
        .h(px(24.0 * s))
        .px(px(PADDING * s))
        .flex()
        .items_center()
        .gap(px(GAP * s))
        .rounded_full()
        .when(open, |item| item.bg(p.border))
        .hover(|style| style.bg(p.border))
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(title.clone()).build(window, cx)
        })
        .child(
            svg()
                .path(mode_icon(value))
                .w(px(GLYPH * s))
                .h(px(14.0 * s))
                .flex_shrink_0()
                .text_color(mode_color(value, p.light)),
        )
        // While a restart into another mode waits (chat core `menus/mode_restart.rs`).
        .when_some(
            values["modeNote"].as_str().map(str::to_owned),
            |item, note| item.child(div().text_color(p.muted).child(note)),
        )
        .child(
            svg()
                .path("titlebar/chevron-down.svg")
                .size(px(CHEVRON * s))
                .flex_shrink_0()
                .text_color(p.primary),
        )
        .on_click(
            cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                chat.menu_from_pill = !event.is_keyboard();
                chat.show_option_menu("mode", bounds.get(), window, cx);
                chat.menu_from_pill = false;
            }),
        )
        .child(
            canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset(px(0.0)),
        )
        .into_any_element()
}
