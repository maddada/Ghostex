//! Snooze's lengths in a chat menu, and Custom…, whose picker takes the place of the menu's rows.
//! SEE-ALSO: apps/desktop/src/app/window/snooze_picker.rs (the picker),
//! packages/gx-protocol/src/snooze.rs (the rows).
use super::super::appearance::ChatAppearance;
use super::window::{ChatOptionMenu, ChatOptionMenuPanel};
use crate::app::window::snooze_picker::{SnoozePicker, SnoozePickerAnswer, SnoozePickerLook};
use gpui::{AppContext as _, Context, Entity, Window};
use serde_json::{Value, json};
use std::rc::Rc;

/// The chat core's snooze choices as menu rows, each with `icon` when the menu's rows wear one.
pub(in crate::app::native_chat) fn snooze_rows(choices: &Value, icon: Option<&str>) -> Vec<Value> {
    choices
        .as_array()
        .into_iter()
        .flatten()
        .map(|choice| {
            let mut row = choice.clone();
            if let Some(icon) = icon.filter(|_| choice["separator"] != true) {
                row["iconPath"] = json!(icon);
            }
            row
        })
        .collect()
}

/// The Snooze lengths for the question form or Live page `id`.
pub(in crate::app::native_chat) fn question_snooze_rows(id: &str) -> Vec<Value> {
    let command = json!({"type": "snoozeQuestion", "id": id});
    snooze_rows(&ghostex_gx_protocol::snooze::menu_rows(&command), None)
}

/// The picker in the chat menus' colours.
pub(in crate::app::native_chat) fn snooze_picker(
    appearance: &ChatAppearance,
    answer: SnoozePickerAnswer,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Entity<SnoozePicker> {
    let foreground: gpui::Hsla =
        gpui::rgb(if appearance.light { 0x292929 } else { 0xfcfcfc }).into();
    let (hover, border) = super::render::menu_ink_washes(appearance.light);
    let look = SnoozePickerLook {
        foreground,
        muted: foreground.opacity(0.62),
        hover,
        border,
        light: appearance.light,
        scale: appearance.scale,
    };
    cx.new(|cx| SnoozePicker::new(look, answer, window, cx))
}

impl ChatOptionMenu {
    /// The picker of a panel opened as one (`open_snooze_picker`): a picked end runs the row's
    /// command with it, Back puts the rows back.
    pub(super) fn panel_snooze_picker(
        menu: &Entity<Self>,
        depth: usize,
        rows: &[Value],
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Option<Entity<SnoozePicker>> {
        let picker = rows.first()?.get("snoozePicker")?;
        let (command, back) = (picker["command"].clone(), picker["back"].clone());
        let appearance = menu.read(cx).appearance.clone();
        let menu = menu.downgrade();
        let answer: SnoozePickerAnswer = Rc::new(move |end, _, cx| {
            let _ = menu.update(cx, |menu, cx| match end {
                Some(end) => menu.close(
                    Some(ghostex_gx_protocol::snooze::with_custom_end(&command, end)),
                    cx,
                ),
                None => match back.as_array() {
                    Some(rows) => menu.reopen(depth, rows.clone(), cx),
                    None => menu.close(None, cx),
                },
            });
        });
        Some(snooze_picker(&appearance, answer, window, cx))
    }
}

impl super::super::state::NativeChatView {
    /// The picker as a menu of its own at `at`, for a Custom… that is a button (Catch up's bar).
    pub(in crate::app::native_chat) fn show_snooze_picker_at(
        &mut self,
        command: Value,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = vec![json!({"snoozePicker": {"command": command}})];
        self.show_dock_row_menu(rows, at, window, cx);
    }
}

impl ChatOptionMenuPanel {
    pub(super) fn open_snooze_picker(&mut self, command: &Value, cx: &mut Context<Self>) {
        let picker = json!({"snoozePicker": {"command": command, "back": self.rows.as_ref()}});
        let depth = self.depth;
        self.menu
            .update(cx, |menu, cx| menu.reopen(depth, vec![picker], cx));
    }
}
