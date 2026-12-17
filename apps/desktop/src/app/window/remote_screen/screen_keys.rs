//! The top bar's keys menu: the keys this computer catches before they reach the viewed one, by
//! the system that runs there.
//!
//! CDXC:RemoteScreen 2026-12-17 WHY: Windows has no Ctrl+Alt+Del and no Windows+L here. It takes
//! neither from a program (only the secure attention service and LockWorkStation do them), so a row
//! for one would do nothing.

/// X keysyms, which the helper turns into its own system's keys.
const SHIFT: u32 = 0xffe1;
const CONTROL: u32 = 0xffe3;
const ALT: u32 = 0xffe9;
/// Super, the Windows key, or Command on a Mac.
const SUPER: u32 = 0xffeb;
const TAB: u32 = 0xff09;
const ESCAPE: u32 = 0xff1b;
const UP: u32 = 0xff52;
const DELETE: u32 = 0xffff;
const PRINT: u32 = 0xff61;
const SPACE: u32 = 0x20;

/// The keys as people write them, what they do there, and the keysyms to hold down in order.
pub(super) type KeyRow = (&'static str, &'static str, &'static [u32]);

pub(super) fn key_rows(os: &str) -> &'static [KeyRow] {
    match os {
        "macos" => &[
            ("⌘ Tab", "Switch app", &[SUPER, TAB]),
            ("⌘ Space", "Spotlight", &[SUPER, SPACE]),
            ("⌃ ↑", "Mission Control", &[CONTROL, UP]),
            ("⌥ ⌘ Esc", "Force quit", &[ALT, SUPER, ESCAPE]),
            ("⌃ ⌘ Q", "Lock the screen", &[CONTROL, SUPER, b'q' as u32]),
        ],
        "windows" => &[
            ("Windows key", "Start menu", &[SUPER]),
            ("Alt+Tab", "Switch window", &[ALT, TAB]),
            ("Windows+D", "Show desktop", &[SUPER, b'd' as u32]),
            ("Ctrl+Shift+Esc", "Task Manager", &[CONTROL, SHIFT, ESCAPE]),
            ("Print Screen", "Screenshot there", &[PRINT]),
        ],
        // Which keys lock the screen differs between Linux desktops.
        _ => &[
            ("Super", "", &[SUPER]),
            ("Alt+Tab", "Switch window", &[ALT, TAB]),
            ("Super+L", "Locks most desktops", &[SUPER, b'l' as u32]),
            ("Ctrl+Alt+Del", "", &[CONTROL, ALT, DELETE]),
            ("Print Screen", "Screenshot there", &[PRINT]),
        ],
    }
}
