//! The agent's status as the transcript's last row: the turning spark and "Thinking…", "Writing…"
//! or a live activity ("Compacting conversation"), while the agent works. While Quiet View's running
//! line is itself the last thing in the chat, that line carries the spark and this row is not there,
//! so there is one sign of life. The row is not in the core's document: the list holds one row more
//! than the transcript has while it shows, so following the end keeps it in view like the newest
//! message. The words and the user's decision are in gx-chat-core `extras/working_card.rs`; the
//! phone draws the same in apps/mobile/app/src/chat/native/cards/WorkingCard.tsx.

use super::{
    appearance::ChatAppearance, quiet_work, row_motion::MotionKind, state::NativeChatView,
    transcript::text, working_card::activity_trailing,
};
use crate::assets::chat_working::VISUAL;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

/// The mark's box, a quiet line's own icon size, so the words start where a quiet line's do.
const MARK: f32 = 13.0;

impl NativeChatView {
    /// The agent works (or a live activity runs) and has words for it.
    pub(super) fn status_shown(&self) -> bool {
        let card = &self.snapshot["workingCard"];
        card["visible"] == true && (card["working"] == true || card["labelKind"] == "activity")
    }

    /// Quiet View's running line `key` is shut and the last thing in the chat, with nothing more
    /// specific to say than its own words: it carries the spark.
    pub(super) fn running_line_carries_status(&self, key: &str) -> bool {
        self.sent_rows_listed == 0
            && self.snapshot["workingCard"]["labelKind"] != "activity"
            && self.running_line_at_end().is_some_and(|line| line == key)
    }

    /// Whether the transcript ends with the status row. A chat with no messages yet has it too,
    /// unless its messages are still on their way.
    fn status_row_wanted(&self) -> bool {
        let has_rows = !self.items.is_empty() || self.sent_rows_listed > 0;
        self.status_shown()
            && (has_rows
                || (self.snapshot["hasMore"] != true
                    && self.transcript_loading_stage(&self.snapshot).is_none()))
            && !self
                .running_line_at_end()
                .is_some_and(|key| self.running_line_carries_status(&key))
    }

    /// Adds or removes the status row after the transcript's last row, before the rows are drawn.
    /// Answers whether the list changed.
    pub(super) fn sync_status_row(&mut self) -> bool {
        let wanted = self.status_row_wanted();
        if wanted == self.status_row {
            return false;
        }
        if wanted {
            self.follow_tail_if_near_end();
        }
        let rows = self.items.len() + self.sent_rows_listed;
        self.spliced_height.splice(&self.list, || {
            self.list.splice(
                rows..rows + usize::from(self.status_row),
                usize::from(wanted),
            )
        });
        self.status_row = wanted;
        true
    }

    /// The status row at list index `index`.
    pub(super) fn status_row_content(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = ChatAppearance::current(&self.snapshot).on_window_glass(
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        let rows = self.transcript_list_rows();
        self.detail_rows.borrow_mut().start_row(true, index, rows);
        self.detail_rows.borrow_mut().end_row();
        // A row the list still holds for a moment after the status went draws nothing.
        if !self.status_shown() {
            return div().into_any_element();
        }
        let s = p.scale;
        let card = &self.snapshot["workingCard"];
        let label = text(card, "label");
        let full = label.clone();
        // Nothing in a row may animate in place, so an activity's track stands still.
        let trailing = if card["labelKind"] == "activity" {
            activity_trailing(&card["activity"], &p)
        } else {
            Vec::new()
        };
        let line = div()
            .id("chat-status-row")
            .role(gpui::Role::Status)
            .aria_label(text(card, "ariaLabel"))
            .w_full()
            .min_w_0()
            .h(px(quiet_work::LINE_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(quiet_work::ICON_GAP * s))
            .text_size(px(quiet_work::TEXT_SIZE * s))
            .line_height(px(quiet_work::LINE_HEIGHT * s))
            .text_color(p.muted)
            .child(self.status_mark("chat-status-row:mark", &p, cx.reduce_motion()))
            .child(
                div()
                    .id("chat-status-row-words")
                    .min_w_0()
                    .truncate()
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(full.clone()).build(window, cx)
                    })
                    .child(label),
            )
            .children(trailing);
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(self.transcript_row_column(&p).child(line))
            .into_any_element()
    }

    /// The turning spark in a quiet line's icon place, drawn over the row (row_motion.rs).
    pub(super) fn status_mark(&self, id: &str, p: &ChatAppearance, still: bool) -> AnyElement {
        let s = p.scale;
        let inset = px((MARK - VISUAL.spark_box) / 2.0 * s);
        let spark = if still {
            super::working_spark::spark(p, true, false)
        } else {
            self.row_motion_part(
                SharedString::from(id.to_owned()),
                px(VISUAL.spark_box * s),
                MotionKind::Spark(Box::new(p.clone())),
            )
        };
        div()
            .relative()
            .flex_shrink_0()
            .size(px(MARK * s))
            .child(div().absolute().top(inset).left(inset).child(spark))
            .into_any_element()
    }

    /// The agent works and the end of the chat, where the status is, is out of sight: the ↓ button
    /// carries the turning ring.
    pub(super) fn status_ring_shown(&self) -> bool {
        self.status_shown() && self.status_out_of_sight.get()
    }
}

/// How far above the end the reader must be for the status to be out of sight: its line and the
/// row gap under it (unscaled).
pub(super) fn status_height(scale: f32) -> Pixels {
    px((quiet_work::LINE_HEIGHT + 16.0) * scale)
}
