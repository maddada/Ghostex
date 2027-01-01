//! The answers a reader sent from an agent's HTML page, drawn as a card instead of the JSON message
//! gxserver typed into the session (`pageAnswers`, packages/gx-chat-core/src/transcript/page_answers.rs).
//!
//! CDXC:SessionChat 2026-10-11 SEE-ALSO:
//! The phone draws the same card in apps/mobile/app/src/chat/native/transcript/PageAnswersCard.tsx; the page's own card reads Answered in visual.rs. Change them together.

use super::ask_card::{AskBodyMotion, RECEIPT_QUESTION_LINE, answer_aside, single_line_press_head};
use super::cards::SINGLE_LINE_CARD;
use super::link_words::LinkWords;
use super::startup_delivery::{DeliveryNote, NoteAction};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Hsla, IntoElement, ParentElement as _, Styled as _, div, px, rgb, svg,
};
use gpui::{InteractiveElement as _, SharedString, StatefulInteractiveElement as _};
use gpui_component::tooltip::ManagedTooltipExt as _;
use serde_json::{Value, json};

/// About two lines of a note at the card's usual width: a longer note folds to two lines with More.
const NOTE_TWO_LINES: usize = 200;

/// The one-line cards' question tile with its green check: these answers were sent.
fn answered_tile(p: &ChatAppearance) -> AnyElement {
    let shape = &*SINGLE_LINE_CARD;
    shape
        .tile(super::ask_card::QUESTION_GLYPH, p)
        .child(shape.check_badge(p))
        .into_any_element()
}

/// Tile for outside visitor answers received via a shared Live page link: clearly distinguished
/// from the user's own answers with an emerald person glyph.
fn outside_answered_tile(p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let green = answered_color(p);
    let size = SINGLE_LINE_CARD.tile_size() * s;
    div()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(6.0 * s))
        .bg(green.opacity(if p.light { 0.14 } else { 0.18 }))
        .border_1()
        .border_color(green.opacity(0.32))
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .path("titlebar/user.svg")
                .size(px(SINGLE_LINE_CARD.glyph_size() * s))
                .text_color(green),
        )
        .into_any_element()
}

/// A row's picks, one line each after a muted check, in two columns from four picks on.
fn answer_checks(labels: Vec<String>, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let two = labels.len() >= 4;
    div()
        .flex()
        .flex_wrap()
        .gap_y(px(3.0 * s))
        .mt(px(1.0 * s))
        .w_full()
        .min_w_0()
        .children(labels.into_iter().map(|label| {
            div()
                .flex()
                .items_start()
                .gap(px(8.0 * s))
                .min_w_0()
                .map(|line| {
                    if two {
                        line.w(gpui::relative(0.5)).pr(px(9.0 * s))
                    } else {
                        line.w_full()
                    }
                })
                .child(answer_glyph("titlebar/check.svg", p))
                .child(answer_words(label, p))
        }))
        .into_any_element()
}

/// The small muted mark before a pick, typed words or a note, set on the first line of its text.
fn answer_glyph(path: &'static str, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    svg()
        .path(path)
        .flex_shrink_0()
        .mt(px(3.0 * s))
        .size(px(13.0 * s))
        .text_color(p.muted)
        .into_any_element()
}

/// An answer's words in the foreground's medium type, wrapping beside its mark.
fn answer_words(words: String, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(13.5 * s))
        .line_height(px(19.0 * s))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(p.foreground)
        .child(words)
        .into_any_element()
}

/// A question's tooltip: its tag, then the whole question.
fn question_hint(tag: &str, label: &str) -> SharedString {
    if tag.is_empty() {
        label.to_string().into()
    } else {
        format!("{tag} \u{b7} {label}").into()
    }
}

/// The green the chat's charts use for good news, which also marks an answered page.
pub(super) fn answered_color(p: &ChatAppearance) -> Hsla {
    rgb(if p.light { 0x059669 } else { 0x34d399 }).into()
}

/// Yellow warning accent used to badge Autopilot-submitted answers in the chat.
fn autopilot_badge_color(p: &ChatAppearance) -> Hsla {
    rgb(if p.light { 0xca8a04 } else { 0xfacc15 }).into()
}

/// Readable label text for the yellow Autopilot badge.
fn autopilot_badge_text(p: &ChatAppearance) -> Hsla {
    rgb(if p.light { 0x854d0e } else { 0xfef08a }).into()
}

/// Pill badge shown on cards whose answers came from Ghostex Autopilot (`source="autopilot"`).
fn autopilot_badge(p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let accent = autopilot_badge_color(p);
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(8.0 * s))
        .py(px(1.5 * s))
        .rounded_full()
        .border(px(s))
        .border_color(accent.opacity(if p.light { 0.48 } else { 0.45 }))
        .bg(accent.opacity(if p.light { 0.16 } else { 0.14 }))
        .text_size(px(11.5 * s))
        .line_height(px(16.0 * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(autopilot_badge_text(p))
        .child("Answered by Autopilot")
        .into_any_element()
}

impl NativeChatView {
    /// The reader's answers card is the very next row after this form or page, so its own Answered
    /// line is left out (gx-chat-core `transcript/page_answers.rs` `answers_below`, Q2995).
    pub(super) fn answers_right_below(&self, id: &str) -> bool {
        self.snapshot["answersBelow"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|known| known == id))
    }

    /// CDXC:SessionChat 2026-10-12 DECISION: User, on the answer card under an answered form: "please make sure the selected answer doesn't have that green thing around it, make it more simple should just say the answer and question there with bit different color/fontweight etc (like we have in other cards) but no background behind the answer like you're showing / also plase remove "1 answer" no need for it". The card keeps its green check tile and numbered rows; each answer is plain foreground text at medium weight under its muted question, with no chip, border or fill, and the head has no answer count. Supersedes the 2026-10-11 green answer chips on this card. The agent's own question receipts (question_exchange.rs) take the same plain answer (`plain_answer`, ask_card.rs).
    ///
    /// CDXC:SessionChat 2026-11-13 DECISION:
    /// User: "when I send answers please make them collapsed by default, and if I expand I don't like seeing the same text twice ('You answered "Settings: which section..."' and then the title again). Do better than this", then picked from ~/.local/share/agent-work/Ghostex/sent-answers/sent-answers.html: Q2990 A (tagged list), Q2991 (the link back to the page on the folded line), Q2992 (skipped questions on one line), Q2993 (a long note shows 2 lines, then More), Q2994 (each question one line beside its tag), Q2996 (several picks joined with commas), Q2997 (Quiet View keeps its line; the card it opens does not repeat it). The card is one 44px line, folded by default everywhere: the answered question tile, the page's or form's name (no "You answered"), the count ("3 answered · 1 skipped", gx-chat-core `answers_summary`) and, for a page, a button that opens it again. Opened, each question shows once: its tag (a number for answers sent before tags were carried) and its question on one line (the whole of it on hover), the answer under it, its note under that. Skipped questions share one line at the end. Under Quiet View's own line the card opens straight onto its rows (`body_only`). Supersedes the 2026-10-11 card that never folded and the numbered tiles. The phone matches (PageAnswersCard.tsx).
    ///
    /// `delivery` is the echo's `startupDelivery` while the answers have not reached the
    /// transcript yet (gx-chat-core `session/answer_echoes.rs`): the card shows its spinner, or
    /// the delivery's error with Retry and Remove, under its line whether or not it is open.
    pub(super) fn page_answers_card(
        &self,
        row_id: &str,
        occurrence: usize,
        answers: &Value,
        delivery: &Value,
        body_only: bool,
        default_open: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let page_id = text(answers, "pageId");
        // `by`: someone else's answers (a Ghostex Collab guest's, held for the owner).
        let by = text(answers, "by");
        let key = format!("answers-card:{row_id}:{occurrence}:{page_id}:{by}");
        let open = body_only || self.is_expanded(&key, default_open);
        let motion = (!body_only)
            .then(|| self.disclosure_frame(&key, open, cx))
            .flatten();
        let rows =
            (open || motion.is_some()).then(|| self.answers_rows(answers, &key, !body_only, p, cx));
        let note = delivery
            .is_object()
            .then(|| self.answers_delivery(&key, delivery, p, cx));
        let outside = answers["outside"] == true;
        let autopilot = answers["autopilot"] == true;
        if body_only {
            let body = div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .pt(px(4.0 * p.scale))
                .children(rows)
                .children(note)
                .into_any_element();
            let card = self.lined_ask_card(div().into_any_element(), Some(body), p);
            return if outside || autopilot {
                let accent = if outside {
                    answered_color(p)
                } else {
                    autopilot_badge_color(p)
                };
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.0 * p.scale))
                    .border_l(px(2.5 * p.scale))
                    .border_color(accent.opacity(if outside { 0.55 } else { 0.7 }))
                    .child(card)
                    .into_any_element()
            } else {
                card
            };
        }
        let head = self.answers_head(answers, &key, open, default_open, motion.is_some(), p, cx);
        let body = match (rows, note) {
            (None, None) => None,
            (rows, note) => Some(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .children(rows)
                    .children(note)
                    .into_any_element(),
            ),
        };
        let close_key = key.clone();
        let row = self.current_disclosure_row();
        let card = self.single_line_ask_card(
            head,
            body,
            Some(AskBodyMotion {
                key: &key,
                frame: motion,
            }),
            std::rc::Rc::new(move |this, cx| {
                this.toggle_marker_disclosure(close_key.clone(), true, row, cx)
            }),
            p,
            cx,
        );
        if outside || autopilot {
            let accent = if outside {
                answered_color(p)
            } else {
                autopilot_badge_color(p)
            };
            div()
                .w_full()
                .min_w_0()
                .rounded(px(10.0 * p.scale))
                .border_l(px(2.5 * p.scale))
                .border_color(accent.opacity(if outside { 0.55 } else { 0.7 }))
                .child(card)
                .into_any_element()
        } else {
            card
        }
    }

    /// The folded line: the answered tile, the name, the count and, for a page, its open button.
    /// A press anywhere else opens or folds the card.
    fn answers_head(
        &self,
        answers: &Value,
        key: &str,
        open: bool,
        default_open: bool,
        moving: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let shape = &*SINGLE_LINE_CARD;
        let outside = answers["outside"] == true;
        let autopilot = answers["autopilot"] == true;
        let by = text(answers, "by");
        let summary = text(answers, "summary");
        let head_label = text(answers, "headLabel");
        let title_text = if outside && !head_label.is_empty() {
            head_label
        } else {
            text(answers, "title")
        };
        let count = if outside || autopilot {
            summary
        } else {
            match (by.is_empty(), summary.is_empty()) {
                (true, _) => summary,
                (false, true) => by.clone(),
                (false, false) => format!("{by} \u{b7} {summary}"),
            }
        };
        let time = text(answers, "answeredTime");
        let count = match (time.is_empty(), count.is_empty()) {
            (true, _) => count,
            (false, true) => time,
            (false, false) => format!("{time} \u{b7} {count}"),
        };
        let mut trailing: Vec<AnyElement> = Vec::new();
        if autopilot {
            trailing.push(autopilot_badge(p));
        }
        if !count.is_empty() {
            trailing.push(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(12.5 * s))
                    .line_height(px(18.0 * s))
                    .text_color(p.muted)
                    .child(count)
                    .into_any_element(),
            );
        }
        if answers["page"].is_object() {
            trailing.push(self.answers_open_page(&answers["page"], key, false, p, cx));
        }
        let head = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(10.0 * s))
            .w_full()
            .min_w_0()
            .h(px(shape.header_height(s)))
            .px(px(shape.padding_x * s))
            .child(if outside {
                outside_answered_tile(p)
            } else {
                answered_tile(p)
            })
            .child(
                shape
                    .title(div().flex_1().min_w_0().truncate(), p)
                    .text_color(p.foreground)
                    .child(title_text),
            )
            .children(trailing);
        let toggle_key = key.to_string();
        let toggle_label: &'static str = if outside {
            if open {
                "Hide shared-link answers"
            } else {
                "Show shared-link answers"
            }
        } else if autopilot {
            if open {
                "Hide Autopilot answers"
            } else {
                "Show Autopilot answers"
            }
        } else if open {
            "Hide your answers"
        } else {
            "Show your answers"
        };
        single_line_press_head(
            head,
            SharedString::from(format!("{key}:head")),
            toggle_label,
            open || moving,
            p,
        )
        .on_click({
            let row = self.current_disclosure_row();
            cx.listener(move |this, _, _, cx| {
                let open = this.is_expanded(&toggle_key, default_open);
                this.toggle_marker_disclosure(toggle_key.clone(), open, row, cx)
            })
        })
        .into_any_element()
    }

    /// The small button at the folded line's end that opens the page again, where Settings > Chat >
    /// Open Ghostex pages in says (the page card's own Open, page_card.rs); `compact` beside Quiet
    /// View's answers line.
    pub(super) fn answers_open_page(
        &self,
        page: &Value,
        key: &str,
        compact: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let (box_size, glyph) = if compact { (20.0, 13.0) } else { (26.0, 15.0) };
        let url = text(page, "url");
        let title = text(page, "title");
        let file = page["file"].clone();
        let hover = super::cards::card_hover_fill(p);
        div()
            .id(SharedString::from(format!("{key}:open-page")))
            .flex_shrink_0()
            .size(px(box_size * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(if compact { 5.0 } else { 7.0 } * s))
            .role(gpui::Role::Button)
            .aria_label("Open the page")
            .chat_cursor_pointer()
            .text_color(p.muted)
            .hover(move |style| style.bg(hover).text_color(p.foreground))
            .child(
                svg()
                    .path("titlebar/arrow-up-right.svg")
                    .size(px(glyph * s))
                    .text_color(p.muted),
            )
            .managed_tooltip_with(
                Some(gpui_component::Placement::Top),
                Some(super::ask_card::QUICK_TOOLTIP_DELAY),
                |window, cx| {
                    crate::app::screenshot_mode::tooltip("Open the page").build(window, cx)
                },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if super::visual_popup::FLOATING_PAGES {
                    cx.emit(super::state::NativeChatEvent::Host(json!({
                        "type": "open",
                        "modal": "visualPage",
                        "url": url,
                        "title": title,
                        "file": file,
                    })));
                } else {
                    this.invoke(
                        json!({"type":"openMarkdownLink","href":url,"external":false}),
                        cx,
                    );
                }
            }))
            .into_any_element()
    }

    /// The opened card's rows: each answered question once (one muted line of question, then each
    /// pick on its own line after a check, or the reader's own words in quotes after a pencil, then
    /// its note after a speech mark), the first `foldAfter` of them before "Show N more", then one
    /// "N skipped" row that opens onto the skipped questions, then the reader's own note last, as on
    /// the page.
    ///
    /// CDXC:SessionChat 2026-12-21 DECISION:
    /// User picked Q2219 B "Checklist" from ~/.local/share/agent-work/Ghostex/answer-receipts-w791/page.html, adding "let's please make it collapsed by default when i answer and not expanded. i don't like when it's expanded and i answered a bunch of questions then it's too large in the transcript". Each pick is a line of its own after a muted check (two columns from four picks); typed words and Other read as the reader's quoted words after a pencil ("Your own answer" under Other's); a note sits under its answer after a speech mark; after four answered questions the rest wait behind "Show N more"; skipped questions fold into "N skipped" and "Your note" comes last. The card stays shut by default, under Quiet View too (gx-chat-core `quiet_view.rs`). Supersedes the 2026-11-17 quiet pills (Q3764 B) and the rule beside each note. The phone matches (PageAnswersCard.tsx).
    fn answers_rows(
        &self,
        answers: &Value,
        key: &str,
        under_title: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let rows: Vec<Value> = answers["rows"].as_array().cloned().unwrap_or_default();
        let more = answers["more"].as_u64().unwrap_or(0) as usize;
        let hairline = p.foreground.opacity(0.05);
        // Under the title, past the tile and its gap; under Quiet View's line there is no tile.
        let indent = if under_title {
            SINGLE_LINE_CARD.tile_size() + 10.0
        } else {
            0.0
        };
        let mut column = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .pl(px(indent * s));
        let mut drawn = 0;
        let row_box = |drawn: usize| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0 * s))
                .w_full()
                .min_w_0()
                .py(px(7.0 * s))
                .when(drawn > 0, |row| row.border_t_1().border_color(hairline))
        };
        let note_label = {
            let label = text(answers, "noteLabel");
            if label.is_empty() {
                "Your note".to_string()
            } else {
                label
            }
        };
        let own_answer_label = {
            let label = text(answers, "ownAnswerLabel");
            if label.is_empty() {
                "Your own answer".to_string()
            } else {
                label
            }
        };
        let answered: Vec<(usize, &Value)> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row["skipped"] != true && row["extra"] != true)
            .collect();
        // Past `foldAfter` answered questions the rest wait behind "Show N more".
        let more_key = format!("{key}:more");
        let more_open = self.is_expanded(&more_key, false);
        let fold_after = answers["foldAfter"]
            .as_u64()
            .map_or(answered.len(), |after| after as usize);
        let folds = answered.len() > fold_after;
        let shown = if folds && !more_open {
            fold_after
        } else {
            answered.len()
        };
        for &(index, row) in answered.iter().take(shown) {
            let question = self.answers_question_line(answers, row, index, p, cx);
            let mut note = text(row, "note");
            // Other's words are the question's note: they are the answer, not a note on it.
            let own = (row["other"] == true && !note.is_empty()).then(|| std::mem::take(&mut note));
            let answer: Option<AnyElement> = match row["picks"].as_array() {
                Some(picks) => {
                    let mut labels: Vec<String> = picks
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    if row["other"] == true && own.is_none() {
                        labels.push("Other".to_string());
                    }
                    (!labels.is_empty()).then(|| answer_checks(labels, p))
                }
                // Typed words read as the reader's own, in quotes after a pencil.
                None => Some(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0 * s))
                        .w_full()
                        .min_w_0()
                        .child(answer_glyph("titlebar/pencil.svg", p))
                        .child(answer_words(
                            format!("\u{201c}{}\u{201d}", text(row, "value")),
                            p,
                        ))
                        .into_any_element(),
                ),
            };
            let own = own.map(|words| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0 * s))
                    .w_full()
                    .min_w_0()
                    .child(answer_glyph("titlebar/pencil.svg", p))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(answer_words(format!("\u{201c}{words}\u{201d}"), p))
                            .child(answer_aside(own_answer_label.clone(), false, p)),
                    )
                    .into_any_element()
            });
            let note = (!note.is_empty())
                .then(|| self.answers_note(note, &format!("{key}:note:{index}"), false, p, cx));
            column = column.child(
                row_box(drawn)
                    .child(question)
                    .children(answer)
                    .children(own)
                    .children(note),
            );
            drawn += 1;
        }
        if folds {
            column = column.child(self.answers_more(
                &more_key,
                more_open,
                answered.len() - fold_after,
                p,
                cx,
            ));
            drawn += 1;
        }
        let skipped: Vec<(usize, &Value)> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row["skipped"] == true)
            .collect();
        if !skipped.is_empty() {
            column = column.child(self.answers_skipped(answers, key, &skipped, drawn > 0, p, cx));
            drawn += 1;
        }
        if more > 0 {
            column = column.child(div().pt(px(4.0 * s)).child(answer_aside(
                format!("and {more} more"),
                false,
                p,
            )));
        }
        // The reader's own notes come last, as on the page itself: what they said about the whole form.
        for (index, row) in rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row["extra"] == true)
        {
            column = column.child(
                row_box(drawn)
                    .child(
                        div()
                            .text_size(px(11.5 * s))
                            .line_height(px(16.0 * s))
                            .text_color(p.muted)
                            .child(note_label.clone()),
                    )
                    .child(self.answers_note(
                        text(row, "value"),
                        &format!("{key}:note:{index}"),
                        true,
                        p,
                        cx,
                    )),
            );
            drawn += 1;
        }
        column.into_any_element()
    }

    /// "Show N more" under the first answered questions, which opens onto the rest (and reads
    /// "Show less" while they show).
    fn answers_more(
        &self,
        fold_key: &str,
        open: bool,
        hidden: usize,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let toggle_key = fold_key.to_string();
        div()
            .id(SharedString::from(format!("{fold_key}:head")))
            .role(gpui::Role::Button)
            .aria_label(if open {
                "Show fewer answers"
            } else {
                "Show the other answers"
            })
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .w_full()
            .min_w_0()
            .py(px(7.0 * s))
            .border_t_1()
            .border_color(p.foreground.opacity(0.05))
            .text_size(px(12.5 * s))
            .line_height(px(18.0 * s))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(p.foreground)
            .chat_cursor_pointer()
            .hover(|style| style.opacity(0.8))
            .child(
                svg()
                    .path(if open {
                        "titlebar/chevron-up.svg"
                    } else {
                        "titlebar/chevron-down.svg"
                    })
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(if open {
                "Show less".to_string()
            } else {
                format!("Show {hidden} more")
            })
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let open = this.is_expanded(&toggle_key, false);
                    this.anchor_disclosure_toggle(
                        &toggle_key,
                        !open,
                        row.map(super::disclosure_anchor::DisclosureScope::Row),
                    );
                    if open {
                        this.expanded.remove(&toggle_key);
                        this.collapsed.insert(toggle_key.clone());
                    } else {
                        this.collapsed.remove(&toggle_key);
                        this.expanded.insert(toggle_key.clone());
                    }
                    cx.notify();
                })
            })
            .into_any_element()
    }

    /// The skipped questions: one "N skipped" row, shut by default, that opens onto one dimmed line
    /// per question, its links kept and the whole question (with its tag) in a tooltip.
    fn answers_skipped(
        &self,
        answers: &Value,
        key: &str,
        skipped: &[(usize, &Value)],
        after_rows: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let fold_key = format!("{key}:skipped");
        let open = self.is_expanded(&fold_key, false);
        let toggle_key = fold_key.clone();
        let label = format!("{} skipped", skipped.len());
        let head = div()
            .id(SharedString::from(format!("{fold_key}:head")))
            .role(gpui::Role::Button)
            .aria_label(if open {
                "Hide the skipped questions"
            } else {
                "Show the skipped questions"
            })
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .w_full()
            .min_w_0()
            .pt(px(7.0 * s))
            .pb(px(if open { 3.0 } else { 7.0 } * s))
            .when(after_rows, |line| {
                line.border_t_1().border_color(p.foreground.opacity(0.05))
            })
            .text_size(px(12.5 * s))
            .line_height(px(18.0 * s))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(move |style| style.text_color(p.foreground))
            .child(
                svg()
                    .path(if open {
                        "titlebar/chevron-down.svg"
                    } else {
                        "titlebar/chevron-right.svg"
                    })
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(label)
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let open = this.is_expanded(&toggle_key, false);
                    this.anchor_disclosure_toggle(
                        &toggle_key,
                        !open,
                        row.map(super::disclosure_anchor::DisclosureScope::Row),
                    );
                    if open {
                        this.expanded.remove(&toggle_key);
                        this.collapsed.insert(toggle_key.clone());
                    } else {
                        this.collapsed.remove(&toggle_key);
                        this.expanded.insert(toggle_key.clone());
                    }
                    cx.notify();
                })
            });
        let mut fold = div().flex().flex_col().w_full().min_w_0().child(head);
        if open {
            let mut list = div().flex().flex_col().w_full().min_w_0().pb(px(4.0 * s));
            for (index, row) in skipped {
                list = list.child(self.answers_skipped_line(answers, row, *index, p, cx));
            }
            fold = fold.child(list);
        }
        fold.into_any_element()
    }

    /// One skipped question, dimmed, on one line; the whole of it and its tag on hover.
    fn answers_skipped_line(
        &self,
        answers: &Value,
        row: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let label = text(row, "label");
        let color = p.muted.opacity(0.75);
        let words: AnyElement = if row["labelRuns"].is_array() {
            self.link_words(
                &format!("answers-skipped:{}:{index}", text(answers, "pageId")),
                LinkWords {
                    plain: label.clone(),
                    runs: &row["labelRuns"],
                    size: 12.5,
                    line_height: 22.0,
                    weight: gpui::FontWeight::NORMAL,
                    color,
                },
                p,
                cx,
            )
        } else {
            div().child(label.clone()).into_any_element()
        };
        let hint = question_hint(&text(row, "tag"), &label);
        div()
            .id(SharedString::from(format!(
                "answers-skipped-line:{}:{index}",
                text(answers, "pageId")
            )))
            .w_full()
            .min_w_0()
            .truncate()
            .text_size(px(12.5 * s))
            .line_height(px(22.0 * s))
            .text_color(color)
            .child(words)
            .managed_tooltip_with(
                Some(gpui_component::Placement::Top),
                Some(super::ask_card::QUICK_TOOLTIP_DELAY),
                move |window, cx| {
                    crate::app::screenshot_mode::tooltip(hint.clone()).build(window, cx)
                },
            )
            .into_any_element()
    }

    /// A row's first line: its question on one line, the whole question and its tag in a tooltip;
    /// a question's links open on a click (`labelRuns`, gx-chat-core questions/form_links.rs).
    fn answers_question_line(
        &self,
        answers: &Value,
        row: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let label = text(row, "label");
        let question: AnyElement = if row["labelRuns"].is_array() {
            self.link_words(
                &format!("answers-question:{}:{index}", text(answers, "pageId")),
                LinkWords {
                    plain: label.clone(),
                    runs: &row["labelRuns"],
                    size: 13.0,
                    line_height: RECEIPT_QUESTION_LINE,
                    weight: gpui::FontWeight::NORMAL,
                    color: p.muted,
                },
                p,
                cx,
            )
        } else {
            div().child(label.clone()).into_any_element()
        };
        let hint = question_hint(&text(row, "tag"), &label);
        div()
            .id(SharedString::from(format!(
                "answers-question-line:{}:{index}",
                text(answers, "pageId")
            )))
            .w_full()
            .min_w_0()
            .truncate()
            .text_size(px(13.0 * s))
            .line_height(px(RECEIPT_QUESTION_LINE * s))
            .text_color(p.muted)
            .child(question)
            .managed_tooltip_with(
                Some(gpui_component::Placement::Top),
                Some(super::ask_card::QUICK_TOOLTIP_DELAY),
                move |window, cx| {
                    crate::app::screenshot_mode::tooltip(hint.clone()).build(window, cx)
                },
            )
            .into_any_element()
    }

    /// A note, two lines until More opens it: muted after a speech mark under its answer, or, for
    /// the reader's own note on the whole form (`lead`), in the foreground's normal type.
    fn answers_note(
        &self,
        note: String,
        key: &str,
        lead: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let open = self.is_expanded(key, false);
        // About two lines of the card's width; a shorter note never needs More.
        let long = note.chars().count() > NOTE_TWO_LINES || note.lines().count() > 2;
        let toggle_key = key.to_string();
        let (size, line) = if lead { (13.0, 19.0) } else { (12.5, 18.0) };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(5.0 * s))
            .w_full()
            .min_w_0()
            .mt(px(if lead { 1.0 } else { 3.0 } * s))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0 * s))
                    .w_full()
                    .min_w_0()
                    .when(!lead, |line| {
                        line.child(answer_glyph("titlebar/message.svg", p))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(size * s))
                            .line_height(px(line * s))
                            .text_color(if lead { p.foreground } else { p.muted })
                            // GPUI clamps only when the text also asks for an ellipsis
                            // (system_cards.rs): `line_clamp` alone left the whole note showing,
                            // so More and Less looked dead.
                            .when(long && !open, |text| text.line_clamp(2).text_ellipsis())
                            .child(note),
                    ),
            )
            .when(long, |column| {
                column.child(
                    div()
                        .id(SharedString::from(format!("{key}:more")))
                        .role(gpui::Role::Button)
                        .aria_label(if open {
                            "Show less"
                        } else {
                            "Show the whole note"
                        })
                        .chat_cursor_pointer()
                        .text_size(px(12.5 * s))
                        .line_height(px(18.0 * s))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.foreground)
                        .hover(|style| style.opacity(0.8))
                        .child(if open { "Less" } else { "More" })
                        .on_click({
                            let row = self.current_disclosure_row();
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                // Anchored like every other disclosure, so the list measures the
                                // card again at its new height.
                                let open = this.is_expanded(&toggle_key, false);
                                this.anchor_disclosure_toggle(
                                    &toggle_key,
                                    !open,
                                    row.map(super::disclosure_anchor::DisclosureScope::Row),
                                );
                                if open {
                                    this.expanded.remove(&toggle_key);
                                    this.collapsed.insert(toggle_key.clone());
                                } else {
                                    this.collapsed.remove(&toggle_key);
                                    this.expanded.insert(toggle_key.clone());
                                }
                                cx.notify();
                            })
                        }),
                )
            })
            .into_any_element()
    }

    /// The bottom-left line of answers on their way: a spinner while the queue holds or types
    /// them, with Remove while they are only held; why they could not be delivered with Retry (the
    /// queue keeps the answers) and Remove; or, once they left the queue and the conversation never
    /// showed them, that fact with Remove and no spinner
    /// (CDXC:SessionChat 2026-10-31 in packages/gx-chat-core/src/session/startup_sends.rs).
    fn answers_delivery(
        &self,
        card_key: &str,
        delivery: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let failed = delivery["state"] == "failed";
        let prompt_id = text(delivery, "promptId");
        let remove = || NoteAction {
            id: format!("answers-remove:{card_key}").into(),
            label: "Remove",
            command: json!({"type":"removeQueue","promptId":prompt_id.clone()}),
        };
        // The card's bottom-left line, in the shape every undelivered note takes
        // (`delivery_note`, startup_delivery.rs).
        let note = |role, lead, status: gpui::SharedString, color, actions| {
            div()
                .pt(px(10.0 * s))
                .min_w_0()
                .child(self.delivery_note(
                    DeliveryNote {
                        id: format!("answers-delivery:{card_key}").into(),
                        role,
                        lead,
                        status,
                        color,
                        actions,
                        end: false,
                    },
                    p,
                    cx,
                ))
                .into_any_element()
        };
        if delivery["state"] == "unconfirmed" {
            let actions = if prompt_id.is_empty() {
                Vec::new()
            } else {
                vec![remove()]
            };
            return note(
                gpui::Role::Status,
                None,
                ghostex_i18n::tr_sent(&text(delivery, "waitReason")).into(),
                p.muted,
                actions,
            );
        }
        if !failed {
            let reason = ghostex_i18n::tr_sent(&text(delivery, "waitReason"));
            let removable = delivery["state"] == "queued"
                && !prompt_id.is_empty()
                && self.snapshot["queue"]["capabilities"]["canRemove"] == true;
            let label: gpui::SharedString = if delivery["state"] == "queued" && !reason.is_empty() {
                // Why gxserver still holds the answers, once they have waited about a minute.
                reason.into()
            } else if delivery["state"] == "queued" {
                ghostex_i18n::tr_sent("Sends when the agent finishes replying.").into()
            } else if delivery["state"] == "reconnecting" {
                ghostex_i18n::tr_sent(
                    "Reconnecting to Ghostex… your answers go out as soon as it's back.",
                )
                .into()
            } else {
                ghostex_i18n::tr_sent("Sending to the agent…").into()
            };
            let glyph = svg()
                .path("titlebar/loader2.svg")
                .size(px(12.0 * s))
                .text_color(p.muted);
            let glyph = if crate::app::helpers::gpui_macos_reduce_motion_enabled() {
                glyph.into_any_element()
            } else {
                glyph
                    .with_throttled_animation(
                        gpui::SharedString::from(format!("answers-spinner:{card_key}")),
                        std::time::Duration::from_millis(900),
                        |svg, delta| {
                            svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                                delta * std::f32::consts::TAU,
                            )))
                        },
                    )
                    .into_any_element()
            };
            let actions = if removable {
                vec![remove()]
            } else {
                Vec::new()
            };
            return note(gpui::Role::Status, Some(glyph), label, p.muted, actions);
        }
        let message = text(delivery, "errorMessage");
        let message = if message.is_empty() {
            ghostex_i18n::tr_sent("Answer not sent")
        } else {
            format!(
                "{}. {}",
                ghostex_i18n::tr("Answer not sent"),
                ghostex_i18n::tr_sent(&message)
            )
        };
        let error: Hsla = rgb(if p.light { 0xb91c1c } else { 0xfb7185 }).into();
        let mut actions = Vec::new();
        if !prompt_id.is_empty() {
            // The card that stands for this row has its own Retry (chat core's
            // `sendFailureCardPromptId`).
            if self.snapshot["sendFailureCardPromptId"] != delivery["promptId"] {
                actions.push(NoteAction {
                    id: format!("answers-retry:{card_key}").into(),
                    label: "Retry",
                    command: json!({"type":"retryQueue","promptId":prompt_id.clone()}),
                });
            }
            actions.push(remove());
        }
        note(gpui::Role::Alert, None, message.into(), error, actions)
    }
}
