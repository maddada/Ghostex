//! The background tasks, in the floating menu the Background pill on the working row opens
//! (chat_pills.rs): one row per task with its own clock, and an (i) beside the clock that says the
//! work continues in the background (`extras::background_tasks` in gx-chat-core words it).
//!
//! CDXC:SessionChat 2026-10-11 SEE-ALSO:
//! The phone draws the same rows in apps/mobile/app/src/chat/native/cards/ChatPills.tsx; the
//! decision and its wording live in packages/gx-chat-core/src/extras/background_tasks.rs.

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::helpers::ThrottledAnimationExt;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontFeatures, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, px, rgb, svg,
};
use serde_json::Value;
use std::time::Duration;

/// One task row, its optional latest-activity line, the "+N more" line and the gap between them,
/// in unscaled pixels: fixed heights, so the floating menu knows its size before it opens
/// (`background_menu_height`).
const ROW_HEIGHT: f32 = 26.0;
const ACTIVITY_LINE_HEIGHT: f32 = 18.0;
const ROW_GAP: f32 = 4.0;
/// Separator and "Stop background work" row heights, copied from the sidebar context menu
/// (`native_sidebar/menu_state.rs` `SIDEBAR_MENU_ROW_HEIGHT` and `option_menu/geometry.rs`).
const STOP_SEPARATOR_HEIGHT: f32 = 13.0;
const STOP_ROW_HEIGHT: f32 = 34.0;
const STOP_REASON_HEIGHT: f32 = 18.0;

fn task_row_height(row: &Value) -> f32 {
    let has_activity = row["latestActivity"]
        .as_str()
        .is_some_and(|line| !line.trim().is_empty());
    ROW_HEIGHT
        + if has_activity {
            ACTIVITY_LINE_HEIGHT
        } else {
            0.0
        }
}

pub(super) fn stop_footer_inner_height(stop: &Value) -> f32 {
    if !stop.is_object() {
        return 0.0;
    }
    let has_reason = stop["reason"]
        .as_str()
        .is_some_and(|reason| !reason.trim().is_empty());
    STOP_SEPARATOR_HEIGHT + STOP_ROW_HEIGHT + if has_reason { STOP_REASON_HEIGHT } else { 0.0 }
}

fn stop_footer_height(stop: &Value) -> f32 {
    let inner = stop_footer_inner_height(stop);
    if inner > 0.0 {
        super::chat_pills::MENU_SECTION_GAP + inner
    } else {
        0.0
    }
}

/// The Background pill's menu: the header line, one row per named task (with its latest activity
/// line when available), "+N more", and the "Stop background work" menu row.
pub(super) fn background_menu_height(tasks: &Value) -> f32 {
    let named = tasks["rows"].as_array().map_or(&[][..], Vec::as_slice);
    let mut row_count = named.len();
    let mut list: f32 = named.iter().map(task_row_height).sum();
    if tasks["more"].is_string() {
        row_count += 1;
        list += ROW_HEIGHT;
    }
    list += row_count.saturating_sub(1) as f32 * ROW_GAP;
    super::chat_pills::MENU_HEADER_HEIGHT
        + super::chat_pills::MENU_SECTION_GAP
        + list
        + stop_footer_height(&tasks["stop"])
}

impl NativeChatView {
    /// The Background pill's floating menu: the rows the background-task card above the composer
    /// showed, under a header line with the running count, and the "Stop background work" row.
    pub(super) fn background_menu_body(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tasks = self.snapshot["backgroundTasksPanel"].clone();
        if !tasks.is_object() {
            return None;
        }
        let s = p.scale;
        let reduced_motion = crate::app::helpers::gpui_macos_reduce_motion_enabled();
        let info = tasks["info"].as_str().unwrap_or_default();
        let header = super::chat_pills::pill_menu_header(
            "titlebar/terminal-2.svg",
            "Background tasks",
            tasks["meta"].as_str().unwrap_or_default().to_owned(),
            None,
            p,
        );
        let mut rows = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(ROW_GAP * s))
            .min_w_0()
            .px(px(4.0 * s));
        let named = tasks["rows"].as_array().into_iter().flatten();
        let mut any_named = false;
        for (index, row) in named.enumerate() {
            any_named = true;
            rows = rows.child(self.background_task_row(index, row, info, p, reduced_motion));
        }
        if let Some(more) = tasks["more"].as_str() {
            rows = rows.child(
                div()
                    .h(px(ROW_HEIGHT * s))
                    .flex()
                    .items_center()
                    // A remainder under named rows lines up with their titles; alone it is the line.
                    .pl(px(if any_named { 22.0 * s } else { 0.0 }))
                    .text_size(px(13.0 * s))
                    .text_color(p.muted)
                    .child(more.to_owned()),
            );
        }
        let footer = tasks["stop"]
            .is_object()
            .then(|| self.background_stop_footer(&tasks["stop"], p, reduced_motion, cx));
        Some(super::chat_pills::pill_menu_column(
            "chat-background-tasks",
            "Background tasks",
            header,
            Some(rows.into_any_element()),
            footer,
            p,
        ))
    }

    fn background_task_row(
        &self,
        index: usize,
        row: &Value,
        info: &str,
        p: &ChatAppearance,
        reduced_motion: bool,
    ) -> AnyElement {
        let s = p.scale;
        let glyph = svg()
            .path("titlebar/loader2.svg")
            .size(px(12.0 * s))
            .text_color(p.control_primary);
        let glyph = if reduced_motion {
            glyph.into_any_element()
        } else {
            glyph
                .with_throttled_animation(
                    ("chat-background-task", index),
                    Duration::from_secs(1),
                    |glyph, progress| {
                        glyph.with_transformation(gpui::Transformation::rotate(gpui::percentage(
                            progress,
                        )))
                    },
                )
                .into_any_element()
        };
        // CDXC:SessionChat 2026-10-11 DECISION: User: the task title takes the same regular weight as the Threads card's title, not bold.
        let prefix = row["prefix"]
            .as_str()
            .map(|prefix| format!("{prefix} "))
            .unwrap_or_default();
        let title = row["title"].as_str().unwrap_or_default();
        let mut name = div()
            .id(("chat-background-task-title", index))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(p.foreground)
            .child(format!("{prefix}{title}"));
        // The command the agent ran, for whoever wants to know exactly what it is.
        if let Some(command) = row["command"]
            .as_str()
            .filter(|command| !command.is_empty())
        {
            let command = command.to_owned();
            name = name.tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(command.clone()).build(window, cx)
            });
        }
        let line = div()
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .min_w_0()
            .flex_shrink_0()
            .h(px(ROW_HEIGHT * s))
            .text_size(px(14.0 * s))
            .child(
                div()
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph),
            )
            .child(name);
        // The (i) sits right against the clock it explains.
        let mut trailing = div().flex().items_center().gap(px(6.0 * s)).flex_shrink_0();
        if !info.is_empty() {
            let info = info.to_owned();
            trailing = trailing.child(
                div()
                    .id(("chat-background-task-info", index))
                    .role(gpui::Role::Image)
                    .aria_label(info.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip_stays_on_press()
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(info.clone()).build(window, cx)
                    })
                    .child(
                        svg()
                            .path("titlebar/info-circle.svg")
                            .size(px(14.0 * s))
                            .text_color(p.muted),
                    ),
            );
        }
        if let Some(elapsed) = row["elapsed"].as_str() {
            trailing = trailing.child(
                div()
                    .text_color(p.muted)
                    .font_features(FontFeatures(vec![("tnum".into(), 1)].into()))
                    .child(elapsed.to_owned()),
            );
        }
        let line = line.child(trailing);
        let latest_activity = row["latestActivity"]
            .as_str()
            .map(str::trim)
            .filter(|activity| !activity.is_empty());
        let Some(latest_activity) = latest_activity else {
            return line.into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .flex_shrink_0()
            .child(line)
            .child(
                div()
                    .h(px(ACTIVITY_LINE_HEIGHT * s))
                    .pl(px(22.0 * s))
                    .pt(px(2.0 * s))
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0 * s))
                    .line_height(px(16.0 * s))
                    .text_color(p.muted)
                    .child(latest_activity.to_owned()),
            )
            .into_any_element()
    }

    /// Separator plus "Stop background work" row, styled identically to a sidebar context menu row
    /// (`native_sidebar/menus.rs` / `option_menu/render.rs`).
    pub(super) fn background_stop_footer(
        &self,
        stop: &Value,
        p: &ChatAppearance,
        reduced_motion: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let label = stop["label"]
            .as_str()
            .unwrap_or("Stop background work")
            .to_owned();
        let reason = stop["reason"]
            .as_str()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned);
        let disabled = stop["disabled"] == true;
        let stopping = stop["stopping"] == true;
        let danger = stop["danger"] == true;
        let command = stop["command"].clone();
        let row_height = STOP_ROW_HEIGHT
            + if reason.is_some() {
                STOP_REASON_HEIGHT
            } else {
                0.0
            };
        let (hover, border) = if p.light {
            (
                gpui::Hsla::from(rgb(0x000000)).opacity(0.06),
                gpui::Hsla::from(rgb(0x000000)).opacity(0.08),
            )
        } else {
            (
                gpui::Hsla::from(rgb(0xffffff)).opacity(0.08),
                gpui::Hsla::from(rgb(0xffffff)).opacity(0.10),
            )
        };
        let danger_ink: gpui::Hsla = rgb(if p.light { 0xd32f2f } else { 0xff7b72 }).into();
        let row_ink = if danger { danger_ink } else { p.foreground };
        let icon_element = if stopping {
            let spinner = svg()
                .path("titlebar/loader2.svg")
                .size(px(16.0 * s))
                .flex_shrink_0()
                .text_color(row_ink);
            if reduced_motion {
                spinner.into_any_element()
            } else {
                spinner
                    .with_throttled_animation(
                        "chat-background-stop-spinner",
                        Duration::from_secs(1),
                        |glyph, progress| {
                            glyph.with_transformation(gpui::Transformation::rotate(
                                gpui::percentage(progress),
                            ))
                        },
                    )
                    .into_any_element()
            }
        } else {
            svg()
                .path(
                    stop["iconPath"]
                        .as_str()
                        .unwrap_or("titlebar/player-stop.svg")
                        .to_owned(),
                )
                .size(px(16.0 * s))
                .flex_shrink_0()
                .text_color(row_ink)
                .into_any_element()
        };
        let aria = match &reason {
            Some(reason) => format!("{label}. {reason}"),
            None => label.clone(),
        };
        let can_invoke = !disabled && command.is_object();
        let command_click = command.clone();
        let command_a11y = command;
        let row = div()
            .id("chat-background-stop")
            .role(gpui::Role::MenuItem)
            .aria_label(aria)
            .w_full()
            .h(px(row_height * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(10.0 * s))
            .rounded(px(6.0 * s))
            .text_size(px(13.0 * s))
            .line_height(px(18.2 * s))
            .text_color(row_ink)
            .opacity(match (disabled, reason.is_some()) {
                (false, _) => 1.0,
                (true, true) => 0.72,
                (true, false) => 0.42,
            })
            .when(can_invoke, move |row| {
                row.chat_cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command_click.clone(), cx);
                    }))
                    .on_a11y_action(gpui::AccessibleAction::Click, {
                        let chat = cx.entity().downgrade();
                        move |_, _, cx| {
                            let _ = chat.update(cx, |this, cx| {
                                this.invoke(command_a11y.clone(), cx);
                            });
                        }
                    })
            })
            .child(icon_element)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().min_w_0().truncate().child(label))
                    .when_some(reason, |col, reason| {
                        col.child(
                            div()
                                .mt(px(2.0 * s))
                                .text_size(px(12.0 * s))
                                .line_height(px(16.0 * s))
                                .truncate()
                                .text_color(p.foreground.opacity(0.58))
                                .child(reason),
                        )
                    }),
            );
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(STOP_SEPARATOR_HEIGHT * s))
                    .px(px(4.0 * s))
                    .py(px((STOP_SEPARATOR_HEIGHT - 1.0) / 2.0 * s))
                    .child(div().h(px(1.0)).bg(border.opacity(0.7))),
            )
            .child(row)
            .into_any_element()
    }
}
