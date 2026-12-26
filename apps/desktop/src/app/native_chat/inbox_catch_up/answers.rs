//! An ask's answers in Catch up: a numbered list right above the bar, each answered by its number
//! key too, and what an approval asks inside the card.
//!
//! CDXC:Coordinators 2026-12-23 DECISION:
//! User, on the Catch up page, picked "Number keys" (1 to 4 answer; the number stands in front of
//! each answer, not on the bar) and "Allow inside" (a thread's approval is answered here, its
//! command shown, without opening the thread).
use super::*;

/// Which of the four number keys (Settings > Hotkeys) an answer's place has.
const HOTKEYS: [&str; 4] = [
    "catchUpAnswer1",
    "catchUpAnswer2",
    "catchUpAnswer3",
    "catchUpAnswer4",
];

/// The answer the pressed number key stands for.
pub(super) fn by_hotkey(answers: &Value, hotkey: &str) -> Option<Value> {
    let place = HOTKEYS.iter().position(|id| *id == hotkey)?;
    answers
        .get(place)
        .filter(|answer| answer["busy"] != true && answer["command"].is_object())
        .cloned()
}

/// An approval's title in the card, its hidden characters marked as its card in the chat marks them.
pub(super) fn approval_head(card: &Value, p: &ChatAppearance) -> Option<gpui::Div> {
    let s = p.scale;
    card.is_object().then(|| {
        div()
            .pb(px(6.0 * s))
            .text_size(px(super::super::dock_row_card::CATCH_UP_TITLE_SIZE * s))
            .line_height(px(super::super::dock_row_card::CATCH_UP_TITLE_LINE * s))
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
    pub(super) fn catch_up_approval(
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

    /// The answers, one per row: its number, its words and what picking it means.
    pub(super) fn catch_up_answers(
        &self,
        ask: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let answers = ask["answers"].as_array()?;
        if answers.is_empty() {
            return None;
        }
        let s = p.scale;
        let fills = p.neutral_button_fills();
        let beside = self.look().low && low_room::trial() == 2 && answers.len() <= 3;
        let rows: Vec<AnyElement> = answers
            .iter()
            .enumerate()
            .map(|(index, answer)| {
                let label = crate::app::screenshot_mode::masked_string(text(answer, "label"));
                let long = text(answer, "tooltip");
                let mut description = text(answer, "description");
                if description.is_empty() && long != label {
                    description = long;
                }
                let description = crate::app::screenshot_mode::masked_string(description);
                let key = HOTKEYS
                    .get(index)
                    .map(|id| bound_key(id))
                    .unwrap_or_default();
                let recommended = answer["recommended"] == true;
                let busy = answer["busy"] == true;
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
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::MEDIUM).child(label))
                            .when(!description.is_empty(), |words| {
                                words.child(
                                    div()
                                        .text_size(px(12.5 * s))
                                        .line_height(px(18.0 * s))
                                        .text_color(p.card_muted)
                                        .child(description),
                                )
                            }),
                    )
                    .when(recommended, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5 * s))
                                .text_color(p.card_muted)
                                .child("Recommended"),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !busy {
                            this.invoke(command.clone(), cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        // Many answers scroll in their own room, so the text above keeps most of the card.
        Some(
            div()
                .id("inbox-catch-up-answers")
                .w_full()
                .flex_shrink_0()
                .max_h(px(300.0 * s))
                .overflow_y_scroll()
                .child(
                    middle_column(s)
                        .pt(px(6.0 * s))
                        .pb(px(2.0 * s))
                        .flex()
                        .when(!beside, |column| column.flex_col())
                        .gap(px(6.0 * s))
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}
