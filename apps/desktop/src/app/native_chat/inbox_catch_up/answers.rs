//! An ask's answers in Catch up: a numbered list right above the bar, each answered by its number
//! key too, and what an approval asks inside the card.
//!
//! CDXC:Coordinators 2026-12-23 DECISION:
//! User, on the Catch up page, picked "Number keys" (1 to 4 answer; the number stands in front of
//! each answer, not on the bar) and "Allow inside" (a thread's approval is answered here, its
//! command shown, without opening the thread).
use super::super::ask_card::{RECOMMENDED_STAR_ROOM, recommended_corner_star};
use super::super::suggestion_queue::queue_answer_icon;
use super::low_room::{
    AnswerWords, answer_lines, answers_per_line, key_over, short_answers_per_line,
};
use super::*;
use ghostex_gx_chat_core::extras::suggestion_queue::in_card_order;

/// The answers' gap, and what of an answer is not its words: its number, its gaps and its edges.
const GAP: f32 = 6.0;
const AROUND_WORDS: f32 = 52.0;
const MORE_SIZE: f32 = 12.5;
/// The icon in front of a suggestion's answers, and what it takes with its gap.
const ICON_SIZE: f32 = 18.0;
const ICON_ROOM: f32 = ICON_SIZE + 10.0;

/// Which of the four number keys (Settings > Hotkeys) an answer's place has.
const HOTKEYS: [&str; 4] = [
    "catchUpAnswer1",
    "catchUpAnswer2",
    "catchUpAnswer3",
    "catchUpAnswer4",
];

/// The numbered answers of what is on screen: an ask's, Approve on what is for review, and on the
/// last card the Catch up that is left.
///
/// A suggestion's Comment + queue is among them: `comment` is its box
/// (gx-chat-core `extras::suggestion_queue::comment`), where the others have a `command`.
pub(super) fn of(value: &Value) -> Value {
    let mut answers = match value["phase"].as_str() {
        Some("status") => value["card"]["answers"].clone(),
        Some("ask") => value["ask"]["answers"].clone(),
        Some("end") => value["end"]["answers"].clone(),
        _ => Value::Null,
    };
    let comment = &value["ask"]["comment"];
    if value["phase"] == "ask"
        && comment.is_object()
        && let Some(list) = answers.as_array_mut()
    {
        let comment = json!({
            "label": comment["label"],
            "comment": comment,
            "busy": value["ask"]["row"]["busy"],
        });
        *list = in_card_order(std::mem::take(list), Some(comment));
    }
    answers
}

/// The answer the pressed number key stands for.
pub(in crate::app::native_chat) fn by_hotkey(answers: &Value, hotkey: &str) -> Option<Value> {
    let place = HOTKEYS.iter().position(|id| *id == hotkey)?;
    answers
        .get(place)
        .filter(|answer| answer["busy"] != true)
        .filter(|answer| answer["command"].is_object() || answer["comment"].is_object())
        .cloned()
}

/// The key that gives the answer at `index`, as Settings > Hotkeys binds it.
pub(in crate::app::native_chat) fn key_of(index: usize) -> String {
    HOTKEYS
        .get(index)
        .map(|id| bound_key(id))
        .unwrap_or_default()
}

/// An approval's title in the card, its hidden characters marked as its card in the chat marks them.
pub(in crate::app::native_chat) fn approval_head(
    card: &Value,
    size: f32,
    line: f32,
    p: &ChatAppearance,
) -> Option<gpui::Div> {
    let s = p.scale;
    card.is_object().then(|| {
        div()
            .pb(px(6.0 * s))
            .text_size(px(size * s))
            .line_height(px(line * s))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.foreground)
            .child(super::super::approval_text::render_inline(
                &card["titleDisplay"],
                &text(card, "title"),
                p,
            ))
    })
}

impl NativeChatView {
    /// What a thread asks to be allowed, as its card in the chat draws it: the path, the command
    /// with Show all, the reason and a refusal's words. Its answers are the numbered list.
    pub(in crate::app::native_chat) fn catch_up_approval(
        &self,
        card: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !card.is_object() {
            return None;
        }
        let s = p.scale;
        let mut body = self.relayed_card_body(card, "catch-up", p, cx);
        if Self::has_autopilot_line(&card["autopilot"]) {
            body.extend(self.autopilot_card_line(
                &format!("relay:catch-up:{}", text(card, "key")),
                &card["autopilot"],
                Vec::new(),
                p,
                cx,
            ));
        }
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.0 * s))
                .children(body)
                .into_any_element(),
        )
    }

    /// The answers, one per row, or side by side when they are short or the window is low: its number, its words and what
    /// picking it means. `room` is what they have together with the card, `most` the tallest they
    /// get before they scroll.
    pub(super) fn catch_up_answers(
        &self,
        answers: &Value,
        room: gpui::Size<gpui::Pixels>,
        most: gpui::Pixels,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let answers = answers.as_array()?;
        if answers.is_empty() {
            return None;
        }
        let s = p.scale;
        let fills = p.neutral_button_fills();
        let words = |answer: &Value| {
            if queue_answer_icon(answer).is_some() {
                let label = ghostex_i18n::tr(&text(answer, "label")).to_string();
                return (label, String::new());
            }
            let label = crate::app::screenshot_mode::masked_string(text(answer, "label"));
            let long = text(answer, "tooltip");
            let mut description = text(answer, "description");
            if description.is_empty() && long != label {
                description = long;
            }
            let description = crate::app::screenshot_mode::masked_string(description);
            (label, description)
        };
        let per_line = {
            let wide = |words: &str, weight: FontWeight, size: f32| {
                super::super::fonts::label_width(words, &p.font, weight, size * s, cx)
            };
            let answers: Vec<AnswerWords> = (answers.iter().enumerate())
                .map(|(index, answer)| {
                    let (label, more) = words(answer);
                    let label = wide(&label, FontWeight::MEDIUM, PROSE_SIZE);
                    let key = HOTKEYS.get(index).map(|id| bound_key(id));
                    let key = crate::hotkey_label::key_cap_label(&key.unwrap_or_default());
                    AnswerWords {
                        label: if answer["recommended"] == true {
                            label + RECOMMENDED_STAR_ROOM * s
                        } else if queue_answer_icon(answer).is_some() {
                            label + ICON_ROOM * s
                        } else {
                            label
                        },
                        more: wide(&more, FontWeight::NORMAL, MORE_SIZE),
                        key: key_over(wide(&key, FontWeight::MEDIUM, 11.0) / s) * s,
                    }
                })
                .collect();
            let column = f32::from(room.width).min((COLUMN_WIDTH + 100.0) * s) - 48.0 * s;
            let fit = match self.look().low {
                true => answers_per_line,
                false => short_answers_per_line,
            };
            fit(&answers, column, GAP * s, AROUND_WORDS * s)
        };
        let beside = per_line > 1;
        let rows: Vec<AnyElement> = answers
            .iter()
            .enumerate()
            .map(|(index, answer)| {
                let (label, description) = words(answer);
                let key = HOTKEYS
                    .get(index)
                    .map(|id| bound_key(id))
                    .unwrap_or_default();
                let recommended = answer["recommended"] == true;
                let busy = answer["busy"] == true;
                let comment = answer["comment"].clone();
                let icon = queue_answer_icon(answer);
                let queues = icon.is_some();
                let command = answer["command"].clone();
                div()
                    .id(("inbox-catch-up-answer", index))
                    .role(gpui::Role::Button)
                    .aria_label(if recommended {
                        format!("{label}, Recommended")
                    } else {
                        label.clone()
                    })
                    .map(|row| match beside {
                        true => row.flex_1().min_w_0(),
                        false => row.w_full().flex_shrink_0(),
                    })
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(10.0 * s))
                    .px(px(10.0 * s))
                    .py(px(8.0 * s))
                    .rounded(px(10.0 * s))
                    .border_1()
                    .text_color(p.foreground)
                    .chat_filled(fills, true)
                    .chat_cursor_pointer()
                    .when(busy, |row| row.opacity(0.5))
                    .when(!key.is_empty(), |row| row.child(key_cap(&key, p)))
                    .when_some(icon, |row, icon| {
                        row.justify_center()
                            .child(
                                gpui::svg()
                                    .path(icon)
                                    .flex_shrink_0()
                                    .size(px(ICON_SIZE * s))
                                    .my(px(1.5 * s))
                                    .text_color(p.foreground),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(label.clone()),
                            )
                    })
                    .when(!queues, |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(recommended, |words| words.pr(px(RECOMMENDED_STAR_ROOM * s)))
                                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                                .when(!description.is_empty(), |words| {
                                    words.child(
                                        div()
                                            .text_size(px(MORE_SIZE * s))
                                            .line_height(px(18.0 * s))
                                            .text_color(p.card_muted)
                                            .child(description),
                                    )
                                }),
                        )
                    })
                    .when(recommended && !queues, |row| {
                        row.child(recommended_corner_star(s, p.foreground))
                            .tooltip(|window, cx| {
                                crate::app::screenshot_mode::tooltip("Recommended")
                                    .build(window, cx)
                            })
                    })
                    .on_click(cx.listener(move |this, event, window, cx| {
                        cx.stop_propagation();
                        if busy || !this.look().settled() {
                            return;
                        }
                        if comment.is_object() {
                            Self::opens_comment(&comment)(this, event, window, cx);
                        } else {
                            this.invoke(command.clone(), cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let list = div().child(
            middle_column(s)
                .pt(px(GAP * s))
                .pb(px(2.0 * s))
                .flex()
                .flex_col()
                .gap(px(GAP * s))
                .children(answer_lines(rows, per_line, px(GAP * s))),
        );
        // Many answers scroll in their own room, so the text above keeps most of the card.
        Some(self.catch_up_answers_room(list, 4.0, most, p, cx))
    }
}
