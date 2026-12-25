//! The keyboard-shortcut label used by the terminal overlays, the hotkey settings rows, the chat and
//! the native modals: key icons, drawn by the key font (`ghostex_settings_catalog::key_icons`).
//!
//! CDXC:Hotkeys 2026-09-16 WHY:
//! This lived in terminal_element.rs, which the native-modal-demo binary cannot
//! include, so a modal that labels a shortcut failed to compile there.
//! It owns its own module, so every binary includes just this file.

use ghostex_settings_catalog::key_icons::{hotkey_icons, icons_in_text};

pub(crate) fn terminal_overlay_hotkey_chord_label(chord: &str) -> String {
    hotkey_chord_label(chord, cfg!(target_os = "macos"))
}

/// The label for a Mac's keyboard or for a Windows/Linux one.
/// The browser build's chat passes whether the browser is on a Mac; everything else uses
/// [`terminal_overlay_hotkey_chord_label`], which follows the compiled platform like the app
/// hotkey bindings it labels.
pub(crate) fn hotkey_chord_label(chord: &str, mac: bool) -> String {
    hotkey_icons(chord, mac)
}

/// One key as a cap draws it: a named key's icon or word, or a letter, digit or word as it is.
pub(crate) fn key_cap_label(key: &str) -> String {
    let mac = cfg!(target_os = "macos");
    match key {
        "↵" | "↩" | "Enter" | "Return" => hotkey_icons("enter", mac),
        "⇥" => hotkey_icons("tab", mac),
        "Esc" | "Escape" | "Tab" | "Space" | "Backspace" | "Delete" | "Right" => {
            hotkey_icons(key, mac)
        }
        key if key.len() > 1 && key.contains('+') => text_with_key_icons(key),
        key => key.to_string(),
    }
}

/// A sentence with the hotkeys written in it (`Shift+Enter`) drawn as icons.
pub(crate) fn text_with_key_icons(text: &str) -> String {
    icons_in_text(text, cfg!(target_os = "macos"))
}
