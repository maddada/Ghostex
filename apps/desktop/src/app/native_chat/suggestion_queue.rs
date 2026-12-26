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
    DOCK_GAP, DOCK_HEADER_PAD_R, DOCK_ROW_PAD_X, dock_group_label, dock_group_line,
    dock_header_end, dock_rows_width, dock_text_cut, dock_text_width,
};
use super::{
    appearance::ChatAppearance, state::NativeChatView, tone_card::ToneButton, transcript::text,
};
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
/// A quiet button's padding, and the least room its title keeps beside Queue it on a row.
const QUIET_PAD: f32 = 6.0;
const LEAST_TITLE: f32 = 160.0;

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
    /// The group's line and, open, what waits in it.
    pub(super) fn work_dock_queued(
        &self,
        value: &Value,
        above: bool,
        open_above: &mut bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let core_open = value["open"] == true;
        let open = self.effective_dock_section_open(QUEUED_SECTION, core_open);
        let (motion, turn) = self.dock_fold(QUEUED_MOTION, open, cx);
        let line_above = above && (open || motion.is_some() || *open_above);
        *open_above = open || motion.is_some();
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
            .child(dock_header_end(vec![send_now.into_any_element()], turn, p))
            .when(line_above, |header| header.child(dock_group_line(p)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = this.toggle_optimistic_dock_section(QUEUED_SECTION, core_open, cx);
                let op = if next { "openQueue" } else { "closeQueue" };
                this.invoke(json!({ "type": "inboxStatuses", "op": op }), cx);
            }));
        let mut out = vec![header.into_any_element()];
        if open || motion.is_some() {
            let mut body = div().w_full().min_w_0().flex().flex_col();
            for row in value["rows"].as_array().into_iter().flatten() {
                body = body.child(self.queued_row(row, p, cx));
            }
            let body = body.into_any_element();
            out.push(self.disclosure_body_motion(QUEUED_MOTION, motion, 0.0, body));
        }
        out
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
            .child(
                quiet_button(format!("dock-queued-back:{id}"), &label, String::new(), p).on_click(
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }),
                ),
            )
            .into_any_element()
    }

    /// Queue it on a suggestion's row, and the room it takes there. `None` where gxserver has no
    /// queue, or where the row is too narrow for it: the row's card has it.
    pub(super) fn row_queue_it(
        &self,
        row: &Value,
        whole: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<(f32, gpui::Stateful<gpui::Div>)> {
        let queue_it = &row["suggestion"]["doIt"];
        if queue_it["queues"] != true {
            return None;
        }
        let label = ghostex_i18n::tr(&text(queue_it, "label")).to_string();
        // Its words, the button's padding and its hairlines.
        let room = dock_text_width(&label, 14.0, p, cx) + 24.0;
        if whole - room < LEAST_TITLE {
            return None;
        }
        let command = queue_it["command"].clone();
        let button = self
            .dock_tone_button(
                SharedString::from(format!("dock-status-queue:{}", text(row, "key"))),
                &label,
                None,
                ToneButton::Secondary,
                None,
                false,
                p,
            )
            .aria_label(format!("{label}: {}", text(row, "title")))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.keep_inbox_height();
                this.invoke(command.clone(), cx);
            }));
        Some((room, button))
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
