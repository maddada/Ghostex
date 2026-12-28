//! One item beside the list, as a card: where it comes from, then its Live page, or its words with
//! the answers under the card.

use ghostex_gx_chat_core::extras::inbox_hints;
use ghostex_gx_core::{InboxMark, InboxRun, InboxRunEntry, InboxRunStep, InboxStepId};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::Value;

use super::ANSWER_KEYS;
use super::bar::{ANSWERS_FOOT, NoticePlace, queue_icon, run_item_answers};
use super::deck::{GONE, deck_colors, gone_note};
use super::kind_label;
use super::parts::{Look, RunButton, key_cap, key_of, tick_box};
use crate::app::native_chat::card_deck::{CARD_WIDTH, CardDeck as _, PageCard};
use crate::app::native_chat::fonts::label_width;
use crate::app::native_chat::low_room::{
    ANSWERS_SHARE, AnswerWords, answer_lines, answers_per_line, key_over, short_answers_per_line,
};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_chat::{RECOMMENDED_STAR_ROOM, recommended_corner_star};
use crate::app::native_inbox::menus::{MenuPlace, item_menu};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{
    COMMAND_TEXT, ROW_TEXT, age, at, icon_at, icon_button, icon_button_with_tip,
};
use crate::app::native_inbox::rows::text;
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::native_sidebar::status::{APPROVAL_COLOR, QUESTION_COLOR};
use crate::app::screenshot_mode::{masked_command, masked_string};
use crate::app::window::native_modal_kit::{
    MarkdownBox, ModalPalette, hsla, neutral_button_fills, ui_focus_ring_inset,
};

/// The narrowest room beside the list whose card has a line for all of its head.
const WAITS_FROM: f32 = 540.0;
/// What is over and under the card and its answers: the page's top row, and the bar.
const AROUND_ITEM: f32 = 112.0;
const ANSWERS_GAP: f32 = 6.0;
/// What of an answer's line is not its words: its key, its gaps and its edges.
const AROUND_WORDS: f32 = 54.0;
const ANSWER_TEXT: f32 = 14.0;
const ANSWER_MORE: f32 = 12.5;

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
                // A page has its own Submit; one for review is approved here.
                let approves = !gone && entry.row["review"]["approve"]["command"].is_object();
                (body, approves.then(|| self.run_answers(entry, p, cx)))
            }
            false => {
                let words = self.run_words(run, entry, p, cx);
                let card = v_flex()
                    .w_full()
                    .child(
                        div()
                            .w_full()
                            .pt(at(10.0))
                            .pl(at(22.0))
                            .pr(at(12.0))
                            .child(self.run_item_head(run, &step, gone, p, cx)),
                    )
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
        v_flex()
            .size_full()
            .child(body)
            .child(
                self.run_under()
                    .children(answers)
                    .child(self.render_run_bar(run, &step, gone, p, window, cx))
                    .children(self.run_notice(NoticePlace::BesideBar, run, p, window, cx))
                    .children(self.run_notice(NoticePlace::Card, run, p, window, cx)),
            )
            .into_any_element()
    }

    /// What stands under the card. Under a page that has the list's room too it stays where it is on
    /// the other cards.
    pub(super) fn run_under(&self) -> gpui::Div {
        let list = match self.has_run_list() {
            true => self.run_list_width() * (1.0 - self.look().list_share()),
            false => 0.0,
        };
        v_flex().relative().w_full().flex_shrink_0().pl(at(list))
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

    /// The project, what the item is and how old, Skip, and ⋯ with the rest.
    pub(super) fn run_item_head(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        gone: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let first = step.entry;
        let Some(project) = run.project(&first.project) else {
            return div().into_any_element();
        };
        let old = age(first.row["at"].as_i64());
        let what = if old.is_empty() {
            kind_label(&first.row).to_string()
        } else {
            format!("{} \u{b7} {old}", kind_label(&first.row))
        };
        // Beside a list there is always room for it; without one the name gives way.
        let roomy = self.has_run_list();
        let list = if roomy { self.run_list_width() } else { 0.0 };
        let waits = if self.page_width() - list < WAITS_FROM {
            "Urgent"
        } else {
            "An agent waits for this"
        };
        let menu = run.session(first).map(|session| {
            let agents_shown = self.run_shows_for_agents(&first.key, cx);
            item_menu(
                &session,
                &first.row,
                &first.key,
                MenuPlace::CatchUp,
                gone,
                agents_shown,
            )
        });
        let more = self.run_view.more_button.clone();
        let muted = |words: String| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(hsla(p.muted))
                .child(words)
        };
        h_flex()
            .flex_1()
            .min_w_0()
            .min_h(at(32.0))
            .gap(at(8.0))
            .text_size(at(ROW_TEXT))
            .child(self.run_tile(project, p, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(masked_string(project.name.clone())),
            )
            .when_some(
                project.computer.clone().filter(|_| roomy),
                |line, computer| {
                    line.child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(at(4.0))
                            .text_size(at(ROW_TEXT))
                            .text_color(hsla(p.muted))
                            .child(
                                crate::app::gx_chat::session_directory::machine_icon(
                                    project
                                        .machine
                                        .remote_id()
                                        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID),
                                )
                                .element(13.0, 1.0, hsla(p.muted)),
                            )
                            .child(masked_string(computer)),
                    )
                },
            )
            .child(muted(what))
            .when(
                first.urgent && !gone && first.row["nobodyWaits"] != true,
                |line| {
                    line.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(gpui::rgb(if first.row["kind"] == "approval" {
                                APPROVAL_COLOR
                            } else {
                                QUESTION_COLOR
                            })))
                            .child(waits),
                    )
                },
            )
            .child(div().flex_1())
            .when_some(run.can_skip(), |line, project| {
                let key = project.key.clone();
                line.child(
                    RunButton::new(format!("Skip {}", masked_string(project.name.clone())))
                        .key(crate::hotkey_label::terminal_overlay_hotkey_chord_label(
                            "shift+right",
                        ))
                        .look(Look::Quiet)
                        .tip("Leave this project out. It stays in your Inbox")
                        .draw("inbox-run-skip", p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let key = key.clone();
                            this.with_app(cx, move |app, cx| app.inbox_run_skip(&key, cx));
                        })),
                )
            })
            .when_some(menu, |line, items| {
                line.child(
                    icon_button_with_tip(
                        "inbox-run-more",
                        "titlebar/dots.svg",
                        "More",
                        gpui_component::Placement::Left,
                        p,
                    )
                    .on_prepaint(record_menu_owner(&more))
                    .on_click(cx.listener(
                        move |this, event: &gpui::ClickEvent, window, cx| {
                            let Some(bounds) = this.run_view.more_button.get() else {
                                return;
                            };
                            this.show_menu(
                                "inbox-run-more".to_string(),
                                items.clone(),
                                bounds,
                                press_position(event),
                                window,
                                cx,
                            );
                        },
                    )),
                )
            })
            .into_any_element()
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
        let gone = note.is_some();
        let notice = match note {
            Some(note) => Some(gone_note(note, p)),
            None => self.run_refused(&entry.row, gone, p),
        };
        #[cfg(not(ghostex_web))]
        self.bring_page(&session, url, p.light, notice.is_none(), cx);
        let card = PageCard {
            url,
            page_id: String::new(),
            open: Value::Null,
            title: masked_string(text(&entry.row, "title")),
            head: self.run_item_head(run, step, gone, p, cx),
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
                        head.child(small(masked_string(from), p))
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
        let detail = text(row, "detail");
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
                    (label, more, answer["recommended"] == true)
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
                let line = if let Some(icon) = queue_icon(answer) {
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
        if several.is_some() {
            let ready = !self.run_view.ticks.is_empty();
            let row = row.clone();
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
                                send.on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.send_run_ticks(&row, cx)
                                    }),
                                )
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

    /// How many of a low page's answers share a line, by how wide their words are.
    fn answers_per_line(
        &self,
        answers: impl Iterator<Item = (String, String, bool)>,
        ticks: bool,
        cx: &gpui::App,
    ) -> usize {
        let wide = |words: &str, weight: FontWeight, size: f32| {
            let scale = chat_scale();
            label_width(words, crate::ui_fonts::UI_FONT, weight, size * scale, cx) / scale
        };
        let answers: Vec<AnswerWords> = answers
            .enumerate()
            .map(|(place, (label, more, recommended))| {
                let label = wide(&label, FontWeight::MEDIUM, ANSWER_TEXT);
                let key = crate::hotkey_label::key_cap_label(&answer_key(place));
                AnswerWords {
                    label: match recommended {
                        true => label + RECOMMENDED_STAR_ROOM,
                        false => label,
                    },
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

    /// A suggestion's Queue it, where its answer stands: always an icon, its name in the tooltip
    /// (CDXC:Coordinators 2026-12-26 DECISION, native_chat/suggestion_queue.rs), and Comment +
    /// queue after it.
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
            .child(icon_at(icon, 18.0, p.foreground))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label.clone()).build(window, cx)
            })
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

/// An answer's words and what they mean, when that is more.
pub(super) fn answer_words(answer: &Value) -> (String, String) {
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
