//! The narrow Inbox beside the current Catch up card.
use super::super::inbox_pings::dock_header_all;
use super::super::work_cards::{CATCH_UP, dock_group_label, dock_row_mark, status_look};
use super::*;
use crate::app::element::{RowKinds, rows_on_screen};
use crate::app::native_inbox::section_chevron;
use crate::app::window::toast::{TOAST_CARD_HEIGHT, list_behind_toast};
use ghostex_gx_chat_core::extras::inbox_hints;
use gpui::SharedString;
use std::rc::Rc;

pub(super) const LIST_WIDTH: f32 = 252.0;
/// What is free at the sides of its rows.
pub(super) const ROWS_LEFT: f32 = 12.0;
pub(super) const ROWS_RIGHT: f32 = 8.0;
/// The room between two rows.
const ROW_GAP: f32 = 1.0;
/// What is free under the notice over their bottom.
pub(super) const NOTICE_FOOT: f32 = 8.0;

impl NativeChatView {
    /// The core keeps the queue in Inbox order even after a jump. Use the very same rows as
    /// the dock for marks and times without copying every card's full contents into the list.
    /// `notice` is the last step's, over the bottom of the rows. With `notices` the rows have room
    /// at their end to be scrolled clear of one.
    pub(super) fn catch_up_list(
        &self,
        value: &Value,
        notice: Option<AnyElement>,
        notices: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let view = &value["listView"];
        let done = &view["done"];
        let lists = self.dock_lists();
        let names = lists.catch_up_names(view, |item| row_name(&text(item, "id")));
        let mut children: Vec<AnyElement> = Vec::new();
        for (at, section) in (view["sections"].as_array().into_iter().flatten()).enumerate() {
            let Some(items) = section["items"].as_array() else {
                continue;
            };
            let ink = if section["id"] == "pings" {
                gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into()
            } else if section["id"] == "review" {
                super::super::inbox_statuses::review_ink(p)
            } else if section["id"] == "suggestions" {
                p.foreground
            } else {
                status_look("finished", p).1
            };
            let folded = section["folded"] == true;
            let fold = section["fold"].clone();
            let motion_key = format!("inbox-catch-up-fold:{}", text(section, "id"));
            let (motion, _) = self.dock_fold(&motion_key, !folded, cx);
            let fresh = folded && items.iter().any(|item| item["fresh"] == true);
            // Its row is folded away, so the head stands in for it.
            let holds = folded && items.iter().any(|item| item["state"] == "current");
            children.push(
                div()
                    .id(SharedString::from(motion_key.clone()))
                    .role(gpui::Role::Button)
                    .aria_label(text(section, "label"))
                    .aria_expanded(!folded)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .pl(px(5.0 * s))
                    .pr(px(8.0 * s))
                    .py(px(5.0 * s))
                    .rounded(px(7.0 * s))
                    .when(!children.is_empty(), |header| header.mt(px(10.0 * s)))
                    .text_color(p.muted)
                    .chat_cursor_pointer()
                    .when(holds, |header| header.bg(p.foreground.opacity(0.08)))
                    .hover(|style| style.bg(p.foreground.opacity(0.05)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(fold.clone(), cx);
                    }))
                    .child(section_chevron(folded, s, p.muted))
                    .child(dock_group_label(&text(section, "label"), p))
                    .child(crate::app::element::count_badge(
                        items.len().to_string(),
                        ink,
                        s,
                    ))
                    .when(fresh, |header| header.child(new_tag(p)))
                    .when(section["readAll"].is_object(), |header| {
                        let kind = text(section, "id");
                        header.child(div().flex_1()).child(dock_header_all(
                            format!("inbox-catch-up-read-all:{kind}"),
                            (kind == "review").then_some("titlebar/checks.svg"),
                            &serde_json::Value::Null,
                            &serde_json::Value::Null,
                            &section["readAll"],
                            p,
                            cx,
                        ))
                    })
                    .into_any_element(),
            );
            if folded && motion.is_none() {
                continue;
            }
            let lines = self.catch_up_list_lines(&names[at], p, cx, {
                let lists = lists.clone();
                move |chat, snapshot, index, p, cx| {
                    let value = &snapshot["workDock"]["catchUp"];
                    let item = &value["listView"]["sections"][at]["items"][index];
                    let row = (item["rowKey"].as_str()).and_then(|key| lists.named(snapshot, key));
                    let menu = row.map_or_else(Vec::new, Self::row_menu);
                    // A page retired while open stays visible even though it has left the dock.
                    let row = row.unwrap_or_else(|| {
                        if item["kind"] == "status" {
                            item
                        } else {
                            &value["ask"]["row"]
                        }
                    });
                    chat.catch_up_list_card(item, row, menu, p, cx)
                }
            });
            children.extend(
                lines.map(|lines| self.disclosure_body_motion(&motion_key, motion, 0.0, lines)),
            );
        }
        // The Done row stays pinned under the scrolling cards, so it is always in reach; the rows
        // it opens go at the end of the cards above it.
        let footer = done.is_object().then(|| {
            children.extend(names.last().and_then(|names| {
                let lists = lists.clone();
                self.catch_up_list_lines(names, p, cx, move |chat, snapshot, index, p, cx| {
                    let done = &snapshot["workDock"]["catchUp"]["listView"]["done"];
                    let item = &done["items"][index];
                    let recent =
                        (item["recentKey"].as_str()).and_then(|key| lists.named(snapshot, key));
                    let menu = done_menu(item, recent);
                    chat.catch_up_list_card(item, &Value::Null, menu, p, cx)
                })
            }));
            let command = done["command"].clone();
            div()
                .flex_shrink_0()
                .pl(px(12.0 * s))
                .pr(px(8.0 * s))
                .py(px(8.0 * s))
                .child(
                    div()
                        .id("inbox-catch-up-list-done")
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .px(px(8.0 * s))
                        .py(px(6.0 * s))
                        .rounded(px(7.0 * s))
                        .text_size(px(11.0 * s))
                        .line_height(px(15.0 * s))
                        .text_color(p.card_muted)
                        .role(gpui::Role::Button)
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.05)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.board.catch_up_list_opened.pressed_for_end();
                            this.invoke(command.clone(), cx);
                        }))
                        .child(div().flex_1().child(format!(
                            "{} \u{b7} {}",
                            text(done, "label"),
                            done["count"].as_u64().unwrap_or_default()
                        )))
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(text(done, "toggle").to_string()),
                        ),
                )
        });
        div()
            .w(px(LIST_WIDTH * s))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(list_behind_toast(
                        div()
                            .id("inbox-catch-up-list")
                            .overflow_y_scroll()
                            .track_scroll(&self.board.catch_up_list_scroll)
                            .on_scroll({
                                let opened = self.board.catch_up_list_opened.clone();
                                move |_, _, _| opened.scrolled_by_hand()
                            })
                            .child(
                                self.board.catch_up_list.content(
                                    &self.board.catch_up_list_scroll,
                                    true,
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(ROW_GAP * s))
                                        .pl(px(ROWS_LEFT * s))
                                        .pr(px(ROWS_RIGHT * s))
                                        .pb(px(12.0 * s
                                            + if notices { TOAST_CARD_HEIGHT } else { 0.0 }))
                                        .children(children)
                                        .child(
                                            self.board
                                                .catch_up_list_opened
                                                .content_end(&self.board.catch_up_list_scroll),
                                        )
                                        .into_any_element(),
                                ),
                            ),
                        notice.is_some().then_some(NOTICE_FOOT * s),
                    ))
                    .children(notice),
            )
            .children(footer)
            .into_any_element()
    }

    /// The list's rows of these `names`, each drawn by `row` while it is on screen.
    fn catch_up_list_lines(
        &self,
        names: &Rc<[SharedString]>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
        row: impl Fn(&Self, &Value, usize, &ChatAppearance, &mut Context<Self>) -> AnyElement + 'static,
    ) -> Option<AnyElement> {
        if names.is_empty() {
            return None;
        }
        let pointed = (self.board.done_hovered.as_ref()).and_then(|id| {
            let name = row_name(id);
            names.iter().position(|row| *row == name)
        });
        let chat = cx.weak_entity();
        let (steady, names) = (self.board.catch_up_list.clone(), names.clone());
        let look = p.clone();
        Some(
            rows_on_screen(
                RowKinds::alike(CATCH_UP, names.len()),
                &self.board.dock_lists.heights,
                p.scale,
                move |index, _, cx| {
                    chat.update(cx, |chat, cx| {
                        row(chat, &chat.snapshot.clone(), index, &look, cx)
                    })
                    .unwrap_or_else(|_| div().into_any_element())
                },
            )
            .gap(px(ROW_GAP * p.scale))
            .always(pointed)
            .placed(move |_, layout, height, step| {
                steady.lines(names.clone(), layout, height, step);
            })
            .into_any_element(),
        )
    }

    /// Keep the time visible. The title gives up space first and stays readable in the tip.
    fn catch_up_list_card(
        &self,
        item: &Value,
        row: &Value,
        menu: Vec<Value>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let state = text(item, "state");
        let current = state == "current" || item["looked"] == true;
        let restore = item["restore"].clone();
        let tip = text(&restore, "tip");
        let open = item["looked"] == true;
        let stays = text(item, "stays");
        let id = text(item, "id");
        let hovered = self.board.done_hovered.as_ref() == Some(&id);
        let gone = !matches!(state.as_str(), "current" | "left");
        let command = item["command"].clone();
        let (icon, icon_color) = if gone {
            ("titlebar/check.svg".into(), p.card_muted)
        } else {
            dock_row_mark(row, p)
        };
        let status = item["kind"] == "status";
        let stamp = text(row, "age");
        let title = crate::app::screenshot_mode::masked_string(text(item, "title"));
        let thread = crate::app::screenshot_mode::masked_string(text(item, "thread"));
        let tip = match state.as_str() {
            "read" => "Seen".to_string(),
            "answered" => "Answered".to_string(),
            "later" => "Skipped".to_string(),
            "snoozed" => "Snoozed".to_string(),
            "dismissed" => "Discarded".to_string(),
            _ if !thread.is_empty() => format!("{title} · {thread}"),
            _ => title.clone(),
        };
        let tip = match stays.as_str() {
            "" => tip,
            why => format!("{tip}. {why}"),
        };
        let name = row_name(&id);
        let row = div()
            .id(name.clone())
            .aria_label(title.clone())
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(8.0 * s))
            .rounded(px(7.0 * s))
            .when(current, |row| row.bg(p.foreground.opacity(0.08)))
            .when(gone && !hovered && !current, |row| row.opacity(0.5))
            .when(!menu.is_empty(), |row| {
                row.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.show_dock_row_menu(menu.clone(), event.position, window, cx);
                    }),
                )
            })
            .with_tip(&tip)
            .when(command.is_object(), |row| {
                row.role(gpui::Role::Button)
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.05)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.catch_up_picked(&text(&command, "id"));
                        this.invoke(command.clone(), cx);
                    }))
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .py(px(5.0 * s))
                    .text_size(px(12.5 * s))
                    .line_height(px(18.0 * s))
                    .text_color(if gone || (!status && row["unread"] != true) {
                        p.card_muted
                    } else {
                        p.foreground
                    })
                    .child(title),
            )
            .when(item["fresh"] == true, |line| line.child(new_tag(p)))
            // The age keeps its room under Restore, so the title does not move.
            .when(!stamp.is_empty() || restore.is_object(), |line| {
                let command = restore["command"].clone();
                let restores = hovered && restore.is_object();
                let button = restores.then(|| {
                    div()
                        .id(gpui::SharedString::from(format!(
                            "inbox-catch-up-restore:{id}"
                        )))
                        .role(gpui::Role::Button)
                        .aria_label(text(&restore, "label"))
                        .absolute()
                        .right(px(-4.0 * s))
                        .top(gpui::relative(0.5))
                        .mt(px(-11.0 * s))
                        .size(px(22.0 * s))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0 * s))
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.08)))
                        .child(
                            svg()
                                .path("titlebar/arrow-back-up.svg")
                                .size(px(14.0 * s))
                                .text_color(p.card_muted),
                        )
                        .map(|button| match open {
                            true => button.with_tip_key(&tip, "catchUpRead"),
                            false => button.with_tip(&tip),
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(command.clone(), cx);
                        }))
                });
                line.child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .when(restore.is_object(), |end| end.min_w(px(18.0 * s)))
                        .h(px(18.0 * s))
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(
                            div()
                                .text_size(px(11.5 * s))
                                .text_color(p.muted)
                                .when(restores, |stamp| stamp.invisible())
                                .child(stamp),
                        )
                        .children(button),
                )
            });
        // Around the row: its tip listens for the pointer on the row itself.
        div()
            .id(gpui::SharedString::from(format!("{name}:over")))
            .w_full()
            .flex_shrink_0()
            .child(row)
            .when(gone, |row| {
                row.on_hover(cx.listener(move |this, on: &bool, _, cx| {
                    let own = this.board.done_hovered.as_ref() == Some(&id);
                    if *on != own {
                        this.board.done_hovered = on.then(|| id.clone());
                        cx.notify();
                    }
                }))
            })
            .into_any_element()
    }
}

/// "New": it came in while Catch up was open and was not on screen yet.
fn new_tag(p: &ChatAppearance) -> gpui::Div {
    let s = p.scale;
    div()
        .flex_shrink_0()
        .px(px(7.0 * s))
        .rounded_full()
        .bg(p.foreground.opacity(0.14))
        .text_size(px(11.0 * s))
        .line_height(px(18.0 * s))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.foreground)
        .child("New")
}

/// A row's name in the list, by its item's id.
fn row_name(id: &str) -> SharedString {
    format!("inbox-catch-up-list-row:{id}").into()
}

/// The right-click menu of a done item: Restore, or for a page all its Recent row has, where Take
/// back answer stands in for Restore. Restore is Catch up's own, so Mark as unread stays out.
fn done_menu(item: &Value, recent: Option<&Value>) -> Vec<Value> {
    let restore = &item["restore"];
    let mut rows = match recent.filter(|row| row["pageMenu"].is_object()) {
        Some(row) => {
            let mut rows = NativeChatView::row_menu(row);
            rows.retain(|entry| {
                !row["markUnread"].is_object() || entry["command"] != row["markUnread"]
            });
            rows
        }
        None => Vec::new(),
    };
    let takes_back = rows
        .iter_mut()
        .find(|row| row["command"]["type"] == "takeBackAnswer");
    if let Some(row) = takes_back {
        // Catch up's own command for it, so its list and its Undo go along.
        if restore.is_object() {
            row["command"] = restore["command"].clone();
        }
    } else if restore.is_object() {
        rows.insert(
            0,
            json!({
                "label": restore["label"],
                "iconPath": "titlebar/arrow-back-up.svg",
                "tooltip": restore["hint"],
                "command": restore["command"],
            }),
        );
    }
    rows
}
