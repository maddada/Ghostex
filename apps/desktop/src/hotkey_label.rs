//! The keyboard-shortcut label used by the terminal overlays, the hotkey settings rows, the chat and
//! the native modals: key icons, drawn by the key font (`ghostex_settings_catalog::key_icons`).
//!
//! CDXC:Hotkeys 2026-09-16 WHY:
//! This lived in terminal_element.rs, which the native-modal-demo binary cannot
//! include, so a modal that labels a shortcut failed to compile there.
//! It owns its own module, so every binary includes just this file.

use ghostex_settings_catalog::key_icons::{
    hotkey_icons, icons_in_text, is_key_icon, keys_are_spaced,
};

pub(crate) fn terminal_overlay_hotkey_chord_label(chord: &str) -> String {
    hotkey_chord_label(chord, cfg!(target_os = "macos"))
}

/// All panes in the rail and in the Flow welcome window (app/islands/keys.rs).
pub(crate) fn flow_overview_label() -> String {
    terminal_overlay_hotkey_chord_label(if cfg!(target_os = "macos") {
        "cmd+alt+o"
    } else {
        "alt+shift+o"
    })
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
        key if keys_are_spaced(mac) => spaced_keys(key),
        key => key.to_string(),
    }
}

/// A lone letter, digit or sign, or arrows side by side (`↑↓`), as keys of the key font; anything else as it is.
fn spaced_keys(keys: &str) -> String {
    let arrow = |key: char| match key {
        '↑' => Some("up"),
        '↓' => Some("down"),
        '←' => Some("left"),
        '→' => Some("right"),
        _ => None,
    };
    if !keys.is_empty() && keys.chars().all(|key| arrow(key).is_some()) {
        return keys
            .chars()
            .filter_map(arrow)
            .map(|key| hotkey_icons(key, false))
            .collect();
    }
    let mut characters = keys.chars();
    match (characters.next(), characters.next()) {
        (Some(key), None) if key.is_ascii_graphic() => hotkey_icons(&key.to_string(), false),
        _ => keys.to_string(),
    }
}

/// Whether `label` is keys drawn as bare letters and signs with their own room between them, which
/// take no cap around them.
pub(crate) fn is_spaced_label(label: &str) -> bool {
    keys_are_spaced(cfg!(target_os = "macos")) && label.contains(is_key_icon)
}

/// A sentence with the hotkeys written in it (`Shift+Enter`) drawn as icons.
pub(crate) fn text_with_key_icons(text: &str) -> String {
    icons_in_text(text, cfg!(target_os = "macos"))
}
