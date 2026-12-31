//! Queue it and Dismiss on a suggestion's row in the Inbox, and what keeps the next suggestion
//! under the pointer there and on its card (suggestion_card.rs). What was queued waits in the queue
//! above the chat box (queue.rs, gx-chat-core `extras::suggestion_queue`). The GPUI web build
//! compiles this file too.
//!
//! CDXC:Coordinators 2026-12-27 SEE-ALSO: the user's decision lives in
//! server/src/session_needs_you/suggestion_queue.rs; the phone does the same
//! (apps/mobile/app/src/chat/native/cards/SuggestionQueue.tsx).

use super::work_cards::dock_trail_button;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::Value;

/// Queue it and Dismiss, wherever a suggestion has them as icons.
pub(crate) const QUEUE_ICON: &str = "titlebar/playlist-add.svg";
/// Comment + queue, beside it (gx-chat-core `extras::suggestion_queue::comment`).
pub(crate) const COMMENT_ICON: &str = "titlebar/message-plus.svg";
/// Queue and pause, between the two (gx-chat-core `extras::suggestion_queue::pause`).
pub(crate) const PAUSE_ICON: &str = "titlebar/player-pause.svg";
pub(crate) const DISMISS_ICON: &str = "titlebar/x.svg";
/// The icon of an answer that queues a suggestion, with the user's comment or without.
pub(crate) fn queue_answer_icon(answer: &Value) -> Option<&'static str> {
    if answer["comment"].is_object() {
        Some(COMMENT_ICON)
    } else {
        (answer["queues"] == true).then_some(QUEUE_ICON)
    }
}

/// The least room a title keeps beside its row's buttons.
const LEAST_TITLE: f32 = 160.0;
/// The most a card keeps free for longer suggestions after it: about four lines.
const MOST_QUEUE_ROOM: f32 = 96.0;

impl NativeChatView {
    /// Queue it and Dismiss (`dismiss`) at the end of a suggestion's row, and the room they take
    /// there. `None` where gxserver has no queue, or where the row is too narrow for them: the
    /// row's card has both.
    ///
    /// CDXC:Coordinators 2026-12-26 DECISION:
    /// User, shown Queue it as a word on a row: "i dont want queue it as a word button it should be icon button always pls and dismiss also should be there". Queue it is an icon with its name in the tooltip wherever a suggestion has it (rows here and in the Inbox of all projects, and the card; both Catch ups say its words, CDXC:Inbox 2026-12-30 in gx-chat-core extras/suggestion_queue.rs) and every row has Dismiss beside it, both under the pointer (CDXC:Inbox 2026-12-27 in gx-chat-core extras/row_asks.rs, which supersedes "without hovering"). The phone does the same (apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx, src/screens/InboxScreen.tsx).
    pub(super) fn row_suggestion_buttons(
        &self,
        row: &Value,
        dismiss: &Value,
        whole: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<(f32, gpui::Div)> {
        let queue_it = &row["suggestion"]["doIt"];
        let mut room = 2.0 * dock_trail_button();
        if queue_it["queues"] != true || whole - room < LEAST_TITLE {
            return None;
        }
        // Where only two fit, its card has them.
        let pause = Some(&row["suggestion"]["pause"])
            .filter(|pause| pause["command"].is_object())
            .filter(|_| whole - room - dock_trail_button() >= LEAST_TITLE);
        if pause.is_some() {
            room += dock_trail_button();
        }
        let comment = Some(&row["suggestion"]["comment"])
            .filter(|comment| comment.is_object())
            .filter(|_| whole - room - dock_trail_button() >= LEAST_TITLE)
            .map(|comment| {
                room += dock_trail_button();
                self.row_icon_button(
                    format!("dock-status-comment:{}", text(row, "key")),
                    COMMENT_ICON,
                    ghostex_i18n::tr(&text(comment, "label")),
                    &text(row, "title"),
                    p,
                )
                .on_click(cx.listener(Self::opens_comment(comment)))
                .into_any_element()
            });
        let words = &row["suggestion"]["notNow"]["label"];
        let none = Value::Null;
        let pause_it = pause.unwrap_or(&none);
        let buttons = [
            (
                "queue",
                QUEUE_ICON,
                &queue_it["label"],
                &queue_it["command"],
            ),
            (
                "pause",
                PAUSE_ICON,
                &pause_it["label"],
                &pause_it["command"],
            ),
            ("dismiss", DISMISS_ICON, words, dismiss),
        ];
        let mut buttons: Vec<gpui::AnyElement> = (buttons.into_iter())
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
                .into_any_element()
            })
            .collect();
        if let Some(comment) = comment {
            buttons.insert(buttons.len().min(1 + usize::from(pause.is_some())), comment);
        }
        let buttons = div()
            .flex_shrink_0()
            // No taller than the title's line, so the row keeps its height.
            .h(px(super::chat_text_look::PROSE_LINE_HEIGHT * p.scale))
            .flex()
            .items_center()
            .children(buttons);
        Some((room, buttons))
    }

    /// A press on Comment + queue: every card's floating Reply box, for the user's words about the
    /// suggestion (`comment`), which queues both.
    pub(super) fn opens_comment(
        comment: &Value,
    ) -> impl Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static {
        let comment = comment.clone();
        move |this, event, window, cx| {
            cx.stop_propagation();
            let at = event.position();
            let command = serde_json::json!({
                "question": comment.clone(),
                "at": [f32::from(at.x), f32::from(at.y)],
            });
            this.open_reply_popover(&command, window, cx);
        }
    }

    /// A quiet icon button at a row's end, its name in the tooltip; `of` is what a screen reader
    /// hears it is about.
    pub(super) fn row_icon_button(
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
