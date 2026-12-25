use super::super::window::ChatOptionMenuPanel;
use super::style::{
    BAR_HEIGHT, ERROR_HEIGHT, FLYOUT_WIDTH, ITEM_RADIUS, Palette, ROW_GAP, TRAIT_ROW_HEIGHT,
};
use crate::app::window::native_modal_kit::{
    SideListPlace, side_list_choice_height, side_list_choice_spoken, side_list_choice_words,
    side_list_dimmed, side_list_divider, side_list_divider_height, side_list_intro,
    side_list_intro_height, side_list_unavailable,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::{Value, json};

const HEADING_HEIGHT: f32 = 26.0;
/// `state.flyout` for a backend's side list is this plus its row, so it never names a footer button.
const SIDE_LIST_FLYOUT: usize = 10_000;
/// A model row's height in the list (its text, 4px above and below and the selected ring).
const MODEL_ROW_HEIGHT: f32 = 30.0;
const CHOICES_MAX_HEIGHT: f32 = 264.0;

/// The side list's height without the 14px `open_panel_at` adds for a row menu. `lines` counts the
/// lines a note wraps to at a width.
pub(in crate::app::native_chat::option_menu) fn flyout_height(
    setting: &Value,
    lines: &dyn Fn(&str, f32) -> usize,
) -> f32 {
    let choices = setting["choices"].as_array().map_or(&[][..], Vec::as_slice);
    let rows: f32 = choices
        .iter()
        .map(|choice| {
            side_list_divider_height(choice)
                + side_list_choice_height(choice, TRAIT_ROW_HEIGHT, lines)
        })
        .sum();
    let gaps = choices.len().saturating_sub(1) as f32 * ROW_GAP;
    let intro = match side_list_intro_height(setting, lines) {
        0.0 => 0.0,
        intro => intro + ROW_GAP,
    };
    10.0 + HEADING_HEIGHT + ROW_GAP + intro + (rows + gaps).min(CHOICES_MAX_HEIGHT) - 14.0
}

impl ChatOptionMenuPanel {
    pub(super) fn model_flyout_is_open(&self, index: usize, cx: &Context<Self>) -> bool {
        self.model_menu
            .as_ref()
            .is_some_and(|state| state.flyout == Some(index))
            && self.menu.read(cx).windows.len() > self.depth + 1
    }

    /// A footer button with at most two values flips to the other one; a longer list opens beside the card.
    pub(super) fn activate_model_button(
        &mut self,
        index: usize,
        secondary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.model_menu.as_ref() else {
            return;
        };
        let traits = state.display_traits(self.menu.read(cx).model_effort.as_deref());
        let Some(setting) = traits.get(index) else {
            return;
        };
        if setting["disabled"] == true || state.view["disabled"] == true {
            return;
        }
        if !setting["toggle"].is_object() {
            self.open_model_flyout(index, window, cx);
            return;
        }
        let command = json!({
            "type": "modelMenuTrait",
            "id": setting["id"],
            "value": setting["toggle"]["value"],
            "exitPlan": setting["toggle"]["exitPlan"],
            "secondary": secondary,
        });
        self.model_menu_send(command, cx);
    }

    /// Opens the footer button's side list, or shuts it when it is the one already open.
    fn open_model_flyout(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let depth = self.depth;
        if self.model_flyout_is_open(index, cx) {
            if let Some(state) = self.model_menu.as_mut() {
                state.flyout = None;
            }
            self.menu
                .update(cx, |menu, cx| menu.truncate(depth + 1, true, cx));
            cx.notify();
            return;
        }
        let effort = self.menu.read(cx).model_effort.clone();
        let Some(state) = self.model_menu.as_mut() else {
            return;
        };
        let Some(setting) = state.display_traits(effort.as_deref()).get(index).cloned() else {
            return;
        };
        if setting["disabled"] == true
            || state.view["disabled"] == true
            || setting["choices"].as_array().is_none_or(Vec::is_empty)
        {
            return;
        }
        state.flyout = Some(index);
        state.cursor.active = state.footer_start() + index;
        let scale = self.menu.read(cx).appearance.scale;
        let mut anchor = window.bounds();
        if let Some(top) = state.button_tops.borrow().get(index) {
            anchor.origin.y += *top;
        }
        anchor.size.height = px(TRAIT_ROW_HEIGHT * scale);
        self.menu.update(cx, |menu, cx| {
            menu.open_side_list(
                vec![json!({"modelMenuFlyout":setting})],
                anchor,
                FLYOUT_WIDTH,
                depth + 1,
                cx,
            )
        });
        cx.notify();
    }

    /// Opens the side list of the backend on row `index` (fx), or shuts it when it is the one open:
    /// its models beside the card, level with the row (CDXC:AgentProviders 2026-11-29 in
    /// gx-chat-core picker/model_menu.rs).
    pub(super) fn open_model_side_list(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let depth = self.depth;
        let flyout = SIDE_LIST_FLYOUT + index;
        if self.model_flyout_is_open(flyout, cx) {
            if let Some(state) = self.model_menu.as_mut() {
                state.flyout = None;
            }
            self.menu
                .update(cx, |menu, cx| menu.truncate(depth + 1, true, cx));
            cx.notify();
            return;
        }
        let Some(state) = self.model_menu.as_mut() else {
            return;
        };
        let Some(setting) = state
            .rows()
            .get(index)
            .map(|row| row["sideList"].clone())
            .filter(Value::is_object)
        else {
            return;
        };
        if state.view["disabled"] == true || setting["choices"].as_array().is_none_or(Vec::is_empty)
        {
            return;
        }
        state.flyout = Some(flyout);
        state.cursor.active = index;
        let error = if state.view["error"].is_string() {
            ERROR_HEIGHT
        } else {
            0.0
        };
        let search = if state.view["searchEnabled"] == true {
            super::style::SEARCH_HEIGHT
        } else {
            0.0
        };
        let scale = self.menu.read(cx).appearance.scale;
        let mut anchor = window.bounds();
        anchor.origin.y +=
            px((1.0 + BAR_HEIGHT + search + error + 4.0 + index as f32 * MODEL_ROW_HEIGHT) * scale);
        anchor.size.height = px(MODEL_ROW_HEIGHT * scale);
        self.menu.update(cx, |menu, cx| {
            menu.open_side_list(
                vec![json!({"modelMenuFlyout":setting})],
                anchor,
                FLYOUT_WIDTH,
                depth + 1,
                cx,
            )
        });
        cx.notify();
    }

    /// A choice applies and only the side list closes, so the picker stays up for the next change.
    /// A model from a backend's side list is a model pick, which closes the picker as a row does.
    fn choose_model_flyout(&mut self, index: usize, secondary: bool, cx: &mut Context<Self>) {
        let Some(setting) = self.rows.first().map(|row| &row["modelMenuFlyout"]) else {
            return;
        };
        let Some(choice) = setting["choices"].get(index) else {
            return;
        };
        if side_list_unavailable(choice).is_some() {
            return;
        }
        let depth = self.depth;
        // The Reasoning list follows the highlighted model; for any model but the one in use it only
        // sets the level that model's pick will carry.
        if let (true, Some(value)) = (setting["browse"].is_string(), choice["value"].as_str()) {
            let value = value.to_owned();
            let current = setting["browseCurrent"] == true;
            self.menu.update(cx, |menu, cx| {
                menu.model_effort = Some(value);
                if !current {
                    menu.truncate(depth, true, cx);
                    if let Some(handle) = menu.windows.get(depth.saturating_sub(1)).copied() {
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, window, _| window.refresh());
                        });
                    }
                }
            });
            if !current {
                return;
            }
        }
        let command = json!({
            "type": "modelMenuTrait",
            "id": setting["id"],
            "value": choice["value"],
            "exitPlan": choice["exitPlan"],
            "secondary": secondary,
        });
        let model_pick = setting["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("modelGroup:"));
        self.menu.update(cx, |menu, cx| {
            menu.dispatch(command, cx);
            if model_pick {
                menu.close(None, cx);
            } else {
                menu.truncate(depth, true, cx);
            }
        });
    }

    fn model_flyout_cursor(&self, choices: &[Value]) -> usize {
        self.selected
            .or_else(|| choices.iter().position(|choice| choice["selected"] == true))
            .unwrap_or(0)
    }

    /// True when this panel is a side list and took the key.
    pub(in crate::app::native_chat::option_menu) fn model_flyout_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(choices) = self
            .rows
            .first()
            .and_then(|row| row["modelMenuFlyout"]["choices"].as_array())
            .cloned()
        else {
            return false;
        };
        let key = &event.keystroke;
        let cursor = self.model_flyout_cursor(&choices);
        match key.key.as_str() {
            // The arrow that points back at the picker shuts the list; over the picker either does.
            "left" if self.menu.read(cx).side_list_place == SideListPlace::Left => {}
            "right" if self.menu.read(cx).side_list_place == SideListPlace::Right => {}
            "escape" | "left" | "right" => {
                let depth = self.depth;
                self.menu
                    .update(cx, |menu, cx| menu.truncate(depth, true, cx));
            }
            "up" | "down" | "n" | "p" if !choices.is_empty() => {
                if matches!(key.key.as_str(), "n" | "p") && !key.modifiers.control {
                    return true;
                }
                // The ends stop rather than wrap, as the picker's own list does; dimmed choices are passed over.
                let usable = |index: &usize| side_list_unavailable(&choices[*index]).is_none();
                let next = if matches!(key.key.as_str(), "up" | "p") {
                    (0..cursor).rev().find(usable)
                } else {
                    (cursor + 1..choices.len()).find(usable)
                }
                .unwrap_or(cursor);
                self.selected = Some(next);
                self.scroll.scroll_to_item(next);
            }
            // Enter before any arrow key was meant for something else: the list shuts, nothing changes.
            "enter" | "space" if self.selected.is_none() => {
                let depth = self.depth;
                self.menu
                    .update(cx, |menu, cx| menu.truncate(depth, true, cx));
            }
            "enter" | "space" => self.choose_model_flyout(cursor, key.modifiers.alt, cx),
            _ => {}
        }
        true
    }

    pub(in crate::app::native_chat::option_menu) fn render_model_flyout(
        &mut self,
        setting: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let appearance = self.menu.read(cx).appearance.clone();
        let scale = appearance.scale;
        let palette = Palette::new(&appearance);
        let choices = setting["choices"].as_array().cloned().unwrap_or_default();
        // Uppercase with hair spaces between the letters stands in for letter spacing, which gpui text lacks.
        let heading = setting["label"]
            .as_str()
            .unwrap_or_default()
            .to_uppercase()
            .chars()
            .map(String::from)
            .collect::<Vec<_>>()
            .join("\u{200a}");
        let mut list = div()
            .id("model-menu-flyout-choices")
            .flex()
            .flex_col()
            .gap(px(ROW_GAP * scale))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let row_hover = palette.ink(0.06);
        for (index, choice) in choices.iter().enumerate() {
            let unavailable = side_list_unavailable(choice).is_some();
            let row = div()
                .id(("model-menu-flyout-choice", index))
                .role(gpui::Role::MenuItemRadio)
                .aria_label(side_list_choice_spoken(choice))
                .flex_shrink_0()
                .min_h(px(TRAIT_ROW_HEIGHT * scale))
                .when(choice["description"].is_string(), |row| {
                    row.py(px(5.0 * scale))
                })
                .px(px(8.0 * scale))
                .flex()
                .items_center()
                .gap(px(10.0 * scale))
                .rounded(px(ITEM_RADIUS * scale))
                .when(self.selected == Some(index), |row| {
                    row.bg(palette.ink(0.11))
                })
                // Hover only shades a choice: Enter takes the one the arrow keys are on.
                .when(!unavailable, |row| {
                    row.hover(move |style| style.bg(row_hover))
                })
                .on_click(
                    cx.listener(move |panel, _, _, cx| panel.choose_model_flyout(index, false, cx)),
                )
                // Right-click takes the other scope from a click's, where the agent can.
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |panel, _, _, cx| panel.choose_model_flyout(index, true, cx)),
                )
                .child(side_list_choice_words(
                    index,
                    choice,
                    palette.muted,
                    palette.ink(0.08),
                    scale,
                ))
                .when(choice["isDefault"] == true, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0 * scale))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(palette.muted)
                            .child("Default"),
                    )
                })
                .when(choice["selected"] == true, |row| {
                    row.child(
                        svg()
                            .path("titlebar/check.svg")
                            .flex_shrink_0()
                            .size(px(14.0 * scale))
                            .text_color(palette.text),
                    )
                });
            // One child per choice, its hairline inside, so the scroll handle's items stay the choices.
            list = list.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .children(side_list_divider(choice, palette.ink(0.1), scale))
                    .child(side_list_dimmed(row, choice, scale)),
            );
        }
        div()
            .id("chat-model-menu-flyout")
            .role(gpui::Role::Menu)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP * scale))
            .rounded(self.card_radius)
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .children(crate::app::helpers::popup_window_backdrop(
                gpui::Corners::all(self.card_radius),
                palette.surface,
                appearance.light,
            ))
            .p(px(4.0 * scale))
            .overflow_hidden()
            .font_family(appearance.font)
            .text_color(palette.text)
            .text_size(px(13.0 * scale))
            .on_key_down(cx.listener(|panel, event, window, cx| {
                if panel.model_flyout_key(event, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(HEADING_HEIGHT * scale))
                    .px(px(8.0 * scale))
                    .pt(px(8.0 * scale))
                    .text_size(px(11.0 * scale))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(palette.muted)
                    .child(heading),
            )
            .children(side_list_intro(setting, palette.muted, scale))
            .child(list)
            .into_any_element()
    }
}
