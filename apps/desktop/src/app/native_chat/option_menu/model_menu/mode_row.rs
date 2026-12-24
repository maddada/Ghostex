//! The Mode row under the models: the current permission mode, always in sight, and the list it
//! opens beside the card. Its words and rows come from `native_chat/mode_section.rs`.

use super::super::super::mode_section;
use super::super::window::ChatOptionMenuPanel;
use super::style::{ITEM_RADIUS, MODE_NOTE_HEIGHT, Palette, TRAIT_ROW_HEIGHT};
use crate::app::native_chat::appearance::ChatAppearance;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use gpui_component::ElementExt as _;
use serde_json::Value;

/// `state.flyout` while the mode list is the open side list.
const MODE_FLYOUT: usize = usize::MAX;

impl ChatOptionMenuPanel {
    /// Opens the mode list beside the card, or shuts it when it is open.
    pub(super) fn open_model_mode_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let depth = self.depth;
        if self.model_flyout_is_open(MODE_FLYOUT, cx) {
            if let Some(state) = self.model_menu.as_mut() {
                state.flyout = None;
            }
            self.menu
                .update(cx, |menu, cx| menu.truncate(depth + 1, true, cx));
            cx.notify();
            return;
        }
        let scale = self.menu.read(cx).appearance.scale;
        let Some(state) = self.model_menu.as_mut() else {
            return;
        };
        let (Some(stop), Some(rows)) = (
            state.mode_stop(),
            state.view["mode"]["rows"].as_array().cloned(),
        ) else {
            return;
        };
        state.flyout = Some(MODE_FLYOUT);
        state.active = stop;
        let mut anchor = window.bounds();
        anchor.origin.y += state.mode_top.get();
        anchor.size.height = px(TRAIT_ROW_HEIGHT * scale);
        let width = mode_section::mode_list_width(&rows);
        self.menu.update(cx, |menu, cx| {
            menu.open_side_list(rows, anchor, width, depth + 1, cx)
        });
        cx.notify();
    }

    pub(super) fn render_model_mode_row(
        &self,
        active: usize,
        appearance: &ChatAppearance,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.model_menu.as_ref()?;
        let stop = state.mode_stop()?;
        let scale = appearance.scale;
        let mode = &state.view["mode"];
        let value = mode["value"].as_str().unwrap_or_default();
        let label = mode["label"]
            .as_str()
            .filter(|label| !label.is_empty())
            .unwrap_or("Choose…")
            .to_owned();
        let note = mode["note"].as_str().map(str::to_owned);
        let open = self.model_flyout_is_open(MODE_FLYOUT, cx);
        // With a search field letters search, so M opens nothing there (`BUTTON_LETTERS`).
        let letter =
            super::keys::button_letter("mode").filter(|_| state.view["searchEnabled"] != true);
        let mut spoken = format!("Mode: {label}");
        if let Some(note) = &note {
            spoken.push_str(&format!(", {note}"));
        }
        if let Some(letter) = letter {
            spoken.push_str(&format!(", shortcut {letter}"));
        }
        let top = state.mode_top.clone();
        let line = div()
            .h(px(TRAIT_ROW_HEIGHT * scale))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0 * scale))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * scale))
                    .child(
                        svg()
                            .path(mode_section::mode_icon(value))
                            .w(px(16.0 * scale))
                            .h(px(14.0 * scale))
                            .text_color(mode_section::mode_color(value, appearance.light)),
                    )
                    .child(div().text_color(palette.muted).child("Mode")),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.0 * scale))
                    .child(div().min_w_0().truncate().child(label))
                    .child(
                        svg()
                            .path(self.menu.read(cx).side_list_place.chevron())
                            .size(px(12.0 * scale))
                            .flex_shrink_0()
                            .text_color(palette.muted),
                    ),
            );
        let row = div()
            .id("model-menu-mode")
            .on_prepaint(move |bounds, _, _| top.set(bounds.top()))
            .role(gpui::Role::MenuItem)
            .aria_label(spoken)
            .aria_expanded(open)
            .px(px(8.0 * scale))
            .rounded(px(ITEM_RADIUS * scale))
            .cursor_pointer()
            .text_size(px(12.0 * scale))
            .font_weight(gpui::FontWeight::MEDIUM)
            .when(open || active == stop, |row| row.bg(palette.ink(0.11)))
            .when_some(letter, |row, letter| {
                row.tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(String::new())
                        .keys(letter)
                        .build(window, cx)
                })
            })
            .on_mouse_move(cx.listener(move |panel, _, _, cx| {
                if let Some(state) = panel.model_menu.as_mut()
                    && state.active != stop
                {
                    state.active = stop;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|panel, _, window, cx| panel.open_model_mode_list(window, cx)))
            .child(line)
            .when_some(note, |row, note| {
                row.child(
                    div()
                        .h(px(MODE_NOTE_HEIGHT * scale))
                        .pl(px(22.0 * scale))
                        .text_size(px(11.0 * scale))
                        .line_height(px(14.0 * scale))
                        .font_weight(gpui::FontWeight::NORMAL)
                        .text_color(palette.muted)
                        .truncate()
                        .child(note),
                )
            });
        Some(
            div()
                .flex_shrink_0()
                .border_t_1()
                .border_color(palette.ink(0.08))
                .p(px(4.0 * scale))
                .child(row)
                .into_any_element(),
        )
    }
}

/// The Mode row's height in the card, `lines` being 0 without one, 1, or 2 with a note.
pub(super) fn mode_row_height(lines: u64) -> f32 {
    match lines {
        0 => 0.0,
        1 => 9.0 + TRAIT_ROW_HEIGHT,
        _ => 9.0 + TRAIT_ROW_HEIGHT + MODE_NOTE_HEIGHT,
    }
}

/// How many lines the Mode row of `view` takes.
pub(super) fn mode_row_lines(view: &Value) -> u64 {
    match &view["mode"] {
        mode if !mode.is_object() => 0,
        mode if mode["note"].is_string() => 2,
        _ => 1,
    }
}
