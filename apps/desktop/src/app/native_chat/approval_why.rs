//! An approval card's reason line for a request the chat's level asked for, its "Stop asking in this
//! chat" button with the arrow to "For all chats…", and the notice the button shows first. All of it
//! is the chat core's `approvalWhy` (gx-chat-core questions/approval_why.rs: words and commands);
//! this only draws it, on the chat's own card, in the Inbox and on a worker's card in its
//! coordinator's chat. The phone's copy is `ApprovalWhy.tsx`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, canvas, div, px,
};
use serde_json::{Value, json};

use super::tone_card::ToneButton;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};

impl NativeChatView {
    /// The line, and under it the button or its open notice. `id` tells apart two places that draw
    /// the same card.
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
        let column = column.children((!line.is_empty()).then(|| {
            div()
                .text_size(px(12.5 * s))
                .line_height(px(17.0 * s))
                .text_color(p.card_muted)
                .child(line)
        }));
        let settings = why["settingsCommand"].clone();
        let label = text(why, "stopLabel");
        if label.is_empty() {
            return Some(column.into_any_element());
        }
        let stop = why["stopCommand"].clone();
        let bounds = Rc::new(Cell::new(gpui::Bounds::default()));
        let measured = bounds.clone();
        let more = text(why, "settingsLabel");
        let row = div()
            .flex()
            .items_center()
            .gap(px(2.0 * s))
            .child(
                self.tone_button(
                    gpui::SharedString::from(format!("stop-asking:{id}")),
                    &label,
                    None,
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(stop.clone(), cx);
                })),
            )
            .children(settings.is_object().then(|| {
                self.tone_square_icon_button(
                    gpui::SharedString::from(format!("stop-asking-more:{id}")),
                    "More",
                    "titlebar/chevron-down.svg",
                    false,
                    p,
                )
                .relative()
                .child(
                    canvas(move |at, _, _| measured.set(at), |_, _, _, _| {})
                        .absolute()
                        .inset(px(0.0)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let rows = vec![json!({
                        "id": "stop-asking-for-all",
                        "label": more.clone(),
                        "command": settings.clone(),
                    })];
                    this.show_chat_menu(rows, bounds.get(), 200.0, window, cx);
                }))
            }));
        Some(column.child(row).into_any_element())
    }
}
