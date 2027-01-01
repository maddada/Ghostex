//! One item of the Inbox: its mark, title, what an approval would allow, and the buttons that
//! answer it without opening its chat.
//!
//! CDXC:Inbox 2026-12-26 WHY:
//! An approval is never answered blind: its row says what is asked and has no Allow, and the card it
//! opens shows the command or path it allows, and says when some of it is cut.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User, of rows with their reason or command under them: "i want every item in the inbox to just be 1 line item", and that text belongs in "the floating card when i click on one of these items". So no row has a second line, also not for an answer that did not go through.

use std::rc::Rc;

use ghostex_gx_chat_core::extras::inbox_review::merges;
use ghostex_gx_chat_core::extras::row_asks::{Asks, asks};
use ghostex_gx_core::{InboxProject, InboxStepId};
use ghostex_gx_protocol::suggestion_types;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use super::menus::{MenuItems, MenuPlace, item_menu};
use super::page::{InboxPage, ListedRow, session_of};
use super::parts::{COMMAND_TEXT, ROW_TEXT, age, at, icon_at, icon_button, small_button};
use crate::app::gx_store::{InboxWrite, done_words};
use crate::app::native_chat::fonts::label_width;
use crate::app::native_chat::plain_step::{self, StepLook};
use crate::app::native_chat::{
    AGE_WIDTH, COMMENT_ICON, DISMISS_ICON, PAUSE_ICON, QUEUE_ICON, mark_text, rating_mark,
    rating_of, repeat_mark, rest_mark,
};
use crate::app::native_sidebar::status::{APPROVAL_COLOR, QUESTION_COLOR};
use crate::app::screenshot_mode::{masked_command, masked_string};
use crate::app::window::native_modal_kit::{ModalPalette, hsla, ui_hover_wash};
use crate::ui_fonts::UI_FONT;

/// A command longer than this shows its start and says there is more.
const SHORT_LINES: usize = 3;
const SHORT_CHARS: usize = 240;
/// The least a one-line row's icon and title take; past it the project's name is cut.
const TITLE_LEAST: f32 = 45.0;

pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    let words = value[key].as_str().unwrap_or_default();
    if value["kind"] == "savedAnswer" && key == "detail" {
        ghostex_i18n::tr(words)
    } else {
        words
    }
}

/// Whether `row` is a notice: a secret request, an approval, a pairing or another ask with a card of
/// its own. It is one line that says what is asked, and opens its card floating over the list
/// (CDXC:Inbox 2026-12-26 in gx-chat-core `notice_rows.rs`).
pub(crate) fn is_notice(row: &Value) -> bool {
    matches!(text(row, "kind"), "secret" | "approval") || !text(row, "notice").is_empty()
}

/// The icon of a row, by its name in the titlebar's set, for the search.
pub(crate) fn row_icon(row: &Value) -> &'static str {
    let own = if row["review"].is_object() {
        Some(crate::app::native_chat::review_icon(&row["review"]))
    } else {
        (row["kind"] == "suggestion").then(|| crate::app::native_chat::suggestion_icon(row))
    };
    if let Some(path) = own {
        return path
            .strip_prefix("titlebar/")
            .and_then(|name| name.strip_suffix(".svg"))
            .unwrap_or(path);
    }
    match text(row, "kind") {
        "approval" => "shield-alert",
        "page" => "file-text",
        "todo" => "checkbox",
        "blocked" => "barrier-block",
        "wait" => "clock",
        _ if row["finished"] == true => "circle-check",
        _ => "help-circle",
    }
}

/// The button of an item under Review, its word and what it runs: Merge on what waits for that, else
/// Seen, also where its computer's Ghostex still offers to approve it (CDXC:Inbox 2026-12-30 in
/// gx-chat-core extras/inbox_review.rs).
pub(super) fn review_press(row: &Value) -> Option<(&'static str, Value)> {
    if !row["review"].is_object() {
        return None;
    }
    let (word, command) = if merges(row) {
        ("Merge", &row["review"]["approve"]["command"])
    } else {
        ("Seen", &row["read"])
    };
    command.is_object().then(|| (word, command.clone()))
}

pub(super) fn mark(row: &Value, p: &ModalPalette) -> (&'static str, Rgba) {
    let pink = gpui::rgb(QUESTION_COLOR);
    if row["review"].is_object() {
        return (
            crate::app::native_chat::review_icon(&row["review"]),
            crate::app::native_chat::review_blue(p.light),
        );
    }
    match text(row, "kind") {
        "secret" => (
            "titlebar/lock.svg",
            crate::app::native_chat::secret_lock_color(p.light)
                .map_or(gpui::rgb(APPROVAL_COLOR), gpui::Rgba::from),
        ),
        "approval" => ("titlebar/shield-alert.svg", gpui::rgb(APPROVAL_COLOR)),
        "page" => ("titlebar/file-text.svg", pink),
        "todo" => ("titlebar/checkbox.svg", pink),
        "blocked" => ("titlebar/barrier-block.svg", pink),
        "wait" => ("titlebar/clock.svg", pink),
        "suggestion" => (crate::app::native_chat::suggestion_icon(row), p.muted),
        _ if row["finished"] == true => ("titlebar/circle-check.svg", p.success),
        _ => ("titlebar/help-circle.svg", pink),
    }
}

/// A suggestion's rating, as in its chat; `place` tells the lists apart that show the row `key`.
pub(super) fn row_rating(
    place: &str,
    key: &str,
    row: &Value,
    p: &ModalPalette,
) -> Option<gpui::AnyElement> {
    rating_mark(
        format!("{place}-{key}"),
        row,
        at(ROW_TEXT),
        hsla(p.foreground),
        hsla(p.muted),
        p.light,
    )
}

/// How often a suggestion came up ("x3"), left of its rating.
pub(super) fn row_repeats(
    place: &str,
    key: &str,
    row: &Value,
    p: &ModalPalette,
) -> Option<gpui::AnyElement> {
    repeat_mark(format!("{place}-{key}"), row, at(ROW_TEXT), hsla(p.muted))
}

/// The word in front of a suggestion's title ("Save time"), as in its chat.
pub(super) fn suggestion_word(row: &Value, p: &ModalPalette) -> Option<gpui::Div> {
    let word = crate::app::native_chat::suggestion_word(row);
    (!word.is_empty()).then(|| {
        div()
            .flex_shrink_0()
            .text_size(at(ROW_TEXT))
            .text_color(hsla(p.muted))
            .child(word)
    })
}

/// The start of `code` as a row shows it, and whether there is more of it.
fn short(code: &str) -> (String, bool) {
    let lines: Vec<&str> = code.lines().collect();
    let mut out = lines[..lines.len().min(SHORT_LINES)].join("\n");
    let mut cut = lines.len() > SHORT_LINES;
    if out.chars().count() > SHORT_CHARS {
        out = out.chars().take(SHORT_CHARS).collect();
        cut = true;
    }
    if cut {
        out.push('\u{2026}');
    }
    (out, cut)
}

/// How wide Allow and Deny both are on a row: as the wider one, so they stand under each other from
/// row to row in every language.
fn answer_width(cx: &gpui::App) -> Pixels {
    let size = f32::from(at(ROW_TEXT));
    ["Allow", "Deny"]
        .map(|label| {
            let label = ghostex_i18n::tr(label);
            px(label_width(label, UI_FONT, FontWeight::NORMAL, size, cx).ceil()) + at(20.0)
        })
        .into_iter()
        .fold(at(58.0), Pixels::max)
}

/// How high a row is.
pub(super) const ROW: f32 = 36.0;
/// Where a row's title starts, and the middle of its line.
pub(super) const TITLE_AT: (f32, f32) = (55.0, 18.0);

impl InboxPage {
    /// One row; `named` says which project it is from.
    pub(super) fn row_line(
        &self,
        listed: &ListedRow,
        key: String,
        named: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (project, row) = (listed.project.get(), listed.get());
        // Why an answer did not go through is on a notice's card.
        let notice = is_notice(row);
        let refused = if notice { "" } else { text(row, "refused") }.to_string();
        let session = session_of(project, row);
        let (icon, color) = mark(row, p);
        // What a held step touches stands beside its question, as on a waiting approval's row.
        let held = plain_step::folds(&row["step"]).then(|| {
            let targets: Vec<&str> = (row["step"]["targets"].as_array().into_iter().flatten())
                .map(|target| text(target, "fullText"))
                .collect();
            format!("{} {}", text(row, "title"), targets.join(", "))
        });
        let title = masked_string(match text(row, "notice") {
            "" => held.as_deref().unwrap_or(text(row, "title")).trim_end(),
            asked => asked,
        });
        let finished = row["finished"] == true;
        let review = &row["review"];
        // For review reads like a ping until it was opened; the rest of what is finished is quiet,
        // and so is a ping that was marked read.
        let quiet = if finished {
            !review.is_object() || review["opened"] == true
        } else {
            row["kind"] != "savedAnswer" && row["unread"] == false
        };
        let from = masked_string(text(row, "from"));
        let detail = match text(review, "what") {
            // A held step's detail holds its whole command: its row's tooltip says what it touches.
            "" if plain_step::folds(&row["step"]) => text(&row["step"]["targets"][0], "fullText"),
            "" => text(row, "detail"),
            what => what,
        };
        let tip = match (from.is_empty(), detail) {
            (true, "") => title.clone(),
            (true, detail) => masked_string(detail),
            (false, "") => from.clone(),
            (false, detail) => format!("{from}\n\n{}", masked_string(detail)),
        };
        // The whole answer, which its one line may cut.
        let saved = row["kind"] == "savedAnswer";
        let tip = match saved {
            true => format!("{}\n\n{tip}", masked_string(text(row, "command"))),
            false => tip,
        };
        let wash = ui_hover_wash(p.foreground);
        let open_key = key.clone();
        let menu: MenuItems = Rc::new({
            let (listed, session, key) = (listed.clone(), session, key.clone());
            move || {
                item_menu(
                    &session,
                    listed.get(),
                    &key,
                    MenuPlace::Row,
                    false,
                    false,
                    false,
                )
            }
        });
        let more = menu.clone();
        let menu_name = format!("inbox-row-menu-{key}");
        let (press_name, press_menu) = (menu_name.clone(), menu.clone());
        // At rest its time; its buttons and ⋯ take that place under the pointer or the keyboard. A
        // suggestion's time and rating stay, and its buttons come before them (`rating_mark`).
        let at_rest = self.at_rest(&key, cx);
        let busy = row["busy"] == true;
        let time_stays = suggestion_word(row, p).is_some() || rating_of(row).is_some();
        let line = v_flex().id(SharedString::from(format!("inbox-row-{key}")));
        let line = self
            .rests(line, &key, cx)
            .w_full()
            .rounded(at(8.0))
            .hover(move |row| row.bg(hsla(wash)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let at = gpui::Bounds::new(event.position, gpui::size(px(1.0), px(1.0)));
                    this.show_menu(menu_name.clone(), menu(), at, None, window, cx);
                }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_h(at(ROW))
                    .pl(at(30.0))
                    .pr(at(8.0))
                    .gap_x(at(10.0))
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("inbox-open-{key}")))
                            .role(gpui::Role::Button)
                            .aria_label(title.clone())
                            .tab_index(0)
                            .flex_1()
                            // Its icon and the start of the title, which nothing ever covers.
                            .min_w(at(TITLE_LEAST))
                            .h(at(ROW))
                            .gap(at(10.0))
                            .cursor_pointer()
                            .rounded(at(6.0))
                            .focus_visible({
                                let ring = p.focus_border;
                                move |line| {
                                    line.shadow(
                                        crate::app::window::native_modal_kit::ui_focus_ring_inset(
                                            ring,
                                        ),
                                    )
                                }
                            })
                            .child(icon_at(icon, 15.0, color))
                            .children(suggestion_word(row, p))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(at(ROW_TEXT))
                                    .text_color(hsla(if quiet { p.muted } else { p.foreground }))
                                    .child(title.clone()),
                            )
                            // The visitors whose answers to its share link the user has not seen.
                            .when(!text(row, "peopleAnswered").is_empty(), |line| {
                                line.child(
                                    div()
                                        .flex_shrink_0()
                                        .max_w(at(200.0))
                                        .truncate()
                                        .text_size(at(ROW_TEXT))
                                        .text_color(hsla(p.muted))
                                        .child(masked_string(format!(
                                            "{} answered",
                                            text(row, "peopleAnswered")
                                        ))),
                                )
                            })
                            .when(!refused.is_empty(), |line| {
                                line.child(
                                    // Shares the line with a long title, so both keep their start.
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(at(ROW_TEXT))
                                        .text_color(hsla(p.destructive))
                                        .child(masked_string(refused)),
                                )
                            })
                            .tooltip(move |window, cx| {
                                crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(
                                move |this, event: &gpui::ClickEvent, window, cx| {
                                    // Its chat is gone, so there is nothing to open but what it can do.
                                    if saved {
                                        let at = gpui::Bounds::new(
                                            event.position(),
                                            gpui::size(px(1.0), px(1.0)),
                                        );
                                        let name = press_name.clone();
                                        this.show_menu(name, press_menu(), at, None, window, cx);
                                        return;
                                    }
                                    let id = InboxStepId(open_key.clone());
                                    this.with_app(cx, move |app, cx| app.open_in_inbox_run(id, cx));
                                },
                            )),
                    )
                    .child(
                        h_flex()
                            .max_w_full()
                            .min_w_0()
                            .justify_end()
                            .ml_auto()
                            .min_h(at(ROW))
                            .gap_x(at(10.0))
                            .gap_y(at(4.0))
                            .when(!at_rest && named, |line| {
                                line.child(
                                    div()
                                        .min_w_0()
                                        .max_w(at(180.0))
                                        .truncate()
                                        .text_size(at(ROW_TEXT))
                                        .text_color(hsla(p.muted))
                                        .child(masked_string(project.name.clone())),
                                )
                            })
                            .when(at_rest && !busy, |line| {
                                line.children(rest_mark(row).map(|words| {
                                    mark_text(words, at(ROW_TEXT), hsla(p.foreground))
                                }))
                            })
                            .when(!at_rest || busy, |line| {
                                line.children(self.row_buttons(project, row, &key, p, cx))
                            })
                            .when(!at_rest, |line| {
                                line.child(self.more_button(
                                    SharedString::from(format!("inbox-more-{key}")),
                                    None,
                                    more,
                                    p,
                                    cx,
                                ))
                            })
                            .when(time_stays || (at_rest && !busy), |line| {
                                line.children(row_repeats("inbox-repeats", &key, row, p))
                                    .children(row_rating("inbox-rating", &key, row, p))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .min_w(at(AGE_WIDTH))
                                            .text_right()
                                            .whitespace_nowrap()
                                            .text_size(at(ROW_TEXT))
                                            .text_color(hsla(p.muted))
                                            .child(age(row["at"].as_i64())),
                                    )
                            }),
                    ),
            );
        line.into_any_element()
    }

    /// What an approval lets the agent do on its card, whole or with its cut said.
    pub(super) fn allows(
        &self,
        row: &Value,
        key: &str,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let step = &row["step"];
        if plain_step::folds(step) {
            let open = plain_step::shows(step, self.whole.contains(key));
            let toggle_key = key.to_string();
            let look = StepLook {
                scale: f32::from(at(100.0)) / 100.0,
                ink: hsla(p.foreground),
                muted: hsla(p.muted),
                fill: hsla(p.raised),
                danger: hsla(p.destructive),
                warning: gpui::rgb(0xf5a524).into(),
            };
            let toggle = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                if !this.whole.remove(&toggle_key) {
                    this.whole.insert(toggle_key.clone());
                }
                cx.notify();
            });
            return Some(plain_step::draw(step, key, open, look, toggle).into_any_element());
        }
        let allows = &row["allows"];
        if !allows.is_object() {
            return None;
        }
        let code = text(allows, "code");
        let whole = self.whole.contains(key);
        let (start, cut) = short(code);
        let shown = if whole { code.to_string() } else { start };
        let line = |words: &str| {
            div()
                .text_size(at(COMMAND_TEXT))
                .line_height(at(17.0))
                .text_color(hsla(p.muted))
                .child(masked_string(words))
        };
        let toggle_key = key.to_string();
        Some(
            v_flex()
                .gap(at(4.0))
                .when(!text(allows, "path").is_empty(), |column| {
                    column.child(line(text(allows, "path")))
                })
                .when(!shown.is_empty(), |column| {
                    column.child(
                        div()
                            .px(at(9.0))
                            .py(at(6.0))
                            .rounded(at(6.0))
                            .bg(hsla(p.raised))
                            .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                            .text_size(at(COMMAND_TEXT))
                            .line_height(at(18.0))
                            .text_color(hsla(p.foreground))
                            .child(masked_command(shown)),
                    )
                })
                .when(cut, |column| {
                    column.child(
                        div()
                            .id(SharedString::from(format!("inbox-whole-{key}")))
                            .role(gpui::Role::Button)
                            .text_size(at(COMMAND_TEXT))
                            .text_color(hsla(p.muted))
                            .cursor_pointer()
                            .hover({
                                let ink = p.foreground;
                                move |link| link.text_color(hsla(ink))
                            })
                            .child(if whole { "Show less" } else { "Show all of it" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.whole.remove(&toggle_key) {
                                    this.whole.insert(toggle_key.clone());
                                }
                                cx.notify();
                            })),
                    )
                })
                .when(!text(allows, "more").is_empty(), |column| {
                    column.child(line(text(allows, "more")))
                })
                .when(!text(allows, "why").is_empty(), |column| {
                    column.child(line(text(allows, "why")))
                })
                .into_any_element(),
        )
    }

    fn row_buttons(
        &self,
        project: &InboxProject,
        row: &Value,
        key: &str,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let session = session_of(project, row);
        let id = |name: &str| SharedString::from(format!("inbox-{name}-{key}"));
        let title = text(row, "title").to_string();
        let mut buttons = Vec::new();
        // Copy and Remove are in its menu (CDXC:Inbox 2026-12-26 DECISION, inbox_list/read.rs).
        if row["kind"] == "savedAnswer" {
            return buttons;
        }
        if row["busy"] == true {
            buttons.push(
                div()
                    .flex_shrink_0()
                    .text_size(at(ROW_TEXT))
                    .text_color(hsla(p.muted))
                    .child("Sending\u{2026}")
                    .into_any_element(),
            );
            return buttons;
        }
        let page = text(&row["page"], "url").to_string();
        let has_page = !page.is_empty();
        if has_page {
            let session = session.clone();
            buttons.push(
                small_button(id("page"), None, "Open page", false, p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_page(session.clone(), page.clone(), cx)
                    }))
                    .into_any_element(),
            );
        }
        if row["finished"] == true {
            if let Some((word, command)) = review_press(row) {
                let row = row.clone();
                let done = if word == "Merge" { "Approved" } else { word };
                buttons.push(
                    small_button(id("approve"), None, word, false, p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer(
                                session.clone(),
                                &row,
                                command.clone(),
                                Some(done_words(done, &title)),
                                cx,
                            )
                        }))
                        .into_any_element(),
                );
            } else if row["read"].is_object() {
                let row = row.clone();
                buttons.push(
                    small_button(id("read"), None, "Seen", false, p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer(
                                session.clone(),
                                &row,
                                row["read"].clone(),
                                Some(done_words("Seen", &title)),
                                cx,
                            )
                        }))
                        .into_any_element(),
                );
            }
            return buttons;
        }
        let role = |role: &str| {
            let answers = row["answers"].as_array()?;
            answers.iter().find(|answer| answer["role"] == role)
        };
        if let (Some(allow), Some(deny)) = (role("allow"), role("deny")) {
            // The same two words on every row, whatever its card calls them, so they line up.
            let width = answer_width(cx);
            return [("Allow", allow), ("Deny", deny)]
                .into_iter()
                .map(|(label, answer)| {
                    let (session, row) = (session.clone(), row.clone());
                    let says = text(answer, "label").to_string();
                    let command = answer["command"].clone();
                    let words = done_words(&format!("Sent: {says}"), &title);
                    small_button(id(label), None, label, false, p)
                        .min_w(width)
                        .justify_center()
                        .when(says != label, |button| {
                            button.tooltip(move |window, cx| {
                                crate::app::screenshot_mode::tooltip(says.clone()).build(window, cx)
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer(
                                session.clone(),
                                &row,
                                command.clone(),
                                Some(words.clone()),
                                cx,
                            )
                        }))
                        .into_any_element()
                })
                .collect();
        }
        if is_notice(row) {
            let open_key = key.to_string();
            let label = match text(row, "kind") {
                "secret" => "Enter secret",
                _ => "Answer",
            };
            return vec![
                small_button(id("notice"), None, label, false, p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = InboxStepId(open_key.clone());
                        this.with_app(cx, move |app, cx| app.open_in_inbox_run(id, cx));
                    }))
                    .into_any_element(),
            ];
        }
        let answers = row["answers"]
            .as_array()
            .filter(|_| row["multiple"] != true);
        let queue_it = (answers.into_iter().flatten()).find(|answer| answer["queues"] == true);
        // Icons, as on its row in the chat's Inbox (CDXC:Coordinators 2026-12-26 DECISION,
        // native_chat/suggestion_queue.rs). Reply and the rest of it are on its card.
        if let Some(queue_it) = queue_it {
            let dismiss = super::run::run_dismiss(row).unwrap_or_default();
            let queued = crate::app::gx_store::queued_in(row);
            let row_comment = row["comment"].clone();
            let comment_after = match row["pause"]["command"].is_object() {
                true => "pause",
                false => "queue",
            };
            for (name, icon, label, command, words) in [
                (
                    "queue",
                    QUEUE_ICON,
                    suggestion_types::HANDLE_IT,
                    &queue_it["command"],
                    done_words(&queued, &title),
                ),
                (
                    "pause",
                    PAUSE_ICON,
                    suggestion_types::QUEUE_PAUSED,
                    &row["pause"]["command"],
                    done_words(&queued, &title),
                ),
                (
                    "dismiss",
                    DISMISS_ICON,
                    suggestion_types::DISMISS,
                    &dismiss,
                    done_words("Discarded", &title),
                ),
            ] {
                if !command.is_object() {
                    continue;
                }
                let (session, row, command) = (session.clone(), row.clone(), command.clone());
                buttons.push(
                    icon_button(id(name), icon, label, p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer_on(
                                session.clone(),
                                &row,
                                command.clone(),
                                Some(words.clone()),
                                cx,
                            )
                        }))
                        .into_any_element(),
                );
                // Before Discard: its card opens with the box to write in.
                if name == comment_after && row_comment["command"].is_object() {
                    let open_key = key.to_string();
                    buttons.push(
                        icon_button(id("comment"), COMMENT_ICON, suggestion_types::REPLY, p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let key = open_key.clone();
                                this.with_app(cx, move |app, cx| {
                                    app.write_in_inbox_run(&key, InboxWrite::Comment, cx)
                                });
                            }))
                            .into_any_element(),
                    );
                }
            }
            return buttons;
        }
        match answers.map(Vec::as_slice) {
            // Few enough to stand on the row: Done, and Merge with Not yet, as in the chat's Inbox.
            Some(few) if few.len() == 1 || few.len() == 2 && asks(row) == Some(Asks::Merge) => {
                for (index, answer) in few.iter().enumerate() {
                    let (session, row) = (session.clone(), row.clone());
                    let (label, command) =
                        (text(answer, "label").to_string(), answer["command"].clone());
                    let words = done_words(&format!("Sent: {label}"), &title);
                    let tip = text(answer, "tooltip").to_string();
                    buttons.push(
                        small_button(id(&format!("answer-{index}")), None, label, false, p)
                            .when(!tip.is_empty(), |button| {
                                button.tooltip(move |window, cx| {
                                    crate::app::screenshot_mode::tooltip(tip.clone())
                                        .build(window, cx)
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.answer(
                                    session.clone(),
                                    &row,
                                    command.clone(),
                                    Some(words.clone()),
                                    cx,
                                )
                            }))
                            .into_any_element(),
                    );
                }
            }
            Some([_, ..]) => {
                let row = row.clone();
                let items = Rc::new(move || super::menus::choices(&session, &row));
                buttons.push(self.menu_button(id("choices"), "Choices", items, p, cx));
            }
            _ if !has_page => {
                let ask = text(row, "id").to_string();
                buttons.push(
                    small_button(id("chat"), None, "Open chat", false, p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_chat(session.clone(), Some(ask.clone()), cx)
                        }))
                        .into_any_element(),
                )
            }
            _ => {}
        }
        buttons
    }
}
