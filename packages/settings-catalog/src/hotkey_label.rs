//! Labels for the chords the catalog stores: icons for what is drawn, words for what is searched,
//! printed by the CLI or written in the guide.
//! SEE-ALSO: key_icons.rs, which has the user's decision and draws every hotkey in the app.

use crate::key_icons::{chord_words, hotkey_icons};
use crate::Platform;

/// A stored chord sequence (`cmd+shift+o`, `ctrl+k ctrl+s`) as `platform`'s key icons.
pub fn hotkey_label(hotkey: &str, platform: Platform) -> String {
    hotkey_icons(hotkey, platform == Platform::MacOs)
}

/// The same hotkey in words: `Ctrl+Shift+O`, `Shift+Cmd+O` on a Mac. For the catalog's own texts,
/// which Settings turns into icons when it draws them (`icons_in_text`).
pub fn hotkey_words(hotkey: &str, platform: Platform) -> String {
    chord_words(&hotkey_label(hotkey, platform))
}
