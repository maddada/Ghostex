//! The Inbox's Recent and Snoozed lists.

use ghostex_gx_chat_core::extras::inbox_hints;

use super::*;

impl NativeChatView {
    /// The collapsible Recent drawer below Snoozed: combines recently handled asks/approvals/to-dos
    /// and work finished in the latest turn, newest first, with the Done check icon, "Recent",
    /// count badge and chevron. Collapsed by default; migrates legacy Done/Handled open state on
    /// read and toggle. With rows `above` it, the group's hairline runs along its top edge while
    /// the group is open or moving.
    pub(super) fn work_dock_recent(
        &self,
        recent: &[Value],
        above: bool,
        open_above: &mut bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let open = self.expanded.contains(DOCK_RECENT_ROWS)
            || self.expanded.contains(DOCK_LEGACY_DONE_ROWS)
            || self.expanded.contains(DOCK_LEGACY_ANSWERED_ROWS);
        let (motion, turn) = self.dock_fold(DOCK_RECENT_MOTION, open, cx);
        let line_above = above && (open || motion.is_some() || *open_above);
        *open_above = open || motion.is_some();
        let line = div()
            .id("work-dock-recent")
            .role(gpui::Role::Button)
            .aria_label(format!("Recent, {}", recent.len()))
            .aria_expanded(open)
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .pl(px(DOCK_ROW_PAD_X * s))
            .pr(px(super::work_cards::DOCK_HEADER_PAD_R * s))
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
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .child(dock_group_label("Recent", p))
                    .child(crate::app::element::count_badge(
                        recent.len().to_string(),
                        p.foreground,
                        s,
                    )),
            )
            .child(super::work_cards::dock_header_end(Vec::new(), turn, p))
            .when(line_above, |header| header.child(dock_group_line(p)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.free_inbox_height();
                let was_open = this.expanded.remove(DOCK_RECENT_ROWS)
                    | this.expanded.remove(DOCK_LEGACY_DONE_ROWS)
                    | this.expanded.remove(DOCK_LEGACY_ANSWERED_ROWS);
                if !was_open {
                    this.expanded.insert(DOCK_RECENT_ROWS.to_string());
                }
                this.notify_composer(cx);
            }));
        let mut out = vec![line.into_any_element()];
        if open || motion.is_some() {
            let mut body = div().w_full().min_w_0().flex().flex_col();
            // The newest rows, then "See all answers" into the history window (recent_panel.rs;
            // the count is the core's, gx-chat-core extras/recent_answers.rs).
            let shown = self.snapshot["workDock"]["recentShown"]
                .as_u64()
                .map_or(recent.len(), |shown| shown as usize);
            for (idx, row) in recent.iter().take(shown).enumerate() {
                if text(row, "kind") == "finished" {
                    body = body.child(self.dock_group_row(&recent_row_look(row), p, cx));
                    continue;
                }
                let key = text(row, "key");
                let title = text(row, "title");
                let outcome = text(row, "outcome");
                let age = text(row, "age");
                let undo = row["undo"].clone();
                let undo_label = Some(text(row, "undoLabel"))
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| "Undo".to_string());
                let clicked = row.clone();
                let clickable = row["showInChat"].is_object()
                    || row["open"].is_object()
                    || row["readOnly"].is_object();
                let (icon_path, icon_color) = super::recent_panel::recent_row_mark(row, p);
                // As a done row in Catch up's list (gx-chat-core `inbox_catch_up/looking.rs`).
                let restore = row["restore"].clone();
                let restore_label = inbox_hints::restore_label(&restore);
                let restore_tip = inbox_hints::restore_tip(&restore);
                let over = format!("recent:{key}");
                let restores =
                    restore.is_object() && self.board.done_hovered.as_ref() == Some(&over);
                // Its ⋯ over the age on hover and its right-click menu: Mark as unread and the
                // row's other actions (`row_menu`), as an open row's.
                let hover = gpui::SharedString::from(format!("dock-recent-hover:{key}:{idx}"));
                let has_menu = !Self::row_menu(row).is_empty();
                let right_row = row.clone();
                let age_slot = (has_menu && !age.is_empty())
                    .then(|| self.row_age_menu(&format!("recent:{key}"), &age, &hover, row, p, cx));
                body = body.child(
                    div()
                        .id(gpui::SharedString::from(format!("dock-recent:{key}:{idx}")))
                        // Named after its row, so accessibility clients can find it.
                        .aria_label(title.clone())
                        .group(hover.clone())
                        .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                            let own = this.board.done_hovered.as_ref() == Some(&over);
                            if *on != own {
                                this.board.done_hovered = on.then(|| over.clone());
                                this.notify_composer(cx);
                            }
                        }))
                        .when(has_menu, |el| {
                            el.on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(
                                    move |this, event: &gpui::MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        let rows = Self::row_menu(&right_row);
                                        this.show_dock_row_menu(rows, event.position, window, cx);
                                    },
                                ),
                            )
                        })
                        .w_full()
                        .min_w_0()
                        .px(px(DOCK_ROW_PAD_X * s))
                        .py(px(6.0 * s))
                        .rounded(px(8.0 * s))
                        .flex()
                        .items_center()
                        .gap(px(DOCK_GAP * s))
                        .when(clickable, |el| {
                            el.role(gpui::Role::Button)
                                .chat_cursor_pointer()
                                .hover(|style| style.bg(p.foreground.opacity(0.04)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_recent_row(&clicked, window, cx);
                                }))
                        })
                        .child(
                            svg()
                                .path(icon_path)
                                .flex_shrink_0()
                                .size(px(13.0 * s))
                                .text_color(icon_color),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.card_muted.opacity(GROUP_ROW_TITLE_ALPHA))
                                .child(title),
                        )
                        // CDXC:Inbox 2026-12-26 DECISION:
                        // User, of this button: "when we show this reply button on the items in the inbox it's making that item in the inbox grow in height pls fix". Its room, beside the title where a row at rest has space anyway, is there without the pointer too, and no taller than the line, so neither the row's height nor its title moves when it shows. The same goes for the done rows of both Catch up lists.
                        .when(restore.is_object(), |el| {
                            el.child(
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .w(px(dock_trail_button() * s))
                                    .h(px(PROSE_LINE_HEIGHT * s))
                                    .when(restores, |slot| {
                                        slot.child(
                                            div()
                                                .id(gpui::SharedString::from(format!(
                                                    "dock-recent-restore:{key}:{idx}"
                                                )))
                                                .role(gpui::Role::Button)
                                                .aria_label(restore_label)
                                                .absolute()
                                                .top(gpui::relative(0.5))
                                                .mt(px(-dock_trail_button() / 2.0 * s))
                                                .size(px(dock_trail_button() * s))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(6.0 * s))
                                                .chat_cursor_pointer()
                                                .hover(|style| style.bg(p.foreground.opacity(0.08)))
                                                .tooltip(move |window, cx| {
                                                    crate::app::screenshot_mode::tooltip(
                                                        restore_tip,
                                                    )
                                                    .build(window, cx)
                                                })
                                                .child(
                                                    svg()
                                                        .path("titlebar/arrow-back-up.svg")
                                                        .size(px(14.0 * s))
                                                        .text_color(p.card_muted),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.invoke(restore.clone(), cx);
                                                })),
                                        )
                                    }),
                            )
                        })
                        .children(self.recent_sender(row, p))
                        // The answer as a quiet one-line preview, no box behind it (gx-chat-core
                        // extras/recent_answers.rs `outcome`, where the user's decision lives).
                        .when(!outcome.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .max_w(px(140.0 * s))
                                    .truncate()
                                    .text_size(px(PROSE_SIZE * 0.93 * s))
                                    .text_color(p.muted)
                                    .child(outcome),
                            )
                        })
                        .when(undo.is_object(), |el| {
                            el.child(
                                div()
                                    .id(gpui::SharedString::from(format!(
                                        "dock-recent-undo:{key}:{idx}"
                                    )))
                                    .role(gpui::Role::Button)
                                    .aria_label(undo_label.clone())
                                    .flex_shrink_0()
                                    .px(px(7.0 * s))
                                    .py(px(1.5 * s))
                                    .rounded(px(5.0 * s))
                                    .bg(p.foreground.opacity(0.08))
                                    .text_size(px(PROSE_SIZE * 0.88 * s))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.foreground)
                                    .chat_cursor_pointer()
                                    .hover(|style| style.bg(p.foreground.opacity(0.14)))
                                    .child(undo_label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.invoke(undo.clone(), cx);
                                    })),
                            )
                        })
                        .map(|el| match age_slot {
                            Some(slot) => el.child(slot),
                            None if !age.is_empty() => {
                                el.child(div().flex_shrink_0().text_color(p.muted).child(age))
                            }
                            None => el,
                        })
                        .into_any_element(),
                );
            }
            let more = recent.len().saturating_sub(shown);
            if more > 0 {
                body = body.child(
                    div()
                        .id("dock-recent-all")
                        .role(gpui::Role::Button)
                        .aria_label(format!("See all answers, {more} more"))
                        .w_full()
                        .min_w_0()
                        .px(px(DOCK_ROW_PAD_X * s))
                        .py(px(6.0 * s))
                        .rounded(px(8.0 * s))
                        .flex()
                        .items_center()
                        .gap(px(DOCK_GAP * s))
                        .text_color(p.muted)
                        .chat_cursor_pointer()
                        .hover(|style| {
                            style
                                .bg(p.foreground.opacity(0.04))
                                .text_color(p.foreground)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_recent_history(window, cx);
                        }))
                        .child(
                            svg()
                                .path("titlebar/arrow-right.svg")
                                .flex_shrink_0()
                                .size(px(13.0 * s))
                                .text_color(p.card_muted),
                        )
                        .child(div().flex_1().min_w_0().truncate().child("See all answers"))
                        .child(div().flex_shrink_0().child(format!("{more} more")))
                        .into_any_element(),
                );
            }
            out.push(self.disclosure_body_motion(
                DOCK_RECENT_MOTION,
                motion,
                0.0,
                body.into_any_element(),
            ));
        }
        out
    }
}

impl NativeChatView {
    /// Who sent a Recent row, quiet on its one line, when it was another chat: this chat's own rows
    /// need no name here.
    pub(in crate::app::native_chat) fn recent_sender(
        &self,
        row: &Value,
        p: &ChatAppearance,
    ) -> Option<AnyElement> {
        let sender = &row["sender"];
        if !sender.is_object() || sender["own"] == true {
            return None;
        }
        let s = p.scale;
        Some(
            div()
                .flex_shrink_0()
                .max_w(px(150.0 * s))
                .truncate()
                .text_size(px(PROSE_SIZE * 0.93 * s))
                .text_color(p.muted)
                .child(text(sender, "title"))
                .into_any_element(),
        )
    }
}

/// Marks a row drawn under the Recent header, whose icon takes the Recent count's gray.
///
/// CDXC:Coordinators 2026-12-14 DECISION: User: "color icons under Recent as gray please" (they were green); Finished's row icons take its count's green instead (inbox_statuses.rs).
pub(super) const RECENT_ROW_FLAG: &str = "__recentRow";

pub(in crate::app::native_chat) fn recent_row_look(row: &Value) -> Value {
    let mut row = row.clone();
    if let Some(map) = row.as_object_mut() {
        map.insert(RECENT_ROW_FLAG.to_string(), Value::Bool(true));
    }
    row
}
