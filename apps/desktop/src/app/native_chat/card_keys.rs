//! The keys of the card a row of the Inbox opens (dock_ask_modal.rs), the same on a question's and
//! on a notice's: Escape closes it, 1 to 4 give its answers, R replies, O opens its link, S shows
//! the Snooze lengths and D its text for agents, each as Settings > Hotkeys binds it for Catch up
//! and the Inbox. Enter does nothing. Only Escape works while something is typed in the card.

use super::keyboard::matches_configured_inbox_hotkey as bound;
use super::{inbox_catch_up::answers, state::NativeChatView, transcript::text};
use crate::app::window::page_band_geometry::{CONTROL_INSET, CONTROL_SIZE};
use gpui::{Context, KeyDownEvent, Window, px};
use serde_json::Value;

const KEYS: [&str; 8] = [
    "catchUpAnswer1",
    "catchUpAnswer2",
    "catchUpAnswer3",
    "catchUpAnswer4",
    "catchUpReply",
    "catchUpOpenLink",
    "catchUpDetails",
    "inboxSnooze",
];

impl NativeChatView {
    /// A key pressed in the card's window. Whether the card took it.
    pub(super) fn floating_card_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &event.keystroke;
        if keys.key == "escape" {
            if !event.is_held {
                self.board.notice.note_escape();
                self.close_dock_ask_modal(cx);
            }
            return true;
        }
        if self.secret_panel_key(keys, window, cx) {
            return true;
        }
        if self.chat_text_field_focused(window, cx) {
            return false;
        }
        let notice = self.board.notice.shown;
        let row = if notice {
            Some(self.floating_notice()["ask"]["row"].clone())
        } else {
            self.dock_ask_row()
        };
        // An answered one is only read (recent_panel.rs).
        let Some(row) = row.filter(|row| row.is_object() && !row["readOnly"].is_object()) else {
            return false;
        };
        let Some(pressed) = KEYS.into_iter().find(|id| bound(id, keys)) else {
            return false;
        };
        // Held down, a key would act on every card that comes.
        if event.is_held {
            return true;
        }
        match pressed {
            "catchUpReply" => {
                self.reply_to_row_from_key(&row, window, cx);
            }
            "catchUpOpenLink" => {
                if let Some(command) = super::dock_ask_modal::row_link_command(&row) {
                    self.invoke(command, cx);
                }
            }
            "catchUpDetails" => {
                if !text(&row, "detailsBody").is_empty() {
                    self.toggle_for_agents(&text(&row, "key"), cx);
                }
            }
            "inboxSnooze" => {
                let rows = super::option_menu::snooze_rows(&row["snooze"], None);
                // Under the ⋯, whose menu has them too.
                let at = gpui::point(
                    window.viewport_size().width - px(CONTROL_INSET + CONTROL_SIZE),
                    px(CONTROL_INSET + CONTROL_SIZE),
                );
                let rows = super::dock_ask_modal::wrap_menu_rows(rows);
                self.show_dock_row_menu(rows, at, window, cx);
            }
            answer if notice => {
                if let Some(answer) = self.notice_answer(answer) {
                    self.run_row_answer(&answer["command"], window, cx);
                    if answer["staysOpen"] != true {
                        self.close_dock_ask_modal(cx);
                    }
                }
            }
            answer => self.answer_question_by_key(&row, answer, window, cx),
        }
        true
    }

    /// A question's or a to-do's answer by its number: what a click on its button does.
    fn answer_question_by_key(
        &mut self,
        row: &Value,
        hotkey: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let buttons = row["buttons"].as_array().map_or(&[][..], Vec::as_slice);
        // Several are ticked together in their menu, and a notice is answered on its own card.
        if !self.card_armed()
            || row["busy"] == true
            || row["notice"].is_object()
            || super::work_actions::answers_multiple(buttons)
        {
            return;
        }
        let Some(answer) = answers::by_hotkey(&row["buttons"], hotkey) else {
            return;
        };
        if answer["locked"] == true || answer["picked"] == true {
            return;
        }
        self.run_row_answer(&answer["command"], window, cx);
        self.close_dock_ask_modal(cx);
    }
}
