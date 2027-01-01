//! One item beside the list: its Live page, or its words on a card with the answers under it. Where
//! it comes from is said in the row over it (top_row.rs).

use ghostex_gx_chat_core::extras::inbox_hints;
use ghostex_gx_core::{InboxMark, InboxRun, InboxRunEntry, InboxRunStep, InboxStepId};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use super::ANSWER_KEYS;
use super::bar::{ANSWERS_FOOT, BAR_BUTTON, NoticePlace, run_item_answers};
use super::deck::{GONE, deck_colors, gone_note};
use super::parts::{Look, RunButton, key_cap, key_of, tick_box};
use crate::app::native_chat::card_deck::{CARD_WIDTH, CardDeck as _, PageCard};
use crate::app::native_chat::fonts::label_width;
use crate::app::native_chat::low_room::{
    ANSWERS_SHARE, AnswerWords, answer_lines, answers_per_line, key_over, short_answers_per_line,
};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_chat::{RECOMMENDED_STAR_ROOM, queue_answer_icon, recommended_corner_star};
use crate::app::native_inbox::menus::{MenuPlace, item_menu};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{COMMAND_TEXT, ROW_TEXT, at, icon_at, icon_button};
use crate::app::native_inbox::rows::{review_press, row_rating, text};
use crate::app::screenshot_mode::{masked_command, masked_string};
use crate::app::window::native_modal_kit::{
    MarkdownBox, ModalPalette, hsla, neutral_button_fills, ui_focus_ring_inset,
};

/// What is over and under the card and its answers: the page's top row with its gap, and the bar.
const AROUND_ITEM: f32 = 98.0;
const ANSWERS_GAP: f32 = 6.0;
/// What of an answer's line is not its words: its key, its gaps and its edges.
const AROUND_WORDS: f32 = 54.0;
const ANSWER_TEXT: f32 = 14.0;
const ANSWER_MORE: f32 = 12.5;
/// The icon in front of a suggestion's answers, and what it takes with its gap.
const ANSWER_ICON: f32 = 18.0;
const ANSWER_ICON_ROOM: f32 = ANSWER_ICON + 11.0;

impl InboxPage {
    pub(super) fn render_run_item(
        &mut self,
        run: &InboxRun,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(step) = run.step() else {
            return div().into_any_element();
        };
        let note = self.run_note(run, &step, cx);
        let gone = note.is_some();
        let entry = step.entry;
        let (body, answers) = match entry.row["page"].is_object() {
            true => {
                let body = self.run_page(run, &step, note, p, window, cx);
                // A page has its own Send; one for review has its button in the row, or here.
                let approves = !gone
                    && review_press(&entry.row).is_some()
                    && !self.approves_in_row(&entry.row, gone, p);
                (body, approves.then(|| self.run_answers(entry, p, cx)))
            }
            false => {
                let words = self.run_words(run, entry, p, cx);
                let card = v_flex()
                    .w_full()
                    .pt(at(8.0))
                    .when_some(note, |card, note| {
                        card.child(div().px(at(22.0)).pt(at(8.0)).child(gone_note(note, p)))
                    })
                    .child(words);
                let card = self.catch_up_deck_card(card.into_any_element(), &deck_colors(p), cx);
                let answers = if gone {
                    None
                } else if entry.row["secret"].is_object() {
                    self.run_secret(&entry.row, p, window, cx)
                } else if entry.row["busy"] != true {
                    Some(self.run_answers(entry, p, cx))
                } else {
                    None
                };
                (card, answers)
            }
        };
        // A reply is written under a page that has the whole window too.
        let alone = self.look().is_bare() && self.run_view.reply.is_none();
        let under = (!alone).then(|| {
            self.run_under()
                .children(answers)
                .child(self.render_run_bar(run, &step, gone, p, window, cx))
                .children(self.run_notice(NoticePlace::Card, run, p, window, cx))
        });
        v_flex()
            .size_full()
            .child(body)
            .children(under)
            .into_any_element()
    }

    /// What stands under the card.
    pub(super) fn run_under(&self) -> gpui::Div {
        v_flex().relative().w_full().flex_shrink_0()
    }

    /// What is said over an item that is not to be answered any more: what was done with it here,
    /// or that it went somewhere else.
    pub(super) fn run_note(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        cx: &gpui::App,
    ) -> Option<SharedString> {
        if !run.looking() {
            return run.answered_elsewhere().then(|| GONE.into());
        }
        let entry = step.entry;
        Some(match self.run_restores(run, entry, cx) {
            Ok(()) if entry.mark == Some(InboxMark::Answered) => inbox_hints::ANSWERED_PAGE.into(),
            Ok(()) => inbox_hints::DONE.into(),
            Err(inbox_hints::STAYS_ANSWERED) => {
                let answer = (run.done_as(&entry.key))
                    .and_then(|what| what.strip_prefix("Sent: "))
                    .map(masked_string)
                    .unwrap_or_default();
                inbox_hints::stays_answered(&answer).into()
            }
            Err(why) => why.into(),
        })
    }

    /// The Live page, which comes as a card and grows to the room the item has.
    #[allow(clippy::too_many_arguments)]
    fn run_page(
        &mut self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        note: Option<SharedString>,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = step.entry;
        let page = &entry.row["page"];
        let Some(session) = run.session(entry) else {
            return div().into_any_element();
        };
        let url = text(page, "url");
        let notice = match note {
            Some(note) => Some(gone_note(note, p)),
            None => self.run_refused(&entry.row, false, p),
        };
        #[cfg(not(ghostex_web))]
        self.bring_page(&session, url, p.light, notice.is_none(), cx);
        let card = PageCard {
            url,
            page_id: String::new(),
            open: Value::Null,
            title: masked_string(text(&entry.row, "title")),
            head: None,
            notice,
        };
        let live = |this: &mut Self, cx: &mut Context<Self>| {
            this.live_page_element(&session, url, p, window, cx)
        };
        let has_list = self.has_run_list();
        self.catch_up_page_card(card, live, has_list, &deck_colors(p), cx)
    }

    /// Why an answer given before did not go through.
    pub(super) fn run_refused(
        &self,
        row: &Value,
        gone: bool,
        p: &ModalPalette,
    ) -> Option<AnyElement> {
        let words = text(row, "refused");
        (!words.is_empty() && !gone).then(|| {
            div()
                .flex_shrink_0()
                .text_size(at(ROW_TEXT))
                .line_height(at(18.0))
                .text_color(hsla(p.destructive))
                .child(masked_string(words))
                .into_any_element()
        })
    }

    pub(super) fn run_shows_for_agents(&self, key: &str, cx: &gpui::App) -> bool {
        self.app
            .upgrade()
            .is_some_and(|app| app.read(cx).inbox_run_for_agents(key))
    }

    /// The item's title and words, which its card scrolls when they are long.
    fn run_words(
        &self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let from = text(&entry.row, "from");
        v_flex()
            .w_full()
            .px(at(22.0))
            .pt(at(10.0))
            .pb(at(22.0))
            .gap(at(10.0))
            .child(
                v_flex()
                    .w_full()
                    .gap(at(3.0))
                    .child(
                        div()
                            .text_size(at(20.0))
                            .line_height(at(28.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(masked_string(run_title(&entry.row))),
                    )
                    .when(!from.is_empty(), |head| {
                        head.child(from_line(&entry.row, &entry.key, from, p))
                    })
                    .children(
                        (self.run(cx).and_then(|run| run.session(entry)))
                            .and_then(|session| {
                                self.sender(
                                    SharedString::from(format!("inbox-run-sender-{}", entry.key)),
                                    &session,
                                    &entry.row,
                                    &entry.key,
                                    p,
                                    cx,
                                )
                            })
                            // Its words stand under the title's, its padding beside them.
                            .map(|sender| h_flex().ml(at(-8.0)).child(sender)),
                    ),
            )
            .children(self.run_text(run, entry, p, cx))
            .into_any_element()
    }

    /// Everything the item says under its title.
    pub(super) fn run_text(
        &self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let row = &entry.row;
        let computer = run
            .project(&entry.project)
            .and_then(|project| project.machine.remote_id())
            .map(str::to_string);
        let to_check = text(&row["review"], "what");
        // The plain words of a held step stand in its place.
        let detail = match crate::app::native_chat::plain_step::folds(&row["step"]) {
            true => "",
            false => text(row, "detail"),
        };
        let body = text(row, "body");
        let command = text(row, "command").to_string();
        let why = &row["why"];
        // Its links and numbers, once picked in its ⋯ menu.
        let for_agents = Some(text(row, "forAgents"))
            .filter(|words| !words.is_empty() && self.run_shows_for_agents(&entry.key, cx));
        let mut parts: Vec<AnyElement> = (self.allows(row, &entry.key, p, cx).into_iter())
            .map(gpui::IntoElement::into_any_element)
            .collect();
        if !body.is_empty() {
            parts.push(
                MarkdownBox::new(
                    SharedString::from(format!("inbox-run-body-{}", entry.key)),
                    body.to_string(),
                    p,
                )
                .on_computer(computer.clone())
                .text_size(ROW_TEXT * chat_scale())
                .into_any_element(),
            );
        } else if !detail.is_empty() {
            parts.push(
                div()
                    .text_size(at(14.0))
                    .line_height(at(22.0))
                    .text_color(hsla(p.foreground))
                    .child(masked_string(detail))
                    .into_any_element(),
            );
        }
        if !to_check.is_empty() {
            parts.push(
                v_flex()
                    .w_full()
                    .pt(at(4.0))
                    .gap(at(2.0))
                    .text_size(at(14.0))
                    .line_height(at(22.0))
                    .text_color(hsla(p.foreground))
                    .child(div().font_weight(FontWeight::MEDIUM).child("What to check"))
                    .child(masked_string(to_check))
                    .into_any_element(),
            );
        }
        if !command.is_empty() {
            parts.push(run_command(command, p, cx));
        }
        if let Some(words) = for_agents {
            parts.push(
                v_flex()
                    .w_full()
                    .px(at(12.0))
                    .py(at(9.0))
                    .gap(at(2.0))
                    .rounded(at(8.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .child(small("For agents".to_string(), p))
                    .child(
                        MarkdownBox::new(
                            SharedString::from(format!("inbox-run-agents-{}", entry.key)),
                            words.to_string(),
                            p,
                        )
                        .on_computer(computer)
                        .text_size(ROW_TEXT * chat_scale()),
                    )
                    .into_any_element(),
            );
        }
        if why.is_object() {
            parts.push(
                v_flex()
                    .w_full()
                    .pt(at(4.0))
                    .child(small(text(why, "label").to_string(), p))
                    .child(
                        div()
                            .line_clamp(4)
                            .text_size(at(ROW_TEXT))
                            .line_height(at(19.0))
                            .text_color(hsla(p.muted))
                            .child(masked_string(text(why, "text"))),
                    )
                    .into_any_element(),
            );
        }
        parts
    }

    /// The answers, one per line with its key or side by side on a low page; what an item without
    /// any can do instead.
    pub(super) fn run_answers(
        &self,
        entry: &InboxRunEntry,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = &entry.row;
        let on = InboxStepId(entry.key.clone());
        let several = row["choices"].as_array().filter(|list| !list.is_empty());
        let own = run_item_answers(row);
        let answers = match several {
            Some(choices) => Some(choices),
            None if row["multiple"] == true => None,
            None => Some(&own).filter(|list| !list.is_empty()),
        };
        let per_line = match answers {
            Some(answers) => {
                let words = answers.iter().map(|answer| {
                    let (label, more) = answer_words(answer);
                    let beside = match queue_answer_icon(answer) {
                        Some(_) => ANSWER_ICON_ROOM,
                        None if answer["recommended"] == true => RECOMMENDED_STAR_ROOM,
                        None => 0.0,
                    };
                    (label, more, beside)
                });
                self.answers_per_line(words, several.is_some(), cx)
            }
            None => 1,
        };
        let lines: Vec<AnyElement> = answers
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(place, answer)| {
                let (label, more) = answer_words(answer);
                let key = answer_key(place);
                let on = on.clone();
                let row = row.clone();
                let line = if let Some(icon) = queue_answer_icon(answer) {
                    self.run_queue_line(place, key, label, icon, per_line > 1, p)
                } else {
                    self.run_answer_line(
                        place,
                        key,
                        several.map(|_| self.run_view.ticks.contains(&place)),
                        label,
                        more,
                        answer["recommended"] == true && several.is_none_or(|list| list.len() > 1),
                        per_line > 1,
                        p,
                    )
                };
                line.on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_run_answer(on.clone(), &row, place, window, cx);
                }))
                .into_any_element()
            })
            .collect();
        let mut lines = answer_lines(lines, per_line, at(ANSWERS_GAP));
        if several.is_some() && self.run_view.reply.is_some() {
            // The box's own Send takes the ticks along. Its room stays, so no answer moves away
            // from under the pointer when the box opens.
            lines.push(div().h(at(BAR_BUTTON + 2.0)).into_any_element());
        } else if several.is_some() {
            let ready = !self.run_view.ticks.is_empty();
            lines.push(
                h_flex()
                    .w_full()
                    .pt(at(2.0))
                    .justify_end()
                    .child(
                        RunButton::new("Send")
                            .key("\u{21b5}")
                            .look(Look::Primary)
                            .draw("inbox-run-send-ticks", p)
                            .when(!ready, |send| send.opacity(0.45))
                            .when(ready, |send| {
                                send.on_click(cx.listener(|this, _, _, cx| this.run_send_reply(cx)))
                            }),
                    )
                    .into_any_element(),
            );
        }
        // A form of several questions, or one with nothing to press here: its chat has it.
        if lines.is_empty()
            && row["kind"] != "savedAnswer"
            && row["finished"] != true
            && let Some(session) = self.run(cx).and_then(|run| run.session(entry))
        {
            let ask = text(row, "id").to_string();
            lines.push(
                self.run_answer_line(
                    0,
                    String::new(),
                    None,
                    "Open chat".to_string(),
                    "Answer it there, then come back to the Inbox to go on".to_string(),
                    false,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_chat(session.clone(), Some(ask.clone()), cx)
                }))
                .into_any_element(),
            );
        }
        let refused = self.run_refused(row, false, p);
        if lines.is_empty() && refused.is_none() {
            return div().into_any_element();
        }
        let foot = ANSWERS_FOOT;
        let list = div().px(at(24.0)).pb(at(foot)).child(
            v_flex()
                .w_full()
                .max_w(at(CARD_WIDTH))
                .mx_auto()
                .gap(at(ANSWERS_GAP))
                .children(refused)
                .children(lines),
        );
        let most = 330.0_f32.min((self.page_height() - AROUND_ITEM) * ANSWERS_SHARE);
        self.catch_up_answers_room(list, foot, at(most), &deck_colors(p), cx)
    }

    /// How many answers share a line, by how wide their words are and the star or icon beside them.
    fn answers_per_line(
        &self,
        answers: impl Iterator<Item = (String, String, f32)>,
        ticks: bool,
        cx: &gpui::App,
    ) -> usize {
        let wide = |words: &str, weight: FontWeight, size: f32| {
            let scale = chat_scale();
            label_width(words, crate::ui_fonts::UI_FONT, weight, size * scale, cx) / scale
        };
        let answers: Vec<AnswerWords> = answers
            .enumerate()
            .map(|(place, (label, more, beside))| {
                let label = wide(&label, FontWeight::MEDIUM, ANSWER_TEXT);
                let key = crate::hotkey_label::key_cap_label(&answer_key(place));
                AnswerWords {
                    label: label + beside,
                    more: wide(&more, FontWeight::NORMAL, ANSWER_MORE),
                    key: key_over(wide(&key, FontWeight::MEDIUM, 11.0)),
                }
            })
            .collect();
        let list = if self.has_run_list() {
            self.run_list_width()
        } else {
            0.0
        };
        let column = (self.page_width() - list - 48.0).min(CARD_WIDTH);
        let box_width = if ticks { 27.0 } else { 0.0 };
        let fit = match self.look().low {
            true => answers_per_line,
            false => short_answers_per_line,
        };
        fit(&answers, column, ANSWERS_GAP, AROUND_WORDS + box_width)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_answer_line(
        &self,
        place: usize,
        key: String,
        ticked: Option<bool>,
        label: String,
        more: String,
        recommended: bool,
        // It shares its line with others.
        beside: bool,
        p: &ModalPalette,
    ) -> gpui::Stateful<gpui::Div> {
        let says = if recommended {
            format!("{label}, Recommended")
        } else {
            label.clone()
        };
        answer_frame(place, &key, says, p)
            .when(beside, |line| line.flex_1().min_w_0())
            .when_some(ticked, |line, ticked| line.child(tick_box(ticked, p)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .when(recommended, |words| words.pr(at(RECOMMENDED_STAR_ROOM)))
                    .child(div().font_weight(FontWeight::MEDIUM).child(label))
                    .when(!more.is_empty(), |words| {
                        words.child(
                            div()
                                .text_size(at(ANSWER_MORE))
                                .line_height(at(17.0))
                                .text_color(hsla(p.muted))
                                .child(more),
                        )
                    }),
            )
            .when(recommended, |line| {
                line.relative()
                    .child(recommended_corner_star(chat_scale(), hsla(p.foreground)))
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("Recommended").build(window, cx)
                    })
            })
    }

    /// A suggestion's Comment + queue or Queue it: its icon and its words, in the middle.
    fn run_queue_line(
        &self,
        place: usize,
        key: String,
        label: String,
        icon: &'static str,
        // It shares its line with the other.
        beside: bool,
        p: &ModalPalette,
    ) -> gpui::Stateful<gpui::Div> {
        answer_frame(place, &key, label.clone(), p)
            .justify_center()
            .when(beside, |line| line.flex_1().min_w_0())
            .child(icon_at(icon, ANSWER_ICON, p.foreground))
            .child(div().min_w_0().font_weight(FontWeight::MEDIUM).child(label))
    }
}

/// The item's title: a finished answer's whole words stand under it, so they are not said twice.
pub(super) fn run_title(row: &Value) -> &str {
    match text(row, "kind") {
        "savedAnswer" => ghostex_i18n::tr("Answer not sent"),
        _ => text(row, "title"),
    }
}

/// A quiet line of an item's words.
pub(super) fn small(words: String, p: &ModalPalette) -> gpui::Div {
    div()
        .text_size(at(ROW_TEXT))
        .line_height(at(19.0))
        .text_color(hsla(p.muted))
        .child(words)
}

/// What the item is and who it is from, after its rating.
pub(super) fn from_line(row: &Value, key: &str, from: &str, p: &ModalPalette) -> gpui::Div {
    let words = crate::app::native_chat::without_rating(row, from);
    h_flex()
        .w_full()
        .gap(at(8.0))
        .children(row_rating("inbox-run-card-rating", key, row, p))
        .child(small(masked_string(words), p).min_w_0())
}

/// An answer's words and what they mean, when that is more.
pub(super) fn answer_words(answer: &Value) -> (String, String) {
    if queue_answer_icon(answer).is_some() {
        let label = ghostex_i18n::tr(text(answer, "label")).to_string();
        return (label, String::new());
    }
    let label = masked_string(text(answer, "label"));
    let more = match text(answer, "description") {
        "" => text(answer, "tooltip"),
        words => words,
    };
    let more = masked_string(more);
    let more = if more == label { String::new() } else { more };
    (label, more)
}

/// The button of an answer's line, with its key: `says` is its name for a screen reader.
fn answer_frame(
    place: usize,
    key: &str,
    says: String,
    p: &ModalPalette,
) -> gpui::Stateful<gpui::Div> {
    let fills = neutral_button_fills(p.light);
    let ring = p.focus_border;
    h_flex()
        .id(("inbox-run-answer", place))
        .role(gpui::Role::Button)
        .aria_label(says)
        .tab_index(0)
        .focus_visible(move |line| line.shadow(ui_focus_ring_inset(ring)))
        .flex_shrink_0()
        .w_full()
        .min_h(at(44.0))
        .px(at(12.0))
        .py(at(7.0))
        .gap(at(11.0))
        .rounded(at(8.0))
        .bg(hsla(fills.rest))
        .hover(move |line| line.bg(hsla(fills.hover)))
        .active(move |line| line.bg(hsla(fills.pressed)))
        .cursor_pointer()
        .text_size(at(ANSWER_TEXT))
        .line_height(at(20.0))
        .text_color(hsla(p.foreground))
        .when(!key.is_empty(), |line| line.child(key_cap(key, p)))
}

/// The key an answer's place has: one of the four hotkeys, then its number.
pub(super) fn answer_key(place: usize) -> String {
    match ANSWER_KEYS.get(place) {
        Some(id) => key_of(id),
        None if place < 9 => (place + 1).to_string(),
        None => String::new(),
    }
}

/// A command the item asks to be run, with its Copy.
fn run_command(command: String, p: &ModalPalette, cx: &mut Context<InboxPage>) -> AnyElement {
    let copied = command.clone();
    h_flex()
        .w_full()
        .items_start()
        .gap(at(8.0))
        .px(at(10.0))
        .py(at(7.0))
        .rounded(at(6.0))
        .bg(hsla(p.raised))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .py(at(4.0))
                .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                .text_size(at(COMMAND_TEXT))
                .line_height(at(18.0))
                .text_color(hsla(p.foreground))
                .child(masked_command(command)),
        )
        .child(
            icon_button("inbox-run-copy", "titlebar/copy.svg", "Copy", p).on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                },
            )),
        )
        .into_any_element()
}
