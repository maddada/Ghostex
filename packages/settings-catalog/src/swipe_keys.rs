//! The keys held to get around by swiping or with a mouse wheel: three settings of the Hotkeys page
//! (its Swipe and scroll group). Each holds the modifier keys that must be down, as the hotkeys
//! store them (`alt+shift`), or `off`. The desktop, the GPUI web build, Settings, `ghostex settings`
//! and the Help files all read them here.
//!
//! CDXC:Hotkeys 2026-12-24 SEE-ALSO: what the keys do is apps/desktop/src/app/swipe_keys.rs (with the user's words); the group in Settings is apps/desktop/src/app/window/settings_modal/tabs/hotkeys/swipe.rs.

use crate::json::J;
use crate::rows::{option, row, section, Section, SettingOption};
use crate::{hotkey_label, Platform};

/// Moving around Flow: a swipe in any direction, or a mouse wheel from lane to lane.
pub const FLOW_KEY: &str = "flowSwipeKeys";
/// Moving along a Flow lane with a mouse wheel.
pub const FLOW_SIDEWAYS_KEY: &str = "flowSidewaysWheelKeys";
/// Going to the next or previous Space.
pub const SPACES_KEY: &str = "spaceSwipeKeys";

/// Every setting of the group, in the order it lists them.
pub const SETTING_KEYS: [&str; 3] = [FLOW_KEY, FLOW_SIDEWAYS_KEY, SPACES_KEY];

/// The Hotkeys page's section with these rows.
pub const SECTION_ID: &str = "swipeScroll";
pub const SECTION_TITLE: &str = "Swipe and scroll";

/// The value of a row that is switched off.
pub const OFF: &str = "off";

/// The modifier keys, in the order a value lists them.
const KEYS: [&str; 4] = ["cmd", "ctrl", "alt", "shift"];

/// Modifier keys that are down, all of them and no other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldKeys {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl HeldKeys {
    fn parse(value: &str) -> Option<HeldKeys> {
        let mut keys = HeldKeys::default();
        for name in value.split('+') {
            match name.trim() {
                "cmd" => keys.cmd = true,
                "ctrl" => keys.ctrl = true,
                "alt" => keys.alt = true,
                "shift" => keys.shift = true,
                _ => return None,
            }
        }
        Some(keys)
    }
}

/// What a saved `value` of `key` means on `platform`: the keys, or `None` when it is off. A value
/// that says nothing there (Command on Windows) reads as the default.
fn meaning(platform: Platform, key: &str, value: Option<&str>) -> Option<HeldKeys> {
    let read = |value: &str| match value {
        OFF => Some(None),
        value => HeldKeys::parse(value)
            .filter(|keys| !keys.cmd || platform == Platform::MacOs)
            .map(Some),
    };
    value
        .and_then(read)
        .or_else(|| {
            crate::availability::default_value_on(platform, key)
                .and_then(J::as_str)
                .and_then(read)
        })
        .flatten()
}

/// The keys to hold for `key`, or `None` when it is off. `read` gives a saved value as text.
pub fn held(
    platform: Platform,
    key: &str,
    read: impl Fn(&str) -> Option<String>,
) -> Option<HeldKeys> {
    meaning(platform, key, read(key).as_deref())
}

/// The value the row of `key` shows as chosen.
pub fn chosen(platform: Platform, key: &str, read: impl Fn(&str) -> Option<String>) -> String {
    held(platform, key, read).map_or_else(|| OFF.to_string(), value_of)
}

fn value_of(keys: HeldKeys) -> String {
    let down = [keys.cmd, keys.ctrl, keys.alt, keys.shift];
    KEYS.iter()
        .zip(down)
        .filter_map(|(name, down)| down.then_some(*name))
        .collect::<Vec<_>>()
        .join("+")
}

/// The other row that has the same keys as `value`, when `key` would take it; `None` for a key of
/// another setting. Rows for which `shown` is false (Flow or Spaces is off) do not count.
pub fn taken_by(
    platform: Platform,
    key: &str,
    value: &str,
    shown: impl Fn(&str) -> bool,
    read: impl Fn(&str) -> Option<String>,
) -> Option<&'static str> {
    let wanted = SETTING_KEYS
        .contains(&key)
        .then(|| meaning(platform, key, Some(value)))??;
    SETTING_KEYS
        .into_iter()
        .filter(|other| *other != key && shown(other))
        .find(|other| held(platform, other, &read) == Some(wanted))
}

/// Off, then every choice of keys, the fewest first.
pub fn options(platform: Platform) -> Vec<SettingOption> {
    let mut choices: Vec<HeldKeys> = (1..16u8)
        .map(|bits| HeldKeys {
            cmd: bits & 1 != 0,
            ctrl: bits & 2 != 0,
            alt: bits & 4 != 0,
            shift: bits & 8 != 0,
        })
        .filter(|keys| !keys.cmd || platform == Platform::MacOs)
        .collect();
    let rank = |keys: &HeldKeys| {
        let down = [keys.cmd, keys.ctrl, keys.alt, keys.shift];
        (
            down.iter().filter(|down| **down).count(),
            down.map(|down| !down),
        )
    };
    choices.sort_by_key(rank);
    std::iter::once(option("Off", OFF))
        .chain(choices.into_iter().map(|keys| {
            let value = value_of(keys);
            option(keys_label(&value, platform), value)
        }))
        .collect()
}

/// `⌥ Option` for one key on a Mac, where the sign alone is easy to miss; `⌥⇧` for several, and
/// `Alt+Shift` elsewhere.
pub fn keys_label(value: &str, platform: Platform) -> String {
    if platform != Platform::MacOs {
        // Not `hotkey_label`: it reads Ctrl beside Command as Alt, and there is no Command here.
        return value
            .split('+')
            .map(|key| match key {
                "ctrl" => "Ctrl",
                "alt" => "Alt",
                _ => "Shift",
            })
            .collect::<Vec<_>>()
            .join("+");
    }
    let name = match value {
        "cmd" => " Command",
        "ctrl" => " Control",
        "alt" => " Option",
        "shift" => " Shift",
        _ => "",
    };
    format!("{}{name}", hotkey_label(value, platform))
}

/// The group with its rows, each with its options, in the order of [`SETTING_KEYS`].
pub fn group(platform: Platform) -> Section {
    let options = options(platform);
    let rows = [
        (
            FLOW_KEY,
            "Move around Flow",
            "Hold these keys and swipe with two fingers to move between lanes and along them, whatever is under the pointer. A mouse wheel goes from lane to lane.",
        ),
        (
            FLOW_SIDEWAYS_KEY,
            "Move sideways with a mouse wheel",
            "Hold these keys and turn the mouse wheel to move along the lane in Flow.",
        ),
        (
            SPACES_KEY,
            "Go between Spaces",
            "Hold these keys and swipe sideways with two fingers, or turn the mouse wheel, to go to the next or previous Space from anywhere in the window. In Classic this does nothing over a web page.",
        ),
    ];
    let rows = rows.map(|(key, title, subtitle)| {
        row(key, title, subtitle).option_list(options.iter().cloned())
    });
    section(SECTION_ID, SECTION_TITLE, rows.into())
}

/// The title of a row, for a sentence about it.
pub fn title(key: &str) -> String {
    group(Platform::current())
        .settings
        .into_iter()
        .find(|row| row.key == key)
        .map(|row| row.title)
        .unwrap_or_default()
}
