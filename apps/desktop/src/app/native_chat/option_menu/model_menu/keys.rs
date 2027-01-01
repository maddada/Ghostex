use super::super::window::ChatOptionMenuPanel;
use crate::app::window::native_modal_kit::EffortDrag;
use gpui::{Context, ScrollStrategy, Window};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(super) struct ModelMenuKey {
    key: String,
}
/// The model picker hotkey last bound to close the pop-up, so a changed binding is bound again.
struct ModelMenuKeysRegistered(Option<String>);
impl gpui::Global for ModelMenuKeysRegistered {}

pub(super) const KEY_CONTEXT: &str = "ChatModelMenu";
/// The picker's search field, which holds focus on a long list.
///
/// CDXC:SessionChat 2026-11-02 WHY:
/// The field's own bindings (Up, Down, Left, Right, Enter, Tab, Escape) sit deeper than the card's and would win, so these keys are bound again for the field inside the card; bound later at the same depth, they reach the picker first. Letters are not, so they type.
const SEARCH_KEY_CONTEXT: &str = "ChatModelMenu > Input";

/// The card holds focus the whole visit and claims its keys as an action in its own context, the
/// way the composer does (keyboard.rs).
pub(super) fn register(cx: &mut gpui::App) {
    bind_toggle_chord(cx);
    if cx.has_global::<KeysBound>() {
        return;
    }
    cx.set_global(KeysBound);
    let navigation = [
        "up",
        "down",
        "ctrl-p",
        "ctrl-n",
        "left",
        "right",
        "enter",
        "alt-enter",
        "escape",
        "tab",
        "shift-tab",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain((1..=9).map(|slot| format!("alt-{slot}")));
    let letters = BUTTON_LETTERS
        .iter()
        .map(|(_, letter)| letter.to_lowercase());
    let binding = |key: String, context: &str| {
        crate::app::hotkeys::gpui_runtime_key_binding(
            &key,
            ModelMenuKey { key: key.clone() },
            Some(context),
            cx,
        )
    };
    let bindings: Vec<_> = navigation
        .clone()
        .chain(letters)
        .map(|key| binding(key, KEY_CONTEXT))
        .chain(navigation.map(|key| binding(key, SEARCH_KEY_CONTEXT)))
        .collect();
    cx.bind_keys(bindings);
}

/// CDXC:SessionChat 2026-09-24 DECISION:
/// User: each footer button has a letter hotkey: C Context, F Fast mode, A Account ("i want a as hotkey for accounts"). Since 2026-12-12 the letter is named only in the button's tooltip, not drawn on the button (CDXC:SessionChat 2026-12-12 in render.rs). The picker had no search field ("just remove the search it's useless"), so the plain letter is the key; on a list long enough for the 2026-11-02 search field (`MODEL_MENU_SEARCH_THRESHOLD` in gx-chat-core), letters type into the field instead.
/// Mode answers to M (2026-12-23, when the mode moved into this list). R went when Reasoning became a slider (2026-12-30): Left and Right move it and there is no list left to open.
const BUTTON_LETTERS: [(&str, &str); 4] = [
    ("context", "C"),
    ("fast", "F"),
    ("account", "A"),
    ("mode", "M"),
];

/// The letter the footer button with this icon answers to.
pub(super) fn button_letter(icon: &str) -> Option<&'static str> {
    BUTTON_LETTERS
        .iter()
        .find(|(kind, _)| *kind == icon)
        .map(|(_, letter)| *letter)
}

struct KeysBound;
impl gpui::Global for KeysBound {}

/// CDXC:SessionChat 2026-09-24 DECISION:
/// User: Option+P opens the model pop-up and pressing it again closes it without saving ("I don't want to have two interfaces for picking the model"). The pop-up holds key status in its own window, so the picker hotkey is bound inside it as a close key; a changed binding is bound again the next time the pop-up opens.
fn bind_toggle_chord(cx: &mut gpui::App) {
    let chord = crate::app::hotkeys::gpui_configured_hotkey_key("openModelPicker")
        .and_then(|key| crate::app::hotkeys::gpui_keystroke_from_shared_hotkey(&key));
    if cx
        .try_global::<ModelMenuKeysRegistered>()
        .is_some_and(|bound| bound.0 == chord)
    {
        return;
    }
    cx.set_global(ModelMenuKeysRegistered(chord.clone()));
    let Some(chord) = chord else {
        return;
    };
    let binding = crate::app::hotkeys::gpui_runtime_key_binding(
        &chord,
        ModelMenuKey {
            key: "toggle".into(),
        },
        Some(KEY_CONTEXT),
        cx,
    );
    cx.bind_keys([binding]);
}

impl ChatOptionMenuPanel {
    pub(super) fn model_menu_key_action(
        &mut self,
        action: &ModelMenuKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.model_menu_key(&action.key, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            cx.notify();
        }
    }

    /// A character no key of the picker claims. While the user is still writing their message
    /// (`typing_belongs_to_message`) it goes there and the picker closes.
    pub(super) fn model_menu_typed(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.model_menu.as_ref() else {
            return;
        };
        let search = state.view["searchEnabled"] == true;
        if state.cursor.keys_used() || !self.menu.read(cx).typing_belongs_to_message(search) {
            return;
        }
        let Some(text) = super::super::window::typed_text(&event.keystroke) else {
            return;
        };
        self.menu
            .update(cx, |menu, cx| menu.close_and_type(text, cx));
        cx.stop_propagation();
        window.prevent_default();
    }

    /// True when the picker used the key.
    ///
    /// CDXC:SessionChat 2026-09-24 DECISION:
    /// User: the model pop-up is the one model picker and is driven from the keyboard (docs/2026-09-24/model-popup-keyboard/): Up and Down move through the models and then the footer buttons and stop at the top and bottom instead of wrapping round ("make it not loop to the top when I press down while I'm at the bottom", 2026-09-24, superseding the wrap); Left and Right move the highlighted model's reasoning a level (a shake at either end or on a model without levels) and move along the footer; Enter saves the highlighted model and level as the agent's default and Option+Enter uses them in this session only, and either one closes the pop-up ("I want holding option and hitting enter to do 'this session only' but otherwise we always don't do 'this session only'", 2026-09-29, superseding the 2026-09-24 Enter for this session and Shift+Enter for the default); Option+Enter on a footer button or a side-list choice likewise applies it to this session only; Option+1 to Option+9 only highlight that row and never apply it ("I should press enter to apply the model change", 2026-09-24; the modifier is Option, not Cmd, "since we use option + p for showing this modal", 2026-09-26); the footer buttons answer to their letters (see `BUTTON_LETTERS`); Tab and Shift+Tab switch agent tabs; Escape or the picker hotkey close without saving. The mouse keeps its old meaning: a click saves the default, a right-click this session only. Since 2026-12-12 Enter and a click do what Settings > Chat > Picking a model says and Option+Enter and a right-click do the other (CDXC:SessionChat 2026-12-12 on `model_pick_scope` in gx-chat-core), and the key reminder no longer listed Enter or Option+Enter. Since 2026-12-30 the reminder is the ⓘ's (bottom_line.rs) and lists both again, without Escape: "Escape for close is useless ... the hotkey to use something just for this time is useful, so we can put that". Since 2026-12-25 Enter acts only on a stop the keys reached, never on a row the mouse is over (`ListCursor::reached`), and after a click on the pill while a message is half written, letters go on into the message instead of pressing the buttons (`typing_belongs_to_message`).
    fn model_menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(state) = self.model_menu.as_mut() else {
            return false;
        };
        let rows = state.rows().len();
        // The cursor runs through the models, the Legacy models row (when the tab has one), then the
        // bottom line: Mode (when the agent has modes) and the other buttons.
        let fold = state.fold_stop();
        let mode = state.mode_stop();
        let line = state.line_start();
        let footer = state.footer_start();
        let count = footer + state.traits().len();
        let search_enabled = state.view["searchEnabled"] == true;
        match key {
            // Escape in the middle of a drag puts the old level back and nothing else.
            "escape" if EffortDrag::cancel(&state.effort_drag, cx) => {}
            // Escape empties a typed filter first; only an empty one closes the picker.
            "escape" if search_enabled && !state.search.read(cx).value().is_empty() => {
                state
                    .search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                state.cursor.active = 0;
                state.cursor.reached = false;
                state.scroll_to_stop(0, ScrollStrategy::Top);
                self.model_menu_send(json!({"type":"modelMenuView","query":""}), cx);
            }
            "escape" | "toggle" => self.menu.update(cx, |menu, cx| menu.close(None, cx)),
            "tab" | "shift-tab" => {
                let tabs = state.view["tabs"].as_array().cloned().unwrap_or_default();
                if tabs.is_empty() {
                    return true;
                }
                let current = tabs
                    .iter()
                    .position(|tab| tab["active"] == true)
                    .unwrap_or(0);
                let next = if key == "tab" {
                    (current + 1) % tabs.len()
                } else {
                    (current + tabs.len() - 1) % tabs.len()
                };
                let tab = tabs[next]["id"].clone();
                state.cursor.reached = false;
                if search_enabled {
                    state
                        .search
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                self.model_menu_send(json!({"type":"modelMenuView","tab":tab,"query":""}), cx);
            }
            "up" | "ctrl-p" | "down" | "ctrl-n" if count > 0 => {
                let up = key == "up" || key == "ctrl-p";
                // No row is lit while the chat's own model isn't drawn: the first key goes to the first.
                let from_none = state.on_hidden_own();
                state.cursor.reached = true;
                state.cursor.pointed = None;
                // Up and Down walk the stops in the order they are drawn: the current models, the
                // Legacy models row, its models once it is open, then the bottom line (Left and Right
                // move along its buttons); the first model and that line are the ends.
                let stops = state.drawn_stops();
                state.cursor.active = if from_none {
                    stops.first().copied().unwrap_or(line)
                } else if state.cursor.active >= line {
                    if up {
                        stops.last().copied().unwrap_or(state.cursor.active)
                    } else {
                        state.cursor.active
                    }
                } else {
                    let at = stops.iter().position(|stop| *stop == state.cursor.active);
                    match at {
                        Some(at) if up => stops[at.saturating_sub(1)],
                        Some(at) if at + 1 < stops.len() => stops[at + 1],
                        Some(_) if count > line => line,
                        _ => state.cursor.active,
                    }
                };
                if state.cursor.active < rows {
                    state.last_row = state.rows()[state.cursor.active]["key"]
                        .as_str()
                        .map(str::to_owned);
                }
                state.scroll_to_stop(state.cursor.active, ScrollStrategy::Nearest);
            }
            // The rows are still those of an earlier search, or the search found none.
            "enter" | "alt-enter"
                if !state.search_settled(cx)
                    || (rows == 0 && !state.search.read(cx).value().is_empty()) => {}
            // Enter before any key reached a row was meant for something else (`reached`).
            "enter" | "alt-enter" => {
                let Some(active) = state.cursor.enter_stop() else {
                    let moved = state.on_hidden_own() && state.cursor.own_level;
                    if let Some(level) = self.menu.read(cx).model_effort.clone().filter(|_| moved) {
                        self.set_model_effort(level, key == "alt-enter", cx);
                    }
                    self.menu.update(cx, |menu, cx| menu.close(None, cx));
                    return true;
                };
                // Option+Enter takes the other scope from Enter's (`pick_is_secondary` in gx-chat-core).
                let session_only = key == "alt-enter";
                if active < rows && state.rows()[active]["sideList"].is_object() {
                    self.open_model_side_list(active, window, cx);
                } else if active < rows {
                    if self.model_menu_pick_with_effort(active, session_only, cx) {
                        self.menu.update(cx, |menu, cx| menu.close(None, cx));
                    }
                } else if fold == Some(active) {
                    let open = state.fold_open();
                    self.model_menu_send(json!({"type":"modelMenuView","legacyOpen":!open}), cx);
                } else if mode == Some(active) {
                    self.open_model_mode_list(window, cx);
                } else {
                    self.activate_model_button(active - footer, session_only, window, cx);
                }
            }
            // The chat's own model isn't drawn: its level moves, and no row is reached.
            "left" | "right" if state.on_hidden_own() => {
                let setting = state.display_effort(self.menu.read(cx).model_effort.as_deref());
                match super::state::step_setting(&setting, key == "right") {
                    Some(next) => {
                        state.cursor.own_level = true;
                        self.menu
                            .update(cx, |menu, _| menu.model_effort = Some(next));
                    }
                    None => state.shake_at = Some(web_time::Instant::now()),
                }
            }
            // Right opens the Legacy models list and Left shuts it, as on any disclosure row.
            "left" | "right" if fold == Some(state.cursor.active) => {
                let open = state.fold_open();
                if open == (key == "left") {
                    self.model_menu_send(json!({"type":"modelMenuView","legacyOpen":!open}), cx);
                }
            }
            // Left or Right opens a backend's side list (fx), whichever side it goes to; the arrow
            // back to the picker shuts it (`model_flyout_key`).
            "left" | "right"
                if state.cursor.active < rows
                    && state.rows()[state.cursor.active]["sideList"].is_object() =>
            {
                let active = state.cursor.active;
                self.open_model_side_list(active, window, cx);
            }
            "left" | "right" if state.cursor.active >= line => {
                let buttons = count - line;
                let index = state.cursor.active - line;
                state.cursor.active = line
                    + if key == "left" {
                        (index + buttons - 1) % buttons
                    } else {
                        (index + 1) % buttons
                    };
            }
            "left" | "right" => {
                state.cursor.reached = true;
                state.cursor.pointed = None;
                let row = state.rows()[state.cursor.active].clone();
                let current = state.effort_for(&row, self.menu.read(cx).model_effort.as_deref());
                match super::state::step_effort(&row, &current, key == "right") {
                    Some(next) => {
                        self.menu.update(cx, |menu, _| {
                            menu.model_effort = Some(next);
                        });
                    }
                    None => state.shake_at = Some(web_time::Instant::now()),
                }
            }
            _ if key.len() == 1 => {
                if search_enabled {
                    return false;
                }
                if !state.cursor.keys_used() && self.menu.read(cx).typing_belongs_to_message(false)
                {
                    let text = key.to_owned();
                    self.menu
                        .update(cx, |menu, cx| menu.close_and_type(text, cx));
                    return true;
                }
                let letter = key.to_uppercase();
                if mode.is_some() && button_letter("mode") == Some(letter.as_str()) {
                    self.open_model_mode_list(window, cx);
                    return true;
                }
                let Some(index) = state.traits().iter().position(|setting| {
                    setting["icon"]
                        .as_str()
                        .and_then(button_letter)
                        .is_some_and(|button| button == letter)
                }) else {
                    return false;
                };
                state.cursor.active = footer + index;
                self.activate_model_button(index, false, window, cx);
            }
            _ => {
                let Some(Ok(slot)) = key.strip_prefix("alt-").map(str::parse::<u64>) else {
                    return false;
                };
                if let Some(index) = state
                    .rows()
                    .iter()
                    .position(|row| row["shortcut"].as_u64() == Some(slot))
                {
                    state.cursor.active = index;
                    state.cursor.reached = true;
                    state.cursor.pointed = None;
                    state.last_row = state.rows()[index]["key"].as_str().map(str::to_owned);
                    state.scroll_to_stop(index, ScrollStrategy::Nearest);
                }
            }
        }
        true
    }
}
