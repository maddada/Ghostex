//! An approval card's reason line for a request the chat's level asked for, its "Stop asking…" button
//! with the list of where to stop, and the notice each choice shows first. All of it
//! is the chat core's `approvalWhy` (gx-chat-core questions/approval_why.rs: words and commands);
//! this only draws it, on the chat's own card, in the Inbox and on a worker's card in its
//! coordinator's chat. The phone's copy is `ApprovalWhy.tsx`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledText, canvas, div, px, svg,
};
use serde_json::Value;

use super::mode_section::{mode_color, mode_icon};
use super::tone_card::ToneButton;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};

impl NativeChatView {
    /// The line with its level's glyph and name, or the button's open notice. `id` tells apart two
    /// places that draw the same card. The button itself stands at the left of the card's foot
    /// ([`Self::stop_asking_button`]).
    pub(super) fn approval_why(
        &self,
        why: &Value,
        id: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !why.is_object() {
            return None;
        }
        let line = text(why, "text");
        let s = p.scale;
        let column = div().w_full().min_w_0().flex().flex_col().gap(px(8.0 * s));
        let notice = &why["notice"];
        if notice.is_object() {
            let words = div()
                .flex()
                .flex_col()
                .gap(px(2.0 * s))
                .child(
                    div()
                        .text_size(px(13.0 * s))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.foreground)
                        .child(text(notice, "title")),
                )
                .child(
                    div()
                        .text_size(px(12.5 * s))
                        .line_height(px(17.0 * s))
                        .text_color(p.card_muted)
                        .child(text(notice, "text")),
                );
            let buttons = [("cancel", "back"), ("confirm", "confirm")].map(|(key, name)| {
                let command = notice[format!("{key}Command")].clone();
                self.tone_button(
                    gpui::SharedString::from(format!("stop-asking-{name}:{id}")),
                    &text(notice, &format!("{key}Label")),
                    None,
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(command.clone(), cx);
                }))
            });
            return Some(
                column
                    .id(gpui::SharedString::from(format!("stop-asking-notice:{id}")))
                    .px(px(12.0 * s))
                    .py(px(10.0 * s))
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
                    .border_1()
                    .border_color(p.control_border)
                    .child(words)
                    .child(div().flex().flex_wrap().gap(px(6.0 * s)).children(buttons))
                    .into_any_element(),
            );
        }
        if line.is_empty() {
            return None;
        }
        let level = text(why, "level");
        let name = text(why, "levelName");
        let bold = line
            .find(&name)
            .filter(|_| !name.is_empty())
            .map(|at| at..at + name.len());
        let words = StyledText::new(line).with_highlights(bold.map(|range| {
            (
                range,
                gpui::HighlightStyle {
                    color: Some(p.foreground),
                    font_weight: Some(gpui::FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            )
        }));
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(7.0 * s))
                .child(
                    svg()
                        .path(mode_icon(&level))
                        .size(px(13.0 * s))
                        .mt(px(2.0 * s))
                        .flex_shrink_0()
                        .text_color(mode_color(&level, p.light)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5 * s))
                        .line_height(px(17.0 * s))
                        .text_color(p.card_muted)
                        .child(words),
                )
                .into_any_element(),
        )
    }

    /// "Stop asking…", for the left of the card's foot: its list says where to stop (`stopMenu`). A
    /// card a rule of the user's own caused has a plain button instead (`stopCommand`). None while
    /// the notice is open, which has its own two buttons.
    ///
    /// CDXC:Permissions 2026-12-30 DECISION:
    /// User, on the button "Stop asking in this chat" with an arrow beside it (Q3809): "Make the
    /// button a dropdown that says "Stop asking..." "In this chat" "In all chats" <separator line>
    /// "Configure"".
    pub(super) fn stop_asking_button(
        &self,
        why: &Value,
        id: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let label = text(why, "stopLabel");
        if label.is_empty() || why["notice"].is_object() {
            return None;
        }
        let button = self.tone_button(
            gpui::SharedString::from(format!("stop-asking:{id}")),
            &label,
            None,
            ToneButton::Secondary,
            None,
            false,
            p,
        );
        let Some(rows) = why["stopMenu"].as_array().cloned() else {
            let command = why["stopCommand"].clone();
            return Some(
                button
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
                    .into_any_element(),
            );
        };
        let bounds = Rc::new(Cell::new(gpui::Bounds::default()));
        let measured = bounds.clone();
        Some(
            button
                .relative()
                .child(
                    svg()
                        .path("titlebar/chevron-down.svg")
                        .size(px(12.0 * s))
                        .flex_shrink_0()
                        .text_color(p.muted),
                )
                .child(
                    canvas(move |at, _, _| measured.set(at), |_, _, _, _| {})
                        .absolute()
                        .inset(px(0.0)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let in_main = this
                        .open_main_window(cx)
                        .is_none_or(|main| main == window.window_handle());
                    if in_main {
                        this.show_chat_menu(rows.clone(), bounds.get(), 200.0, window, cx);
                        return;
                    }
                    // A card in a window of its own: the pane is measured in the main one.
                    let card = gpui::Bounds::new(gpui::Point::default(), window.viewport_size());
                    let at = bounds.get();
                    this.show_chat_menu_under(rows.clone(), at, card, 200.0, true, window, cx);
                }))
                .into_any_element(),
        )
    }
}
