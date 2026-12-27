//! X11 keysym -> Linux evdev keycode mapping and a self-contained US XKB keymap for
//! `zwp_virtual_keyboard_v1`.

/// Modifier bits matching the US XKB keymap below.
pub const MOD_SHIFT: u32 = 1 << 0;
pub const MOD_LOCK: u32 = 1 << 1;
pub const MOD_CTRL: u32 = 1 << 2;
pub const MOD_ALT: u32 = 1 << 3;
pub const MOD_SUPER: u32 = 1 << 6;

/// Result of resolving an X11 keysym to a Linux evdev keycode.
#[derive(Clone, Copy, Debug)]
pub struct KeyMapping {
    /// Linux input-event-codes.h keycode (evdev, NOT X11 keycode = evdev + 8).
    pub evdev: u32,
    /// Whether Shift must be held to produce this keysym (`Some(true)` = need Shift,
    /// `Some(false)` = must NOT hold Shift, `None` = modifier-independent).
    pub shift: Option<bool>,
    /// If this keysym itself is a modifier key, its modifier bit.
    pub modifier_bit: u32,
}

/// Maps an X11 keysym (as sent by voxl's `k,<keysym>,<down>` protocol) to a Linux evdev keycode.
pub fn keysym_to_evdev(ks: u32) -> Option<KeyMapping> {
    let plain = |evdev| {
        Some(KeyMapping {
            evdev,
            shift: Some(false),
            modifier_bit: 0,
        })
    };
    let shifted = |evdev| {
        Some(KeyMapping {
            evdev,
            shift: Some(true),
            modifier_bit: 0,
        })
    };
    let any = |evdev| {
        Some(KeyMapping {
            evdev,
            shift: None,
            modifier_bit: 0,
        })
    };
    let modifier = |evdev, bit| {
        Some(KeyMapping {
            evdev,
            shift: None,
            modifier_bit: bit,
        })
    };

    match ks {
        // ASCII lowercase letters
        0x0061 => plain(30), // a -> KEY_A
        0x0062 => plain(48), // b
        0x0063 => plain(46), // c
        0x0064 => plain(32), // d
        0x0065 => plain(18), // e
        0x0066 => plain(33), // f
        0x0067 => plain(34), // g
        0x0068 => plain(35), // h
        0x0069 => plain(23), // i
        0x006a => plain(36), // j
        0x006b => plain(37), // k
        0x006c => plain(38), // l
        0x006d => plain(50), // m
        0x006e => plain(49), // n
        0x006f => plain(24), // o
        0x0070 => plain(25), // p
        0x0071 => plain(16), // q
        0x0072 => plain(19), // r
        0x0073 => plain(31), // s
        0x0074 => plain(20), // t
        0x0075 => plain(22), // u
        0x0076 => plain(47), // v
        0x0077 => plain(17), // w
        0x0078 => plain(45), // x
        0x0079 => plain(21), // y
        0x007a => plain(44), // z

        // ASCII uppercase letters
        0x0041 => shifted(30), // A
        0x0042 => shifted(48), // B
        0x0043 => shifted(46), // C
        0x0044 => shifted(32), // D
        0x0045 => shifted(18), // E
        0x0046 => shifted(33), // F
        0x0047 => shifted(34), // G
        0x0048 => shifted(35), // H
        0x0049 => shifted(23), // I
        0x004a => shifted(36), // J
        0x004b => shifted(37), // K
        0x004c => shifted(38), // L
        0x004d => shifted(50), // M
        0x004e => shifted(49), // N
        0x004f => shifted(24), // O
        0x0050 => shifted(25), // P
        0x0051 => shifted(16), // Q
        0x0052 => shifted(19), // R
        0x0053 => shifted(31), // S
        0x0054 => shifted(20), // T
        0x0055 => shifted(22), // U
        0x0056 => shifted(47), // V
        0x0057 => shifted(17), // W
        0x0058 => shifted(45), // X
        0x0059 => shifted(21), // Y
        0x005a => shifted(44), // Z

        // Digits & shifted digit row (US layout)
        0x0031 => plain(2),    // 1
        0x0032 => plain(3),    // 2
        0x0033 => plain(4),    // 3
        0x0034 => plain(5),    // 4
        0x0035 => plain(6),    // 5
        0x0036 => plain(7),    // 6
        0x0037 => plain(8),    // 7
        0x0038 => plain(9),    // 8
        0x0039 => plain(10),   // 9
        0x0030 => plain(11),   // 0
        0x0021 => shifted(2),  // !
        0x0040 => shifted(3),  // @
        0x0023 => shifted(4),  // #
        0x0024 => shifted(5),  // $
        0x0025 => shifted(6),  // %
        0x005e => shifted(7),  // ^
        0x0026 => shifted(8),  // &
        0x002a => shifted(9),  // *
        0x0028 => shifted(10), // (
        0x0029 => shifted(11), // )

        // Punctuation (US layout)
        0x0020 => any(57),     // space -> KEY_SPACE
        0x002d => plain(12),   // - -> KEY_MINUS
        0x005f => shifted(12), // _
        0x003d => plain(13),   // = -> KEY_EQUAL
        0x002b => shifted(13), // +
        0x005b => plain(26),   // [ -> KEY_LEFTBRACE
        0x007b => shifted(26), // {
        0x005d => plain(27),   // ] -> KEY_RIGHTBRACE
        0x007d => shifted(27), // }
        0x005c => plain(43),   // \ -> KEY_BACKSLASH
        0x007c => shifted(43), // |
        0x003b => plain(39),   // ; -> KEY_SEMICOLON
        0x003a => shifted(39), // :
        0x0027 => plain(40),   // ' -> KEY_APOSTROPHE
        0x0022 => shifted(40), // "
        0x0060 => plain(41),   // ` -> KEY_GRAVE
        0x007e => shifted(41), // ~
        0x002c => plain(51),   // , -> KEY_COMMA
        0x003c => shifted(51), // <
        0x002e => plain(52),   // . -> KEY_DOT
        0x003e => shifted(52), // >
        0x002f => plain(53),   // / -> KEY_SLASH
        0x003f => shifted(53), // ?

        // Control & navigation keys
        0xff08 => any(14),  // BackSpace -> KEY_BACKSPACE
        0xff09 => any(15),  // Tab -> KEY_TAB
        0xfe20 => any(15),  // ISO_Left_Tab -> KEY_TAB
        0xff0d => any(28),  // Return -> KEY_ENTER
        0xff1b => any(1),   // Escape -> KEY_ESC
        0xffff => any(111), // Delete -> KEY_DELETE
        0xff63 => any(110), // Insert -> KEY_INSERT
        0xff50 => any(102), // Home -> KEY_HOME
        0xff57 => any(107), // End -> KEY_END
        0xff55 => any(104), // Page_Up -> KEY_PAGEUP
        0xff56 => any(109), // Page_Down -> KEY_PAGEDOWN
        0xff51 => any(105), // Left -> KEY_LEFT
        0xff52 => any(103), // Up -> KEY_UP
        0xff53 => any(106), // Right -> KEY_RIGHT
        0xff54 => any(108), // Down -> KEY_DOWN
        0xff61 => any(99),  // Print -> KEY_SYSRQ
        0xff14 => any(70),  // Scroll_Lock -> KEY_SCROLLLOCK
        0xff13 => any(119), // Pause -> KEY_PAUSE
        0xff67 => any(127), // Menu -> KEY_COMPOSE

        // Function keys
        0xffbe => any(59), // F1
        0xffbf => any(60), // F2
        0xffc0 => any(61), // F3
        0xffc1 => any(62), // F4
        0xffc2 => any(63), // F5
        0xffc3 => any(64), // F6
        0xffc4 => any(65), // F7
        0xffc5 => any(66), // F8
        0xffc6 => any(67), // F9
        0xffc7 => any(68), // F10
        0xffc8 => any(87), // F11
        0xffc9 => any(88), // F12

        // Keypad
        0xff8d => any(96), // KP_Enter
        0xffaa => any(55), // KP_Multiply
        0xffab => any(78), // KP_Add
        0xffad => any(74), // KP_Subtract
        0xffae => any(83), // KP_Decimal
        0xffaf => any(98), // KP_Divide
        0xffb0 => any(82), // KP_0
        0xffb1 => any(79), // KP_1
        0xffb2 => any(80), // KP_2
        0xffb3 => any(81), // KP_3
        0xffb4 => any(75), // KP_4
        0xffb5 => any(76), // KP_5
        0xffb6 => any(77), // KP_6
        0xffb7 => any(71), // KP_7
        0xffb8 => any(72), // KP_8
        0xffb9 => any(73), // KP_9
        0xff7f => any(69), // Num_Lock

        // Modifiers
        0xffe1 => modifier(42, MOD_SHIFT), // Shift_L -> KEY_LEFTSHIFT
        0xffe2 => modifier(54, MOD_SHIFT), // Shift_R -> KEY_RIGHTSHIFT
        0xffe3 => modifier(29, MOD_CTRL),  // Control_L -> KEY_LEFTCTRL
        0xffe4 => modifier(97, MOD_CTRL),  // Control_R -> KEY_RIGHTCTRL
        0xffe5 => modifier(58, MOD_LOCK),  // Caps_Lock -> KEY_CAPSLOCK
        0xffe9 => modifier(56, MOD_ALT),   // Alt_L -> KEY_LEFTALT
        0xffea => modifier(100, MOD_ALT),  // Alt_R -> KEY_RIGHTALT
        // ISO_Level3_Shift: this keymap has no third level, and the viewer sends the character
        // it typed. As Alt it would make a shortcut of it.
        0xfe03 => None,
        0xffeb => modifier(125, MOD_SUPER), // Super_L -> KEY_LEFTMETA
        0xffec => modifier(126, MOD_SUPER), // Super_R -> KEY_RIGHTMETA
        0xffe7 => modifier(125, MOD_SUPER), // Meta_L
        0xffe8 => modifier(126, MOD_SUPER), // Meta_R

        _ => None,
    }
}

/// Ghostex: characters the US keymap has no key for (é, €, ł, д), each on a key of its own that is
/// added to the keymap when the character first comes. A letter's small and capital form share one.
///
/// The keys are the X keycodes the standard layouts leave without a symbol: a compositor such as
/// Hyprland looks a key up in the person's own layout for its shortcuts, where nearly every other
/// spare code is a brightness, sound or launcher key.
#[derive(Default)]
pub struct ExtraKeys {
    /// For each of [`SPARE_KEYCODES`] in use: what it types without and with Shift.
    slots: Vec<(char, char)>,
    /// The slot to give up next once all are in use.
    next: usize,
}

const SPARE_KEYCODES: [u32; 14] = [
    97, 103, 120, 132, 149, 154, 168, 178, 183, 184, 219, 222, 230, 248,
];

impl ExtraKeys {
    /// The key for a character without one in the US keymap, and whether the keymap changed.
    /// `held` are the evdev keys that are down, which keep what they type.
    pub fn place(
        &mut self,
        keysym: u32,
        held: &std::collections::HashSet<u32>,
    ) -> Option<(KeyMapping, bool)> {
        let ch = match keysym {
            0xa0..=0xff => char::from_u32(keysym)?,
            0x0100_0100..=0x0110_ffff => char::from_u32(keysym - 0x0100_0000)?,
            _ => return None,
        };
        let found = self.slots.iter().position(|(a, b)| *a == ch || *b == ch);
        let evdev = |slot: usize| SPARE_KEYCODES[slot] - 8;
        let slot = match found {
            Some(slot) => slot,
            None => {
                let pair = (
                    single(ch.to_lowercase()).unwrap_or(ch),
                    single(ch.to_uppercase()).unwrap_or(ch),
                );
                // A letter whose other form has more than one character, or lies elsewhere.
                let pair = if pair.0 == ch || pair.1 == ch {
                    pair
                } else {
                    (ch, ch)
                };
                if self.slots.len() < SPARE_KEYCODES.len() {
                    self.slots.push(pair);
                    self.slots.len() - 1
                } else {
                    let slot = (0..SPARE_KEYCODES.len())
                        .map(|step| (self.next + step) % SPARE_KEYCODES.len())
                        .find(|slot| !held.contains(&evdev(*slot)))?;
                    self.next = (slot + 1) % SPARE_KEYCODES.len();
                    self.slots[slot] = pair;
                    slot
                }
            }
        };
        let (small, capital) = self.slots[slot];
        let shift = (small != capital).then_some(ch == capital);
        Some((
            KeyMapping {
                evdev: evdev(slot),
                shift,
                modifier_bit: 0,
            },
            found.is_none(),
        ))
    }

    /// The US keymap with these keys in it.
    pub fn keymap(&self) -> String {
        let keys = || SPARE_KEYCODES.iter().zip(&self.slots).enumerate();
        let codes: String = keys()
            .map(|(i, (code, _))| format!("    <X{i:03}> = {code};\n"))
            .collect();
        let symbols: String = keys()
            .map(|(i, (_, (small, capital)))| {
                let (small, capital) = (*small as u32, *capital as u32);
                format!("    key <X{i:03}> {{ [ U{small:04X}, U{capital:04X} ] }};\n")
            })
            .collect();
        US_XKB_KEYMAP
            .replacen(CODES_END, &format!("{CODES_END}\n{codes}"), 1)
            .replacen(SYMBOLS_END, &format!("{SYMBOLS_END}\n{symbols}"), 1)
    }
}

/// The last lines of the keymap's keycodes and symbols, which the extra ones follow.
const CODES_END: &str = "<PAUS> = 127; <LWIN> = 133; <RWIN> = 134; <COMP> = 135;";
const SYMBOLS_END: &str = "key <COMP> { [ Menu ] };";

fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
    chars.next().filter(|_| chars.next().is_none())
}

/// Self-contained US evdev XKB keymap uploaded to `zwp_virtual_keyboard_v1`, so virtual keyboard
/// injection requires no external `libxkbcommon` C dependency or system XKB database path.
///
/// CDXC:RemoteScreen 2026-12-18 WHY: The compositor forwards this keymap to Xwayland, and Xwayland
/// (24.1.15 and upstream master) crashes on a NULL indicator table when an X11 app then sends
/// XkbGetIndicatorMap, which every libxkbcommon-x11 app does on a keymap change. The `indicator`
/// lines are what prevent it (tested on sway + Xwayland); the virtual modifiers are declared once
/// only to silence xkbcomp's "multiply defined" warnings.
pub const US_XKB_KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "evdev_minimal" {
    minimum = 8;
    maximum = 255;
    <ESC>  = 9;
    <AE01> = 10; <AE02> = 11; <AE03> = 12; <AE04> = 13; <AE05> = 14;
    <AE06> = 15; <AE07> = 16; <AE08> = 17; <AE09> = 18; <AE10> = 19;
    <AE11> = 20; <AE12> = 21; <BKSP> = 22;
    <TAB>  = 23;
    <AD01> = 24; <AD02> = 25; <AD03> = 26; <AD04> = 27; <AD05> = 28;
    <AD06> = 29; <AD07> = 30; <AD08> = 31; <AD09> = 32; <AD10> = 33;
    <AD11> = 34; <AD12> = 35; <RTRN> = 36;
    <LCTL> = 37;
    <AC01> = 38; <AC02> = 39; <AC03> = 40; <AC04> = 41; <AC05> = 42;
    <AC06> = 43; <AC07> = 44; <AC08> = 45; <AC09> = 46; <AC10> = 47;
    <AC11> = 48; <TLDE> = 49;
    <LFSH> = 50; <BKSL> = 51;
    <AB01> = 52; <AB02> = 53; <AB03> = 54; <AB04> = 55; <AB05> = 56;
    <AB06> = 57; <AB07> = 58; <AB08> = 59; <AB09> = 60; <AB10> = 61;
    <RTSH> = 62; <KPMU> = 63; <LALT> = 64; <SPCE> = 65; <CAPS> = 66;
    <FK01> = 67; <FK02> = 68; <FK03> = 69; <FK04> = 70; <FK05> = 71;
    <FK06> = 72; <FK07> = 73; <FK08> = 74; <FK09> = 75; <FK10> = 76;
    <NMLK> = 77; <SCLK> = 78;
    <KP7>  = 79; <KP8>  = 80; <KP9>  = 81; <KPSU> = 82;
    <KP4>  = 83; <KP5>  = 84; <KP6>  = 85; <KPAD> = 86;
    <KP1>  = 87; <KP2>  = 88; <KP3>  = 89; <KP0>  = 90; <KPDL> = 91;
    <FK11> = 95; <FK12> = 96;
    <KPEN> = 104; <RCTL> = 105; <KPDV> = 106; <PRSC> = 107; <RALT> = 108;
    <HOME> = 110; <UP>   = 111; <PGUP> = 112; <LEFT> = 113; <RGHT> = 114;
    <END>  = 115; <DOWN> = 116; <PGDN> = 117; <INS>  = 118; <DELE> = 119;
    <PAUS> = 127; <LWIN> = 133; <RWIN> = 134; <COMP> = 135;
};
xkb_types "basic" {
    virtual_modifiers Alt, Super;
    type "ONE_LEVEL" {
        modifiers = none;
        level_name[Level1] = "Any";
    };
    type "TWO_LEVEL" {
        modifiers = Shift;
        map[Shift] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Shift";
    };
    type "ALPHABETIC" {
        modifiers = Shift+Lock;
        map[Shift] = Level2;
        map[Lock] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Caps";
    };
};
xkb_compatibility "basic" {
    interpret Shift_L { action = SetMods(modifiers=Shift); };
    interpret Shift_R { action = SetMods(modifiers=Shift); };
    interpret Control_L { action = SetMods(modifiers=Control); };
    interpret Control_R { action = SetMods(modifiers=Control); };
    interpret Caps_Lock { action = LockMods(modifiers=Lock); };
    interpret Alt_L { action = SetMods(modifiers=Mod1); };
    interpret Alt_R { action = SetMods(modifiers=Mod1); };
    interpret Super_L { action = SetMods(modifiers=Mod4); };
    interpret Super_R { action = SetMods(modifiers=Mod4); };
    indicator "Caps Lock" { !allowExplicit; whichModState = Locked; modifiers = Lock; };
    indicator "Num Lock" { !allowExplicit; whichModState = Locked; modifiers = Mod2; };
    indicator "Scroll Lock" { whichModState = Locked; modifiers = Mod3; };
};
xkb_symbols "us_basic" {
    key <ESC>  { [ Escape ] };
    key <AE01> { [ 1, exclam ] };
    key <AE02> { [ 2, at ] };
    key <AE03> { [ 3, numbersign ] };
    key <AE04> { [ 4, dollar ] };
    key <AE05> { [ 5, percent ] };
    key <AE06> { [ 6, asciicircum ] };
    key <AE07> { [ 7, ampersand ] };
    key <AE08> { [ 8, asterisk ] };
    key <AE09> { [ 9, parenleft ] };
    key <AE10> { [ 0, parenright ] };
    key <AE11> { [ minus, underscore ] };
    key <AE12> { [ equal, plus ] };
    key <BKSP> { [ BackSpace ] };
    key <TAB>  { [ Tab, ISO_Left_Tab ] };
    key <AD01> { [ q, Q ] };
    key <AD02> { [ w, W ] };
    key <AD03> { [ e, E ] };
    key <AD04> { [ r, R ] };
    key <AD05> { [ t, T ] };
    key <AD06> { [ y, Y ] };
    key <AD07> { [ u, U ] };
    key <AD08> { [ i, I ] };
    key <AD09> { [ o, O ] };
    key <AD10> { [ p, P ] };
    key <AD11> { [ bracketleft, braceleft ] };
    key <AD12> { [ bracketright, braceright ] };
    key <RTRN> { [ Return ] };
    key <LCTL> { [ Control_L ] };
    key <AC01> { [ a, A ] };
    key <AC02> { [ s, S ] };
    key <AC03> { [ d, D ] };
    key <AC04> { [ f, F ] };
    key <AC05> { [ g, G ] };
    key <AC06> { [ h, H ] };
    key <AC07> { [ j, J ] };
    key <AC08> { [ k, K ] };
    key <AC09> { [ l, L ] };
    key <AC10> { [ semicolon, colon ] };
    key <AC11> { [ apostrophe, quotedbl ] };
    key <TLDE> { [ grave, asciitilde ] };
    key <LFSH> { [ Shift_L ] };
    key <BKSL> { [ backslash, bar ] };
    key <AB01> { [ z, Z ] };
    key <AB02> { [ x, X ] };
    key <AB03> { [ c, C ] };
    key <AB04> { [ v, V ] };
    key <AB05> { [ b, B ] };
    key <AB06> { [ n, N ] };
    key <AB07> { [ m, M ] };
    key <AB08> { [ comma, less ] };
    key <AB09> { [ period, greater ] };
    key <AB10> { [ slash, question ] };
    key <RTSH> { [ Shift_R ] };
    key <KPMU> { [ KP_Multiply ] };
    key <LALT> { [ Alt_L ] };
    key <SPCE> { [ space ] };
    key <CAPS> { [ Caps_Lock ] };
    key <FK01> { [ F1 ] };
    key <FK02> { [ F2 ] };
    key <FK03> { [ F3 ] };
    key <FK04> { [ F4 ] };
    key <FK05> { [ F5 ] };
    key <FK06> { [ F6 ] };
    key <FK07> { [ F7 ] };
    key <FK08> { [ F8 ] };
    key <FK09> { [ F9 ] };
    key <FK10> { [ F10 ] };
    key <NMLK> { [ Num_Lock ] };
    key <SCLK> { [ Scroll_Lock ] };
    key <KP7>  { [ KP_7 ] };
    key <KP8>  { [ KP_8 ] };
    key <KP9>  { [ KP_9 ] };
    key <KPSU> { [ KP_Subtract ] };
    key <KP4>  { [ KP_4 ] };
    key <KP5>  { [ KP_5 ] };
    key <KP6>  { [ KP_6 ] };
    key <KPAD> { [ KP_Add ] };
    key <KP1>  { [ KP_1 ] };
    key <KP2>  { [ KP_2 ] };
    key <KP3>  { [ KP_3 ] };
    key <KP0>  { [ KP_0 ] };
    key <KPDL> { [ KP_Decimal ] };
    key <FK11> { [ F11 ] };
    key <FK12> { [ F12 ] };
    key <KPEN> { [ KP_Enter ] };
    key <RCTL> { [ Control_R ] };
    key <KPDV> { [ KP_Divide ] };
    key <PRSC> { [ Print ] };
    key <RALT> { [ Alt_R ] };
    key <HOME> { [ Home ] };
    key <UP>   { [ Up ] };
    key <PGUP> { [ Prior ] };
    key <LEFT> { [ Left ] };
    key <RGHT> { [ Right ] };
    key <END>  { [ End ] };
    key <DOWN> { [ Down ] };
    key <PGDN> { [ Next ] };
    key <INS>  { [ Insert ] };
    key <DELE> { [ Delete ] };
    key <PAUS> { [ Pause ] };
    key <LWIN> { [ Super_L ] };
    key <RWIN> { [ Super_R ] };
    key <COMP> { [ Menu ] };
    modifier_map Shift   { <LFSH>, <RTSH> };
    modifier_map Lock    { <CAPS> };
    modifier_map Control { <LCTL>, <RCTL> };
    modifier_map Mod1    { <LALT>, <RALT> };
    modifier_map Mod4    { <LWIN>, <RWIN> };
};
};
"#;
