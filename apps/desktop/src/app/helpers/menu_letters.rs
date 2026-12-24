//! A menu label with its action's letter underlined, and the keys that pick by letter
//! (gx-core `menu_letters`, which has the user's words and says which action gets which letter).
//!
//! CDXC:ContextMenus 2026-12-24 WHY: a letter only ever asks "Are you sure?"; Enter or a click
//! answers. GPUI on X11 reports a key held down as fresh presses (`is_held` is always false there),
//! so a letter that also answered would close or delete by being held for half a second.

use ghostex_gx_core::menu_letters::{MenuLetter, pressed_letter};
use gpui::{
    AnyElement, App, HighlightStyle, IntoElement, KeyDownEvent, Keystroke, SharedString,
    Styled as _, StyledText, UnderlineStyle, Window, px,
};

/// `label` as a menu row draws it, `letter` underlined.
pub(crate) fn lettered_label(
    label: impl Into<SharedString>,
    letter: Option<MenuLetter>,
) -> AnyElement {
    let label = label.into();
    let Some(range) = letter
        .map(MenuLetter::range)
        .filter(|range| label.get(range.clone()).is_some())
    else {
        return label.into_any_element();
    };
    let underlined = HighlightStyle {
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            color: None,
            wavy: false,
        }),
        ..HighlightStyle::default()
    };
    StyledText::new(label)
        .with_highlights([(range, underlined)])
        .into_any_element()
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
                    if Window::window_handle(window) != here || !types_a_character(&event.keystroke)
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
