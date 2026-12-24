//! One item beside the list: where it comes from, then its Live page, or its words with the
//! answers under them, or everything a project finished as one list.

use ghostex_gx_core::{InboxRun, InboxRunEntry, InboxRunStep, InboxStepId};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::Value;

use super::kind_label;
use super::list::row_age;
use super::parts::{Look, RunButton, key_cap, key_of, tick_box};
use super::{ANSWER_KEYS, NO_LIST};
use crate::app::native_inbox::menus::item_menu;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{SMALL_TEXT, age, icon_button};
use crate::app::native_inbox::rows::text;
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::screenshot_mode::{masked_command, masked_string};
use crate::app::window::native_modal_kit::{
    MarkdownBox, ModalPalette, app_vertical_scrollbar, hsla, modal_icon, neutral_button_fills,
    ui_focus_ring_inset, ui_hover_wash,
};

/// The widest an item's words and answers run.
const COLUMN: f32 = 600.0;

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
        let gone = run.answered_elsewhere();
        let body = match step.entries.as_slice() {
            [entry] if entry.row["page"].is_object() => {
                self.run_page(run, entry, gone, p, window, cx)
            }
            [entry] => self.run_words(entry, gone, p, cx),
            entries => self.run_finished(entries, p, cx),
        };
        v_flex()
            .size_full()
            .child(self.run_item_head(run, &step, gone, p, cx))
            .when(gone, |column| {
                column.child(
                    h_flex()
                        .flex_shrink_0()
                        .mx(px(18.0))
                        .mt(px(6.0))
                        .px(px(12.0))
                        .py(px(9.0))
                        .gap(px(9.0))
                        .rounded(px(8.0))
                        .bg(hsla(neutral_button_fills(p.light).rest))
                        .text_size(px(14.0))
                        .text_color(hsla(p.foreground))
                        .child(modal_icon("titlebar/check.svg", 15.0, p.muted))
                        .child("This was answered somewhere else."),
                )
            })
            .child(div().flex_1().min_h_0().w_full().child(body))
            .children(self.render_run_undo(run, p, cx))
            .child(self.render_run_bar(&step, gone, p, window, cx))
            .into_any_element()
    }

    /// The project, what the item is and how old, Skip, and ⋯ with the rest.
    fn run_item_head(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        gone: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(first) = step.entries.first() else {
            return div().into_any_element();
        };
        let Some(project) = run.project(&first.project) else {
            return div().into_any_element();
        };
        let single = step.entries.len() == 1;
        let what = if single {
            let old = age(first.row["at"].as_i64());
            if old.is_empty() {
                kind_label(&first.row).to_string()
            } else {
                format!("{} \u{b7} {old}", kind_label(&first.row))
            }
        } else {
            "Finished".to_string()
        };
        // Beside a list there is always room for it; without one the name gives way.
        let roomy = self.page_width() >= NO_LIST;
        let menu = single
            .then(|| run.session(first))
            .flatten()
            .map(|session| item_menu(&session, &first.row, &first.key, true, gone));
        let more = self.run_view.more_button.clone();
        let muted = |words: String| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(hsla(p.muted))
                .child(words)
        };
        h_flex()
            .flex_shrink_0()
            .w_full()
            .min_h(px(42.0))
            .pt(px(12.0))
            .pl(px(18.0))
            .pr(px(14.0))
            .gap(px(8.0))
            .text_size(px(13.0))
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
                            .gap(px(4.0))
                            .text_size(px(SMALL_TEXT))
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
            .when(first.urgent && single && !gone, |line| {
                line.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(gpui::rgb(QUESTION_COLOR)))
                        .child("An agent waits for this"),
                )
            })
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
                    icon_button("inbox-run-more", "titlebar/dots.svg", "More", p)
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

    /// The Live page, in the room the item has.
    fn run_page(
        &mut self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        gone: bool,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = &entry.row["page"];
        let Some(session) = run.session(entry) else {
            return div().into_any_element();
        };
        let shown = self.live_page_element(&session, text(page, "url"), p, window, cx);
        let refused = self.run_refused(&entry.row, gone, p);
        let body = shown.unwrap_or_else(|| {
            let url = text(page, "url").to_string();
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .text_size(px(14.0))
                .text_color(hsla(p.muted))
                .child(masked_string(text(&entry.row, "title")))
                .when(self.live_page_failed(), |column| {
                    column.child(
                        RunButton::new("Open page")
                            .draw("inbox-run-open-page", p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_page(session.clone(), url.clone(), cx)
                            })),
                    )
                })
                .into_any_element()
        });
        v_flex()
            .size_full()
            .px(px(18.0))
            .pt(px(8.0))
            .pb(px(14.0))
            .gap(px(8.0))
            .children(refused)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .child(body),
            )
            .into_any_element()
    }

    /// Why an answer given before did not go through.
    fn run_refused(&self, row: &Value, gone: bool, p: &ModalPalette) -> Option<AnyElement> {
        let words = text(row, "refused");
        (!words.is_empty() && !gone).then(|| {
            div()
                .flex_shrink_0()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.destructive))
                .child(masked_string(words))
                .into_any_element()
        })
    }

    /// The item's title and words, which scroll, with its answers right under them.
    fn run_words(
        &self,
        entry: &InboxRunEntry,
        gone: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = &entry.row;
        let small = |words: String| {
            div()
                .text_size(px(13.0))
                .line_height(px(19.0))
                .text_color(hsla(p.muted))
                .child(words)
        };
        let to_check = text(&row["review"], "what");
        let detail = text(row, "detail");
        let body = text(row, "body");
        let command = text(row, "command").to_string();
        let from = text(row, "from");
        let why = &row["why"];
        let column = v_flex()
            .w_full()
            .max_w(px(COLUMN))
            .mx_auto()
            .pt(px(26.0))
            .pb(px(20.0))
            .gap(px(10.0))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(20.0))
                            .line_height(px(28.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(masked_string(text(row, "title"))),
                    )
                    .when(!from.is_empty(), |head| {
                        head.child(small(masked_string(from)))
                    }),
            )
            .children(self.allows(row, &entry.key, true, p, cx))
            .when(!body.is_empty(), |column| {
                column.child(
                    MarkdownBox::new(
                        SharedString::from(format!("inbox-run-body-{}", entry.key)),
                        body.to_string(),
                        p,
                    )
                    .text_size(14.0),
                )
            })
            .when(body.is_empty() && !detail.is_empty(), |column| {
                column.child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .text_color(hsla(p.foreground))
                        .child(masked_string(detail)),
                )
            })
            .when(!to_check.is_empty(), |column| {
                column.child(
                    v_flex()
                        .w_full()
                        .pt(px(4.0))
                        .gap(px(2.0))
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .text_color(hsla(p.foreground))
                        .child(div().font_weight(FontWeight::MEDIUM).child("What to check"))
                        .child(masked_string(to_check)),
                )
            })
            .when(!command.is_empty(), |column| {
                column.child(run_command(command, p, cx))
            })
            .when(why.is_object(), |column| {
                column.child(
                    v_flex()
                        .w_full()
                        .pt(px(4.0))
                        .child(small(text(why, "label").to_string()))
                        .child(
                            div()
                                .line_clamp(4)
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(hsla(p.muted))
                                .child(masked_string(text(why, "text"))),
                        ),
                )
            });
        v_flex()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_initial()
                    .min_h(px(120.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("inbox-run-words")
                            .w_full()
                            .flex_initial()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.run_view.item_scroll)
                            .px(px(24.0))
                            .child(column),
                    )
                    .child(app_vertical_scrollbar(&self.run_view.item_scroll)),
            )
            .when(!gone && row["busy"] != true, |body| {
                body.child(self.run_answers(entry, p, cx))
            })
            .into_any_element()
    }

    /// The answers, one per line with its key; what an item without any can do instead.
    fn run_answers(
        &self,
        entry: &InboxRunEntry,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = &entry.row;
        let on = InboxStepId::One(entry.key.clone());
        let several = row["choices"].as_array().filter(|list| !list.is_empty());
        let answers = match several {
            Some(choices) => Some(choices),
            None if row["multiple"] == true => None,
            None => row["answers"].as_array().filter(|list| !list.is_empty()),
        };
        let mut lines: Vec<AnyElement> = answers
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(place, answer)| {
                let label = masked_string(text(answer, "label"));
                let more = match text(answer, "description") {
                    "" => text(answer, "tooltip"),
                    words => words,
                };
                let more = masked_string(more);
                let key = match ANSWER_KEYS.get(place) {
                    Some(id) => key_of(id),
                    None if place < 9 => (place + 1).to_string(),
                    None => String::new(),
                };
                let on = on.clone();
                let row = row.clone();
                self.run_answer_line(
                    place,
                    key,
                    several.map(|_| self.run_view.ticks.contains(&place)),
                    label.clone(),
                    if more == label { String::new() } else { more },
                    answer["recommended"] == true && several.is_none_or(|list| list.len() > 1),
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick_run_answer(on.clone(), &row, place, cx);
                }))
                .into_any_element()
            })
            .collect();
        if several.is_some() {
            let ready = !self.run_view.ticks.is_empty();
            let row = row.clone();
            lines.push(
                h_flex()
                    .w_full()
                    .pt(px(2.0))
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
        div()
            .id("inbox-run-answers")
            .flex_shrink_0()
            .w_full()
            .max_h(px(330.0))
            .overflow_y_scroll()
            .px(px(24.0))
            .pb(px(16.0))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(COLUMN))
                    .mx_auto()
                    .gap(px(6.0))
                    .children(refused)
                    .children(lines),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn run_answer_line(
        &self,
        place: usize,
        key: String,
        ticked: Option<bool>,
        label: String,
        more: String,
        recommended: bool,
        p: &ModalPalette,
    ) -> gpui::Stateful<gpui::Div> {
        let fills = neutral_button_fills(p.light);
        let ring = p.focus_border;
        h_flex()
            .id(("inbox-run-answer", place))
            .role(gpui::Role::Button)
            .aria_label(if recommended {
                format!("{label}, Recommended")
            } else {
                label.clone()
            })
            .tab_index(0)
            .focus_visible(move |line| line.shadow(ui_focus_ring_inset(ring)))
            .flex_shrink_0()
            .w_full()
            .min_h(px(44.0))
            .px(px(12.0))
            .py(px(7.0))
            .gap(px(11.0))
            .rounded(px(8.0))
            .bg(hsla(fills.rest))
            .hover(move |line| line.bg(hsla(fills.hover)))
            .active(move |line| line.bg(hsla(fills.pressed)))
            .cursor_pointer()
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .when(!key.is_empty(), |line| line.child(key_cap(&key, p)))
            .when_some(ticked, |line, ticked| line.child(tick_box(ticked, p)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(label))
                    .when(!more.is_empty(), |words| {
                        words.child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(17.0))
                                .text_color(hsla(p.muted))
                                .child(more),
                        )
                    }),
            )
            .when(recommended, |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(SMALL_TEXT))
                        .text_color(hsla(p.muted))
                        .child("Recommended"),
                )
            })
    }

    /// Everything a project finished, as one list; a press on a line shows it alone.
    fn run_finished(
        &self,
        entries: &[&InboxRunEntry],
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wash = ui_hover_wash(p.foreground);
        let ring = p.focus_border;
        let count = entries.len();
        let lines = entries.iter().enumerate().map(|(at, entry)| {
            let done = entry.mark.is_some() || entry.gone;
            let title = masked_string(text(&entry.row, "title"));
            let id = InboxStepId::One(entry.key.clone());
            h_flex()
                .id(("inbox-run-finished-line", at))
                .role(gpui::Role::Button)
                .aria_label(title.clone())
                .tab_index(0)
                .focus_visible(move |line| line.shadow(ui_focus_ring_inset(ring)))
                .w_full()
                .min_h(px(38.0))
                .px(px(12.0))
                .gap(px(10.0))
                .cursor_pointer()
                .hover(move |line| line.bg(hsla(wash)))
                .when(at + 1 < count, |line| {
                    line.border_b_1().border_color(hsla(p.hairline))
                })
                .text_size(px(14.0))
                .text_color(hsla(if done { p.muted } else { p.foreground }))
                .child(modal_icon(
                    "titlebar/circle-check.svg",
                    15.0,
                    if done { p.muted } else { p.success },
                ))
                .child(div().flex_1().min_w_0().truncate().child(title))
                .child(row_age(entry.row["at"].as_i64(), p))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.run_step(cx, move |run| run.open(id));
                }))
        });
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("inbox-run-finished")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.run_view.item_scroll)
                    .px(px(24.0))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(COLUMN))
                            .mx_auto()
                            .pt(px(26.0))
                            .pb(px(20.0))
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_size(px(20.0))
                                    .line_height(px(28.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(p.foreground))
                                    .child(format!("{count} finished")),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .rounded(px(8.0))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(hsla(p.hairline))
                                    .children(lines),
                            ),
                    ),
            )
            .child(app_vertical_scrollbar(&self.run_view.item_scroll))
            .into_any_element()
    }
}

/// A command the item asks to be run, with its Copy.
fn run_command(command: String, p: &ModalPalette, cx: &mut Context<InboxPage>) -> AnyElement {
    let copied = command.clone();
    h_flex()
        .w_full()
        .items_start()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(6.0))
        .bg(hsla(p.raised))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .py(px(4.0))
                .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                .text_size(px(SMALL_TEXT))
                .line_height(px(18.0))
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
