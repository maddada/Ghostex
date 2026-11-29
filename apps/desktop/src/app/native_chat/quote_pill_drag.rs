//! A quote pill in the chat box (gx-chat-core `composer/quote_pills.rs`): dragged to move it,
//! double clicked to turn it into its plain quote, and its right-click menu.
//!
//! CDXC:SessionChat 2026-11-28 WHY:
//! The user asked for quote pills they can move around in the chat box (CDXC:SessionChat 2026-11-28 in quote_pills.rs). No other chat box pill can be dragged, so the press on a quote pill is taken before the text field sees it (it would start a text selection instead): a drag moves the caret along to show where the pill will land and the release moves the pill there, a plain click puts the caret after the pill, and a double click expands it. The text field tells where the pointer is through `offset_at` in gpui-component's inline replacement API.

use super::composer_references::ComposerReference;
use super::state::NativeChatView;
use gpui::{
    AnyElement, Context, IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Styled as _, Window, canvas,
};
use serde_json::{Value, json};
use std::ops::Range;

/// How far the pointer travels before a press on a pill is a drag rather than a click.
const DRAG_THRESHOLD_PX: f32 = 4.0;

/// A quote pill pressed and maybe being dragged.
pub(super) struct QuoteDrag {
    /// The pill's byte range in the draft at the press.
    range: Range<usize>,
    /// The draft the range belongs to.
    draft: String,
    from: Point<Pixels>,
    moved: bool,
    /// Where the pill would land (a byte offset), while the pointer is over the chat box.
    drop: Option<usize>,
}

/// The UTF-16 offset of byte `byte` in `text`, which is how the core counts.
fn utf16(text: &str, byte: usize) -> usize {
    text.get(..byte)
        .map_or(0, |head| head.encode_utf16().count())
}

impl NativeChatView {
    /// The quote pill a press at `position` landed on, when the draft's pills are current.
    fn quote_pill_at(&self, position: Point<Pixels>, cx: &gpui::App) -> Option<ComposerReference> {
        if self.composer_reference_draft.as_deref() != Some(self.draft.as_str()) {
            return None;
        }
        let range = self
            .input
            .as_ref()?
            .read(cx)
            .inline_replacement_at(position)?;
        self.composer_references
            .iter()
            .find(|reference| reference.range == range && reference.kind == "quote")
            .cloned()
    }

    /// A left press in the chat box, before the text field gets it: a press on a quote pill is the
    /// pill's (a double click expands it, anything else may become a drag). Returns whether it was.
    pub(super) fn quote_pill_press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.button != MouseButton::Left || event.modifiers.shift {
            return false;
        }
        let Some(reference) = self.quote_pill_at(event.position, cx) else {
            return false;
        };
        self.cancel_composer_reference_open();
        if event.click_count >= 2 {
            self.quote_drag = None;
            self.expand_quote_pill(reference.range, cx);
            return true;
        }
        if let Some(input) = self.input.clone() {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.quote_drag = Some(QuoteDrag {
            range: reference.range,
            draft: self.draft.clone(),
            from: event.position,
            moved: false,
            drop: None,
        });
        cx.notify();
        true
    }

    /// The window-wide move and release listeners of a press on a quote pill, while there is one: a
    /// drag usually leaves the pill, and may leave the chat box.
    pub(super) fn quote_drag_listeners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.quote_drag.as_ref()?;
        let chat = cx.weak_entity();
        Some(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let moving = chat.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if !phase.capture() {
                            return;
                        }
                        let _ = moving.update(cx, |chat, cx| chat.quote_drag_move(event, cx));
                    });
                    let up = chat.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if !phase.capture() || event.button != MouseButton::Left {
                            return;
                        }
                        let _ = up.update(cx, |chat, cx| chat.quote_drag_release(window, cx));
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    /// The pointer moved while a quote pill is held: past the threshold it is a drag, and the caret
    /// shows where the pill would land.
    fn quote_drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.quote_drag.as_mut() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The release happened somewhere that never told us (another window): no move.
            self.quote_drag = None;
            cx.notify();
            return;
        }
        let travelled = (event.position.x - drag.from.x)
            .abs()
            .max((event.position.y - drag.from.y).abs());
        if !drag.moved && f32::from(travelled) < DRAG_THRESHOLD_PX {
            return;
        }
        drag.moved = true;
        let over_box = self.composer_bounds.get().contains(&event.position);
        let Some(input) = self.input.clone() else {
            return;
        };
        let drop = over_box.then(|| {
            let offset = input.read(cx).offset_at(event.position);
            // Never inside another pill's source, which would break both.
            self.composer_references
                .iter()
                .find(|reference| reference.range.start < offset && offset < reference.range.end)
                .map_or(offset, |reference| {
                    if offset - reference.range.start < reference.range.end - offset {
                        reference.range.start
                    } else {
                        reference.range.end
                    }
                })
        });
        let Some(drag) = self.quote_drag.as_mut() else {
            return;
        };
        if drag.drop != drop {
            drag.drop = drop;
            if let Some(offset) = drop {
                input.update(cx, |input, cx| input.set_selected_range(offset..offset, cx));
            }
            cx.notify();
        }
    }

    /// The release of a press on a quote pill: a drag moves the pill to where the caret showed, a
    /// click leaves the caret after the pill.
    fn quote_drag_release(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.quote_drag.take() else {
            return;
        };
        cx.notify();
        if drag.draft != self.draft {
            return;
        }
        let Some(input) = self.input.clone() else {
            return;
        };
        if !drag.moved {
            let end = drag.range.end;
            input.update(cx, |input, cx| input.set_selected_range(end..end, cx));
            return;
        }
        let Some(drop) = drag.drop else {
            // Let go outside the chat box: the pill stays where it was.
            let end = drag.range.end;
            input.update(cx, |input, cx| input.set_selected_range(end..end, cx));
            return;
        };
        let draft = self.draft.clone();
        if let Some((next, caret)) =
            ghostex_gx_chat_core::composer::quote_pills::move_quote_in_draft(
                &draft,
                utf16(&draft, drag.range.start),
                utf16(&draft, drag.range.end),
                utf16(&draft, drop),
            )
        {
            self.insert_prompt(&next, cx);
            self.input_caret = Some(caret);
        } else {
            let end = drag.range.end;
            input.update(cx, |input, cx| input.set_selected_range(end..end, cx));
        }
    }

    /// The pill at byte `range` turned into its plain quote in place (double click, Expand text).
    pub(super) fn expand_quote_pill(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let draft = self.draft.clone();
        if let Some((next, caret)) =
            ghostex_gx_chat_core::composer::quote_pills::expand_quote_in_draft(
                &draft,
                utf16(&draft, range.start),
                utf16(&draft, range.end),
            )
        {
            self.insert_prompt(&next, cx);
            self.input_caret = Some(caret);
        }
    }

    /// A chat box quote pill's right-click menu: Go to message and Expand text, the second
    /// carrying the pill's place so the pick finds it.
    pub(super) fn quote_pill_menu_rows(&self, reference: &ComposerReference) -> Vec<Value> {
        let rows =
            ghostex_gx_chat_core::composer::quote_pills::composer_pill_menu_rows(&reference.path);
        serde_json::to_value(rows)
            .ok()
            .and_then(|rows| rows.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|mut row| {
                if row["command"]["type"]
                    == ghostex_gx_chat_core::composer::quote_pills::COMPOSER_EXPAND_COMMAND
                {
                    row["command"]["start"] = json!(reference.range.start);
                    row["command"]["end"] = json!(reference.range.end);
                }
                row
            })
            .collect()
    }

    /// Expand text picked in a chat box quote pill's menu. The pill must still be where the menu
    /// was opened; an edit to the draft since then leaves the pick doing nothing.
    pub(super) fn expand_quote_pill_command(&mut self, command: &Value, cx: &mut Context<Self>) {
        let (Some(start), Some(end)) = (command["start"].as_u64(), command["end"].as_u64()) else {
            return;
        };
        let range = start as usize..end as usize;
        let href = command["href"].as_str().unwrap_or_default();
        let still_there = self
            .composer_references
            .iter()
            .any(|reference| reference.range == range && reference.path == href);
        if still_there {
            self.expand_quote_pill(range, cx);
        }
    }
}
