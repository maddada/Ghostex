//! The key a menu row shows at its right (its hotkey, or its action's letter), and the keys that pick by letter
//! (gx-core `menu_letters`, which has the user's words and says which action gets which letter).
//!
//! CDXC:ContextMenus 2026-12-24 WHY: a letter only ever asks "Are you sure?"; Enter or a click
//! answers. GPUI on X11 reports a key held down as fresh presses (`is_held` is always false there),
//! so a letter that also answered would close or delete by being held for half a second.

use std::cell::Cell;

use ghostex_gx_core::menu_letters::{MenuLetter, pressed_letter};
use gpui::{
    App, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke,
    ParentElement as _, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

/// What a menu row shows in its key column: its own hotkey, else its letter as a capital.
pub(crate) fn menu_row_key(
    letter: Option<MenuLetter>,
    hotkey: Option<&str>,
) -> Option<SharedString> {
    hotkey
        .filter(|hotkey| !hotkey.is_empty())
        .map(|hotkey| hotkey.to_owned().into())
        .or_else(|| letter.map(|letter| menu_letter_label(letter).into()))
}

/// Whether a row's hotkey shows only while the row is under the pointer or the keyboard.
///
/// CDXC:ContextMenus 2026-12-27 DECISION:
/// User: "for longer hotkeys that have modifiers like ctrl alt shift etc please don't show the hotkey unless when i hover on that action". Letters and single keys stay in view. The hotkey shows in the space the row has left, the empty arrow column too, and hidden hotkeys widen a menu by [`HIDDEN_HOTKEY_ROOM`] at most; past that the row's name gives way, and nothing else moves.
pub(crate) fn hotkey_waits_for_pointer(hotkey: Option<&str>) -> bool {
    hotkey.is_some_and(ghostex_settings_catalog::key_icons::has_modifier)
}

/// The most a menu widens for hotkeys that are not in view.
const HIDDEN_HOTKEY_ROOM: f32 = 24.0;

/// The width of a menu that is `resting` wide without its hidden hotkeys, and whose rows need `lit`
/// with them in view.
pub(crate) fn width_with_hidden_hotkeys(resting: f32, lit: f32) -> f32 {
    lit.clamp(resting, resting + HIDDEN_HOTKEY_ROOM)
}

/// A row's letter as a capital, drawn like its hotkey would be.
fn menu_letter_label(letter: MenuLetter) -> String {
    crate::hotkey_label::key_cap_label(&letter.letter.to_ascii_uppercase().to_string())
}

/// The size of the text in the key column, before the menu's scale.
pub(crate) const MENU_KEY_TEXT: f32 = 12.0;

/// The key column's cell, which goes right after the row's label (a `flex_1`), so every key of a
/// menu ends at the same place.
///
/// CDXC:ContextMenus 2026-12-27 DECISION:
/// User: "for this menu dropdown on the right and any other one like it please if there's no dropdowns there then align the letters to the most right not have margin from the right like this", and "the pin icon can just replace this letter". So the keys end at the row's right padding, and only a submenu's arrow (or a button that always shows, as in the workspace menu) keeps a column right of them. A pin that shows under the pointer or the keyboard takes the key's place (`menu_key_under_pin`), and in a menu without arrows a tick stands before its row's key.
pub(crate) fn menu_key_cell(key: SharedString, foreground: Hsla, scale: f32) -> Div {
    div()
        .flex_none()
        .pl(px(8.0 * scale))
        .whitespace_nowrap()
        .text_size(px(MENU_KEY_TEXT * scale))
        .font_weight(FontWeight::NORMAL)
        .text_color(foreground.opacity(0.55))
        .child(key)
}

/// The key cell of a row whose pin shows only while the row is `lit` (under the pointer or the
/// keyboard): the pin, which the caller puts at the right edge of this cell, then stands in the
/// key's place, and nothing moves. `hover_group` is the row's group, for a row whose `lit` does not
/// know about the pointer.
pub(crate) fn menu_key_under_pin(
    key: Option<Div>,
    pin_size: f32,
    lit: bool,
    hover_group: Option<&'static str>,
) -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_end()
        .min_w(px(pin_size))
        .children(key.map(|key| {
            key.when(lit, |key| key.opacity(0.0))
                .when_some(hover_group, |key, group| {
                    key.group_hover(group, |key| key.opacity(0.0))
                })
        }))
}

/// A tile's letter, in the corner over its icon and label (the tile is `relative`).
pub(crate) fn menu_tile_letter(letter: MenuLetter, foreground: Hsla, scale: f32) -> Div {
    div()
        .absolute()
        .top(px(3.0 * scale))
        .right(px(5.0 * scale))
        .text_size(px(11.0 * scale))
        .line_height(px(12.0 * scale))
        .text_color(foreground.opacity(0.55))
        .children(menu_row_key(Some(letter), None))
}

/// Whether `keystroke` types something and nothing more: a letter, digit, sign or space without
/// Cmd, Ctrl or Alt. An open menu keeps such a key from the chat box or terminal behind it.
pub(crate) fn types_a_character(keystroke: &Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    !modifiers.control
        && !modifiers.platform
        && !modifiers.alt
        && !modifiers.function
        && (keystroke.key == "space" || keystroke.key.chars().count() == 1)
}

thread_local! {
    /// The key being handled comes again, to the island of the strip that gets the keyboard for it
    /// (element/page_keys.rs).
    pub(crate) static KEY_COMES_AGAIN: Cell<bool> = const { Cell::new(false) };
}

/// GPUI asks every interceptor also about a key that one of them stopped: one that acts on letters
/// leaves this one alone, for it comes again.
pub(crate) fn key_comes_again() -> bool {
    KEY_COMES_AGAIN.with(Cell::get)
}

/// The letter a key press picks a menu row with. A key still held down picks nothing more.
pub(crate) fn picked_menu_letter(event: &KeyDownEvent) -> Option<char> {
    (!event.is_held && types_a_character(&event.keystroke))
        .then(|| pressed_letter(&event.keystroke.key))
        .flatten()
}

/// Reads the letters of a menu that never takes the keyboard: part of the menu in the window that
/// has the keyboard, where it draws nothing. A key that types something there is the menu's, not
/// the chat box's or the terminal's behind it, and a letter goes to `pick`. It reads for as long as
/// it is drawn, so a menu that goes away with its view (another session opened with a hotkey) never
/// keeps the keys.
pub(crate) fn menu_letter_reader(
    id: &'static str,
    pick: impl Fn(char, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui::canvas(
        move |_, window, cx| {
            window.use_keyed_state(id, cx, |window, cx| {
                let here = window.window_handle();
                cx.intercept_keystrokes(move |event, window, cx| {
                    if Window::window_handle(window) != here
                        || !types_a_character(&event.keystroke)
                        || key_comes_again()
                    {
                        return;
                    }
                    cx.stop_propagation();
                    if let Some(letter) = pressed_letter(&event.keystroke.key) {
                        pick(letter, window, cx);
                    }
                })
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// Reads Escape for a menu that never takes the keyboard, as [`menu_letter_reader`] reads its
/// letters: part of the open menu's window, where it draws nothing. Escape then closes the menu
/// before anything that has the keyboard hears of it, such as the chat box, which would stop its
/// agent.
pub(crate) fn menu_escape_reader(
    id: &'static str,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui::canvas(
        move |_, window, cx| {
            window.use_keyed_state(id, cx, |window, cx| {
                let here = window.window_handle();
                cx.intercept_keystrokes(move |event, window, cx| {
                    let key = &event.keystroke;
                    if Window::window_handle(window) != here
                        || key.key != "escape"
                        || key.modifiers.modified()
                        || key_comes_again()
                        || crate::app::window::text_field_menu::takes_keystroke(key)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    close(window, cx);
                })
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}
