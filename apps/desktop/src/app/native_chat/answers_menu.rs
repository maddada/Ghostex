//! Where an ask's Choices menu opens and how it explains its answers (work_actions.rs
//! `answers_dropdown` builds its button and rows).
//!
//! CDXC:Coordinators 2026-12-27 DECISION:
//! User, of the menu as wide as its longest explanation, opened at the pointer over its own row:
//! "i dont like how massive this choices dropdown is". On the page of smaller designs (Q3124)
//! they picked a mix: "D [narrow, small text under each answer] most cases but if it's very long
//! for one of the options then we do A [names only, the explanation behind an "i"] ok? (like if 4
//! lines or more)". So the menu is at most `MENU_MAX` wide, wraps instead of cutting, opens from
//! its button, never covers the button's row or leaves the Inbox's sides, and stars the
//! recommended answer beside its name.
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/workItemParts.tsx (`AnswerChoices`, the phone's
//! sheet, whose full-width rows always show the explanation whole).

use super::{
    appearance::ChatAppearance, option_menu::answer_description_lines, row_rest::CHOICES_OF,
    state::NativeChatView,
};
use gpui::{Bounds, Context, Pixels, Window};
use serde_json::{Value, json};

/// The menu's widest (unscaled): with explanations under the names, and with names alone.
const MENU_MAX: f32 = 272.0;
const NAMES_MENU_MAX: f32 = 300.0;
/// One explanation this many lines long puts every one of the menu's behind its "i".
const LONG_LINES: usize = 4;
/// The toggle's name for every Choices button (menu_toggle.rs); `answers_open` tells which.
const TRIGGER: &str = "work-answers-choose";

/// Puts the explanations under the names, or behind an "i" on each row (`names_only`).
fn place_descriptions(rows: &mut [Value], names_only: bool) {
    for row in rows.iter_mut().filter(|row| row["description"].is_string()) {
        if names_only {
            row["info"] = row["description"].take();
            row["infoCard"] = json!("beside");
        } else {
            row["wrap"] = json!(true);
        }
    }
}

impl NativeChatView {
    /// The Choices menu of the ask `key`, from its button at `trigger` in `window` (the chat's, or
    /// the floating Work card's).
    pub(super) fn show_answers_menu(
        &mut self,
        key: &str,
        mut rows: Vec<Value>,
        trigger: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if rows.is_empty() {
            return;
        }
        // A second press on the same button only shuts its menu.
        if self.board.answers_open == key {
            if self.chat_menu_toggled_shut(TRIGGER, cx) {
                return;
            }
        } else {
            self.menu_toggle.arm(TRIGGER);
            self.board.answers_open = key.to_string();
        }
        let in_main = self
            .open_main_window(cx)
            .is_none_or(|main| main == window.window_handle());
        // The Inbox for its rows; a card elsewhere keeps to the window or chat it is in.
        let dock = if self.inbox_in_panel() {
            self.board.panel_bounds.get()
        } else {
            self.board.dock_bounds.get()
        };
        let within = if in_main && dock.contains(&trigger.center()) {
            dock
        } else if in_main && self.bounds.get().size.width > gpui::px(0.0) {
            self.bounds.get()
        } else {
            Bounds::new(gpui::Point::default(), window.viewport_size())
        };
        let appearance = ChatAppearance::current(&self.snapshot);
        let room = within.size.width.as_f32() / appearance.scale - 16.0;
        let names_only = rows.iter().any(|row| {
            row["description"].as_str().is_some_and(|description| {
                answer_description_lines(
                    description,
                    MENU_MAX.min(room),
                    row["pick"] == true,
                    &appearance,
                    cx,
                ) >= LONG_LINES
            })
        });
        place_descriptions(&mut rows, names_only);
        let width = if names_only { NAMES_MENU_MAX } else { MENU_MAX };
        self.show_chat_menu_under(rows, trigger, within, width, !in_main, window, cx);
        // Its row keeps its buttons while the pointer is on the menu (row_rest.rs).
        self.board.dock_menu_row = (self.option_menu.as_ref())
            .map(|menu| (format!("{CHOICES_OF}{key}"), menu.entity_id()));
    }
}
