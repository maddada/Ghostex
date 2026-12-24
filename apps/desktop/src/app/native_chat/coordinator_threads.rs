//! A coordinator's threads, in the floating menu the Workers pill opens: the running ones and those
//! that need the user under their own labels, then one Finished line that opens to the finished
//! ones, each row opening its thread. Order, labels and the steps come from the core
//! (packages/gx-chat-core/src/extras/coordinator_threads.rs, where the user's 2026-11-14 decision
//! on this layout lives); the pill is chat_pills.rs.
//!
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/AgentPanels.tsx (`CoordinatorThreadsMenu`, the
//! phone's twin), apps/desktop/src/app/session_chat/host_actions.rs (`openCoordinatorThread`).

use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use serde_json::{Value, json};

/// The sidebar's working colour (native_sidebar/status.rs), so a thread reads the same in both
/// places, its approval red and its question pink.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User, of the Workers list: "please make the needs approval one red like the dot that's related to it". The row's dot takes the sidebar's approval red (the app's one error red, the same in dark and light), so the header's red dot and the row read as one thing. The phone's AgentPanels.tsx follows.
const WORKING_COLOR: u32 = 0xc68a06;
const APPROVAL_COLOR: u32 = crate::app::native_sidebar::status::APPROVAL_COLOR;
const QUESTION_COLOR: u32 = crate::app::native_sidebar::status::QUESTION_COLOR;
const HOLD_COLOR: u32 = 0x7fa1c4;

/// The list's pieces, in unscaled pixels: fixed heights, so the floating menu knows its size before
/// it opens (`threads_menu_height`).
const ROW_GAP: f32 = 2.0;
const LIST_MAX: f32 = 420.0;
/// "Running 2" and "Needs you 1" above their rows.
const GROUP_HEIGHT: f32 = 22.0;
/// The Finished line that folds and opens the finished rows.
const FOLD_HEIGHT: f32 = 26.0;
/// The quiet line when nothing is listed.
const EMPTY_HEIGHT: f32 = 28.0;
/// A row: its title line, then its stats line (gx-chat-core `stats`, CDXC:Coordinators 2026-11-18
/// on `RowStat`), inside its padding. Always those two lines: its work item's Now line (`nowLine`)
/// shows only in the card its hover opens.
///
/// CDXC:Coordinators 2026-11-18 DECISION:
/// User, of the rows with a Now line under the title: "pls make the description line appear when
/// hovering on each worker. i want all workers to be 2 lines always." Every row, running or
/// finished, is its title line and its stats line; hovering the row shows the frosted card the
/// work item refs use, headed by the row's title, with the Now line under it (and the computer of
/// a worker on another computer). A row with no Now line has no card. The phone's sheet follows
/// (AgentPanels.tsx: the Now line on a long press). Supersedes the Now line as the row's second
/// line from earlier the same day.
const TITLE_LINE: f32 = 20.0;
const STATS_LINE: f32 = 18.0;
const ROW_PAD_TOP: f32 = 4.0;
const ROW_PAD_BOTTOM: f32 = 5.0;

/// One piece of the list, in the order it draws.
enum Entry<'a> {
    Group(&'static str, usize),
    Row(&'a Value),
    Fold,
    Empty,
}

/// The list as the menu draws it: Running and Needs you with their rows, then the Finished line,
/// with the finished rows under it once it is open (`finishedStep` 0).
fn entries(panel: &Value) -> Vec<Entry<'_>> {
    let rows: Vec<&Value> = panel["rows"].as_array().into_iter().flatten().collect();
    let status = |row: &Value| text(row, "status");
    let running: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|row| status(row) == "working")
        .collect();
    let needs_you: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|row| matches!(status(row).as_str(), "approval" | "question"))
        .collect();
    let paused: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|row| status(row) == "paused")
        .collect();
    // A row from an older core has no status: it reads finished.
    let finished: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|row| {
            !matches!(
                status(row).as_str(),
                "working" | "approval" | "question" | "paused"
            )
        })
        .collect();
    let mut list = Vec::new();
    if !running.is_empty() {
        list.push(Entry::Group("Running", running.len()));
        list.extend(running.into_iter().map(Entry::Row));
    }
    if !needs_you.is_empty() {
        list.push(Entry::Group("Needs you", needs_you.len()));
        list.extend(needs_you.into_iter().map(Entry::Row));
    }
    if !paused.is_empty() {
        list.push(Entry::Group("Paused", paused.len()));
        list.extend(paused.into_iter().map(Entry::Row));
    }
    if !text(panel, "finishedLabel").is_empty() {
        list.push(Entry::Fold);
        if panel["finishedStep"].as_u64() == Some(0) {
            list.extend(finished.into_iter().map(Entry::Row));
        }
    } else if list.is_empty() {
        list.extend(finished.into_iter().map(Entry::Row));
    }
    if list.is_empty() && !text(panel, "emptyLabel").is_empty() {
        list.push(Entry::Empty);
    }
    list
}

/// Every row is two lines; one from an older core with no stats keeps its second line empty.
fn row_height(_row: &Value) -> f32 {
    ROW_PAD_TOP + TITLE_LINE + STATS_LINE + ROW_PAD_BOTTOM
}

/// The icon of a stats piece: the phase's, or the Quiet View lines' for the counts
/// (completed_work_row.rs `stat_icon`).
fn stat_icon(kind: &str) -> &'static str {
    match kind {
        "reading" => "titlebar/file-search.svg",
        "web" => "titlebar/world.svg",
        "editing" => "titlebar/pencil-code.svg",
        "building" => "titlebar/package.svg",
        "testing" => "titlebar/test-pipe.svg",
        "command" => "titlebar/terminal-2.svg",
        "agent" => "titlebar/robot.svg",
        "planning" => "titlebar/list-check.svg",
        "thinking" => "titlebar/bulb.svg",
        "approval" => "titlebar/shield-check.svg",
        "question" => "titlebar/help-circle.svg",
        "signIn" => "titlebar/alert-triangle.svg",
        "usageLimit" => "titlebar/clock.svg",
        "stalled" => "titlebar/alert-circle.svg",
        "untested" => "titlebar/flask.svg",
        "delivered" => "titlebar/mail-check.svg",
        "finished" => "titlebar/circle-check.svg",
        "files" => "titlebar/pencil.svg",
        _ => "titlebar/tool.svg",
    }
}

fn entry_height(entry: &Entry<'_>) -> f32 {
    match entry {
        Entry::Group(..) => GROUP_HEIGHT,
        Entry::Row(row) => row_height(row),
        Entry::Fold => FOLD_HEIGHT,
        Entry::Empty => EMPTY_HEIGHT,
    }
}

/// The footer ("1216 more", "Show fewer") shows once the Finished line is open; folded, the line
/// itself is the way in.
fn footer_label(panel: &Value) -> String {
    let more = text(panel, "moreLabel");
    if panel["step"].as_u64().unwrap_or(0) == 0 && !text(panel, "finishedLabel").is_empty() {
        String::new()
    } else {
        more
    }
}

/// The Workers pill's menu: the header line, the list and the footer.
pub(super) fn threads_menu_height(panel: &Value) -> f32 {
    let list = entries(panel);
    let heights: f32 = list.iter().map(entry_height).sum();
    let list = (heights + list.len().saturating_sub(1) as f32 * ROW_GAP).min(LIST_MAX);
    let footer = if footer_label(panel).is_empty() {
        0.0
    } else {
        super::chat_pills::MENU_SECTION_GAP + super::chat_pills::MENU_FOOTER_HEIGHT
    };
    super::chat_pills::MENU_HEADER_HEIGHT + super::chat_pills::MENU_SECTION_GAP + list + footer
}

/// "now", "4m", "2h", "3d": how long ago the thread was last active.
fn age_label(active_at: &str) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(active_at) else {
        return String::new();
    };
    let minutes = chrono::Utc::now()
        .signed_duration_since(at)
        .num_minutes()
        .max(0);
    match minutes {
        0 => "now".to_string(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

impl NativeChatView {
    /// The Workers pill's floating menu: what the Threads panel above the composer listed, with the
    /// same rows and steps. Drawn in the menu's window (`option_menu/pill_menu.rs`) with this
    /// view's listeners, so a row still talks to the chat it belongs to.
    pub(super) fn threads_menu_body(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.snapshot["coordinatorThreadsPanel"].clone();
        if !panel.is_object() {
            return None;
        }
        let s = p.scale;
        // An older core sends no `header`: its `meta` stands in.
        let header_text = match text(&panel, "header") {
            header if header.is_empty() => text(&panel, "meta"),
            header => header,
        };
        let header = super::chat_pills::pill_menu_header(
            "titlebar/users-group.svg",
            "Workers",
            header_text,
            // The pill's waiting colour (CDXC:SessionChat 2026-10-27 in the core's
            // extras/chat_pills.rs): the sidebar's red for an approval, its pink for a question.
            super::chat_pills::waiting_color(if panel["attention"] == true {
                "approval"
            } else if panel["question"] == true {
                "question"
            } else {
                ""
            })
            .map(|color| {
                div()
                    .size(px(8.0 * s))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(color)
                    .into_any_element()
            }),
            p,
        );
        let list = entries(&panel);
        let listed = !list.is_empty();
        let mut rows = div()
            .id("chat-coordinator-threads-rows")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(ROW_GAP * s))
            .max_h(px(LIST_MAX * s))
            .overflow_y_scroll();
        for entry in &list {
            rows = rows.child(match entry {
                Entry::Group(label, count) => group_label(label, *count, p),
                Entry::Row(row) => self.coordinator_thread_row(row, p, cx),
                Entry::Fold => self.finished_line(&panel, p, cx),
                Entry::Empty => div()
                    .h(px(EMPTY_HEIGHT * s))
                    .flex()
                    .items_center()
                    .px(px(4.0 * s))
                    .text_size(px(13.0 * s))
                    .text_color(p.card_muted)
                    .child(text(&panel, "emptyLabel"))
                    .into_any_element(),
            });
        }
        let more = footer_label(&panel);
        let footer = (!more.is_empty()).then(|| {
            let step = panel["moreStep"].as_u64().unwrap_or(0);
            div()
                .id("chat-coordinator-threads-more")
                .role(gpui::Role::Button)
                .aria_label(match step {
                    0 => "Show fewer workers".to_string(),
                    1 => "Show recent workers".to_string(),
                    _ if more == "1 more" => "Show 1 more worker".to_string(),
                    _ => format!("Show {more} workers"),
                })
                .h(px(super::chat_pills::MENU_FOOTER_HEIGHT * s))
                .flex()
                .items_center()
                .px(px(4.0 * s))
                .chat_cursor_pointer()
                .text_size(px(13.0 * s))
                .text_color(p.card_muted)
                .hover(|style| style.text_color(p.foreground))
                .child(more)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.invoke(
                        json!({"type":"toggleCoordinatorThreadsMore","step":step}),
                        cx,
                    )
                }))
                .into_any_element()
        });
        Some(super::chat_pills::pill_menu_column(
            "chat-coordinator-threads",
            "Coordinator workers",
            header,
            listed.then(|| rows.into_any_element()),
            footer,
            p,
        ))
    }

    /// "› Finished  27 in the last 2 hours": folded, a click opens the finished rows under it;
    /// open, its chevron points down and a click folds them again.
    fn finished_line(&self, panel: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let step = panel["finishedStep"].as_u64().unwrap_or(0);
        let open = step == 0;
        div()
            .id("chat-coordinator-threads-finished")
            .role(gpui::Role::Button)
            .aria_label(if open {
                "Fold the finished workers"
            } else {
                "Show the finished workers"
            })
            .h(px(FOLD_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .px(px(4.0 * s))
            .rounded(px(5.0 * s))
            .text_size(px(13.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.06)))
            .child(
                gpui::svg()
                    .path(if open {
                        "titlebar/chevron-down.svg"
                    } else {
                        "titlebar/chevron-right.svg"
                    })
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.card_muted)
                    .child("Finished"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(p.muted)
                    .child(text(panel, "finishedLabel")),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke(
                    json!({"type":"toggleCoordinatorThreadsMore","step":step}),
                    cx,
                )
            }))
            .into_any_element()
    }

    fn coordinator_thread_row(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let dot = |color: u32| {
            div()
                .size(px(8.0 * s))
                .rounded_full()
                .bg(rgb(color))
                .into_any_element()
        };
        let marker = match text(row, "status").as_str() {
            "working" => dot(WORKING_COLOR),
            "approval" => dot(APPROVAL_COLOR),
            "question" => dot(QUESTION_COLOR),
            "paused" => gpui::svg()
                .path("titlebar/player-pause.svg")
                .size(px(12.0 * s))
                .text_color(rgb(HOLD_COLOR))
                .into_any_element(),
            _ => gpui::svg()
                .path("titlebar/circle-check.svg")
                .size(px(12.0 * s))
                .text_color(p.muted)
                .into_any_element(),
        };
        let title = text(row, "title");
        let now_line = text(row, "nowLine");
        let branch = text(row, "branch");
        let age = age_label(&text(row, "activeAt"));
        // A worker on another computer than the coordinator's: its server, which the click opens
        // it on, and its name, which the hover card says (`row_computer` draws the computer's icon).
        let computer = text(row, "computer");
        // The hover card: the title as its heading, then the Now line (and the computer); none
        // without a Now line.
        let card = (!now_line.is_empty()).then(|| {
            [title.as_str(), now_line.as_str(), computer.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        });
        let command = json!({
            "type": "openCoordinatorThread",
            "serverId": row["serverId"],
            "projectId": row["projectId"],
            "sessionId": row["sessionId"],
        });
        let key = text(row, "key");
        // The listed session's logo, else the agent gxserver names (`agentLogo`, Q3216); the
        // generic agent icon only when neither is known.
        let logo = match row["agentLogo"].as_str() {
            Some(logo) if !logo.is_empty() => logo.to_string(),
            _ => text(row, "agentIcon"),
        };
        let (icon, icon_color) =
            super::markdown_links::session_pill_icon(&logo, row["coordinator"] == true, p);
        let title_line = div()
            .id(gpui::SharedString::from(format!(
                "chat-coordinator-thread-line:{key}"
            )))
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .min_w_0()
            .h(px(TITLE_LINE * s))
            .child(
                gpui::svg()
                    .path(icon)
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.foreground)
                    .child(title.clone()),
            )
            .children(self.row_computer(row, &key, p))
            .children(self.item_refs(row, &key, p, cx))
            .child(div().flex_1().min_w(px(8.0 * s)))
            .when(!branch.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(140.0 * s))
                        .truncate()
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child(crate::app::screenshot_mode::masked_string(branch)),
                )
            })
            .when(!age.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child(age),
                )
            });
        div()
            .id(gpui::SharedString::from(format!(
                "chat-coordinator-thread:{key}"
            )))
            .role(gpui::Role::Button)
            .aria_label(format!("Open worker {title}"))
            .flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(8.0 * s))
            .h(px(row_height(row) * s))
            .pt(px(ROW_PAD_TOP * s))
            .pb(px(ROW_PAD_BOTTOM * s))
            .px(px(4.0 * s))
            .rounded(px(5.0 * s))
            .text_size(px(13.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.06)))
            .child(
                div()
                    .size(px(13.0 * s))
                    .mt(px(3.5 * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(marker),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(title_line)
                    .child(stats_line(row, p)),
            )
            .when_some(card, |row, card| {
                row.tooltip(move |window, cx| {
                    crate::app::native_sidebar::tooltips::sidebar_style_card_tooltip(
                        card.clone(),
                        0.0,
                        0.0,
                        window,
                        cx,
                    )
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke(command.clone(), cx);
                this.close_pill_menu(cx);
            }))
            .into_any_element()
    }

    /// The icon of the computer the row's agent runs on, right after its title, on every row while
    /// there is more than one computer (`worker_computer`); pointing at it names the computer. A
    /// worker on a computer the sidebar doesn't list keeps the plain computer.
    fn row_computer(&self, row: &Value, key: &str, p: &ChatAppearance) -> Option<AnyElement> {
        use crate::app::window::native_modal_kit::ComputerGlyph;
        let s = p.scale;
        let server = row["serverId"].as_str().unwrap_or_default();
        let (icon, name) = crate::app::gx_chat::session_directory::worker_computer(
            server,
            &self.config.machine_id,
        )
        .or_else(|| {
            let name = text(row, "computer");
            (!name.is_empty()).then_some((ComputerGlyph::PLAIN, name))
        })?;
        let label = crate::app::screenshot_mode::masked_string(name.clone());
        Some(
            div()
                .id(gpui::SharedString::from(format!(
                    "chat-coordinator-thread-computer:{key}"
                )))
                .role(gpui::Role::Image)
                .aria_label(format!("Runs on {label}"))
                .flex_shrink_0()
                .flex()
                .items_center()
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(name.clone()).build(window, cx)
                })
                .child(icon.element_in(11.0 * s, s, p.muted, super::fonts::CHAT_MONO))
                .into_any_element(),
        )
    }

    /// The work items the thread is on, after its title: the Work panel's board icon and the item's
    /// ref ("W461"), two then "+N". Hovering a ref shows the item's card and a click shows it in the
    /// Work panel (`jumpToWorkCard`) instead of opening the thread, as the pills did. The refs,
    /// cards and order come from the core (gx-chat-core extras/coordinator_threads.rs
    /// `attach_items`).
    fn item_refs(
        &self,
        row: &Value,
        key: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let tint = super::markdown_links::board_tint(p).unwrap_or(p.muted);
        let mut refs = Vec::new();
        for item in row["items"].as_array().into_iter().flatten() {
            let reference = text(item, "ref");
            let card = text(item, "tooltip");
            let command = item["command"].clone();
            refs.push(
                div()
                    .id(gpui::SharedString::from(format!(
                        "chat-coordinator-thread-item:{key}:{reference}"
                    )))
                    .role(gpui::Role::Button)
                    .aria_label(format!("Show {reference} in Work"))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap(px(3.0 * s))
                    .px(px(2.0 * s))
                    .rounded(px(4.0 * s))
                    .text_size(px(12.0 * s))
                    .text_color(p.muted)
                    .when(item["done"] == true, |item| item.opacity(0.55))
                    .chat_cursor_pointer()
                    .hover(|style| {
                        style
                            .text_color(p.foreground)
                            .bg(p.foreground.opacity(0.08))
                    })
                    .tooltip(move |window, cx| {
                        crate::app::native_sidebar::tooltips::sidebar_style_card_tooltip(
                            card.clone(),
                            0.0,
                            0.0,
                            window,
                            cx,
                        )
                    })
                    .child(
                        gpui::svg()
                            .path("titlebar/layout-board-split.svg")
                            .flex_shrink_0()
                            .size(px(12.0 * s))
                            .text_color(tint),
                    )
                    .child(reference)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                        this.close_pill_menu(cx);
                    }))
                    .into_any_element(),
            );
        }
        let more = text(row, "moreItems");
        if !more.is_empty() {
            let rest = text(row, "moreItemsTooltip");
            refs.push(
                div()
                    .id(gpui::SharedString::from(format!(
                        "chat-coordinator-thread-items-more:{key}"
                    )))
                    .flex_shrink_0()
                    .text_size(px(12.0 * s))
                    .text_color(p.muted)
                    .tooltip(move |window, cx| {
                        crate::app::native_sidebar::tooltips::sidebar_style_tooltip(
                            rest.clone(),
                            window,
                            cx,
                        )
                    })
                    .child(more)
                    .into_any_element(),
            );
        }
        refs
    }
}

/// "Building · 46 tool calls · 3 files": the row's phase in the row's muted text, then its turn's
/// counts in the quieter grey, each after its icon.
fn stats_line(row: &Value, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let mut line = div()
        .h(px(STATS_LINE * s))
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(10.0 * s))
        .overflow_hidden()
        .text_size(px(12.0 * s));
    for (index, stat) in row["stats"].as_array().into_iter().flatten().enumerate() {
        let phase = index == 0;
        let kind = text(stat, "kind");
        let icon_color: gpui::Hsla = match kind.as_str() {
            "stalled" => rgb(WORKING_COLOR).into(),
            "delivered" => rgb(0x2fa865).into(),
            _ => p.muted,
        };
        line = line.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0 * s))
                .min_w_0()
                .when(!phase, |piece| piece.flex_shrink_0())
                .text_color(if phase { p.card_muted } else { p.muted })
                .child(
                    gpui::svg()
                        .path(stat_icon(&kind))
                        .size(px(12.0 * s))
                        .flex_shrink_0()
                        .text_color(icon_color),
                )
                .child(div().min_w_0().truncate().child(text(stat, "label"))),
        );
    }
    line.into_any_element()
}

/// "Running 2" above the running rows, "Needs you 1" above those waiting on the user.
fn group_label(label: &'static str, count: usize, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .h(px(GROUP_HEIGHT * s))
        .flex()
        .items_end()
        .gap(px(6.0 * s))
        .px(px(4.0 * s))
        .pb(px(3.0 * s))
        .text_size(px(12.0 * s))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(p.muted)
        .child(label)
        .child(div().text_color(p.card_muted).child(count.to_string()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Entry, entries, threads_menu_height};
    use serde_json::json;

    fn shape(panel: &serde_json::Value) -> Vec<String> {
        entries(panel)
            .iter()
            .map(|entry| match entry {
                Entry::Group(label, count) => format!("{label} {count}"),
                Entry::Row(row) => row["key"].as_str().unwrap_or_default().to_string(),
                Entry::Fold => "fold".to_string(),
                Entry::Empty => "empty".to_string(),
            })
            .collect()
    }

    /// Running and Needs you list their rows under their labels; the finished rows show only
    /// while the Finished line is open, and the footer only then.
    #[test]
    fn live_rows_first_and_finished_folded() {
        let rows = json!([
            {"key": "a", "status": "working", "nowLine": "short"},
            {"key": "b", "status": "approval"},
            {"key": "c", "status": "done", "nowLine": "x",
             "stats": [{"kind": "delivered", "label": "Delivered"}]},
        ]);
        let folded = json!({"rows": rows, "step": 0, "finishedLabel": "1 in the last 2 hours",
            "finishedStep": 1, "moreLabel": "Show recent"});
        assert_eq!(
            shape(&folded),
            ["Running 1", "a", "Needs you 1", "b", "fold"]
        );
        let open = json!({"rows": rows, "step": 1, "finishedLabel": "1 in the last 2 hours",
            "finishedStep": 0, "moreLabel": "40 more"});
        assert_eq!(
            shape(&open),
            ["Running 1", "a", "Needs you 1", "b", "fold", "c"]
        );
        // The open list adds the finished row (its two lines) and the footer.
        let grown = threads_menu_height(&open) - threads_menu_height(&folded);
        assert_eq!(grown, 2.0 + (4.0 + 20.0 + 18.0 + 5.0) + 4.0 + 26.0);
        let quiet = json!({"rows": [], "emptyLabel": "No workers working"});
        assert_eq!(shape(&quiet), ["empty"]);
    }
}
