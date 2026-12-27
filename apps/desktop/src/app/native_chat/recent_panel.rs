//! The dock's Recent drawer, past its first rows: the history window of every answer from the
//! last 24 hours ("See all answers"), and the read-only view an answered row opens. Both draw in
//! the to-do panel's floating window (dock_ask_modal.rs), as a queued message's popup does
//! (queued_prompt_panel.rs). The rules (how long, how many, what each row was and holds) are the
//! chat core's (gx-chat-core extras/recent_answers.rs, with the user's decision).

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::dock_ask_modal::{PANEL_PAD_X, title_markdown};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;

/// The panel's key for the history window (`board.dock_modal`).
pub(super) const RECENT_HISTORY_KEY: &str = "recent-history";

/// The Done green of the Recent drawer's marks (`status_look`'s "finished").
const DONE_GREEN: u32 = 0x2fa865;

/// A Recent row's mark: the icon its open row had (`row_mark`: a page, a form, a question, a
/// to-do, an approval) in green, a denied approval's red shield as before (Q414 B, the decision
/// in gx-chat-core extras/recent_answers.rs).
/// A Recent row's mark, shared by its row and the card it opens so the two always match
/// (CDXC:Coordinators 2026-12-15 in work_cards/look.rs `dock_row_mark`).
pub(super) fn recent_row_mark(row: &Value, p: &ChatAppearance) -> (&'static str, gpui::Hsla) {
    if text(row, "kind") == "finished" {
        super::work_cards::status_look("finished", p)
    } else if text(row, "kind") == "withdrawnPage" || text(row, "status") == "withdrawn" {
        ("titlebar/file-minus.svg", p.card_muted)
    } else {
        recent_mark(row)
    }
}

pub(super) fn recent_mark(row: &Value) -> (&'static str, gpui::Hsla) {
    let green: gpui::Hsla = gpui::rgb(DONE_GREEN).into();
    let red: gpui::Hsla = gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into();
    if matches!(text(row, "status").as_str(), "denied" | "dropped") {
        return ("titlebar/shield-x.svg", red);
    }
    let icon = match text(row, "askKind").as_str() {
        "page" => "titlebar/file.svg",
        "form" => "titlebar/list-check.svg",
        "question" => "titlebar/help-circle.svg",
        "todo" => "titlebar/checkbox.svg",
        "approval" => "titlebar/shield-check.svg",
        _ => "titlebar/message-circle-check.svg",
    };
    (icon, green)
}

/// A command as a code block whose fence is longer than any run of backticks inside it, so the
/// command's own backticks never close it (CDXC:SessionChat 2026-11-29 in gx-chat-core
/// extras/dock_approvals.rs).
fn fenced(code: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for character in code.chars() {
        if character == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}\n{code}\n{fence}")
}

/// When `at` (epoch ms) was, as a day heading of the history window.
fn day_label(at: i64) -> String {
    use chrono::TimeZone as _;
    let Some(when) = chrono::Local.timestamp_millis_opt(at).single() else {
        return "Earlier".to_string();
    };
    let today = chrono::Local::now().date_naive();
    let day = when.date_naive();
    if day == today {
        "Today".to_string()
    } else if Some(day) == today.pred_opt() {
        "Yesterday".to_string()
    } else {
        when.format("%A").to_string()
    }
}

impl NativeChatView {
    /// What the drawer's row `row` does when clicked: a page or form opens as itself (a page
    /// locked with the reader's picks, a form in the Resources modal), another answered ask its
    /// read-only panel, anything else scrolls the chat to it as before.
    pub(super) fn open_recent_row(
        &mut self,
        row: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if row["open"].is_object() {
            self.close_dock_ask_modal(cx);
            self.open_work_target(row["open"].clone(), window, cx);
        } else if row["readOnly"].is_object() {
            let back = self.board.dock_modal.as_deref() == Some(RECENT_HISTORY_KEY);
            self.board.recent_back = back;
            self.open_dock_ask_modal(&text(row, "key"), window, cx);
        } else if row["showInChat"].is_object() {
            // From the history window: close it first, so the chat it scrolls is not covered.
            self.close_dock_ask_modal(cx);
            self.invoke(row["showInChat"].clone(), cx);
        }
    }

    /// Opens the history window of every answer in Recent.
    pub(super) fn open_recent_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.board.recent_back = false;
        self.open_dock_ask_modal(RECENT_HISTORY_KEY, window, cx);
    }

    /// One row of the history window, as the drawer draws it.
    fn recent_history_row(
        &self,
        row: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let (icon, color) = recent_row_mark(row, p);
        let outcome = text(row, "outcome");
        let age = text(row, "age");
        let clicked = row.clone();
        let hover = gpui::SharedString::from(format!("recent-history-hover:{index}"));
        let menu_key = format!("recent-history:{}", text(row, "key"));
        div()
            .group(hover.clone())
            .id(gpui::SharedString::from(format!(
                "recent-history:{}:{index}",
                text(row, "key")
            )))
            .role(gpui::Role::Button)
            .w_full()
            .min_w_0()
            .px(px(8.0 * s))
            .py(px(6.0 * s))
            .rounded(px(8.0 * s))
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.05)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_recent_row(&clicked, window, cx);
            }))
            // Right-click and the ⋯ over its age: the row's menu, as in the Inbox's Recent drawer.
            .when(!Self::row_menu(row).is_empty(), |el| {
                let menu_row = row.clone();
                el.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let rows = Self::row_menu(&menu_row);
                        this.show_dock_row_menu(rows, event.position, window, cx);
                    }),
                )
            })
            .child(
                svg()
                    .path(icon)
                    .flex_shrink_0()
                    .size(px(13.0 * s))
                    .text_color(color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.card_muted)
                    .child(text(row, "title")),
            )
            .children(self.recent_sender(row, p))
            .when(!outcome.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(160.0 * s))
                        .truncate()
                        .text_size(px(PROSE_SIZE * 0.93 * s))
                        .text_color(p.muted)
                        .child(outcome),
                )
            })
            .child(self.row_age_menu(&menu_key, &age, &hover, row, p, cx))
            .into_any_element()
    }

    /// The search field at the top of the history window, made in the panel's own window the
    /// first time it draws.
    fn recent_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<InputState> {
        if let Some((input, _)) = &self.board.recent_search {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search answers"));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |_: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        self.board.recent_search = Some((input.clone(), vec![subscription]));
        input
    }

    /// The history window: every row of Recent, newest first under day headings, with a search
    /// over their titles and answers. A click opens what the drawer's row opens.
    pub(super) fn recent_history_panel(
        &mut self,
        p: &ChatAppearance,
        measured: Rc<Cell<(f32, f32, f32)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows: Vec<Value> = self.snapshot["workDock"]["recent"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let s = p.scale;
        let input = self.recent_search(window, cx);
        let query = input.read(cx).value().trim().to_lowercase();
        let shown: Vec<&Value> = rows
            .iter()
            .filter(|row| {
                query.is_empty()
                    || text(row, "title").to_lowercase().contains(&query)
                    || text(row, "outcome").to_lowercase().contains(&query)
                    || text(&row["readOnly"], "answer")
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        let count = match rows.len() {
            1 => "1 answer".to_string(),
            n => format!("{n} answers"),
        };
        let (done_icon, done_color) = super::work_cards::status_look("finished", p);
        let mark = Self::panel_mark(done_icon, done_color, "", p);
        let band = self.panel_band(Some(mark), count, None, p, cx);
        let title_line = PROSE_LINE_HEIGHT + 3.0;
        let head = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(10.0 * s))
            .px(px(PANEL_PAD_X * s))
            .pb(px(10.0 * s))
            .child(
                div()
                    .id("recent-history-title")
                    .role(gpui::Role::Heading)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_size(px((PROSE_SIZE + 2.0) * s))
                    .line_height(px(title_line * s))
                    .text_color(p.strengthened(p.prose))
                    .child("Answered in the last 24 hours"),
            )
            .child(
                div()
                    .id("recent-history-search")
                    .px(px(10.0 * s))
                    .py(px(5.0 * s))
                    .rounded(px(7.0 * s))
                    .border_1()
                    .border_color(p.foreground.opacity(0.1))
                    .child(
                        Input::new(&input)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false)
                            .w_full()
                            .p_0()
                            .text_size(px(13.0 * s))
                            .text_color(p.foreground)
                            .placeholder_color(p.muted.opacity(0.7))
                            .caret_color(p.foreground),
                    ),
            );
        let mut list = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s));
        let mut last_day = String::new();
        for (index, row) in shown.iter().enumerate() {
            let day = row["at"].as_i64().map(day_label).unwrap_or_default();
            if !day.is_empty() && day != last_day {
                list = list.child(
                    div()
                        .px(px(8.0 * s))
                        .pt(px(if index == 0 { 2.0 } else { 10.0 } * s))
                        .pb(px(4.0 * s))
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child(day.clone()),
                );
                last_day = day;
            }
            list = list.child(self.recent_history_row(row, index, p, cx));
        }
        if shown.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0 * s))
                    .py(px(6.0 * s))
                    .text_color(p.muted)
                    .child(if rows.is_empty() {
                        "Nothing answered in the last 24 hours."
                    } else {
                        "No answer matches."
                    }),
            );
        }
        let measure = |part: usize, measured: Rc<Cell<(f32, f32, f32)>>| {
            gpui::canvas(
                move |bounds, _, _| {
                    let mut now = measured.get();
                    let height = f32::from(bounds.size.height);
                    if part == 0 {
                        now.0 = height;
                    } else {
                        now.1 = height;
                    }
                    measured.set(now);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        };
        measured.set((measured.get().0, measured.get().1, 0.0));
        Some(
            div()
                .id("recent-history-content")
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .min_h_0()
                .text_color(p.primary)
                .role(gpui::Role::Dialog)
                .aria_label("Answered in the last 24 hours")
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .child(band)
                        .child(head)
                        .child(measure(0, measured.clone())),
                )
                .child(
                    div()
                        .id("recent-history-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .relative()
                                .px(px((PANEL_PAD_X - 8.0) * s))
                                .pb(px(16.0 * s))
                                .child(list)
                                .child(measure(1, measured)),
                        ),
                )
                .into_any_element(),
        )
    }

    /// "From", the sender's logo and name: a click opens its chat where this was asked.
    fn recent_from_line(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sender = &row["sender"];
        if !sender.is_object() {
            return None;
        }
        let s = p.scale;
        let agent = text(sender, "agent");
        let logo = crate::app::helpers::workspace_tab_agent_icon_path(&agent).map(|path| {
            svg()
                .path(path)
                .flex_shrink_0()
                .size(px(13.0 * s))
                .text_color(gpui::rgb(super::option_pills::agent_accent(&agent, p)))
        });
        let open = row["openThread"].clone();
        let name = text(sender, "title");
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.0 * s))
                .min_w_0()
                .text_size(px(PROSE_SIZE * 0.93 * s))
                .line_height(px(PROSE_LINE_HEIGHT * s))
                .text_color(p.muted)
                .child(div().flex_shrink_0().child("From"))
                .children(logo)
                .child(
                    div()
                        .id("recent-answer-from")
                        .min_w_0()
                        .truncate()
                        .child(name.clone())
                        .when(open.is_object(), |el| {
                            el.role(gpui::Role::Button)
                                .aria_label(format!("Open chat {name}"))
                                .text_color(p.card_muted)
                                .chat_cursor_pointer()
                                .hover(|style| style.text_color(p.foreground).underline())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_dock_ask_modal(cx);
                                    this.invoke(open.clone(), cx);
                                }))
                        }),
                )
                .into_any_element(),
        )
    }

    /// An answered ask's read-only view: its title with its green mark, what it asked (details, a
    /// command), who sent it, its choices with the reader's pick marked, the words they typed, Show
    /// in chat and Reply.
    pub(super) fn recent_answer_panel(
        &mut self,
        row: &Value,
        p: &ChatAppearance,
        measured: Rc<Cell<(f32, f32, f32)>>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let key = text(row, "key");
        let title = text(row, "title");
        let (icon, color) = recent_row_mark(row, p);
        let read_only = &row["readOnly"];
        let age = text(row, "age");
        // The core's age is "now", "5m", "26h" or "3d": only a duration takes "ago".
        // A seen status says "Seen" (gx-chat-core `settledWord`).
        let word = Some(text(row, "settledWord"))
            .filter(|word| !word.is_empty())
            .unwrap_or_else(|| "Answered".to_string());
        let status = if age.is_empty() {
            word
        } else if age.starts_with(|c: char| c.is_ascii_digit()) {
            format!("{word} {age} ago")
        } else {
            format!("{word} {age}")
        };
        let back = self.board.recent_back.then(|| {
            div()
                .id("recent-answer-back")
                .role(gpui::Role::Button)
                .aria_label("Back to all answers")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .text_size(px(12.0 * s))
                .text_color(p.muted)
                .chat_cursor_pointer()
                .hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.06))
                        .text_color(p.foreground)
                })
                .child("All answers")
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_recent_history(window, cx);
                }))
                .into_any_element()
        });
        let mark = Self::panel_mark(icon, color, &text(row, "availability"), p);
        // Its ⋯, for what is not on the card itself.
        let more = (!self.opened_row_menu(row).is_empty()).then(|| {
            let menu_row = row.clone();
            crate::app::window::page_controls::control_button(
                "recent-answer-more",
                "titlebar/dots.svg",
                "More actions",
                crate::app::window::page_controls::ControlGlass::for_theme(p.light),
            )
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let rows = this.opened_row_menu(&menu_row);
                    this.show_dock_row_menu(rows, event.position(), window, cx);
                }),
            )
            .into_any_element()
        });
        let controls = (back.is_some() || more.is_some()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .children(back)
                .children(more)
                .into_any_element()
        });
        let band = self.panel_band(Some(mark), status, controls, p, cx);
        let title_line = PROSE_LINE_HEIGHT + 3.0;
        let body = p.strengthened(p.prose);
        let head = div()
            .flex()
            .flex_col()
            .gap(px(4.0 * s))
            .flex_shrink_0()
            .px(px(PANEL_PAD_X * s))
            .pb(px(10.0 * s))
            .child(
                div()
                    .id("recent-answer-title")
                    .role(gpui::Role::Heading)
                    .w_full()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(self.text_view_look(
                        format!("recent-answer-title:{key}"),
                        title_markdown(&title, &row["titleRuns"]),
                        &Value::Null,
                        p,
                        super::rich_markdown::TextLook {
                            color: body,
                            semibold: false,
                            size: PROSE_SIZE + 2.0,
                            line_height: title_line,
                            arrow: true,
                            quiet_links: true,
                        },
                        cx,
                    )),
            )
            .children(self.recent_from_line(row, p, cx))
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(Self::panel_text_menu));

        let mut column = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.0 * s))
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s));
        let asked = text(read_only, "asked");
        if !asked.is_empty() {
            column = column.child(div().text_color(p.card_muted).child(asked));
        }
        let detail = text(row, "body");
        if !detail.is_empty() {
            column = column.child(self.ask_markdown(
                &format!("recent-answer:{key}"),
                &detail,
                row["realBody"].as_str(),
                p.card_muted,
                PROSE_SIZE,
                PROSE_LINE_HEIGHT,
                p,
                cx,
            ));
        }
        let details_body = text(row, "detailsBody");
        if !details_body.is_empty() && self.board.dock_modal_for_agents {
            column = column.child(self.for_agents_box(
                &key,
                &details_body,
                row["realDetailsBody"].as_str(),
                p,
                cx,
            ));
        }
        let command = text(read_only, "command");
        if !command.is_empty() {
            column = column.child(self.ask_markdown(
                &format!("recent-answer-command:{key}"),
                &fenced(&command),
                read_only["copyCommand"].as_str().map(fenced).as_deref(),
                p.card_muted,
                PROSE_SIZE,
                PROSE_LINE_HEIGHT,
                p,
                cx,
            ));
        }
        let choices: Vec<Value> = read_only["choices"].as_array().cloned().unwrap_or_default();
        if !choices.is_empty() {
            let mut list = div().flex().flex_col().gap(px(6.0 * s));
            for (index, choice) in choices.iter().enumerate() {
                let picked = choice["picked"] == true;
                let letter = char::from(b'A' + (index % 26) as u8).to_string();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0 * s))
                        .px(px(10.0 * s))
                        .py(px(6.0 * s))
                        .rounded(px(8.0 * s))
                        .border_1()
                        .border_color(p.foreground.opacity(0.08))
                        .when(picked, |el| el.bg(p.foreground.opacity(0.08)))
                        .text_color(if picked { p.foreground } else { p.muted })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.0 * s))
                                .text_color(p.muted)
                                .child(letter),
                        )
                        .child(div().flex_1().min_w_0().child(text(choice, "label")))
                        .when(picked, |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(12.0 * s))
                                    .text_color(p.muted)
                                    .child("Your answer"),
                            )
                        }),
                );
            }
            column = column.child(list);
        }
        let said = text(read_only, "said");
        let answer = text(read_only, "answer");
        // Typed words, or the answer of an ask that offered no choices (an approval's Allow, a
        // task's Done).
        let (label, words) = if !said.is_empty() {
            ("Your reply", said)
        } else if choices.is_empty() && !answer.is_empty() {
            ("Your answer", answer)
        } else {
            ("", String::new())
        };
        if !words.is_empty() {
            column = column.child(
                div()
                    .px(px(10.0 * s))
                    .py(px(8.0 * s))
                    .rounded(px(8.0 * s))
                    .bg(p.foreground.opacity(0.05))
                    .flex()
                    .flex_col()
                    .gap(px(2.0 * s))
                    .child(
                        div()
                            .text_size(px(12.0 * s))
                            .text_color(p.muted)
                            .child(label),
                    )
                    .child(div().text_color(p.foreground).child(words)),
            );
        }

        let show = row["showInChat"].clone();
        let status_action = row["statusAction"]
            .is_object()
            .then(|| {
                self.status_action_button(
                    &format!("recent-answer:{key}:action"),
                    &row["statusAction"],
                    p,
                    cx,
                )
            })
            .flatten();
        let reply = row["replyTo"].is_object().then(|| {
            self.dock_reply_icon(
                &format!("recent-answer:{key}"),
                &Self::reply_answer(&row["replyTo"], "", false),
                false,
                p,
                cx,
            )
        });
        let foot = (show.is_object() || status_action.is_some() || reply.is_some()).then(|| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap(px(8.0 * s))
                .px(px(PANEL_PAD_X * s))
                .py(px(12.0 * s))
                .border_t_1()
                .border_color(p.foreground.opacity(0.08))
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .children(status_action),
                )
                .child(div().flex_1())
                .when(show.is_object(), |foot| {
                    foot.child(
                        div()
                            .id("recent-answer-show")
                            .role(gpui::Role::Button)
                            .flex()
                            .items_center()
                            .gap(px(6.0 * s))
                            .px(px(12.0 * s))
                            .py(px(5.0 * s))
                            .rounded(px(7.0 * s))
                            .border_1()
                            .border_color(p.foreground.opacity(0.1))
                            .bg(p.foreground.opacity(0.05))
                            .text_size(px(13.0 * s))
                            .text_color(p.foreground)
                            .chat_cursor_pointer()
                            .hover(|style| style.bg(p.foreground.opacity(0.09)))
                            .child(
                                svg()
                                    .path("titlebar/message-share.svg")
                                    .size(px(13.0 * s))
                                    .text_color(p.muted),
                            )
                            .child("Show in chat")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_dock_ask_modal(cx);
                                this.invoke(show.clone(), cx);
                            })),
                    )
                })
                .children(reply)
        });
        let has_foot = foot.is_some();
        let measure = |part: usize, measured: Rc<Cell<(f32, f32, f32)>>| {
            gpui::canvas(
                move |bounds, _, _| {
                    let mut now = measured.get();
                    let height = f32::from(bounds.size.height);
                    match part {
                        0 => now.0 = height,
                        1 => now.1 = height,
                        _ => now.2 = height,
                    }
                    measured.set(now);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        };
        if !has_foot {
            measured.set((measured.get().0, measured.get().1, 0.0));
        }
        Some(
            div()
                .id("recent-answer-content")
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .min_h_0()
                .text_color(p.primary)
                .role(gpui::Role::Dialog)
                .aria_label(title.clone())
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .child(band)
                        .child(head)
                        .child(measure(0, measured.clone())),
                )
                .child(
                    div()
                        .id("recent-answer-text")
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(Self::panel_text_menu))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .relative()
                                .px(px(PANEL_PAD_X * s))
                                .pb(px(16.0 * s))
                                .child(column)
                                .child(measure(1, measured.clone())),
                        ),
                )
                .when_some(foot, |panel, foot| {
                    panel.child(div().relative().child(foot).child(measure(2, measured)))
                })
                .into_any_element(),
        )
    }
}
