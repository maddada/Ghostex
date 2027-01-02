use super::super::{appearance::ChatAppearance, mode_section};
use super::window::ChatOptionMenuPanel;
use crate::app::helpers::menu_letters::{
    hotkey_waits_for_pointer, menu_key_cell, menu_row_key, menu_tile_letter, picked_menu_letter,
    types_a_character,
};
use crate::app::window::native_modal_kit::SideListPlace;
use ghostex_gx_core::menu_letters::MenuRowLetters;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use gpui_component::ElementExt as _;

/// The Choices menu's button when the ticked answers go into the chat box.
pub(super) const PUT_IN_CHAT: &str = "Put in chat";
/// The diameter of a row's count badge, unscaled.
pub(super) const BADGE_SIZE: f32 = 14.0;
/// The glyph of a row's (i), unscaled; it sits in 2px of padding.
pub(super) const INFO_ICON: f32 = 14.0;

impl ChatOptionMenuPanel {
    /// Scrolls a row its letter picked into view, so "Are you sure?" is seen asking. It moves the
    /// list now, not at the next paint as `scroll_to_item` does: a submenu that opens in the same
    /// key press sits beside where its row is.
    fn show_row(&self, index: usize) {
        let Some(row) = self.scroll.bounds_for_item(index) else {
            return;
        };
        let (view, mut offset) = (self.scroll.bounds(), self.scroll.offset());
        if row.top() + offset.y < view.top() {
            offset.y = view.top() - row.top();
        } else if row.bottom() + offset.y > view.bottom() {
            offset.y = view.bottom() - row.bottom();
        }
        self.scroll.set_offset(offset);
    }

    fn activate(
        &mut self,
        index: usize,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows.clone();
        let Some(row) = rows.get(index) else {
            return;
        };
        // A pick-several ask's box ticks or clears and leaves the menu up; its foot's Send answers.
        if row["pick"] == true {
            self.toggle_pick(index, cx);
            return;
        }
        if row["pickSend"].is_object() {
            self.send_picks(index, cx);
            return;
        }
        if row["disabled"] == true
            || row["heading"] == true
            || row["separator"] == true
            || row["quick"].is_array()
        {
            return;
        }
        if row["custom"] == true {
            self.open_snooze_picker(&row["command"], cx);
            return;
        }
        if let Some(children) = row["children"].as_array() {
            if self.child == Some(index) && self.menu.read(cx).windows.len() > self.depth + 1 {
                // Pressing the parent row of an open submenu shuts that submenu and leaves this
                // panel up, the same toggle a chat-box trigger gives its own menu (menu_toggle.rs).
                // Hovering it again, and the right arrow, still only keep the submenu open.
                if toggle {
                    self.child = None;
                    let depth = self.depth;
                    self.menu
                        .update(cx, |menu, cx| menu.truncate(depth + 1, true, cx));
                    cx.notify();
                }
                return;
            }
            self.child = Some(index);
            let scale = self.menu.read(cx).appearance.scale;
            let m = self.menu.read(cx).metrics();
            let mut anchor = window.bounds();
            anchor.origin.y += px((m.chrome() / 2.0
                + self.heights[..index].iter().sum::<f32>()
                + index as f32 * m.gap)
                * scale)
                + self.scroll.offset().y;
            anchor.size.height = px(self.heights[index] * scale);
            let rows = children.clone();
            if rows.first().is_some_and(|row| row["accounts"].is_object()) {
                let (panel, depth) = (window.bounds(), self.depth + 1);
                self.menu.update(cx, |menu, cx| {
                    menu.open_accounts_panel(rows, anchor, panel, depth, cx)
                });
                cx.notify();
                return;
            }
            self.menu.update(cx, |menu, cx| {
                menu.open_panel(
                    rows,
                    anchor,
                    if children
                        .first()
                        .is_some_and(|row| row["context"]["details"].is_array())
                    {
                        380.0
                    } else if mode_section::is_mode_list(&children) {
                        mode_section::mode_list_width(&children)
                    } else if children.iter().any(|row| row["dot"].is_string()) {
                        // The branches list: a title, its time and a lifecycle dot per row.
                        288.0
                    } else if children.iter().any(|row| row["description"].is_string()) {
                        // Rows with a one-line subtitle (the Skills list): room for its first words.
                        320.0
                    } else if children.iter().any(|row| row["command"]["op"] == "rate") {
                        // A suggestion's ratings: whole sentences, in every language.
                        440.0
                    } else {
                        256.0
                    },
                    self.depth + 1,
                    cx,
                )
            });
        } else if let Some(command) = row.get("command") {
            // With Confirm before closing a session set to Never, a Close row runs on its first
            // press (gx-core `menu_row_asks_first`); a shared session row wraps the sidebar's
            // command in `sidebarMenu`.
            let asks_first = ghostex_gx_core::menu_row_asks_first(
                if command["type"] == "sidebarMenu" {
                    &command["command"]
                } else {
                    command
                },
                crate::app::gx_store::close_confirm_mode(),
            );
            let confirm = row["confirm"] == true && asks_first;
            if confirm && !self.press_confirm(index, cx) {
                return;
            }
            let mut command = command.clone();
            if confirm {
                // Confirmed in its row: a busy close does not ask its dialog as well. A shared
                // session row carries the sidebar's own command inside `sidebarMenu`.
                use ghostex_gx_core::confirm_in_place::CONFIRMED_IN_PLACE;
                if command["type"] == "sidebarMenu" {
                    command["command"][CONFIRMED_IN_PLACE] = true.into();
                } else {
                    command[CONFIRMED_IN_PLACE] = true.into();
                }
            }
            if row["keepOpen"] == true {
                // A select opened from a panel: apply the pick, close only the list.
                let depth = self.depth;
                self.menu.update(cx, |menu, cx| {
                    menu.dispatch(command, cx);
                    menu.truncate(depth, true, cx);
                });
            } else {
                self.menu
                    .update(cx, |menu, cx| menu.close(Some(command), cx));
            }
        }
    }

    /// A press on a row that asks "Are you sure?" in its own place (gx-core confirm_in_place.rs,
    /// as the sidebar's menus do): true when this press runs it. The first press arms it and the
    /// menu stays up; a second under 200 ms counts for nothing; it stands down after 4 s.
    fn press_confirm(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        use ghostex_gx_core::confirm_in_place::{
            CONFIRM_IN_PLACE_TIMEOUT, ConfirmPress, confirm_press,
        };
        let since = self
            .armed
            .filter(|(armed, _)| *armed == index)
            .map(|(_, at)| at.elapsed());
        match confirm_press(since) {
            ConfirmPress::Arm => {
                self.armed = Some((index, web_time::Instant::now()));
                cx.spawn(async move |panel, cx| {
                    cx.background_executor()
                        .timer(CONFIRM_IN_PLACE_TIMEOUT)
                        .await;
                    let _ = panel.update(cx, |_, cx| cx.notify());
                })
                .detach();
                cx.notify();
                false
            }
            ConfirmPress::Ignore => false,
            ConfirmPress::Run => {
                self.armed = None;
                true
            }
        }
    }

    /// Whether row `index` reads "Are you sure?".
    fn row_is_armed(&self, index: usize) -> bool {
        self.armed.is_some_and(|(armed, at)| {
            armed == index
                && at.elapsed() < ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_TIMEOUT
        })
    }

    /// The labels of the ticked boxes, in the order the menu shows them.
    fn ticked_picks(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|row| row["pick"] == true && row["picked"] == true)
            .filter_map(|row| row["label"].as_str().map(str::to_owned))
            .collect()
    }

    /// Ticks or clears one box of a pick-several ask's Choices menu (work_actions.rs
    /// `pick_menu_rows`) and tells the chat, whose Choices button then reads "Choices: 2".
    fn toggle_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let rows = std::sync::Arc::make_mut(&mut self.rows);
        let Some(row) = rows.get_mut(index) else {
            return;
        };
        row["picked"] = serde_json::json!(row["picked"] != true);
        let key = self
            .rows
            .iter()
            .find_map(|row| row["pickSend"]["key"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let ticked = self.ticked_picks();
        let chat = self.menu.read(cx).chat.clone();
        cx.defer(move |cx| {
            let _ = chat.update(cx, |chat, cx| chat.set_ask_ticks(&key, ticked, cx));
        });
        cx.notify();
    }

    /// The Choices menu's Send: the ask is answered with every ticked box, and the menu closes.
    fn send_picks(&mut self, index: usize, cx: &mut Context<Self>) {
        let picks = self.ticked_picks();
        if picks.is_empty() {
            return;
        }
        let send = self.rows[index]["pickSend"].clone();
        let chat = self.menu.read(cx).chat.clone();
        self.menu.update(cx, |menu, cx| menu.close(None, cx));
        cx.defer(move |cx| {
            let _ = chat.update(cx, |chat, cx| chat.send_ask_picks(&send, picks, cx));
        });
    }

    /// The foot of a pick-several ask's Choices menu: a hairline, then Send with how many are
    /// ticked ("Send 2"), or Put in chat, at the right, in the chat's primary button look (never the accent).
    fn render_pick_send(
        &self,
        index: usize,
        appearance: &ChatAppearance,
        border: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let scale = appearance.scale;
        let count = self.ticked_picks().len();
        let label = if self.rows[index]["pickSend"]["intoChat"] == true {
            PUT_IN_CHAT.to_string()
        } else if count == 0 {
            "Send".to_string()
        } else {
            format!("Send {count}")
        };
        let (fill, ink) = if appearance.light {
            (gpui::rgb(0x292929), gpui::rgb(0xfcfcfc))
        } else {
            (gpui::rgb(0xfcfcfc), gpui::rgb(0x292929))
        };
        let selected = self.selected == Some(index);
        div()
            .flex_shrink_0()
            .h(px(self.heights[index] * scale))
            .pt(px(6.0 * scale))
            .px(px(4.0 * scale))
            .pb(px(2.0 * scale))
            .border_t_1()
            .border_color(border)
            .flex()
            .justify_end()
            .items_start()
            .child(
                div()
                    .id(format!("option-menu-pick-send-{index}"))
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .h(px(26.0 * scale))
                    .px(px(10.0 * scale))
                    .flex()
                    .items_center()
                    .rounded(px(6.0 * scale))
                    .bg(fill)
                    .text_color(ink)
                    .text_size(px(12.0 * scale))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .when(count == 0, |button| button.opacity(0.42))
                    .when(count > 0, |button| {
                        button
                            .cursor_pointer()
                            .hover(|button| button.opacity(0.88))
                            .when(selected, |button| button.opacity(0.88))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        cx.stop_propagation();
                        this.send_picks(index, cx);
                    })),
            )
            .into_any_element()
    }

    /// A tile of the session menu's quick row (gx-core sidebar_menu/layout.rs) runs its own command.
    fn activate_quick(&mut self, index: usize, tile: usize, cx: &mut Context<Self>) {
        let Some(button) = self.rows.get(index).and_then(|row| row["quick"].get(tile)) else {
            return;
        };
        if button["disabled"] == true {
            return;
        }
        if let Some(command) = button.get("command").cloned() {
            self.menu
                .update(cx, |menu, cx| menu.close(Some(command), cx));
        }
    }

    /// The quick row: tiles side by side, an icon over a label of up to two lines (the sidebar
    /// menu's tiles, native_sidebar/menus.rs).
    fn render_quick_row(
        &self,
        index: usize,
        tiles: &[serde_json::Value],
        foreground: gpui::Rgba,
        hover: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let scale = self.menu.read(cx).appearance.scale;
        let letters = self.letters();
        let mut strip = div()
            .flex_shrink_0()
            .flex()
            .w_full()
            .h(px(self.heights[index] * scale))
            .gap(px(super::geometry::QUICK_TILE_GAP * scale))
            .pb(px(4.0 * scale));
        for (tile_index, tile) in tiles.iter().enumerate() {
            let label = tile["label"].as_str().unwrap_or_default().to_owned();
            let disabled = tile["disabled"] == true;
            let selected = self.selected == Some(index) && self.selected_tile == tile_index;
            let icon_path = tile["iconPath"].as_str().map(str::to_owned);
            strip = strip.child(
                div()
                    .id(format!("option-menu-tile-{index}-{tile_index}"))
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0 * scale))
                    .px(px(4.0 * scale))
                    .rounded(px(6.0 * scale))
                    .bg(if selected { hover } else { hover.opacity(0.5) })
                    .when(!disabled, |tile| tile.hover(|tile| tile.bg(hover)))
                    .when(disabled, |tile| tile.opacity(0.42))
                    .when_some(icon_path, |tile, path| {
                        tile.child(
                            svg()
                                .path(path)
                                .flex_shrink_0()
                                .size(px(16.0 * scale))
                                .text_color(foreground),
                        )
                    })
                    .child(
                        div()
                            .max_w_full()
                            .text_center()
                            .line_clamp(2)
                            .text_size(px(super::geometry::QUICK_TILE_TEXT * scale))
                            .line_height(px(14.0 * scale))
                            .child(label),
                    )
                    .relative()
                    .children(
                        letters
                            .letter(index, Some(tile_index))
                            .map(|letter| menu_tile_letter(letter, foreground.into(), scale)),
                    )
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        cx.stop_propagation();
                        this.activate_quick(index, tile_index, cx);
                    })),
            );
        }
        strip.into_any_element()
    }

    /// Shuts this panel for an Enter that no arrow key aimed at a row: the whole menu, or only a
    /// side list.
    fn close_unaimed(&mut self, cx: &mut Context<Self>) {
        let depth = self.depth;
        self.menu.update(cx, |menu, cx| {
            if depth > 0 {
                menu.truncate(depth, true, cx)
            } else {
                menu.close(None, cx)
            }
        });
    }

    /// The letters its common actions are picked with (gx-core menu_letters.rs), read from the
    /// rows as they are now.
    fn letters(&self) -> MenuRowLetters {
        MenuRowLetters::new(&self.rows, str::to_owned)
    }

    fn key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Snooze's picker reads its own keys (window/snooze_picker.rs).
        if self.snooze_picker.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if self
            .rows
            .first()
            .is_some_and(|row| row["accounts"].is_object())
        {
            match key {
                "escape" => self.menu.update(cx, |menu, cx| menu.close(None, cx)),
                "left" if self.depth > 0 => self
                    .menu
                    .update(cx, |menu, cx| menu.truncate(self.depth, true, cx)),
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // A pill's menu holds its own controls: Escape and Tab close it, nothing else moves a row.
        if self
            .rows
            .first()
            .is_some_and(|row| row["pillMenu"].is_object())
        {
            if !matches!(key, "escape" | "tab") {
                return;
            }
            self.menu.update(cx, |menu, cx| menu.close(None, cx));
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if let Some(context) = self.rows.first().and_then(|row| row.get("context")) {
            let has_details = context["details"].is_array();
            let compact_enabled = context["compactDisabled"] != true;
            let choices: Vec<_> = [compact_enabled.then_some(0), has_details.then_some(1)]
                .into_iter()
                .flatten()
                .collect();
            match key {
                "escape" => self.menu.update(cx, |menu, cx| menu.close(None, cx)),
                "tab" | "up" | "down" if !choices.is_empty() => {
                    let current = self
                        .selected
                        .and_then(|selected| choices.iter().position(|choice| *choice == selected));
                    let backwards =
                        key == "up" || (key == "tab" && event.keystroke.modifiers.shift);
                    let next = if backwards {
                        current
                            .map(|index| (index + choices.len() - 1) % choices.len())
                            .unwrap_or(choices.len() - 1)
                    } else {
                        current
                            .map(|index| (index + 1) % choices.len())
                            .unwrap_or(0)
                    };
                    self.selected = Some(choices[next]);
                }
                "enter" | "space" => {
                    let command = match self.selected {
                        Some(0) if compact_enabled => Some("contextCompact"),
                        Some(1) if has_details => Some("contextEdit"),
                        _ => None,
                    };
                    if let Some(command) = command {
                        self.menu.update(cx, |menu, cx| {
                            menu.close(Some(serde_json::json!({"type":command})), cx)
                        });
                    }
                }
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !self.keyed
            && self.menu.read(cx).typing_belongs_to_message(false)
            && let Some(text) = super::window::typed_text(&event.keystroke)
        {
            self.menu
                .update(cx, |menu, cx| menu.close_and_type(text, cx));
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // A quick row's tiles: Left and Right move between them, Enter runs the one selected.
        let tiles = self
            .selected
            .and_then(|index| self.rows.get(index))
            .and_then(|row| row["quick"].as_array())
            .map(Vec::len);
        match key {
            "left" | "right" if tiles.is_some() => {
                let count = tiles.unwrap_or(1).max(1);
                self.selected_tile = if key == "left" {
                    (self.selected_tile + count - 1) % count
                } else {
                    (self.selected_tile + 1) % count
                };
            }
            "enter" | "space" if !self.keyed => self.close_unaimed(cx),
            "enter" | "space" if tiles.is_some() => {
                if let Some(index) = self.selected {
                    self.activate_quick(index, self.selected_tile, cx);
                }
            }
            // The model pop-up's mode list shuts on its own, as the pop-up's other side lists do, and
            // on the arrow that points back at the pop-up whichever side it opened on.
            "escape" | "left" | "right"
                if self.depth > 0 && mode_section::is_mode_list(&self.rows) =>
            {
                let outward = match self.menu.read(cx).side_list_place {
                    SideListPlace::Left => key == "left",
                    SideListPlace::Right => key == "right",
                    SideListPlace::Over => false,
                };
                if !outward {
                    let depth = self.depth;
                    self.menu
                        .update(cx, |menu, cx| menu.truncate(depth, true, cx));
                }
            }
            "escape" | "tab" => self.menu.update(cx, |menu, cx| menu.close(None, cx)),
            "left" if self.depth > 0 => self
                .menu
                .update(cx, |menu, cx| menu.truncate(self.depth, true, cx)),
            "enter" | "space" => {
                if let Some(index) = self.selected {
                    self.activate(index, true, window, cx);
                }
            }
            "right" => {
                if let Some(index) = self.selected
                    && self.rows[index]["children"].is_array()
                {
                    self.activate(index, false, window, cx);
                }
            }
            "up" | "down" | "home" | "end" => {
                self.child = None;
                self.menu
                    .update(cx, |menu, cx| menu.truncate(self.depth + 1, false, cx));
                let enabled: Vec<_> = self
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| {
                        row["heading"] != true
                            && row["separator"] != true
                            && row["disabled"] != true
                    })
                    .map(|(index, _)| index)
                    .collect();
                if !enabled.is_empty() {
                    let current = self
                        .selected
                        .and_then(|selected| enabled.iter().position(|index| *index == selected));
                    let position = match key {
                        "home" => 0,
                        "end" => enabled.len() - 1,
                        "up" => current
                            .map(|i| (i + enabled.len() - 1) % enabled.len())
                            .unwrap_or(enabled.len() - 1),
                        _ => current.map(|i| (i + 1) % enabled.len()).unwrap_or(0),
                    };
                    if self.selected != Some(enabled[position]) {
                        self.selected_tile = 0;
                    }
                    self.selected = Some(enabled[position]);
                    self.keyed = true;
                    self.scroll.scroll_to_item(enabled[position]);
                    self.key_row_hint(enabled[position], window, cx);
                }
            }
            // A row with a number key (the new chat bar's where menu: 1 to 4) picks it.
            digit
                if digit.len() == 1
                    && digit.as_bytes()[0].is_ascii_digit()
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.platform
                    && !event.keystroke.modifiers.alt =>
            {
                let Some(index) = self
                    .rows
                    .iter()
                    .position(|row| row["key"].as_str() == Some(digit) && row["disabled"] != true)
                else {
                    return;
                };
                self.activate(index, true, window, cx);
            }
            // An action's letter does what a click on it does.
            _ if types_a_character(&event.keystroke) => {
                if let Some((index, tile)) = picked_menu_letter(event)
                    .and_then(|letter| self.letters().picks(letter))
                    .filter(|(index, _)| !self.row_is_armed(*index))
                {
                    self.selected = Some(index);
                    self.keyed = true;
                    self.show_row(index);
                    // In place of a scroll Home or an arrow asked for that has not run yet.
                    self.scroll.scroll_to_item(index);
                    match tile {
                        Some(tile) => {
                            self.selected_tile = tile;
                            self.activate_quick(index, tile, cx);
                        }
                        None => self.activate(index, true, window, cx),
                    }
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for ChatOptionMenuPanel {
    /// CDXC:SessionChat 2026-09-13 DECISION: User: chat menus follow light mode, the root menu and both versions of the Switch Account submenu included.
    /// Every panel reads the chat's `appearance.light` here and in `accounts.rs` (`Colors::new`), because each menu is its own window outside the chat pane.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.model_menu.is_some() {
            return self.render_model_menu(window, cx);
        }
        if let Some(setting) = self.rows.first().map(|row| row["modelMenuFlyout"].clone())
            && setting.is_object()
        {
            return self.render_model_flyout(&setting, cx);
        }
        let appearance = self.menu.read(cx).appearance.clone();
        let m = self.menu.read(cx).metrics();
        let scale = appearance.scale;
        let foreground = gpui::rgb(if appearance.light { 0x292929 } else { 0xfcfcfc });
        let (hover, border) = menu_ink_washes(appearance.light);
        let mut body = div()
            .id("chat-option-menu-scroll")
            .flex()
            .flex_col()
            .gap(px(m.gap * scale))
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let letters = self.letters();
        // A menu with an arrow keeps its column in every row, so its keys line up.
        let arrows = self.rows.iter().any(super::geometry::has_arrow);
        for (index, row) in self.rows.iter().enumerate() {
            if row["snoozePicker"].is_object() {
                body = body.children(self.snooze_picker.clone());
                continue;
            }
            if row["context"].is_object() {
                body = body.child(self.render_context(&row["context"], cx));
                continue;
            }
            if row["pillMenu"].is_object() {
                body = body.child(self.render_pill_menu(&row["pillMenu"], window, cx));
                continue;
            }
            if let Some(hint) = row["rowHint"]["text"].as_str() {
                body = body.child(super::row_hints::row_hint_body(
                    hint,
                    gpui::Hsla::from(foreground).opacity(0.86),
                    scale,
                ));
                continue;
            }
            if row["switchModesCard"].is_object() {
                body = body.child(super::super::native_switch_chip::switch_modes_body(
                    foreground.into(),
                    gpui::Hsla::from(foreground).opacity(0.62),
                    scale,
                ));
                continue;
            }
            if row["accounts"].is_object() {
                body = body.child(self.render_accounts(&row["accounts"], cx));
                continue;
            }
            if row["separator"] == true {
                body = body.child(
                    div()
                        .flex_shrink_0()
                        .h(px(m.separator * scale))
                        .px(px(4.0 * scale))
                        .py(px((m.separator - 1.0) / 2.0 * scale))
                        .child(div().h(px(1.0)).bg(border.opacity(0.7))),
                );
                continue;
            }
            if let Some(tiles) = row["quick"].as_array() {
                body = body.child(self.render_quick_row(index, tiles, foreground, hover, cx));
                continue;
            }
            if row["pickSend"].is_object() {
                body = body.child(self.render_pick_send(index, &appearance, border, cx));
                continue;
            }
            let letter = letters
                .letter(index, None)
                .filter(|_| !self.row_is_armed(index));
            let label = if self.row_is_armed(index) {
                ghostex_gx_core::confirm_in_place::question(row)
            } else {
                row["label"].as_str().unwrap_or_default()
            }
            .to_owned();
            let description = row["description"].as_str().map(str::to_owned);
            let badge = row["badge"].as_str().map(str::to_owned);
            let tooltip = row["tooltip"].is_string() && self.depth == 0;
            if row["heading"] == true {
                body = body.child(
                    div()
                        .flex_shrink_0()
                        .h(px(self.heights[index] * scale))
                        .px(px(m.row_x * scale))
                        .pt(px(4.0 * scale))
                        .pb(px(2.0 * scale))
                        .text_size(px(11.0 * scale))
                        .text_color(foreground.opacity(0.58))
                        .map(|this| {
                            let strong = row["strong"] == true;
                            let Some(value) = row["detail"].as_str() else {
                                return this.child(div().child(label).when(strong, |title| {
                                    title
                                        .text_size(px(m.text * scale))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(foreground)
                                }));
                            };
                            // A fact: its name, and how it stands at the right.
                            this.text_size(px(12.0 * scale)).child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(m.row_gap * scale))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(foreground)
                                            .child(label),
                                    )
                                    .child(div().flex_shrink_0().child(value.to_owned())),
                            )
                        })
                        .when_some(description, |this, description| {
                            this.child(
                                div()
                                    .mt(px(2.0 * scale))
                                    .line_height(px(16.0 * scale))
                                    .child(description),
                            )
                        }),
                );
                continue;
            }
            let disabled = row["disabled"] == true;
            let selected = self.selected == Some(index);
            let hotkey = super::geometry::row_hotkey(row);
            let key_waits = hotkey_waits_for_pointer(hotkey);
            let lit = selected || self.hovered == Some(index);
            let children = row["children"].is_array();
            let mut item = div()
                .id(format!("option-menu-row-{index}"))
                .role(if row.get("checked").is_some() {
                    gpui::Role::MenuItemCheckBox
                } else {
                    gpui::Role::MenuItem
                })
                .aria_label(if super::geometry::starred(row) {
                    format!("{label}, Recommended")
                } else {
                    label.clone()
                })
                .when_some(row["checked"].as_bool(), |item, checked| {
                    item.aria_toggled(if checked {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                })
                .when(children, |item| {
                    item.aria_expanded(self.child == Some(index))
                })
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(m.row_gap * scale))
                .w_full()
                .h(px(self.heights[index] * scale))
                .px(px(m.row_x * scale))
                .py(px(m.row_y * scale))
                .rounded(px(m.row_radius * scale))
                // A greyed mode's line says how to turn it on, so it stays readable.
                .opacity(match (disabled, description.is_some()) {
                    (false, _) => 1.0,
                    (true, true) => 0.72,
                    (true, false) => 0.42,
                })
                .when(selected, |item| item.bg(hover))
                .when(row["danger"] == true, |item| {
                    item.text_color(crate::app::helpers::chrome_palette::chrome_color(
                        0xff7b72, 0xd32f2f,
                    ))
                })
                // Hover only shades a row: Enter runs the one the keys reached (`keyed`; CDXC:SessionChat 2026-12-25 on `ModelMenuState::reached`).
                // CDXC:SessionChat 2026-09-22 DECISION: The user asked that the Switch Account submenu not close when the pointer moves over another More Actions row. A submenu stays up while other rows are hovered; a press, the arrow keys, or Escape still replace or close it.
                // CDXC:ContextMenus 2026-11-12 DECISION:
                // User: "make clicking here not close the dropdown please. and make it need to click on this to show the menu", then "apply this to all sub menus like this". No chat menu submenu opens on hover any more (the dock row's Snooze, Branches, the Skills list and the rest): a row with `children` opens only on a press or the right arrow, and hovering it does nothing.
                // The submenu a press opened stays up while other rows are hovered, so hovering never closes it either.
                .when(!disabled, |item| item.hover(move |style| style.bg(hover)))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.activate(index, true, window, cx)),
                )
                // A row's `tooltip` shows in a card beside the menu (row_hints.rs).
                .when(tooltip, |item| {
                    item.on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        this.hover_row_key(index, *hovered, cx);
                        this.hover_row_hint(index, *hovered, window, cx);
                    }))
                })
                .when(key_waits && !tooltip, |item| {
                    item.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.hover_row_key(index, *hovered, cx);
                    }))
                });
            // A pick-several ask's box: an outline, filled with a check once ticked.
            if row["pick"] == true {
                let ticked = row["picked"] == true;
                item = item
                    .role(gpui::Role::MenuItemCheckBox)
                    .aria_toggled(if ticked {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(13.0 * scale))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.5 * scale))
                            .border_1()
                            .border_color(if ticked {
                                gpui::Hsla::from(foreground)
                            } else {
                                gpui::Hsla::from(foreground).opacity(0.45)
                            })
                            .when(ticked, |check| {
                                check.bg(foreground).child(
                                    svg()
                                        .path("titlebar/check.svg")
                                        .size(px(10.0 * scale))
                                        .text_color(gpui::rgb(if appearance.light {
                                            0xfcfcfc
                                        } else {
                                            0x292929
                                        })),
                                )
                            }),
                    );
            }
            let icon_path = row["iconPath"].as_str().map(str::to_owned).or_else(|| {
                row["icon"]
                    .as_str()
                    .map(|icon| format!("agent-icons/{icon}.svg"))
            });
            if let Some(icon_path) = icon_path {
                // A tag's own colour (Tag As), darkened in light mode as the sidebar menu does.
                let tag_color = row["iconColor"]
                    .as_str()
                    .and_then(|color| u32::from_str_radix(color.trim_start_matches('#'), 16).ok())
                    .map(|color| {
                        if !appearance.light {
                            return color;
                        }
                        let channel =
                            |shift| ((color >> shift & 255u32) as f32 * 0.42).round() as u32;
                        channel(16) << 16 | channel(8) << 8 | channel(0)
                    });
                let agent_icon_color = row["iconPath"]
                    .is_null()
                    .then(|| row["icon"].as_str())
                    .flatten()
                    .map(|icon| super::super::option_pills::agent_accent(icon, &appearance));
                let ink = if row["danger"] == true {
                    gpui::Hsla::from(crate::app::helpers::chrome_palette::chrome_color(
                        0xff7b72, 0xd32f2f,
                    ))
                } else if let Some(color) = tag_color {
                    gpui::Hsla::from(gpui::rgb(color))
                } else if let Some(color) = agent_icon_color {
                    gpui::Hsla::from(gpui::rgb(color))
                } else {
                    gpui::Hsla::from(foreground)
                };
                item = item.child(
                    svg()
                        .path(icon_path)
                        .flex_shrink_0()
                        .size(px(m.icon * scale))
                        .text_color(ink),
                );
            }
            // A lifecycle dot instead of a glyph (the fork branch list).
            if let Some(tone) = row["dot"].as_str() {
                item = item.child(
                    div()
                        .flex_shrink_0()
                        .size(px(6.0 * scale))
                        .rounded_full()
                        .bg(super::super::fork_branches::branch_dot_color(
                            tone,
                            &appearance,
                        )),
                );
            }
            item = item.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0 * scale))
                            .child(
                                div()
                                    .min_w_0()
                                    .when(row["answer"] != true, |name| name.text_ellipsis())
                                    // The hotkey that just showed never wraps the name.
                                    .when(key_waits && lit, |name| {
                                        name.overflow_hidden().whitespace_nowrap()
                                    })
                                    .child(label),
                            )
                            // An ask's recommended answer keeps its star, beside its name.
                            .when(super::geometry::starred(row), |this| {
                                this.child(
                                    svg()
                                        .path("titlebar/star-filled.svg")
                                        .flex_shrink_0()
                                        .size(px(10.0 * scale))
                                        .text_color(foreground),
                                )
                            })
                            // A count after the label (Stash prompt): the chat's filled count badge.
                            .when_some(badge, |this, badge| {
                                this.child(
                                    div()
                                        .flex_shrink_0()
                                        .size(px(BADGE_SIZE * scale))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(foreground)
                                        .text_color(gpui::rgb(if appearance.light {
                                            0xfcfcfc
                                        } else {
                                            0x292929
                                        }))
                                        .text_size(px(11.0 * scale))
                                        .line_height(px(10.0 * scale))
                                        .child(badge),
                                )
                            }),
                    )
                    .when_some(description, |this, description| {
                        this.child(
                            // One line, like React's menu rows: a long subtitle ends in an ellipsis
                            // instead of growing the row to two lines (`measure_rows` agrees).
                            div()
                                .mt(px(2.0 * scale))
                                .text_size(px(12.0 * scale))
                                .line_height(px(16.0 * scale))
                                .when(
                                    !disabled && row["toggle"] != true && row["wrap"] != true,
                                    |line| line.truncate(),
                                )
                                .text_color(foreground.opacity(0.58))
                                .child(description),
                        )
                    }),
            );
            // A row's (i) (Switch to Terminal-based, Switch to Native): its `info` text in the
            // app's card tooltip on hover. A press on it stays on it, so the row does not run
            // (CDXC:AgentProviders 2026-11-26 in gx-chat-core extras/native_switch.rs).
            if let Some(info) = row["info"].as_str().map(str::to_owned) {
                let modes_card = row["infoCard"] == "switchModes";
                // An answer's opens in the card beside the menu (row_hints.rs), off its rows.
                let beside = row["infoCard"] == "beside";
                let info_bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
                let info_bounds_writer = info_bounds.clone();
                item = item.child(
                    div()
                        .id(format!("option-menu-row-info-{index}"))
                        .on_prepaint(move |bounds, _, _| info_bounds_writer.set(bounds))
                        .role(gpui::Role::Button)
                        .aria_label(info.replace('\n', " "))
                        .flex_shrink_0()
                        .p(px(2.0 * scale))
                        .rounded(px(4.0 * scale))
                        .hover(move |button| button.bg(hover))
                        .child(
                            svg()
                                .path(crate::app::consts::TITLEBAR_ICON_INFO)
                                .size(px(INFO_ICON * scale))
                                .text_color(foreground.opacity(0.58)),
                        )
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .when(beside, |button| {
                            button.on_hover(cx.listener(
                                move |panel, hovered: &bool, window, cx| {
                                    panel.hover_row_hint(index, *hovered, window, cx);
                                },
                            ))
                        })
                        .when(!modes_card && !beside, |button| {
                            button.tooltip_stays_on_press().tooltip(move |window, cx| {
                                crate::app::native_sidebar::tooltips::compact_card_tooltip(
                                    info.clone(),
                                    280.0,
                                    window,
                                    cx,
                                )
                            })
                        })
                        // The modes card opens beside the menu as its own small panel, so it
                        // covers none of the menu's rows (CDXC:AgentProviders 2026-12-09 in
                        // gx-chat-core extras/native_switch.rs).
                        .when(modes_card, |button| {
                            button.on_hover(cx.listener(
                                move |panel, hovered: &bool, window, cx| {
                                    panel.hover_switch_modes(
                                        *hovered,
                                        info_bounds.get(),
                                        window,
                                        cx,
                                    );
                                },
                            ))
                        }),
                );
            }
            if let Some(value) = super::geometry::row_value(row) {
                item = item.child(
                    div()
                        .text_size(px(12.0 * scale))
                        .text_color(foreground.opacity(0.58))
                        .child(value.to_owned()),
                );
            }
            let key = if key_waits && !lit {
                None
            } else {
                menu_row_key(letter, hotkey)
            };
            // In a menu without arrows the key ends the row, after the row's tick.
            let tick_before_key = key.is_some() && !key_waits && !arrows && row["checked"] == true;
            if tick_before_key && row["toggle"] != true {
                item = item.child(
                    svg()
                        .path("titlebar/check.svg")
                        .flex_shrink_0()
                        .size(px(m.icon * scale))
                        .text_color(foreground),
                );
            }
            if let Some(key) = key {
                item = item.child(menu_key_cell(key, foreground.into(), scale));
            }
            if row["toggle"] == true {
                // A row that turns something on or off draws the app's switch (the Mode menu's
                // "Restart in Bypass when idle", chat core `menus/mode_restart.rs`).
                use crate::app::window::native_modal_kit::{SwitchOff, SwitchShape, draw_switch};
                let light = appearance.light;
                item = item.role(gpui::Role::Switch).child(
                    draw_switch(
                        SwitchShape::REGULAR.scaled(scale),
                        SwitchOff {
                            track: gpui::Hsla::from(gpui::rgb(if light {
                                0x000000
                            } else {
                                0xffffff
                            }))
                            .opacity(if light { 0.144 } else { 0.135 })
                            .into(),
                            edge: None,
                            thumb: gpui::rgb(if light { 0xfcfcfc } else { 0x292929 }),
                        },
                        light,
                        row["checked"] == true,
                        disabled,
                    )
                    .flex_shrink_0(),
                );
            } else if arrows && !(key_waits && lit && !children)
                || row["checked"] == true && !tick_before_key
            {
                item = item.child(div().flex_shrink_0().size(px(m.icon * scale)).when(
                    children || row["checked"] == true,
                    |item| {
                        item.child(
                            svg()
                                .path(if children {
                                    "titlebar/chevron-right.svg"
                                } else {
                                    "titlebar/check.svg"
                                })
                                .size(px(m.icon * scale))
                                .text_color(foreground),
                        )
                    },
                ));
            }
            body = body.child(item);
        }
        // A menu the chat box's pill strip opened takes the sidebar menus' surface and edge
        // (`popup_menu_surface` has the user's words).
        let strip_menu = self
            .menu
            .read(cx)
            .pill()
            .is_some_and(|pill| pill.starts_with("chat-pill-"));
        let (surface, edge) = if strip_menu {
            (
                crate::app::helpers::popup_menu_surface(),
                crate::app::helpers::titlebar_popup_menu_border_color(),
            )
        } else {
            let glass = ChatMenuGlass::menu(&appearance);
            (glass.fill, glass.edge)
        };
        let card = div()
            .id("chat-option-menu")
            .role(gpui::Role::Menu)
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .rounded(self.card_radius)
            .border_1()
            .border_color(edge)
            .bg(surface)
            .children(crate::app::helpers::popup_window_backdrop(
                gpui::Corners::all(self.card_radius),
                surface,
                if strip_menu {
                    crate::app::helpers::chrome_uses_light_appearance()
                } else {
                    appearance.light
                },
            ))
            .p(px(m.padding * scale))
            .font_family(appearance.font)
            .text_color(foreground)
            .text_size(px(m.text * scale))
            .line_height(px(m.line * scale))
            .on_key_down(cx.listener(Self::key))
            // The question keys (issue #1069) pressed while a panel has the keyboard, as the
            // question form's popup does once Next opened it: they act in the chat's own window,
            // whose chat steps the form the popup shows.
            .on_action(cx.listener(
                |this, action: &crate::app::hotkeys::RunConfiguredGhostexHotkey, _, cx| {
                    if crate::app::hotkeys::gpui_question_step_for_action(&action.action_id)
                        .is_none()
                    {
                        cx.propagate();
                        return;
                    }
                    let source = this.menu.read(cx).source;
                    let action = action.clone();
                    cx.defer(move |cx| {
                        let _ = source.update(cx, |_, window, cx| {
                            window.dispatch_action(Box::new(action), cx)
                        });
                    });
                },
            ));
        crate::app::window::popup_frame::popup_open_frame(
            card,
            body,
            !self.opens_animated,
            cx.reduce_motion(),
        )
    }
}

/// The hover fill and hairline of the chat's menus: washes of the menu's own ink, like
/// `titlebar_popup_menu_hover_color` on the sidebar menus. The surface follows the chrome colour
/// (and is frosted under window glass), so an opaque grey such as `ChatAppearance::border` lands as
/// a solid slab on it rather than a highlight.
pub(super) fn menu_ink_washes(light: bool) -> (gpui::Hsla, gpui::Hsla) {
    let foreground: gpui::Hsla = gpui::rgb(if light { 0x292929 } else { 0xfcfcfc }).into();
    let border: gpui::Hsla = gpui::rgba(if light { 0x0000001f } else { 0xffffff1f }).into();
    (foreground.opacity(if light { 0.06 } else { 0.08 }), border)
}

/// The chat menu's material (the transcript's right-click menu): its fill, hairline, ink, row hover
/// and corner radius, for the menu itself and for the bars that float over the transcript in the
/// chat's own window (the selection bar, an inline command's Copy / Paste in terminal bar).
///
/// CDXC:SessionChat 2026-11-13 DECISION: User, of the selection bar (Copy / Add to Chat / Reply) drawn as a near-black box: "can we make this not so dark please? also should be glassy, like the context menu looks. Do the same for the buttons for the commands too." Both bars take the right-click menu's own colours: its tone (the chat's menu colour, never darkened toward black as the tooltip bubble is), its hairline, its ink for the icons, its row hover and its 8px corners, with no drop shadow (the menu's window has none). GPUI blurs only behind a whole window, and both bars live in the chat's window (`selection_bar.rs` WHY, `run_command.rs` WHY), so under window glass the bar covers nearly all of what is under it (now the lifted chat colour, CDXC:Theming 2026-11-20), where the menu is its tone at the frosted menus' coverage over a blur; glass off, both are the solid menu colour. Supersedes, for these two bars only, the tooltip bubble fill of CDXC:Tooltips 2026-10-25 (`in_window_bubble`); the 2026-10-25 rule that a floating control is never a faint wash text reads through still holds.
#[derive(Clone, Copy)]
pub(in crate::app::native_chat) struct ChatMenuGlass {
    pub(in crate::app::native_chat) fill: gpui::Hsla,
    pub(in crate::app::native_chat) edge: gpui::Hsla,
    pub(in crate::app::native_chat) ink: gpui::Hsla,
    pub(in crate::app::native_chat) hover: gpui::Hsla,
    pub(in crate::app::native_chat) radius: gpui::Pixels,
}

impl ChatMenuGlass {
    /// The menu's own window: frosted under window glass (`ChatAppearance::menu_surface`).
    pub(in crate::app::native_chat) fn menu(appearance: &ChatAppearance) -> Self {
        let (hover, edge) = menu_ink_washes(appearance.light);
        Self {
            fill: appearance.menu_surface(),
            edge,
            ink: gpui::rgb(if appearance.light { 0x292929 } else { 0xfcfcfc }).into(),
            hover,
            radius: px(super::geometry::MenuMetrics::REGULAR.radius * appearance.scale),
        }
    }

    /// A bar drawn inside the chat's window, where nothing blurs behind it.
    ///
    /// CDXC:Theming 2026-11-20 (helpers/chrome_palette.rs): under window glass the bar is the chat's
    /// own colour lifted toward white (`glass_lifted_from`), never the menu colour at 88%, which read
    /// as a near-black pill on the glass. Supersedes, under glass only, the menu fill of
    /// CDXC:SessionChat 2026-11-13 above; its hairline, ink, hover and corners stay. Glass off, the
    /// solid menu colour.
    pub(in crate::app::native_chat) fn in_window(appearance: &ChatAppearance) -> Self {
        Self {
            fill: if appearance.window_glass {
                crate::app::helpers::glass_lifted_from(appearance.background, appearance.light)
            } else {
                appearance.menu_opaque()
            },
            ..Self::menu(appearance)
        }
    }
}
