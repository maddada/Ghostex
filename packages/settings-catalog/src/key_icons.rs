//! Hotkeys as small icons: the one place that says how a key is drawn, in what order a hotkey's
//! keys come, and what a screen reader says for them.
//!
//! CDXC:Hotkeys 2026-12-24 DECISION:
//! User: "for longer hotkeys evereywhere in the app I don't want to see a single + in the hotkey", "for windows and linux we MUST find icons that we can just place there to show the hotkey instead so all hotkeys are way shorter", "same for macOS never Cmd+Option+Shift+Escape isntead we use the icons!". Picked on the hotkey pages: plain icons from a key font (Q2570), solid panes for the Windows key (Q2576) and a spark for Hyper, all four held together (Q2577). Supersedes the Windows and Linux names of 2026-09-16 (`Alt+Enter`) and the spelled-out named keys of 2026-09-27 (`Esc`, `Space`).
//!
//! CDXC:Hotkeys 2026-12-25 DECISION:
//! User, on the unsend row under a sent message: "I don't like the escape icon that it has. It should be ESC instead.", then, seeing it: "I like how u showed the word esc. please do alt and ctrl same way for windows/linux machines cuz how u do it now it's not clear the key". Escape is the letters ESC everywhere; on a Windows or Linux keyboard Ctrl and Alt are CTRL and ALT in the same letters, which supersedes their C and A keys of 2026-12-24 (Q2574, Q2575, Q2657). There is still no "+", and a Mac keeps its own signs.
//!
//! CDXC:Hotkeys 2026-12-25 WHY:
//! Asked to do the same for any other Windows or Linux key whose sign is as unclear: Tab, Space, Delete, Caps Lock, Home, End, Page Up, Page Down and Insert are words there too, because those keyboards print the names and the signs (⇥ ␣ ⌦ ⇪ ↖ ↘ ⇞ ⇟ ⎀) are a Mac's. Shift, Enter, Backspace, the arrows and the Windows key keep signs that are printed on the keys or known from phones. A word is one character of the key font, so it keeps its size beside other keys and a screen reader still says "Ctrl" or "Esc".
//!
//! CDXC:Hotkeys 2026-12-25 DECISION:
//! User, of the words beside bare letters: "the ctrl alt are shorter than normal characters and shift doesn't have space between it and the letter this looks ugly", and, after seeing every key in an outlined box: "honestly i hate the outlines, maybe let's keep this font but without the outlines". On a Windows or Linux keyboard every key, letters, digits and signs too, is as high as the text's capitals with the same clear room between any two, with no box, cap or chip around it, and Shift keeps its arrow (Q2904). Supersedes the outlines of the same day (Q2903); a Mac keeps its signs as they were. Shown the merged look: "It's cool, but ... maybe slightly reduce the spacing between the words if possible". Offered five condensed monospace fonts, the user chose "keep today's" (Q2930) with the smaller space between keys (Q2931): Inter stays, and the room between two keys is about a third less.
//!
//! CDXC:Hotkeys 2026-12-24 WHY:
//! The icons are characters of our own font (`KEY_FONT`), so a hotkey stays a plain string that menus, tooltips and buttons measure and draw like any other text. They sit in a private range no other font uses: gpui draws that range in the key font whatever font the text around it has (`TextSystem::set_symbol_font`), and an agent's own `⌘` is left alone.
//! SEE-ALSO: tooling/key-font/build.py draws the font; its `KEYS` has the order of `KEYS` here.

use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicBool, Ordering};

/// The font the icons are in.
pub const KEY_FONT: &[u8] = include_bytes!("../fonts/GhostexKeys.ttf");
pub const KEY_FONT_FAMILY: &str = "Ghostex Keys";

const FIRST: u32 = 0x10F100;

/// Every icon, in the font's order: the name a hotkey stores its key under, and the word for it.
const KEYS: &[(&str, &str)] = &[
    ("ctrl", "Ctrl"),
    ("alt", "Alt"),
    ("super", "Super"),
    ("hyper", "Hyper"),
    ("mac-ctrl", "Control"),
    ("mac-alt", "Option"),
    ("shift", "Shift"),
    ("mac-cmd", "Cmd"),
    ("enter", "Enter"),
    ("escape", "Esc"),
    ("tab", "Tab"),
    ("space", "Space"),
    ("backspace", "Backspace"),
    ("delete", "Delete"),
    ("capslock", "Caps Lock"),
    ("home", "Home"),
    ("end", "End"),
    ("pageup", "Page Up"),
    ("pagedown", "Page Down"),
    ("insert", "Insert"),
    ("up", "Up"),
    ("down", "Down"),
    ("left", "Left"),
    ("right", "Right"),
    ("pc-tab", "Tab"),
    ("pc-space", "Space"),
    ("pc-delete", "Delete"),
    ("pc-capslock", "Caps Lock"),
    ("pc-home", "Home"),
    ("pc-end", "End"),
    ("pc-pageup", "Page Up"),
    ("pc-pagedown", "Page Down"),
    ("pc-insert", "Insert"),
    ("pc-escape", "Esc"),
    ("pc-shift", "Shift"),
    ("pc-enter", "Enter"),
    ("pc-backspace", "Backspace"),
    ("pc-up", "Up"),
    ("pc-down", "Down"),
    ("pc-left", "Left"),
    ("pc-right", "Right"),
    ("pc-f1", "F1"),
    ("pc-f2", "F2"),
    ("pc-f3", "F3"),
    ("pc-f4", "F4"),
    ("pc-f5", "F5"),
    ("pc-f6", "F6"),
    ("pc-f7", "F7"),
    ("pc-f8", "F8"),
    ("pc-f9", "F9"),
    ("pc-f10", "F10"),
    ("pc-f11", "F11"),
    ("pc-f12", "F12"),
    ("pc-f13", "F13"),
    ("pc-f14", "F14"),
    ("pc-f15", "F15"),
    ("pc-f16", "F16"),
    ("pc-f17", "F17"),
    ("pc-f18", "F18"),
    ("pc-f19", "F19"),
    ("pc-f20", "F20"),
    ("pc-f21", "F21"),
    ("pc-f22", "F22"),
    ("pc-f23", "F23"),
    ("pc-f24", "F24"),
    ("pc-!", "!"),
    ("pc-\"", "\""),
    ("pc-#", "#"),
    ("pc-$", "$"),
    ("pc-%", "%"),
    ("pc-&", "&"),
    ("pc-'", "'"),
    ("pc-(", "("),
    ("pc-)", ")"),
    ("pc-*", "*"),
    ("pc-+", "+"),
    ("pc-,", ","),
    ("pc--", "-"),
    ("pc-.", "."),
    ("pc-/", "/"),
    ("pc-0", "0"),
    ("pc-1", "1"),
    ("pc-2", "2"),
    ("pc-3", "3"),
    ("pc-4", "4"),
    ("pc-5", "5"),
    ("pc-6", "6"),
    ("pc-7", "7"),
    ("pc-8", "8"),
    ("pc-9", "9"),
    ("pc-:", ":"),
    ("pc-;", ";"),
    ("pc-<", "<"),
    ("pc-=", "="),
    ("pc->", ">"),
    ("pc-?", "?"),
    ("pc-@", "@"),
    ("pc-a", "A"),
    ("pc-b", "B"),
    ("pc-c", "C"),
    ("pc-d", "D"),
    ("pc-e", "E"),
    ("pc-f", "F"),
    ("pc-g", "G"),
    ("pc-h", "H"),
    ("pc-i", "I"),
    ("pc-j", "J"),
    ("pc-k", "K"),
    ("pc-l", "L"),
    ("pc-m", "M"),
    ("pc-n", "N"),
    ("pc-o", "O"),
    ("pc-p", "P"),
    ("pc-q", "Q"),
    ("pc-r", "R"),
    ("pc-s", "S"),
    ("pc-t", "T"),
    ("pc-u", "U"),
    ("pc-v", "V"),
    ("pc-w", "W"),
    ("pc-x", "X"),
    ("pc-y", "Y"),
    ("pc-z", "Z"),
    ("pc-[", "["),
    ("pc-\\", "\\"),
    ("pc-]", "]"),
    ("pc-^", "^"),
    ("pc-_", "_"),
    ("pc-`", "`"),
    ("pc-{", "{"),
    ("pc-|", "|"),
    ("pc-}", "}"),
    ("pc-~", "~"),
];

/// Whether the browser this app runs in is on a Mac: see [`use_mac_keyboard`].
static MAC_KEYBOARD: AtomicBool = AtomicBool::new(false);

/// Draws every hotkey with a Mac's signs, also one with the Windows and Linux keys. The browser
/// build calls it when its reader is on a Mac: it is compiled with those keys, so there a hotkey of
/// the app is held with the Mac's own Control and Option (⌃⌥K), whatever computer it looks at.
pub fn use_mac_keyboard() {
    MAC_KEYBOARD.store(true, Ordering::Relaxed);
}

/// The characters the key font draws.
pub fn key_icon_range() -> RangeInclusive<char> {
    icon_at(0)..=icon_at(KEYS.len() - 1)
}

fn icon_at(index: usize) -> char {
    char::from_u32(FIRST + index as u32).unwrap_or(' ')
}

fn icon(name: &str) -> Option<char> {
    KEYS.iter().position(|(key, _)| *key == name).map(icon_at)
}

/// Whether `character` is one of the key font's icons.
pub fn is_key_icon(character: char) -> bool {
    key_icon_range().contains(&character)
}

/// Whether every key of a hotkey is drawn by the key font, with room of its own between the keys and
/// no cap around them: on a Windows or Linux keyboard. `mac` says whose keyboard the app was built for.
pub fn keys_are_spaced(mac: bool) -> bool {
    !(mac || MAC_KEYBOARD.load(Ordering::Relaxed))
}

/// About how wide a hotkey is drawn, in ems of its text: for a menu that sets its width before it
/// can measure.
pub fn hotkey_ems(label: &str) -> f32 {
    label
        .chars()
        .map(|character| match key_icon_name(character) {
            Some("pc-space") => 3.7,
            Some("ctrl" | "pc-pageup" | "pc-pagedown" | "pc-home" | "pc-capslock") => 3.2,
            Some("alt" | "pc-tab" | "pc-delete" | "pc-end" | "pc-insert" | "pc-escape") => 2.3,
            Some(name) if is_pc_key(name) && name.len() > 5 && name.starts_with("pc-f") => 2.0,
            Some(name) if is_pc_key(name) => 1.2,
            _ => 1.0,
        })
        .sum()
}

fn key_icon_name(character: char) -> Option<&'static str> {
    let index = (character as u32).checked_sub(FIRST)? as usize;
    KEYS.get(index).map(|(name, _)| *name)
}

fn is_pc_key(name: &str) -> bool {
    matches!(name, "ctrl" | "alt" | "super" | "hyper") || name.starts_with("pc-")
}

/// Whether `character` is a key drawn as its own name, letter or sign (CTRL, ESC, K), which needs no
/// explaining.
pub fn is_key_word(character: char) -> bool {
    key_icon_name(character).is_some_and(|name| match name {
        "ctrl" | "alt" | "escape" => true,
        "pc-shift" | "pc-enter" | "pc-backspace" | "pc-up" | "pc-down" | "pc-left" | "pc-right" => {
            false
        }
        name => name.starts_with("pc-"),
    })
}

/// What an icon is called: "Ctrl", "Page Up".
pub fn key_icon_word(character: char) -> Option<&'static str> {
    let index = (character as u32).checked_sub(FIRST)? as usize;
    KEYS.get(index).map(|(_, word)| *word)
}

/// The modifiers of a chord, in the order they are drawn.
#[derive(Clone, Copy, Default)]
struct Modifiers {
    control: bool,
    alt: bool,
    shift: bool,
    command: bool,
}

/// A hotkey (`cmd+shift+o`, `ctrl+k ctrl+s`) as icons: `mac` says whose keyboard it is for. On
/// Windows and Linux a stored `cmd` is Ctrl, and a `ctrl` beside it is Alt.
pub fn hotkey_icons(hotkey: &str, mac: bool) -> String {
    hotkey
        .split_whitespace()
        .map(|chord| chord_icons(chord, mac))
        .collect::<Vec<_>>()
        .join(" ")
}

fn chord_icons(chord: &str, mac: bool) -> String {
    draw_chord(chord, mac, !keys_are_spaced(mac))
}

/// `mac` says what the chord's `cmd` and `ctrl` mean, `mac_signs` how its keys are drawn.
fn draw_chord(chord: &str, mac: bool, mac_signs: bool) -> String {
    // "cmd++" is Cmd and the plus key, which is typed on the = key.
    let chord = chord
        .strip_suffix("++")
        .map_or_else(|| chord.to_string(), |held| format!("{held}+="));
    let parts: Vec<String> = chord
        .split('+')
        .map(|part| part.trim().to_lowercase())
        .filter(|part| !part.is_empty())
        .collect();
    let primary = parts
        .iter()
        .any(|part| matches!(part.as_str(), "cmd" | "command" | "meta"));
    let mut held = Modifiers::default();
    let mut keys = String::new();
    for part in &parts {
        match part.as_str() {
            "cmd" | "command" | "meta" if mac => held.command = true,
            "cmd" | "command" | "meta" => held.control = true,
            "ctrl" | "control" if !mac && primary => held.alt = true,
            "ctrl" | "control" => held.control = true,
            "alt" | "opt" | "option" => held.alt = true,
            "shift" => held.shift = true,
            "super" | "win" | "windows" => held.command = true,
            key => keys.push_str(&key_label(key, held.alt, mac_signs)),
        }
    }
    let mut label = String::new();
    if !mac_signs && held.control && held.alt && held.shift && held.command {
        label.extend(icon("hyper"));
    } else {
        for (is_held, name) in [
            (held.control, if mac_signs { "mac-ctrl" } else { "ctrl" }),
            (held.alt, if mac_signs { "mac-alt" } else { "alt" }),
            (held.shift, if mac_signs { "shift" } else { "pc-shift" }),
            (held.command, if mac_signs { "mac-cmd" } else { "super" }),
        ] {
            if is_held {
                label.extend(icon(name));
            }
        }
    }
    label + &keys
}

/// The icon of a key. A Mac's letters, digits, signs and `F5` are the text's own, and so is a letter
/// outside ASCII everywhere.
fn key_label(key: &str, alt: bool, mac_signs: bool) -> String {
    let name = match key {
        "return" => "enter",
        "esc" => "escape",
        "del" | "forwarddelete" => "delete",
        "ins" => "insert",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        // The minus a zoom tooltip is written with.
        "−" if !mac_signs => "-",
        // What Option+S types on a Mac.
        "ß" if alt => "s",
        other => other,
    };
    if let Some(word) = icon(&format!("pc-{name}")).filter(|_| !mac_signs) {
        return word.to_string();
    }
    if let Some(icon) = icon(name).filter(|_| !matches!(name, "super" | "hyper")) {
        return icon.to_string();
    }
    let function_key = name.strip_prefix('f').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    if function_key || name.chars().count() == 1 {
        return name.to_uppercase();
    }
    let mut characters = name.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}

/// The keys of a hotkey made of icons, one by one: each icon, and each run of letters or digits
/// (`F12`).
pub fn hotkey_keys(label: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    let mut in_word = false;
    for character in label.chars() {
        if character.is_whitespace() {
            in_word = false;
            continue;
        }
        let word = character.is_ascii_alphanumeric();
        match keys.last_mut() {
            Some(last) if word && in_word => last.push(character),
            _ => keys.push(character.to_string()),
        }
        in_word = word;
    }
    keys
}

/// `text` with every icon as its word, `+` between the keys of one hotkey: for a screen reader, a
/// page drawn by the browser engine, a search and anything else that has only words.
pub fn key_words(text: &str) -> String {
    spell_icons(text, false)
}

/// [`key_words`] of a text that is only hotkeys, where a `,` or `;` is a key too (`Ctrl+,`).
pub fn chord_words(label: &str) -> String {
    spell_icons(label, true)
}

fn spell_icons(text: &str, only_hotkeys: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = None;
    for character in text.chars() {
        let word = key_icon_word(character);
        // A sentence goes on right after a hotkey's last key ("Ctrl+G's"), never after a held one.
        if before.is_some()
            && (word.is_some()
                || before.is_some_and(is_held_key)
                    && !character.is_whitespace()
                    && (only_hotkeys || !":;,.)·".contains(character)))
        {
            out.push('+');
        }
        match word {
            Some(word) => out.push_str(word),
            None => out.push(character),
        }
        before = word.map(|_| character);
    }
    out
}

/// Whether `character` is a key held down for another one.
fn is_held_key(character: char) -> bool {
    matches!(
        key_icon_name(character),
        Some(
            "ctrl"
                | "alt"
                | "super"
                | "hyper"
                | "mac-ctrl"
                | "mac-alt"
                | "shift"
                | "mac-cmd"
                | "pc-shift"
        )
    )
}

/// `text` with the hotkeys written in it (`Shift+Enter`, `Cmd+=`) as icons. A hotkey keeps the
/// keyboard it names: Cmd and Option are a Mac's.
pub fn icons_in_text(text: &str, mac: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((start, end)) = next_written_hotkey(rest) {
        out.push_str(&rest[..start]);
        let written = &rest[start..end];
        let for_mac = mac
            || ["Cmd+", "Option+", "Control+"]
                .iter()
                .any(|key| written.contains(key));
        let for_mac = for_mac && !(written.starts_with("Alt+") || written.contains("+Alt+"));
        out.push_str(&chord_icons(written, for_mac));
        if written.ends_with('+') && !written.ends_with("++") {
            out.push(' ');
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Where the first hotkey written in words starts and ends in `text`. Of `Shift+click` it is the
/// `Shift+`: what is done while the key is held stays a word.
fn next_written_hotkey(text: &str) -> Option<(usize, usize)> {
    const HELD: &[&str] = &[
        "Ctrl+", "Control+", "Cmd+", "Alt+", "Option+", "Shift+", "Super+",
    ];
    const NAMED: &[&str] = &[
        "Enter",
        "Return",
        "Escape",
        "Esc",
        "Tab",
        "Space",
        "Backspace",
        "Delete",
        "Del",
        "Up",
        "Down",
        "Left",
        "Right",
        "Home",
        "End",
    ];
    let start = text
        .char_indices()
        .map(|(at, _)| at)
        .filter(|at| {
            !text[..*at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
        })
        .find(|at| {
            HELD.iter().any(|held| text[*at..].starts_with(held)) && {
                let end = after_modifiers(&text[*at..], HELD) + at;
                key_length(&text[end..], NAMED) > 0
                    || text[end..].starts_with(|next: char| next.is_ascii_lowercase())
            }
        })?;
    let key = start + after_modifiers(&text[start..], HELD);
    Some((start, key + key_length(&text[key..], NAMED)))
}

fn after_modifiers(text: &str, held: &[&str]) -> usize {
    let mut at = 0;
    while let Some(modifier) = held.iter().find(|held| text[at..].starts_with(**held)) {
        at += modifier.len();
    }
    at
}

/// How long the key at the start of `text` is: a name, `F5`, or one letter, digit or sign.
fn key_length(text: &str, named: &[&str]) -> usize {
    let ends = |length: usize| {
        !text[length..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
    };
    if let Some(name) = named
        .iter()
        .find(|name| text.starts_with(**name) && ends(name.len()))
    {
        return name.len();
    }
    let Some(first) = text.chars().next().filter(|key| !key.is_whitespace()) else {
        return 0;
    };
    if first == 'F' {
        let digits = text[1..].bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && ends(1 + digits) {
            return 1 + digits;
        }
    }
    let length = first.len_utf8();
    if !first.is_alphanumeric() || ends(length) {
        length
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(hotkey: &str, mac: bool) -> String {
        key_words(&hotkey_icons(hotkey, mac))
    }

    #[test]
    fn a_hotkey_is_icons_with_no_plus() {
        let label = hotkey_icons("cmd+alt+shift+m", false);
        assert_eq!(label.chars().count(), 4);
        assert!(!label.contains('+'));
        assert_eq!(words("cmd+alt+shift+m", false), "Ctrl+Alt+Shift+M");
        assert_eq!(words("cmd+shift+backspace", true), "Shift+Cmd+Backspace");
        assert_eq!(words("ctrl+k ctrl+s", false), "Ctrl+K Ctrl+S");
    }

    #[test]
    fn a_comma_is_a_key_in_a_hotkey_and_a_comma_in_a_sentence() {
        assert_eq!(chord_words(&hotkey_icons("cmd+,", false)), "Ctrl+,");
        assert_eq!(
            chord_words(&hotkey_icons("ctrl+k ctrl+s", false)),
            "Ctrl+K Ctrl+S"
        );
        let enter = icons_in_text("Shift+Enter, then Tab", false);
        assert_eq!(key_words(&enter), "Shift+Enter, then Tab");
    }

    #[test]
    fn a_stored_ctrl_beside_cmd_is_alt_on_windows_and_linux() {
        assert_eq!(words("cmd+ctrl+e", false), "Ctrl+Alt+E");
        assert_eq!(words("ctrl+e", false), "Ctrl+E");
        assert_eq!(words("cmd+ctrl+e", true), "Control+Cmd+E");
    }

    #[test]
    fn four_modifiers_are_hyper_except_on_a_mac() {
        assert_eq!(words("ctrl+alt+shift+super+k", false), "Hyper+K");
        assert_eq!(words("super+k", false), "Super+K");
        assert_eq!(
            words("ctrl+alt+shift+cmd+k", true),
            "Control+Option+Shift+Cmd+K"
        );
    }

    #[test]
    fn unclear_keys_are_words_off_a_mac_and_signs_on_one() {
        for key in [
            "tab", "space", "delete", "capslock", "home", "end", "pageup", "pagedown", "insert",
        ] {
            assert!(hotkey_icons(key, false).chars().all(is_key_word), "{key}");
            assert!(!hotkey_icons(key, true).chars().any(is_key_word), "{key}");
            assert_eq!(words(key, false), words(key, true));
        }
        assert!(hotkey_icons("cmd+alt+escape", false)
            .chars()
            .all(is_key_word));
        for key in ["shift", "enter", "backspace", "up", "super"] {
            assert!(!hotkey_icons(key, false).chars().any(is_key_word), "{key}");
        }
    }

    #[test]
    fn a_mac_browser_draws_the_apps_windows_and_linux_hotkeys_with_its_own_signs() {
        let drawn = |chord| key_words(&draw_chord(chord, false, true));
        assert_eq!(drawn("cmd+ctrl+shift+k"), "Control+Option+Shift+K");
        assert_eq!(draw_chord("tab", false, true), hotkey_icons("tab", true));
    }

    #[test]
    fn letters_function_keys_and_the_plus_key_keep_their_sign() {
        assert_eq!(hotkey_icons("f12", true), "F12");
        assert_eq!(hotkey_icons("k", true), "K");
        for (key, word) in [("f12", "F12"), ("k", "K"), ("\\", "\\"), ("[", "[")] {
            let label = hotkey_icons(key, false);
            assert_eq!(label.chars().count(), 1);
            assert!(label.chars().all(is_key_word));
            assert_eq!(key_words(&label), word);
        }
        assert_eq!(words("cmd++", false), "Ctrl+=");
        assert_eq!(hotkey_keys(&hotkey_icons("cmd+f12", false)).len(), 2);
    }

    #[test]
    fn written_hotkeys_become_icons_and_the_rest_stays() {
        let line = icons_in_text("Press Esc or Ctrl+Z (Cmd+Z on a Mac), or Cmd+=.", false);
        assert!(!line.contains('+'));
        assert_eq!(
            key_words(&line),
            "Press Esc or Ctrl+Z (Cmd+Z on a Mac), or Cmd+=."
        );
        assert_eq!(icons_in_text("C++ and 1 + 1", false), "C++ and 1 + 1");
        assert_eq!(
            key_words(&icons_in_text("Shift+click a link", false)),
            "Shift click a link"
        );
        assert_eq!(
            key_words(&icons_in_text("Editor for Control+G", true)),
            "Editor for Control+G"
        );
    }
}
