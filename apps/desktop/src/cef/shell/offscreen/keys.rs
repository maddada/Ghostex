//! gpui keystrokes as CEF key events for a windowless page: a key-down is a RAWKEYDOWN plus one
//! CHAR per UTF-16 unit of the text it types, a key-up a KEYUP.
//!
//! CDXC:Extensions 2026-12-09 WHY:
//! The tables follow opencode-rune's browser engine (apps/browser-engine/src/handlers.rs and keys.rs, which the user pointed at for this work): `windows_key_code` is the US-layout VKEY, `native_key_code` is what each OS's Chromium reads for `KeyboardEvent.code` (a macOS virtual key code, an XKB keycode on Linux, the `WM_KEYDOWN` lParam scan code on Windows), and a CHAR carries the UTF-16 unit in `windows_key_code` on Windows only (Linux CEF maps that field through `XKeysymForWindowsKeyCode` and reads the character from `character`). A slot is a small strip of buttons and short fields, so an input method's composition (Chinese, Japanese, dead keys) is not forwarded: that needs the window's text input handler wired to CEF's `ime_*` calls.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffscreenKeyKind {
    RawKeyDown,
    KeyUp,
    Char,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffscreenKey {
    pub kind: OffscreenKeyKind,
    pub windows_key_code: i32,
    pub native_key_code: i32,
    pub character: u16,
    pub unmodified_character: u16,
    pub modifiers: u32,
}

impl OffscreenKey {
    pub(super) fn cef(&self) -> KeyEvent {
        KeyEvent {
            type_: match self.kind {
                OffscreenKeyKind::RawKeyDown => KeyEventType::RAWKEYDOWN,
                OffscreenKeyKind::KeyUp => KeyEventType::KEYUP,
                OffscreenKeyKind::Char => KeyEventType::CHAR,
            },
            modifiers: self.modifiers,
            windows_key_code: self.windows_key_code,
            native_key_code: self.native_key_code,
            character: self.character,
            unmodified_character: self.unmodified_character,
            ..Default::default()
        }
    }
}

/// A named key: its VKEY, macOS key code and the character it types, if any.
fn named_key(key: &str) -> Option<(i32, i32, Option<u16>)> {
    Some(match key {
        "enter" => (0x0D, 36, Some('\r' as u16)),
        "backspace" => (0x08, 51, None),
        "delete" => (0x2E, 117, None),
        "tab" => (0x09, 48, None),
        "escape" => (0x1B, 53, None),
        "left" => (0x25, 123, None),
        "right" => (0x27, 124, None),
        "down" => (0x28, 125, None),
        "up" => (0x26, 126, None),
        "home" => (0x24, 115, None),
        "end" => (0x23, 119, None),
        "pageup" => (0x21, 116, None),
        "pagedown" => (0x22, 121, None),
        "f1" => (0x70, 122, None),
        "f2" => (0x71, 120, None),
        "f3" => (0x72, 99, None),
        "f4" => (0x73, 118, None),
        "f5" => (0x74, 96, None),
        "f6" => (0x75, 97, None),
        "f7" => (0x76, 98, None),
        "f8" => (0x77, 100, None),
        "f9" => (0x78, 101, None),
        "f10" => (0x79, 109, None),
        "f11" => (0x7A, 103, None),
        "f12" => (0x7B, 111, None),
        _ => return None,
    })
}

/// macOS: the character AppKit gives a named key that types nothing (`NSDeleteCharacter`, the
/// `NS*FunctionKey` private-use codes), put on its key down and key up.
///
/// CDXC:Hotkeys 2026-12-12 WHY: User, on a windowless Live page: "when i do backspace or left or
/// right arrows it's doing it twice not once". CEF's macOS key translation reads a key event with
/// no character as a modifier key (an `NSEventTypeFlagsChanged`), and Chromium reads that event for
/// a key that is not a modifier as a key press, so the key up of Backspace or an arrow arrived as a
/// second key down: two characters deleted, the caret moved twice. With its AppKit character the
/// key up stays a key up.
fn mac_named_key_character(key: &str) -> Option<u16> {
    Some(match key {
        "backspace" => 0x7F,
        "tab" => 0x09,
        "escape" => 0x1B,
        "up" => 0xF700,
        "down" => 0xF701,
        "left" => 0xF702,
        "right" => 0xF703,
        "delete" => 0xF728,
        "home" => 0xF729,
        "end" => 0xF72B,
        "pageup" => 0xF72C,
        "pagedown" => 0xF72D,
        _ => {
            let number: u16 = key.strip_prefix('f')?.parse().ok()?;
            if !(1..=12).contains(&number) {
                return None;
            }
            0xF704 + number - 1
        }
    })
}

/// The US-layout VKEY of a character, or 0 (`VKEY_UNKNOWN`), so a code point never collides with a
/// navigation key (`(` is 0x28, `VK_DOWN`).
fn ascii_vk(ch: char) -> i32 {
    match ch {
        'a'..='z' | 'A'..='Z' => ch.to_ascii_uppercase() as i32,
        '0' | ')' => 0x30,
        '1' | '!' => 0x31,
        '2' | '@' => 0x32,
        '3' | '#' => 0x33,
        '4' | '$' => 0x34,
        '5' | '%' => 0x35,
        '6' | '^' => 0x36,
        '7' | '&' => 0x37,
        '8' | '*' => 0x38,
        '9' | '(' => 0x39,
        ' ' => 0x20,
        '-' | '_' => 0xBD,
        '=' | '+' => 0xBB,
        '[' | '{' => 0xDB,
        ']' | '}' => 0xDD,
        '\\' | '|' => 0xDC,
        ';' | ':' => 0xBA,
        '\'' | '"' => 0xDE,
        ',' | '<' => 0xBC,
        '.' | '>' => 0xBE,
        '/' | '?' => 0xBF,
        '`' | '~' => 0xC0,
        _ => 0,
    }
}

fn mac_key_code(ch: char) -> i32 {
    match ch.to_ascii_lowercase() {
        'a' => 0,
        's' => 1,
        'd' => 2,
        'f' => 3,
        'h' => 4,
        'g' => 5,
        'z' => 6,
        'x' => 7,
        'c' => 8,
        'v' => 9,
        'b' => 11,
        'q' => 12,
        'w' => 13,
        'e' => 14,
        'r' => 15,
        'y' => 16,
        't' => 17,
        '1' | '!' => 18,
        '2' | '@' => 19,
        '3' | '#' => 20,
        '4' | '$' => 21,
        '6' | '^' => 22,
        '5' | '%' => 23,
        '=' | '+' => 24,
        '9' | '(' => 25,
        '7' | '&' => 26,
        '-' | '_' => 27,
        '8' | '*' => 28,
        '0' | ')' => 29,
        ']' | '}' => 30,
        'o' => 31,
        'u' => 32,
        '[' | '{' => 33,
        'i' => 34,
        'p' => 35,
        'l' => 37,
        'j' => 38,
        '\'' | '"' => 39,
        'k' => 40,
        ';' | ':' => 41,
        '\\' | '|' => 42,
        ',' | '<' => 43,
        '/' | '?' => 44,
        'n' => 45,
        'm' => 46,
        '.' | '>' => 47,
        ' ' => 49,
        '`' | '~' => 50,
        _ => 0,
    }
}

#[cfg(target_os = "macos")]
fn native_key_code(_vk: i32, mac: i32) -> i32 {
    mac
}

/// Chromium's Linux key events use XKB keycodes (evdev + 8), under Ozone X11 too.
#[cfg(target_os = "linux")]
fn native_key_code(vk: i32, _mac: i32) -> i32 {
    for (row, first) in [
        (b"1234567890".as_slice(), 10),
        (b"QWERTYUIOP", 24),
        (b"ASDFGHJKL", 38),
        (b"ZXCVBNM", 52),
    ] {
        if let Some(offset) = row.iter().position(|&key| i32::from(key) == vk) {
            return first + offset as i32;
        }
    }
    match vk {
        0x1b => 9,
        0xbd => 20,
        0xbb => 21,
        0x08 => 22,
        0x09 => 23,
        0xdb => 34,
        0xdd => 35,
        0x0d => 36,
        0xba => 47,
        0xde => 48,
        0xc0 => 49,
        0xdc => 51,
        0xbc => 59,
        0xbe => 60,
        0xbf => 61,
        0x20 => 65,
        0x24 => 110,
        0x26 => 111,
        0x21 => 112,
        0x25 => 113,
        0x27 => 114,
        0x23 => 115,
        0x28 => 116,
        0x22 => 117,
        0x2e => 119,
        0x70..=0x79 => 67 + (vk - 0x70),
        0x7a => 95,
        0x7b => 96,
        _ => 0,
    }
}

/// The `WM_KEYDOWN` lParam with the key's scan code (bit 24 marks extended keys).
#[cfg(target_os = "windows")]
fn native_key_code(vk: i32, _mac: i32) -> i32 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC_EX, MapVirtualKeyW};
    if vk == 0 {
        return 0;
    }
    // SAFETY: a plain table lookup with no pointers.
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) };
    if scan == 0 {
        return 0;
    }
    let extended = u32::from(scan & 0xFF00 == 0xE000) << 24;
    (((scan & 0xFF) << 16) | extended | 1) as i32
}

/// The `windows_key_code` of a CHAR event (see the module's WHY).
fn char_key_code(vk: i32, unit: u16) -> i32 {
    if cfg!(target_os = "windows") {
        i32::from(unit)
    } else {
        vk
    }
}

/// The CEF events for one gpui key press (`down`) or release.
pub fn offscreen_key_events(keystroke: &gpui::Keystroke, down: bool) -> Vec<OffscreenKey> {
    let modifiers = offscreen_modifiers(&keystroke.modifiers, None);
    let key = keystroke.key.as_str();
    let (vk, mac, named_char) = match named_key(key) {
        Some(named) => named,
        None => {
            let ch = if key == "space" {
                Some(' ')
            } else {
                let mut chars = key.chars();
                chars.next().filter(|_| chars.next().is_none())
            };
            match ch {
                Some(ch) => (ascii_vk(ch), mac_key_code(ch), None),
                None => (0, 0, None),
            }
        }
    };
    let native = native_key_code(vk, mac);
    // The text this key types: none with Control or Command held (a shortcut the page reads from
    // the key-down), Enter's carriage return, or what gpui says it types.
    let text: Option<Vec<u16>> = if keystroke.modifiers.control || keystroke.modifiers.platform {
        None
    } else if let Some(unit) = named_char {
        Some(vec![unit])
    } else if named_key(key).is_some() {
        None
    } else {
        keystroke
            .key_char
            .as_deref()
            .filter(|text| !text.is_empty())
            .map(|text| text.encode_utf16().collect())
    };
    let first = text
        .as_ref()
        .and_then(|units| units.first().copied())
        .or_else(|| {
            cfg!(target_os = "macos")
                .then(|| mac_named_key_character(key))
                .flatten()
        })
        .unwrap_or(0);
    let unmodified = key
        .chars()
        .next()
        .filter(|_| key.chars().count() == 1)
        .and_then(|ch| {
            ch.to_ascii_lowercase()
                .encode_utf16(&mut [0; 2])
                .first()
                .copied()
        })
        .unwrap_or(first);
    // macOS: a chord that types nothing (Command or Control held) carries its key's character too,
    // as AppKit's own event does, so its key up stays a key up (see `mac_named_key_character`).
    let first = if first == 0 && cfg!(target_os = "macos") {
        unmodified
    } else {
        first
    };
    let event = |kind, windows_key_code, character, unmodified_character| OffscreenKey {
        kind,
        windows_key_code,
        native_key_code: native,
        character,
        unmodified_character,
        modifiers,
    };
    if !down {
        return vec![event(OffscreenKeyKind::KeyUp, vk, first, unmodified)];
    }
    let mut events = vec![event(OffscreenKeyKind::RawKeyDown, vk, first, unmodified)];
    if let Some(units) = text {
        let single = units.len() == 1;
        events.extend(units.into_iter().map(|unit| {
            event(
                OffscreenKeyKind::Char,
                char_key_code(vk, unit),
                unit,
                if single { unmodified } else { unit },
            )
        }));
    }
    events
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn events(key: &'static str, down: bool) -> Vec<OffscreenKey> {
        let keystroke = gpui::Keystroke::parse(key).expect("valid keystroke");
        offscreen_key_events(&keystroke, down)
    }

    // A key event with no character reads as a modifier key in CEF on macOS, and its key up then
    // lands in the page as a second key down (Backspace deleted two characters).
    #[test]
    fn every_mac_key_event_carries_a_character() {
        for key in [
            "backspace",
            "left",
            "right",
            "up",
            "down",
            "delete",
            "cmd-a",
            "ctrl-e",
        ] {
            for down in [true, false] {
                for event in events(key, down) {
                    assert_ne!(event.character, 0, "{key} down={down}");
                }
            }
        }
        assert_eq!(events("backspace", false)[0].character, 0x7F);
        assert_eq!(events("left", true)[0].character, 0xF702);
    }
}
