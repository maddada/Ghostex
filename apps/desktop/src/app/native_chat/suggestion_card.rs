//! A suggestion's floating card foot (dock_ask_modal.rs): Dismiss and Tomorrow as plain text at the
//! left, Reply, Comment + queue, Queue and pause and Queue it (all icons) at the right in the card's neutral button look. Queue it shows the next
//! suggestion in the same card (suggestion_queue.rs). Reply is every ping's
//! Reply button (work_actions.rs `reply_answer`): it opens the floating reply box
//! (reply_popover.rs), which sends the words through the suggestion's own `send`. The buttons and
//! what they send are the chat core's (gx-chat-core extras/inbox_statuses.rs `suggestion_actions`,
//! where the user's decision on the reply box is). The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-07 SEE-ALSO: the user's decision on the buttons lives in
//! server/src/session_needs_you/suggestion_answers.rs; the phone draws the same foot
//! (apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx).

use super::{
    appearance::ChatAppearance,
    state::NativeChatView,
    suggestion_queue::{COMMENT_ICON, PAUSE_ICON, QUEUE_ICON},
    tone_card::ToneButton,
    transcript::text,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use ghostex_gx_chat_core::extras::suggestion_queue::in_card_order;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

impl NativeChatView {
    /// The suggestion card's foot for row `key`: what goes at its left and what at its right.
    pub(super) fn suggestion_foot(
        &mut self,
        key: &str,
        actions: &Value,
        busy: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let s = p.scale;
        // Both clear the card without telling the agent: Dismiss for good, Tomorrow until then. A
        // snoozed suggestion's card has no Tomorrow.
        let mut left = Vec::new();
        for (name, id) in [
            ("notNow", "suggestion-not-now"),
            ("later", "suggestion-later"),
        ] {
            let command = actions[name]["command"].clone();
            if !command.is_object() {
                continue;
            }
            let button = div()
                .id(gpui::SharedString::from(format!("{id}:{key}")))
                .role(gpui::Role::Button)
                .px(px(4.0 * s))
                .text_color(p.muted)
                .chat_cursor_pointer()
                .hover(|style| style.text_color(p.foreground))
                .child(ghostex_i18n::tr(&text(&actions[name], "label")).to_string())
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.invoke(command.clone(), cx);
                }))
                .into_any_element();
            left.push(self.closes_panel(button, cx));
        }
        // Add to Chat stays out of `closes_panel`: `open_row_reply` closes the card itself.
        let reply = Self::reply_answer(&actions["reply"], "", busy);
        let mut right = self.work_answer_buttons(
            &format!("suggestion:{key}:reply"),
            std::slice::from_ref(&reply),
            busy,
            p,
            cx,
        );
        let comment = &actions["comment"];
        let comment =
            (comment.is_object()).then(|| json!({ "label": comment["label"], "comment": comment }));
        let mut answers = vec![actions["doIt"].clone()];
        if actions["pause"]["command"].is_object() {
            let mut pause = actions["pause"].clone();
            pause["queues"] = json!(true);
            pause["pauses"] = json!(true);
            answers.insert(0, pause);
        }
        for answer in in_card_order(answers, comment) {
            let label = text(&answer, "label");
            let label = ghostex_i18n::tr(&label);
            // Its box opens over the card too.
            if answer["comment"].is_object() {
                let id = gpui::SharedString::from(format!("suggestion-comment:{key}"));
                let button = self.tone_square_icon_button(id, label, COMMENT_ICON, busy, p);
                let button = match busy {
                    true => button,
                    false => button.on_click(cx.listener(Self::opens_comment(&answer["comment"]))),
                };
                right.push(button.into_any_element());
                continue;
            }
            // An older gxserver has no queue: there it sends the answer at once and the card closes.
            let queues = answer["queues"] == true;
            let queue_it = answer["command"].clone();
            let own_key = key.to_string();
            let (name, icon) = match answer["pauses"] == true {
                true => ("suggestion-pause", PAUSE_ICON),
                false => ("suggestion-do-it", QUEUE_ICON),
            };
            let id = gpui::SharedString::from(format!("{name}:{key}"));
            // Queue it is an icon here (CDXC:Coordinators 2026-12-26 DECISION, suggestion_queue.rs).
            let button = if queues {
                self.tone_square_icon_button(id, label, icon, busy, p)
            } else {
                self.dock_tone_button(id, label, None, ToneButton::Secondary, None, busy, p)
            };
            let button = button
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if queues {
                        this.show_next_suggestion(&own_key, window, cx);
                    }
                    this.invoke(queue_it.clone(), cx);
                }))
                .into_any_element();
            right.push(if queues {
                button
            } else {
                self.closes_panel(button, cx)
            });
        }
        (left, right)
    }
}
