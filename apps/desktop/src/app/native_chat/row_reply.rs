//! The reply arrow on an Inbox row and a Work panel card: the small reply form at the press, or,
//! with Settings' Inbox reply arrow set to the chat (`chatInboxReplyArrow` set to `chat`, the core's
//! `inboxReplyInChat`), what the row answers straight into the chat box as Reply in chat box puts
//! it there (`reply_popover::answer_pill`).

use super::state::NativeChatView;
use gpui::{Context, Window};
use serde_json::{Value, json};

impl NativeChatView {
    /// Whether a press on `reply` goes straight to the chat box, so what lies over it closes.
    pub(super) fn replies_in_chat(&self, reply: &Value) -> bool {
        self.snapshot["inboxReplyInChat"] == true || reply["toChat"] == true
    }

    /// A row's reply arrow (`command` is the Reply popover's: `{question, at}`).
    ///
    /// CDXC:SessionChat 2026-11-26 DECISION:
    /// A tester (issue #771): the reply arrow's small form is "two steps" before Reply in chat box
    /// or Option+Enter, "I personally always want to reply in chat". User: "add toggle in settings
    /// for my friend", then (Q5016) a two-choice row in Settings > Chat's main list under Open Live
    /// pages in: "Inbox reply arrow: Open the reply form / Reply in the chat". Open the reply form
    /// by default, so nothing changes for anyone else; Reply in the chat makes the arrow do what
    /// Reply in chat box does with no words typed: the row's pill at the end of the chat box, and
    /// the chat box focused. A row with no tag to name (a page that only waits to be seen) still
    /// opens the form. The phone follows the computer's choice
    /// (apps/mobile/app/src/chat/native/cards/workItemParts.tsx `openWorkReply`).
    pub(super) fn open_row_reply(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A suggestion's Add to Chat brings its own pill.
        let own = Some(command)
            .filter(|command| command["question"]["toChat"] == true)
            .and_then(super::reply_popover::question_reply_of)
            .and_then(|question| question.pill);
        let pill = own.or_else(|| {
            let question = (self.snapshot["inboxReplyInChat"] == true)
                .then(|| super::reply_popover::question_reply_of(command))
                .flatten();
            question.and_then(|question| {
                let pill = super::reply_popover::answer_pill(&question)?;
                let picks = self.ticked_for(&question);
                Some(match picks.is_empty() {
                    true => pill,
                    false => pill + &ghostex_gx_protocol::answer_to_note(&picks.join(", "), ""),
                })
            })
        });
        let Some(pill) = pill else {
            self.open_reply_popover(command, window, cx);
            return;
        };
        self.close_reply_popover(cx);
        // The row's floating panel, when the arrow was its Reply, steps aside for the chat box.
        self.close_dock_ask_modal(cx);
        self.append_prompt(&pill, cx);
        // Pressed in the floating Work card or another window: the chat's own window comes
        // forward, as the form's Reply in chat box brings it.
        if let Some(main) = self
            .main_window
            .filter(|main| *main != window.window_handle())
        {
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| {
                    crate::app::window_activation::activate_window_if_frontmost(
                        window,
                        cx,
                        "row reply",
                    );
                });
            });
        }
    }
}

impl NativeChatView {
    /// The Reply keys (Inbox: Reply on the highlighted row, Catch up: Reply): what the row's reply
    /// arrow does, with the form over the chat box's right end, where Catch up's Reply button and
    /// the Inbox's arrows sit, since a key has no press to open it at. A row with no reply, or one
    /// already replied to, takes the key and does nothing, as its arrow does.
    /// Whether the row's reply arrow would open: it has a reply, no answer is on its way and it
    /// was not already answered.
    pub(super) fn row_reply_key_open(row: &Value) -> bool {
        let reply = &row["reply"];
        if !reply.is_object() || row["busy"] == true {
            return false;
        }
        let replied = row["replied"].as_str().unwrap_or_default();
        Self::reply_answer(reply, replied, false)["picked"] != true
    }

    pub(super) fn reply_to_row_from_key(
        &mut self,
        row: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !Self::row_reply_key_open(row) {
            return false;
        }
        let reply = row["reply"].clone();
        let column = self.composer_bounds.get();
        let at = if column.size.width > gpui::px(0.0) {
            gpui::point(column.right() - gpui::px(48.0), column.top())
        } else {
            let view = self.bounds.get();
            gpui::point(
                view.right() - gpui::px(48.0),
                view.bottom() - gpui::px(120.0),
            )
        };
        let command = json!({
            "question": reply,
            "at": [f32::from(at.x), f32::from(at.y)],
        });
        self.open_row_reply(&command, window, cx);
        true
    }
}
