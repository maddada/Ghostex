//! The narrow Inbox beside the current Catch up card.
use super::super::work_cards::{dock_group_label, dock_row_mark, status_look};
use super::*;

pub(super) const LIST_WIDTH: f32 = 252.0;

impl NativeChatView {
    /// The core keeps the queue in Inbox order even after a jump. Use the very same rows as
    /// the dock for marks and times without copying every card's full contents into the list.
    pub(super) fn catch_up_list(
        &self,
        value: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let dock = &self.snapshot["workDock"];
        let rows: std::collections::HashMap<_, _> = [&dock["rows"], &dock["statuses"]["rows"]]
            .into_iter()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(|row| Some((row["key"].as_str()?, row)))
            .collect();
        let view = &value["listView"];
        let done = &view["done"];
        let mut children: Vec<AnyElement> = Vec::new();
        for section in view["sections"].as_array().into_iter().flatten() {
            let Some(items) = section["items"].as_array() else {
                continue;
            };
            let ink = if section["id"] == "pings" {
                gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into()
            } else if section["id"] == "review" {
                super::super::inbox_statuses::review_ink(p)
            } else {
                status_look("finished", p).1
            };
            children.push(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .px(px(8.0 * s))
                    .py(px(5.0 * s))
                    .when(!children.is_empty(), |header| header.mt(px(10.0 * s)))
                    .text_color(p.muted)
                    .child(dock_group_label(&text(section, "label"), p))
                    .child(crate::app::element::count_badge(
                        items.len().to_string(),
                        ink,
                        s,
                    ))
                    .when(section["readAll"].is_object(), |header| {
                        let command = section["readAll"]["command"].clone();
                        header.child(div().flex_1()).child(
                            div()
                                .id(gpui::SharedString::from(format!(
                                    "inbox-catch-up-read-all:{}",
                                    text(section, "id")
                                )))
                                .role(gpui::Role::Button)
                                .aria_label(text(&section["readAll"], "label"))
                                .flex_shrink_0()
                                .size(px(20.0 * s))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0 * s))
                                .chat_cursor_pointer()
                                .hover(|style| style.bg(p.foreground.opacity(0.08)))
                                .with_tip(&text(&section["readAll"], "hint"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.invoke(command.clone(), cx);
                                }))
                                .child(
                                    svg()
                                        .path("titlebar/checks.svg")
                                        .size(px(14.0 * s))
                                        .text_color(p.card_muted),
                                ),
                        )
                    })
                    .into_any_element(),
            );
            for item in items {
                // A page retired while open stays visible even though it has left the dock.
                let row = item["rowKey"]
                    .as_str()
                    .and_then(|key| rows.get(key).copied())
                    .unwrap_or_else(|| {
                        if item["kind"] == "status" {
                            item
                        } else {
                            &value["ask"]["row"]
                        }
                    });
                children.push(self.catch_up_list_card(item, row, p, cx));
            }
        }
        // The Done row stays pinned under the scrolling cards, so it is always in reach; the rows
        // it opens go at the end of the cards above it.
        let footer = done.is_object().then(|| {
            for item in done["items"].as_array().into_iter().flatten() {
                children.push(self.catch_up_list_card(item, &Value::Null, p, cx));
            }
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
                    .id("inbox-catch-up-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.board.catch_up_list_scroll)
                    .child(
                        self.board.catch_up_list.content(
                            &self.board.catch_up_list_scroll,
                            true,
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(1.0 * s))
                                .pl(px(12.0 * s))
                                .pr(px(8.0 * s))
                                .pb(px(12.0 * s))
                                .children(children)
                                .into_any_element(),
                        ),
                    ),
            )
            .children(footer)
            .into_any_element()
    }

    /// Keep the time visible. The title gives up space first and stays readable in the tip.
    fn catch_up_list_card(
        &self,
        item: &Value,
        row: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let state = text(item, "state");
        let current = state == "current";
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
            "later" => "Kept for later".to_string(),
            "snoozed" => "Snoozed".to_string(),
            "dismissed" => "Dismissed".to_string(),
            _ if !thread.is_empty() => format!("{title} · {thread}"),
            _ => title.clone(),
        };
        let name =
            gpui::SharedString::from(format!("inbox-catch-up-list-row:{}", text(item, "id")));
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
            .when(gone, |row| row.opacity(0.5))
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
            .when(item["fresh"] == true, |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .px(px(7.0 * s))
                        .rounded_full()
                        .bg(p.foreground.opacity(0.14))
                        .text_size(px(11.0 * s))
                        .line_height(px(18.0 * s))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.foreground)
                        .child("New"),
                )
            })
            .when(!stamp.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.5 * s))
                        .text_color(p.muted)
                        .child(stamp),
                )
            });
        self.board.catch_up_list.row(name, row.into_any_element())
    }
}
