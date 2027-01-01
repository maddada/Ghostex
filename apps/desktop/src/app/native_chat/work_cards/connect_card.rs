//! The card that asks the user to connect something, under its row's title and on the opened card,
//! in the command strip's place. Its words, steps and buttons are the chat core's
//! (gx-chat-core extras/connect_card.rs, which holds the user's decision); the phone draws the same
//! in apps/mobile/app/src/chat/native/cards/ConnectCard.tsx.

use super::*;

const TEXT: f32 = PROSE_SIZE * 0.93;
const LINE: f32 = PROSE_LINE_HEIGHT * 0.93;
const MARK: f32 = 15.0;
/// A step's button goes under its words when they would get narrower than this.
const WORDS_MIN: f32 = 190.0;
const GOOD: u32 = 0x30a46c;
const WAITING: u32 = 0xe5a00d;
const FAILED: u32 = 0xe5484d;

impl NativeChatView {
    /// `row`'s connect card, or `None` for every other row.
    pub(super) fn connect_card(
        &self,
        key: &str,
        row: &Value,
        compact: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card = &row["connect"];
        if !card.is_object() {
            return None;
        }
        let s = p.scale;
        // The same row can be drawn in the dock and on the opened card at once.
        let place = if compact { "dock" } else { "card" };
        let line = || {
            div()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(TEXT * s))
                .line_height(px(LINE * s))
                .text_color(p.card_muted)
        };
        let title = || {
            line()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.strengthened(p.prose))
        };
        let mark = |icon: &'static str, color: gpui::Hsla| {
            svg()
                .path(icon)
                .flex_shrink_0()
                .mt(px((LINE - MARK) / 2.0 * s))
                .size(px(MARK * s))
                .text_color(color)
        };
        let good: gpui::Hsla = gpui::rgb(GOOD).into();
        let frame = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(9.0 * s))
            .px(px(if compact { 10.0 } else { 12.0 } * s))
            .py(px(if compact { 8.0 } else { 10.0 } * s))
            .rounded(px(if compact { 8.0 } else { 10.0 } * s))
            .bg(p.foreground.opacity(0.05))
            .border_1()
            .border_color(p.foreground.opacity(0.09));

        let done = &card["done"];
        if done.is_object() {
            return Some(
                frame
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0 * s))
                            .child(mark("titlebar/circle-check-filled.svg", good))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(title().child(text(done, "title")))
                                    .child(line().child(text(done, "text"))),
                            ),
                    )
                    .into_any_element(),
            );
        }

        let mut answers: Vec<AnyElement> = Vec::new();
        for (name, label) in [("answer", "Done"), ("notNow", "Not now")] {
            let action = card[name].clone();
            if !action.is_object() {
                continue;
            }
            answers.push(
                self.connect_button(
                    format!("connect-{place}-{name}:{key}"),
                    label,
                    name == "answer",
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(action.clone(), cx);
                }))
                .into_any_element(),
            );
        }
        let why = div()
            .flex()
            .items_start()
            .gap(px(8.0 * s))
            .child(line().flex_1().child(text(card, "why")))
            .children(answers);

        let account = text(card, "account");
        let account = (!account.is_empty()).then(|| {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0 * s))
                .px(px(9.0 * s))
                .py(px(6.0 * s))
                .rounded(px(7.0 * s))
                .bg(p.foreground.opacity(0.04))
                .border_1()
                .border_color(p.foreground.opacity(0.08))
                .child(self.agent_logo(&json!({ "agentIcon": "claude" }), 14.0 * s, p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(5.0 * s))
                        .child(line().child("Use this account:"))
                        .child(title().child(crate::app::screenshot_mode::masked_string(account))),
                )
        });

        let steps = card["steps"].as_array().cloned().unwrap_or_default();
        let steps = steps.into_iter().enumerate().map(|(index, step)| {
            let state = text(&step, "state");
            let words = text(&step, "text");
            let failed = step["failed"] == true;
            let waiting = step["waiting"] == true;
            let icon = if state == "done" {
                mark("titlebar/circle-check-filled.svg", good)
            } else {
                mark("titlebar/circle.svg", p.card_muted)
            };
            let button = &step["button"];
            let button = button.is_object().then(|| {
                let (url, action) = (text(button, "url"), button["action"].clone());
                self.connect_button(
                    format!("connect-{place}-step:{key}:{index}"),
                    &text(button, "label"),
                    true,
                    p,
                )
                .when(!url.is_empty() || button["onComputer"] == true, |el| {
                    el.child(
                        svg()
                            .path("titlebar/external-link.svg")
                            .flex_shrink_0()
                            .size(px(11.0 * s))
                            .text_color(p.strengthened(p.prose)),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !url.is_empty() {
                        crate::app::link_menu::open_link_in_default_browser(&url);
                    }
                    this.invoke(action.clone(), cx);
                }))
            });
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(8.0 * s))
                .when(state == "later", |el| el.opacity(0.5))
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap_x(px(10.0 * s))
                        .gap_y(px(6.0 * s))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(WORDS_MIN * s))
                                .child(title().child(text(&step, "title")))
                                .when(!words.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .flex()
                                            .items_start()
                                            .gap(px(7.0 * s))
                                            .when(waiting, |el| {
                                                el.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .mt(px((LINE - 8.0) / 2.0 * s))
                                                        .size(px(8.0 * s))
                                                        .rounded_full()
                                                        .bg(gpui::rgb(WAITING)),
                                                )
                                            })
                                            .child(
                                                line()
                                                    .flex_1()
                                                    .when(failed, |el| {
                                                        el.text_color(gpui::rgb(FAILED))
                                                    })
                                                    .child(words),
                                            ),
                                    )
                                }),
                        )
                        .children(button),
                )
        });
        Some(
            frame
                .child(why)
                .children(account)
                .children(steps)
                .into_any_element(),
        )
    }

    /// A button of the card: with the strip's neutral fill, or quiet.
    fn connect_button(
        &self,
        id: String,
        label: &str,
        filled: bool,
        p: &ChatAppearance,
    ) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        div()
            .id(gpui::SharedString::from(id))
            .role(gpui::Role::Button)
            .chat_cursor_pointer()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .px(px(if filled { 10.0 } else { 6.0 } * s))
            .py(px(3.0 * s))
            .rounded(px(6.0 * s))
            .text_size(px(12.0 * s))
            .line_height(px(17.0 * s))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .when(filled, |el| {
                el.bg(p.foreground.opacity(0.08))
                    .border_1()
                    .border_color(p.foreground.opacity(0.14))
                    .text_color(p.strengthened(p.prose))
                    .hover(|style| style.bg(p.foreground.opacity(0.14)))
            })
            .when(!filled, |el| {
                el.text_color(p.card_muted).hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.07))
                        .text_color(p.foreground)
                })
            })
            .child(label.to_string())
    }
}
