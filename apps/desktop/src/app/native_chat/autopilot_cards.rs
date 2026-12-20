//! Autopilot in the chat (gx-chat-core `extras/autopilot_card.rs`, `transcript/autopilot_runs.rs`):
//! the line at the bottom of the card it is looking at, with "Leave it", and the
//! "Autopilot did 3 things" card, one line that opens to a row each (a plane for what it did, a
//! block for what it declined or left for the user) and "Turn off for this chat" / "Open
//! Autopilot log". This file owns only their GPUI layout.

use super::cards::{SINGLE_LINE_CARD, card_hover_fill};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;

/// A row's glyph: the plane for what Autopilot did, the block for what it declined or left.
fn row_icon(icon: &str) -> &'static str {
    if icon == "block" {
        "titlebar/ban.svg"
    } else {
        "titlebar/plane.svg"
    }
}

impl NativeChatView {
    /// A quiet button of these cards: the card's muted text on the neutral hover, never accent.
    fn autopilot_quiet_button(
        &self,
        id: String,
        label: &str,
        command: Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        div()
            .id(SharedString::from(id))
            .role(gpui::Role::Button)
            .aria_label(label.to_string())
            .flex_shrink_0()
            .px(px(8.0 * s))
            .py(px(3.0 * s))
            .rounded(px(6.0 * s))
            .bg(p.foreground.opacity(if p.light { 0.05 } else { 0.06 }))
            .text_size(px(12.5 * s))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.foreground.opacity(0.85))
            .whitespace_nowrap()
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(if p.light { 0.09 } else { 0.11 })))
            .child(label.to_string())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.handle_action(
                    &super::actions::NativeChatAction {
                        command: command.clone(),
                    },
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }

    /// Whether Autopilot has a line for this card (`{ text, leave }`).
    pub(super) fn has_autopilot_line(line: &Value) -> bool {
        !text(line, "text").is_empty()
    }

    /// Autopilot's line at the bottom of the card it is looking at (`{ text, leave }`), with the
    /// card's own `buttons` after "Leave it" on its right end, or nothing when it says nothing
    /// about this card. Long words wrap on the left while the buttons stay together on the right;
    /// on a card too narrow for both, the buttons drop under the words, still one right-aligned
    /// row.
    ///
    /// CDXC:Autopilot 2026-12-05 DECISION:
    /// User, of the cards with Autopilot's line (round 3, their pictures of the won't-run card and the relayed card: "these are ugly"): the card's buttons go on the Autopilot line's row, right aligned, `[plane  Autopilot is asking its supervisor.  ...  Leave it  Allow  Deny]`, with no separate row of Allow / Deny under the line. The phone matches where its card has buttons (AutopilotLine.tsx).
    pub(super) fn autopilot_card_line(
        &self,
        scope: &str,
        line: &Value,
        buttons: Vec<AnyElement>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let words = text(line, "text");
        if words.is_empty() {
            return None;
        }
        let s = p.scale;
        let leave = line["leave"].is_object().then(|| {
            let id = format!("autopilot-leave:{scope}");
            let label = text(&line["leave"], "label");
            let command = line["leave"]["command"].clone();
            if buttons.is_empty() {
                return self.autopilot_quiet_button(id, &label, command, p, cx);
            }
            // Beside the card's own buttons it wears their shape, so the row reads as one.
            self.tone_button(
                SharedString::from(id),
                &label,
                None,
                super::tone_card::ToneButton::Secondary,
                None,
                false,
                p,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.handle_action(
                    &super::actions::NativeChatAction {
                        command: command.clone(),
                    },
                    window,
                    cx,
                );
            }))
            .into_any_element()
        });
        let actions: Vec<AnyElement> = leave.into_iter().chain(buttons).collect();
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(12.0 * s))
                .gap_y(px(6.0 * s))
                .pt(px(6.0 * s))
                .child(
                    // Its least room before the buttons drop under it.
                    div()
                        .flex_grow(1.0)
                        .flex_shrink(1.0)
                        .flex_basis(px(200.0 * s))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0 * s))
                        .child(
                            gpui::svg()
                                .path("titlebar/plane.svg")
                                .size(px(13.0 * s))
                                .flex_shrink_0()
                                .text_color(p.card_muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(px(12.5 * s))
                                .text_color(p.card_muted)
                                .child(words),
                        ),
                )
                .when(!actions.is_empty(), |row| {
                    // One row at the right end, never wider than the card: many long choices
                    // (a relayed card's) wrap onto more rows, still right aligned.
                    row.child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .ml_auto()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .items_center()
                            .gap(px(6.0 * s))
                            .children(actions),
                    )
                })
                .into_any_element(),
        )
    }

    /// The "Autopilot did 3 things" card: the one-line card's shape (no chevron, the whole line
    /// opens it, the time muted on the right), opening to a row each and its two actions.
    pub(super) fn autopilot_run_card(
        &self,
        id: &str,
        card: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let shape = &*SINGLE_LINE_CARD;
        let key = format!("autopilot-run:{id}");
        let expanded = self.expanded.contains(&key);
        let motion = self.disclosure_frame(&key, expanded, cx);
        let rows: Vec<Value> = card["rows"].as_array().cloned().unwrap_or_default();
        // One action wears its own glyph; a run of them the plane.
        let glyph = match rows.as_slice() {
            [one] => row_icon(&text(one, "icon")),
            _ => "titlebar/plane.svg",
        };
        let time = text(card, "time");
        let hover = card_hover_fill(p);
        let toggle = key.clone();
        let header = div()
            .id(SharedString::from(format!("{key}:row")))
            .h(px(shape.header_height(s)))
            .flex_shrink_0()
            .px(px(shape.padding_x * s))
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .min_w_0()
            .child(shape.tile(glyph, p))
            .child(
                shape
                    .title(div().flex_1().min_w_0().truncate(), p)
                    .text_color(p.foreground)
                    .child(text(card, "title")),
            )
            .when(!time.is_empty(), |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME * s))
                        .text_color(p.muted)
                        .child(time),
                )
            })
            .role(gpui::Role::Button)
            .aria_label(text(card, "title"))
            .aria_expanded(expanded)
            .chat_cursor_pointer()
            .map(|header| super::cards::header_corners(header, p))
            .hover(move |style| style.bg(hover))
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    this.toggle_marker_disclosure(toggle.clone(), expanded, row, cx)
                })
            });
        let opened = (expanded || motion.is_some()).then(|| {
            let detail = |label: &str, words: String| {
                (!words.is_empty()).then(|| {
                    div()
                        .flex()
                        .gap(px(6.0 * s))
                        .min_w_0()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(52.0 * s))
                                .text_color(p.muted)
                                .child(label.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_color(p.card_muted)
                                .child(words),
                        )
                })
            };
            let list = rows.iter().map(|row| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0 * s))
                    .min_w_0()
                    .child(
                        gpui::svg()
                            .path(row_icon(&text(row, "icon")))
                            .size(px(15.0 * s))
                            .mt(px(2.0 * s))
                            .flex_shrink_0()
                            .text_color(p.card_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0 * s))
                            .text_size(px(12.5 * s))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0 * s))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.5 * s))
                                            .text_color(p.foreground)
                                            .child(text(row, "title")),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(
                                                crate::app::window::native_modal_kit::UI_TEXT_TIME
                                                    * s,
                                            ))
                                            .text_color(p.muted)
                                            .child(text(row, "time")),
                                    ),
                            )
                            .children(detail("Asked", text(row, "asked")))
                            .children(detail("Answer", text(row, "answer")))
                            .children(detail("Why", text(row, "why"))),
                    )
            });
            let actions = card["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|action| {
                    self.autopilot_quiet_button(
                        format!("{key}:{}", text(action, "id")),
                        &text(action, "label"),
                        action["command"].clone(),
                        p,
                        cx,
                    )
                })
                .collect::<Vec<_>>();
            let body = div()
                .px(px(12.0 * s))
                .pt(px(10.0 * s))
                .pb(px(10.0 * s))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(12.0 * s))
                .children(list)
                .when(!actions.is_empty(), |body| {
                    body.child(div().flex().flex_wrap().gap(px(6.0 * s)).children(actions))
                })
                .into_any_element();
            let body = self.card_fold_body(&key, body, p, cx);
            self.disclosure_body_motion(&key, motion, 0.0, body)
        });
        shape
            .shell(div(), p)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .child(header)
            .children(opened)
            .into_any_element()
    }
}
