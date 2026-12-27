//! What the user queued from the suggestions (gx-chat-core `extras::suggestion_queue`, the dock's
//! `queued`): a group line like Snoozed and In progress that folds open to the queued ones, each
//! with Take back, and Send now for all of them. Queue it itself is on a suggestion's row
//! (inbox_statuses.rs) and card (suggestion_card.rs); both keep the next one under the pointer.
//! The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-26 SEE-ALSO: the user's decision lives in
//! server/src/session_needs_you/suggestion_queue.rs; the phone draws the same line
//! (apps/mobile/app/src/chat/native/cards/SuggestionQueue.tsx).

use super::work_cards::{
    DOCK_GAP, DOCK_HEADER_PAD_R, DOCK_LIST_PAD, DOCK_ROW_PAD_X, dock_group_label, dock_header_end,
    dock_rows_width, dock_text_cut, dock_text_width, dock_trail_button,
};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::{Value, json};

/// The group's fold, as the chat's disclosure motion knows it (`dock_fold`).
const QUEUED_MOTION: &str = "work-dock:queued";
/// Its name among the folds that answer a press at once (coordinator_board/optimistic.rs).
const QUEUED_SECTION: &str = "queued";
/// Queue it and Dismiss, wherever a suggestion has them as icons.
pub(crate) const QUEUE_ICON: &str = "titlebar/playlist-add.svg";
pub(crate) const DISMISS_ICON: &str = "titlebar/x.svg";
/// A quiet button's padding, and the least room its title keeps beside a row's two buttons.
const QUIET_PAD: f32 = 6.0;
const LEAST_TITLE: f32 = 160.0;
/// The most a card keeps free for longer suggestions after it: about four lines.
const MOST_QUEUE_ROOM: f32 = 96.0;
/// What the open group shows before it scrolls: five of its rows and a half.
const MAX_ROWS_HEIGHT: f32 = 165.0;
/// The group's line with its padding, and one of its rows.
const LINE_HEIGHT: f32 = 38.0;
const ROW_HEIGHT: f32 = 30.0;

/// A button of words alone, for what the line and its rows offer.
fn quiet_button(
    id: impl Into<SharedString>,
    label: &str,
    tip: String,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(id.into())
        .role(gpui::Role::Button)
        .aria_label(label.to_string())
        .flex_shrink_0()
        .h(px(22.0 * s))
        .px(px(QUIET_PAD * s))
        .flex()
        .items_center()
        .rounded(px(6.0 * s))
        .text_color(p.muted)
        .chat_cursor_pointer()
        .hover(|style| {
            style
                .bg(p.foreground.opacity(0.08))
                .text_color(p.foreground)
        })
        .child(ghostex_i18n::tr(label).to_string())
        .when(!tip.is_empty(), |button| {
            button.tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
            })
        })
}

impl NativeChatView {
    /// What the group takes of the Inbox's height, `most`. Its line's room is free before the first
    /// suggestion is queued, so at the full height the rows stay in place too.
    pub(super) fn queued_room(&self, queued: &Value, most: f32) -> f32 {
        let s = ChatAppearance::current(&self.snapshot).scale;
        let rows = self.snapshot["workDock"]["statuses"]["rows"].as_array();
        let mut waiting = rows.into_iter().flatten();
        if !queued.is_object() && !waiting.any(|row| row["suggestion"]["doIt"]["queues"] == true) {
            return 0.0;
        }
        let open = self.effective_dock_section_open(QUEUED_SECTION, queued["open"] == true);
        let rows = queued["rows"].as_array().map_or(0, Vec::len) as f32;
        let list = if open {
            (rows * ROW_HEIGHT).min(MAX_ROWS_HEIGHT)
        } else {
            0.0
        };
        ((LINE_HEIGHT + list) * s).min(most / 2.0)
    }

    /// The group's line and, open, what waits in it, over the Inbox's list.
    ///
    /// CDXC:Coordinators 2026-12-26 WHY: the Inbox stands on the chat box, so this line under or
    /// between its rows moved them when the first suggestion was queued, and the next press landed
    /// on "2 more" instead of the next suggestion. Over the list it only makes the Inbox taller.
    pub(super) fn work_dock_queued(
        &self,
        value: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let core_open = value["open"] == true;
        let open = self.effective_dock_section_open(QUEUED_SECTION, core_open);
        let (motion, turn) = self.dock_fold(QUEUED_MOTION, open, cx);
        let hint = text(value, "hint");
        let send = value["sendNow"]["command"].clone();
        let send_now = quiet_button(
            "work-dock-queued-send",
            &text(&value["sendNow"], "label"),
            String::new(),
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.invoke(send.clone(), cx);
        }));
        let header = div()
            .id("work-dock-queued")
            .group("work-dock-queued")
            .role(gpui::Role::Button)
            .aria_label(text(value, "countLabel"))
            .aria_expanded(open)
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .pl(px(DOCK_ROW_PAD_X * s))
            .pr(px(DOCK_HEADER_PAD_R * s))
            .py(px(6.0 * s))
            .rounded(px(8.0 * s))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.foreground.opacity(0.04))
                    .text_color(p.foreground)
            })
            .child(
                div()
                    .id("work-dock-queued-label")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .child(dock_group_label(ghostex_i18n::tr(&text(value, "label")), p))
                    .child(crate::app::element::count_badge(
                        value["count"].as_u64().unwrap_or(0).to_string(),
                        p.foreground,
                        s,
                    ))
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(ghostex_i18n::tr(&hint).to_string())
                            .build(window, cx)
                    }),
            )
            .child(dock_header_end(
                super::row_rest::header_buttons(
                    vec![send_now.into_any_element()],
                    "work-dock-queued".into(),
                    false,
                    p,
                ),
                turn,
                p,
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = this.toggle_optimistic_dock_section(QUEUED_SECTION, core_open, cx);
                let op = if next { "openQueue" } else { "closeQueue" };
                this.invoke(json!({ "type": "inboxStatuses", "op": op }), cx);
            }));
        let mut out = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .px(px(DOCK_LIST_PAD * s))
            .pt(px(DOCK_LIST_PAD * s))
            .child(header);
        if open || motion.is_some() {
            let mut body = div()
                .id("work-dock-queued-rows")
                .w_full()
                .min_w_0()
                .max_h(px(MAX_ROWS_HEIGHT * s))
                .overflow_y_scroll()
                .flex()
                .flex_col();
            for row in value["rows"].as_array().into_iter().flatten() {
                body = body.child(self.queued_row(row, p, cx));
            }
            let body = body.into_any_element();
            out = out.child(self.disclosure_body_motion(QUEUED_MOTION, motion, 0.0, body));
        }
        out.into_any_element()
    }

    /// One queued suggestion: its type's mark, its title and Take back.
    fn queued_row(&self, row: &Value, p: &ChatAppearance, cx: &mut Context<Self>) -> AnyElement {
        const ICON: f32 = 13.0;
        let s = p.scale;
        let id = text(row, "id");
        let title = text(row, "title");
        let label = text(&row["takeBack"], "label");
        let command = row["takeBack"]["command"].clone();
        let end = dock_text_width(ghostex_i18n::tr(&label), 14.0, p, cx) + 2.0 * QUIET_PAD;
        let room = dock_rows_width(self) - 2.0 * DOCK_ROW_PAD_X - ICON - 2.0 * DOCK_GAP - end;
        let cut = dock_text_cut(&title, 14.0, FontWeight::NORMAL, room, p, cx);
        let whole = title.clone();
        div()
            .id(SharedString::from(format!("dock-queued:{id}")))
            .group(SharedString::from(format!("dock-queued:{id}")))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(4.0 * s))
            .child(
                svg()
                    .path(super::inbox_statuses::suggestion_icon(row))
                    .flex_shrink_0()
                    .size(px(ICON * s))
                    .text_color(p.card_muted),
            )
            .child(
                div()
                    .id(SharedString::from(format!("dock-queued-title:{id}")))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.muted)
                    .child(title)
                    .when(cut, |line| {
                        line.tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(whole.clone()).build(window, cx)
                        })
                    }),
            )
            .children(super::row_rest::header_buttons(
                vec![
                    quiet_button(format!("dock-queued-back:{id}"), &label, String::new(), p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(command.clone(), cx);
                        }))
                        .into_any_element(),
                ],
                format!("dock-queued:{id}").into(),
                false,
                p,
            ))
            .into_any_element()
    }

    /// Queue it and Dismiss (`dismiss`) at the end of a suggestion's row, and the room they take
    /// there. `None` where gxserver has no queue, or where the row is too narrow for them: the
    /// row's card has both.
    ///
    /// CDXC:Coordinators 2026-12-26 DECISION:
    /// User, shown Queue it as a word on a row: "i dont want queue it as a word button it should be icon button always pls and dismiss also should be there". Queue it is an icon with its name in the tooltip wherever a suggestion has it (rows here and in the Inbox of all projects, the card, both Catch ups) and every row has Dismiss beside it, both under the pointer (CDXC:Inbox 2026-12-27 in gx-chat-core extras/row_asks.rs, which supersedes "without hovering"). The phone does the same (apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx, src/screens/InboxScreen.tsx).
    pub(super) fn row_suggestion_buttons(
        &self,
        row: &Value,
        dismiss: &Value,
        whole: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<(f32, gpui::Div)> {
        let queue_it = &row["suggestion"]["doIt"];
        let room = 2.0 * dock_trail_button();
        if queue_it["queues"] != true || whole - room < LEAST_TITLE {
            return None;
        }
        let words = &row["suggestion"]["notNow"]["label"];
        let buttons = [
            (
                "queue",
                QUEUE_ICON,
                &queue_it["label"],
                &queue_it["command"],
            ),
            ("dismiss", DISMISS_ICON, words, dismiss),
        ];
        let buttons = (buttons.into_iter())
            .filter(|(_, _, _, command)| command.is_object())
            .map(|(name, icon, label, command)| {
                let label = ghostex_i18n::tr(label.as_str().unwrap_or_default()).to_string();
                let command = command.clone();
                self.row_icon_button(
                    format!("dock-status-{name}:{}", text(row, "key")),
                    icon,
                    &label,
                    &text(row, "title"),
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.keep_inbox_height();
                    this.invoke(command.clone(), cx);
                }))
            });
        let buttons = div()
            .flex_shrink_0()
            // No taller than the title's line, so the row keeps its height.
            .h(px(super::chat_text_look::PROSE_LINE_HEIGHT * p.scale))
            .flex()
            .items_center()
            .children(buttons);
        Some((room, buttons))
    }

    /// A quiet icon button at a row's end, its name in the tooltip; `of` is what a screen reader
    /// hears it is about.
    fn row_icon_button(
        &self,
        id: String,
        icon: &'static str,
        label: &str,
        of: &str,
        p: &ChatAppearance,
    ) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        let tip = label.to_string();
        let group = SharedString::from(format!("{id}:hover"));
        div()
            .id(SharedString::from(id))
            .group(group.clone())
            .role(gpui::Role::Button)
            .aria_label(format!("{label}: {of}"))
            .size(px(dock_trail_button() * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(15.0 * s))
                    .text_color(p.card_muted)
                    .group_hover(group, |style| style.text_color(p.foreground)),
            )
    }

    /// The room the open suggestion's card keeps for the longer ones Queue it moves on to, so the
    /// card stays one size. Nothing for another row's card, or with no longer suggestion waiting.
    ///
    /// CDXC:Coordinators 2026-12-26 WHY: a card that grew with the next suggestion moved Queue it
    /// away from the pointer, and only macOS lets a window keep its bottom edge while it grows.
    pub(super) fn queue_room(&self, width: f32, main_height: f32) -> f32 {
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let queues = |row: &Value| row["suggestion"]["doIt"]["queues"] == true;
        let needs = |row: &Value| {
            super::dock_ask_modal::estimated_panel_height(row, width, scale, main_height)
        };
        let Some(open) = self.dock_ask_row().filter(queues) else {
            return 0.0;
        };
        let rows = self.snapshot["workDock"]["statuses"]["rows"].as_array();
        let tallest = (rows.into_iter().flatten())
            .filter(|row| queues(row))
            .map(needs)
            .fold(0.0, f32::max);
        (tallest - needs(&open)).clamp(0.0, MOST_QUEUE_ROOM * scale)
    }

    /// Shows the suggestion after `key` in the open card, or closes the card with none left.
    ///
    /// CDXC:Coordinators 2026-12-26 WHY: closing after each Queue it meant finding and opening the
    /// next one, where the user wants to press it on many in a row.
    pub(super) fn show_next_suggestion(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = {
            let rows = self.snapshot["workDock"]["statuses"]["rows"].as_array();
            let rows: Vec<&Value> = (rows.into_iter().flatten())
                .filter(|row| row["suggestion"]["doIt"].is_object())
                .collect();
            let at = rows.iter().position(|row| row["key"] == key);
            let after = at.map_or(0, |at| at + 1);
            (rows.get(after).or_else(|| rows.first()))
                .filter(|row| row["key"] != key)
                .map(|row| text(row, "key"))
        };
        match next {
            Some(next) => {
                self.board.dock_modal_moved_on = true;
                self.open_dock_ask_panel(&next, cx);
            }
            // After this press, which the card is still handling.
            None => cx.defer_in(window, |this, _, cx| this.close_dock_ask_modal(cx)),
        }
    }
}
