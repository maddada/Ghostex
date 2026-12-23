//! The voice apps on this computer and the shortcut each one really uses now, for the phone's
//! Voice buttons (`voiceShortcuts` in `/api/remoteScreenStatus`).
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

/// Where a shortcut's keys came from; the phone says so beside the shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum KeysSource {
    /// Read from the app's own saved setting.
    Setting,
    /// The app has nothing saved, so it uses its documented default.
    Default,
    /// Something is saved but its shape is unknown: the documented default stands in for it.
    Unreadable,
}

/// One button the phone shows for a voice app on this computer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VoiceShortcut {
    /// Stable id the phone matches its saved buttons against (`skydive`, `stop`).
    pub id: &'static str,
    /// The app the shortcut belongs to, for "Skydive's default".
    pub app: &'static str,
    pub label: &'static str,
    /// The phone's icon kind (`skydive`, `stop`).
    pub icon: &'static str,
    /// Key labels in press order, as the phone's `keys` command takes them.
    pub keys: Vec<String>,
    pub source: KeysSource,
}

/// A saved preference value, reduced to the shapes a shortcut can be stored in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PrefValue {
    Bool(bool),
    Int(i64),
    Text(String),
    Bytes(Vec<u8>),
    Array(Vec<PrefValue>),
    Map(Vec<(String, PrefValue)>),
    Other,
}

const SKYDIVE_BUNDLE_ID: &str = "com.openai.sky.dive";
const SKYDIVE_APP: &str = "Skydive";
/// Skydive's own setting keys, the only ones this module reads.
const SKYDIVE_OPEN_KEY: &str = "skydive.launcherShortcut";
const SKYDIVE_STOP_KEY: &str = "skydive.stopShortcut";
/// macOS System Settings › Keyboard › Dictation shortcut (`com.apple.symbolichotkeys`, id 164)
/// and master switch (`com.apple.assistant.support`, `"Dictation Enabled"`).
const SYMBOLIC_HOTKEYS_DOMAIN: &str = "com.apple.symbolichotkeys";
const SYMBOLIC_HOTKEYS_KEY: &str = "AppleSymbolicHotKeys";
const MACOS_DICTATION_HOTKEY_ID: &str = "164";
const ASSISTANT_SUPPORT_DOMAIN: &str = "com.apple.assistant.support";
const DICTATION_ENABLED_KEY: &str = "Dictation Enabled";

/// IOKit device-dependent modifier masks (`IOKit/hidsystem/IOLLEvent.h`) stored in the low word
/// of `AppleSymbolicHotKeys["164"]` `type = "modifier"` parameters to tell left and right keys apart.
const NX_DEVICELCTLKEYMASK: i64 = 0x0001;
const NX_DEVICELCMDKEYMASK: i64 = 0x0008;
const NX_DEVICERCMDKEYMASK: i64 = 0x0010;
const NX_DEVICELALTKEYMASK: i64 = 0x0020;
const NX_DEVICERALTKEYMASK: i64 = 0x0040;
const NX_DEVICERCTLKEYMASK: i64 = 0x2000;

/// How long one reading answers status polls (each open viewer polls every 3 s).
const FRESH_FOR: Duration = Duration::from_secs(2);

struct Cache {
    read_at: Option<Instant>,
    shortcuts: Option<Vec<VoiceShortcut>>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    read_at: None,
    shortcuts: None,
});

/// Reads the voice apps again when the last reading is older than two seconds. Blocking (it
/// reads preferences and app bundles): call it from `spawn_blocking`.
pub(crate) fn refresh() {
    let stale = CACHE
        .lock()
        .ok()
        .map(|cache| cache.read_at.is_none_or(|at| at.elapsed() >= FRESH_FOR))
        .unwrap_or(false);
    if !stale {
        return;
    }
    let shortcuts = read_now();
    if let Ok(mut cache) = CACHE.lock() {
        cache.read_at = Some(Instant::now());
        cache.shortcuts = shortcuts;
    }
}

/// The last reading: `None` where Ghostex does not read voice apps (the phone keeps its own
/// defaults), an empty list when this computer has none of them.
pub(crate) fn cached() -> Option<Vec<VoiceShortcut>> {
    CACHE.lock().ok().and_then(|cache| cache.shortcuts.clone())
}

#[cfg(target_os = "macos")]
fn read_now() -> Option<Vec<VoiceShortcut>> {
    let installed = mac::skydive_installed();
    let (open, stop) = if installed {
        (
            mac::read_pref(SKYDIVE_BUNDLE_ID, SKYDIVE_OPEN_KEY),
            mac::read_pref(SKYDIVE_BUNDLE_ID, SKYDIVE_STOP_KEY),
        )
    } else {
        (None, None)
    };
    let dictation_enabled = mac::read_pref(ASSISTANT_SUPPORT_DOMAIN, DICTATION_ENABLED_KEY);
    let symbolic = mac::read_pref(SYMBOLIC_HOTKEYS_DOMAIN, SYMBOLIC_HOTKEYS_KEY);
    let mut list = skydive_shortcuts(installed, open.as_ref(), stop.as_ref());
    if let Some(dictation) = apple_dictation_shortcut(dictation_enabled.as_ref(), symbolic.as_ref())
    {
        list.push(dictation);
    }
    Some(list)
}

#[cfg(not(target_os = "macos"))]
fn read_now() -> Option<Vec<VoiceShortcut>> {
    None
}

/// Skydive's two buttons from its saved settings.
///
/// CDXC:RemoteScreen 2026-12-22 DECISION: The computer tells the phone which voice apps it has and the shortcut each one uses now: changed on the Mac, the phone follows; not installed, no button; not readable, the app's documented default, marked as such and never claimed as read; a shortcut edited on the phone stays customized (the phone's `micShortcutsModel.ts`).
///
/// CDXC:RemoteScreen 2026-12-22 WHY: Skydive keeps its shortcuts itself, in its own preferences (`com.openai.sky.dive`, keys `skydive.launcherShortcut` and `skydive.stopShortcut`); the "Open Skydive" row in ChatGPT's settings shows Skydive's own `launcherShortcut` setting, and `~/.codex/keybindings.json` holds none of Skydive's settings. Nothing is saved until the user picks another shortcut, so a missing key means the documented default: Control Space to open, Escape twice within a second to stop (help.openai.com/en/articles/20001745). A saved value has the `keyCode` and `modifiers` fields of Skydive's `GlobalShortcut`; how it is encoded was not seen on a real Mac, so every encoding read here is tested and anything else counts as unreadable.
fn skydive_shortcuts(
    installed: bool,
    open: Option<&PrefValue>,
    stop: Option<&PrefValue>,
) -> Vec<VoiceShortcut> {
    if !installed {
        return Vec::new();
    }
    let (open_keys, open_source) = keys_or_default(open, &["⌃", "Space"]);
    let (stop_keys, stop_source) = keys_or_default(stop, &["Esc", "Esc"]);
    vec![
        VoiceShortcut {
            id: "skydive",
            app: SKYDIVE_APP,
            label: "Skydive",
            icon: "skydive",
            keys: open_keys,
            source: open_source,
        },
        VoiceShortcut {
            id: "stop",
            app: SKYDIVE_APP,
            label: "Stop",
            icon: "stop",
            keys: stop_keys,
            source: stop_source,
        },
    ]
}

/// Apple Dictation's button from `com.apple.assistant.support` (`"Dictation Enabled"`) and
/// `com.apple.symbolichotkeys` (`AppleSymbolicHotKeys["164"]`), only when Dictation is on and its
/// shortcut is enabled and bound to a shortcut a posted `CGEvent` can actually trigger.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: macOS stores the Dictation master toggle in
/// `com.apple.assistant.support` `"Dictation Enabled"` (a stale `AppleSymbolicHotKeys["164"]` entry
/// can stay `enabled = true` after Dictation is switched off) and the shortcut itself in
/// `AppleSymbolicHotKeys["164"]` (`enabled`, `value.type` = `"standard"` or `"modifier"`,
/// `value.parameters`). When Dictation is off, `164` is disabled, or Dictation uses macOS's
/// "Press Globe key to" setting (`com.apple.HIToolbox` `AppleFnUsageType = 3`), we emit no button:
/// WindowServer reads `AppleFnUsageType` from hardware HID below user-space `CGEventTap`s, so a
/// posted `fn` event cannot start Apple's Globe-key action (only third-party `CGEventTap`/`NSEvent`
/// dictation apps such as Raycast, Wispr Flow, and Superwhisper react to posted `fn`). For
/// `"modifier"` double-tap presets, right-only device bits (`NX_DEVICERCMDKEYMASK` = `0x0010`,
/// `NX_DEVICERCTLKEYMASK` = `0x2000`, `NX_DEVICERALTKEYMASK` = `0x0040`) are preserved as
/// `"Right ⌘"` / `"Right ⌃"` / `"Right ⌥"` so the phone sends the matching right keysym
/// (`Super_R` / `Control_R` / `Alt_R` -> `kVK_RightCommand` 54, etc.).
fn apple_dictation_shortcut(
    dictation_enabled: Option<&PrefValue>,
    symbolic_hotkeys: Option<&PrefValue>,
) -> Option<VoiceShortcut> {
    let dictation_on = match dictation_enabled {
        Some(PrefValue::Bool(b)) => *b,
        Some(PrefValue::Int(n)) => *n != 0,
        _ => false,
    };
    if !dictation_on {
        return None;
    }
    let PrefValue::Map(all) = symbolic_hotkeys? else {
        return None;
    };
    let PrefValue::Map(entry) = map_get(all, MACOS_DICTATION_HOTKEY_ID)? else {
        return None;
    };
    let enabled = match map_get(entry, "enabled") {
        Some(PrefValue::Bool(b)) => *b,
        Some(PrefValue::Int(n)) => *n != 0,
        _ => false,
    };
    if !enabled {
        return None;
    }
    let PrefValue::Map(value) = map_get(entry, "value")? else {
        return None;
    };
    let PrefValue::Text(kind) = map_get(value, "type")? else {
        return None;
    };
    let PrefValue::Array(params) = map_get(value, "parameters")? else {
        return None;
    };
    let keys = match kind.as_str() {
        "standard" => {
            let PrefValue::Int(key_code) = params.get(1)? else {
                return None;
            };
            let PrefValue::Int(modifiers) = params.get(2)? else {
                return None;
            };
            // 0xFFFF (65535) is macOS's unset placeholder when no key is assigned.
            if *key_code < 0 || *key_code == 65535 {
                return None;
            }
            keys_for(*key_code, *modifiers)?
        }
        "modifier" => {
            let PrefValue::Int(mask) = params.first()? else {
                return None;
            };
            if *mask <= 0 {
                return None;
            }
            // Control twice (1 << 18), Command twice (1 << 20), or Option twice (1 << 19),
            // preserving right-only device masks (`0x2000`, `0x0010`, `0x0040`).
            // SecondaryFn (1 << 23) is skipped because Apple's hardware Globe-key dictation path
            // runs below user-space CGEventPost.
            let label = if (mask & (1 << 18)) != 0 {
                if (mask & NX_DEVICERCTLKEYMASK) != 0 && (mask & NX_DEVICELCTLKEYMASK) == 0 {
                    "Right ⌃"
                } else {
                    "⌃"
                }
            } else if (mask & (1 << 20)) != 0 {
                if (mask & NX_DEVICERCMDKEYMASK) != 0 && (mask & NX_DEVICELCMDKEYMASK) == 0 {
                    "Right ⌘"
                } else {
                    "⌘"
                }
            } else if (mask & (1 << 19)) != 0 {
                if (mask & NX_DEVICERALTKEYMASK) != 0 && (mask & NX_DEVICELALTKEYMASK) == 0 {
                    "Right ⌥"
                } else {
                    "⌥"
                }
            } else {
                return None;
            };
            vec![label.to_string(), label.to_string()]
        }
        _ => return None,
    };
    Some(VoiceShortcut {
        id: "dictation",
        app: "macOS",
        label: "Dictation",
        icon: "dictation",
        keys,
        source: KeysSource::Setting,
    })
}

fn map_get<'a>(entries: &'a [(String, PrefValue)], name: &str) -> Option<&'a PrefValue> {
    entries.iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

fn keys_or_default(saved: Option<&PrefValue>, default: &[&str]) -> (Vec<String>, KeysSource) {
    let documented = || default.iter().map(|key| (*key).to_string()).collect();
    match saved {
        None => (documented(), KeysSource::Default),
        Some(value) => match keys_from_saved(value) {
            Some(keys) => (keys, KeysSource::Setting),
            None => (documented(), KeysSource::Unreadable),
        },
    }
}

/// Key labels for a saved `{keyCode, modifiers}` (a dictionary, or JSON in text or data), or
/// `None` for any other shape or a key the phone cannot press.
fn keys_from_saved(value: &PrefValue) -> Option<Vec<String>> {
    match value {
        PrefValue::Map(entries) => {
            let field = |names: &[&str]| {
                entries
                    .iter()
                    .find(|(name, _)| names.contains(&name.as_str()))
                    .map(|(_, value)| value)
            };
            let key_code = match field(&["keyCode", "carbonKeyCode"])? {
                PrefValue::Int(code) => *code,
                _ => return None,
            };
            let modifiers = match field(&["modifiers", "carbonModifiers"]) {
                None => 0,
                Some(PrefValue::Int(flags)) => *flags,
                Some(_) => return None,
            };
            keys_for(key_code, modifiers)
        }
        PrefValue::Text(text) => keys_from_json(text.as_bytes()),
        PrefValue::Bytes(bytes) => keys_from_json(bytes),
        PrefValue::Bool(_) | PrefValue::Int(_) | PrefValue::Array(_) | PrefValue::Other => None,
    }
}

fn keys_from_json(bytes: &[u8]) -> Option<Vec<String>> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let object = json.as_object()?;
    let key_code = object
        .get("keyCode")
        .or_else(|| object.get("carbonKeyCode"))?
        .as_i64()?;
    let modifiers = match object
        .get("modifiers")
        .or_else(|| object.get("carbonModifiers"))
    {
        None => 0,
        Some(flags) => flags.as_i64()?,
    };
    keys_for(key_code, modifiers)
}

/// Whether macOS automatically sets `NSEventModifierFlagFunction` (`1 << 23`) on this virtual key
/// code without the user pressing `fn`: F1–F20, Help, Home, Page Up, Forward Delete, End, Page Down,
/// the four arrow keys, and `kVK_Function` itself (`developer.apple.com/documentation/appkit/nsevent/modifierflags-swift.struct/function`
/// and `HIToolbox/Events.h`).
fn is_implicit_function_flag_key(key_code: i64) -> bool {
    matches!(
        key_code,
        63  // kVK_Function
        | 64  // kVK_F17
        | 79  // kVK_F18
        | 80  // kVK_F19
        | 90  // kVK_F20
        | 96  // kVK_F5
        | 97  // kVK_F6
        | 98  // kVK_F7
        | 99  // kVK_F3
        | 100 // kVK_F8
        | 101 // kVK_F9
        | 103 // kVK_F11
        | 105 // kVK_F13
        | 106 // kVK_F16
        | 107 // kVK_F14
        | 109 // kVK_F10
        | 111 // kVK_F12
        | 113 // kVK_F15
        | 114 // kVK_Help
        | 115 // kVK_Home
        | 116 // kVK_PageUp
        | 117 // kVK_ForwardDelete (Del)
        | 118 // kVK_F4
        | 119 // kVK_End
        | 120 // kVK_F2
        | 121 // kVK_PageDown
        | 122 // kVK_F1
        | 123 // kVK_LeftArrow
        | 124 // kVK_RightArrow
        | 125 // kVK_DownArrow
        | 126 // kVK_UpArrow
    )
}

/// Modifier labels in the Mac's order (fn ⌃ ⌥ ⇧ ⌘), then the key.
fn keys_for(key_code: i64, modifiers: i64) -> Option<Vec<String>> {
    if modifiers < 0 {
        return None;
    }
    // CGEventFlags and NSEvent flags keep modifiers above bit 16; Carbon keeps them in its low
    // word (controlKey 0x1000, optionKey 0x800, shiftKey 0x200, cmdKey 0x100).
    let (control, option, shift, command, function) = if modifiers & !0xFFFF != 0 {
        (1 << 18, 1 << 19, 1 << 17, 1 << 20, 1 << 23)
    } else {
        (0x1000, 0x0800, 0x0200, 0x0100, 0)
    };
    let mut keys = Vec::new();
    // Do not emit "fn" for keys that carry NSEventModifierFlagFunction implicitly (F1–F20, arrows,
    // Forward Delete, Home, End, Page Up, Page Down, Help, and kVK_Function itself).
    if function != 0 && modifiers & function != 0 && !is_implicit_function_flag_key(key_code) {
        keys.push("fn".to_string());
    }
    for (bit, label) in [(control, "⌃"), (option, "⌥"), (shift, "⇧"), (command, "⌘")] {
        if modifiers & bit != 0 {
            keys.push(label.to_string());
        }
    }
    keys.push(key_label(key_code)?.to_string());
    Some(keys)
}

/// The phone's label for a Mac virtual key code (`kVK_*`, US layout positions).
fn key_label(key_code: i64) -> Option<&'static str> {
    Some(match key_code {
        0 => "A",
        1 => "S",
        2 => "D",
        3 => "F",
        4 => "H",
        5 => "G",
        6 => "Z",
        7 => "X",
        8 => "C",
        9 => "V",
        11 => "B",
        12 => "Q",
        13 => "W",
        14 => "E",
        15 => "R",
        16 => "Y",
        17 => "T",
        18 => "1",
        19 => "2",
        20 => "3",
        21 => "4",
        22 => "6",
        23 => "5",
        24 => "=",
        25 => "9",
        26 => "7",
        27 => "-",
        28 => "8",
        29 => "0",
        30 => "]",
        31 => "O",
        32 => "U",
        33 => "[",
        34 => "I",
        35 => "P",
        36 => "Return",
        37 => "L",
        38 => "J",
        39 => "'",
        40 => "K",
        41 => ";",
        42 => "\\",
        43 => ",",
        44 => "/",
        45 => "N",
        46 => "M",
        47 => ".",
        48 => "Tab",
        49 => "Space",
        50 => "`",
        51 => "Backspace",
        53 => "Esc",
        63 => "fn",
        117 => "Del",
        122 => "F1",
        120 => "F2",
        99 => "F3",
        118 => "F4",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        100 => "F8",
        101 => "F9",
        109 => "F10",
        103 => "F11",
        111 => "F12",
        105 => "F13",
        107 => "F14",
        113 => "F15",
        106 => "F16",
        64 => "F17",
        79 => "F18",
        80 => "F19",
        90 => "F20",
        123 => "←",
        124 => "→",
        125 => "↓",
        126 => "↑",
        _ => return None,
    })
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::path::PathBuf;

    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::CFData;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::propertylist::{create_with_data, kCFPropertyListImmutable};
    use core_foundation::string::CFString;
    use core_foundation_sys::preferences::{
        CFPreferencesAppSynchronize, CFPreferencesCopyAppValue,
    };

    use super::{PrefValue, SKYDIVE_BUNDLE_ID};

    /// Nested values deeper than this are not a shortcut.
    const MAX_DEPTH: usize = 4;

    /// Whether Skydive is on this Mac: it ships inside the ChatGPT app.
    pub(super) fn skydive_installed() -> bool {
        let mut places = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            places.push(PathBuf::from(home).join("Applications"));
        }
        places.iter().any(|place| {
            let info = place.join("ChatGPT.app/Contents/Resources/Skydive.app/Contents/Info.plist");
            bundle_id(&info).as_deref() == Some(SKYDIVE_BUNDLE_ID)
        })
    }

    fn bundle_id(info_plist: &std::path::Path) -> Option<String> {
        let bytes = std::fs::read(info_plist).ok()?;
        match property_list_from_bytes(&bytes, 0)? {
            PrefValue::Map(entries) => entries.into_iter().find_map(|(name, value)| match value {
                PrefValue::Text(id) if name == "CFBundleIdentifier" => Some(id),
                _ => None,
            }),
            _ => None,
        }
    }

    /// One key of another app's preferences, through `cfprefsd` (current even before the app
    /// writes its file). Nothing else of that domain is read.
    pub(super) fn read_pref(domain: &str, key: &str) -> Option<PrefValue> {
        let domain = CFString::new(domain);
        let key = CFString::new(key);
        // SAFETY: both strings live across the calls; the copied value is owned (create rule).
        let raw = unsafe {
            CFPreferencesAppSynchronize(domain.as_concrete_TypeRef());
            CFPreferencesCopyAppValue(key.as_concrete_TypeRef(), domain.as_concrete_TypeRef())
        };
        if raw.is_null() {
            return None;
        }
        // SAFETY: a non-null copy returned by CFPreferencesCopyAppValue, released on drop.
        let value = unsafe { CFType::wrap_under_create_rule(raw) };
        Some(convert(&value, 0))
    }

    fn property_list_from_bytes(bytes: &[u8], depth: usize) -> Option<PrefValue> {
        let data = CFData::from_buffer(bytes);
        let (raw, _format) = create_with_data(data, kCFPropertyListImmutable).ok()?;
        // SAFETY: CFPropertyListCreateWithData returned an owned, non-null list.
        let value = unsafe { CFType::wrap_under_create_rule(raw) };
        Some(convert(&value, depth))
    }

    fn convert(value: &CFType, depth: usize) -> PrefValue {
        if depth > MAX_DEPTH {
            return PrefValue::Other;
        }
        if let Some(boolean) = value.downcast::<CFBoolean>() {
            return PrefValue::Bool(bool::from(boolean));
        }
        if let Some(number) = value.downcast::<CFNumber>() {
            return number.to_i64().map_or(PrefValue::Other, PrefValue::Int);
        }
        if let Some(text) = value.downcast::<CFString>() {
            return PrefValue::Text(text.to_string());
        }
        if let Some(array) = value.downcast::<CFArray<*const c_void>>() {
            let mut items = Vec::with_capacity(array.len() as usize);
            for item in array.iter() {
                // SAFETY: the array keeps its items alive while it lives; get rule retains each item.
                let wrapped = unsafe { CFType::wrap_under_get_rule(*item as *const _) };
                items.push(convert(&wrapped, depth + 1));
            }
            return PrefValue::Array(items);
        }
        if let Some(data) = value.downcast::<CFData>() {
            let bytes = data.bytes();
            // A Codable value saved with PropertyListEncoder is itself a binary property list.
            if bytes.starts_with(b"bplist") {
                return property_list_from_bytes(bytes, depth + 1).unwrap_or(PrefValue::Other);
            }
            return PrefValue::Bytes(bytes.to_vec());
        }
        if let Some(dictionary) = value.downcast::<CFDictionary<*const c_void, *const c_void>>() {
            let (keys, values) = dictionary.get_keys_and_values();
            let mut entries = Vec::with_capacity(keys.len());
            for (key, item) in keys.into_iter().zip(values) {
                // SAFETY: the dictionary keeps its keys and values alive while it lives; the
                // get rule retains each one for the wrapper.
                let (key, item) = unsafe {
                    (
                        CFType::wrap_under_get_rule(key as *const _),
                        CFType::wrap_under_get_rule(item as *const _),
                    )
                };
                if let Some(name) = key.downcast::<CFString>() {
                    entries.push((name.to_string(), convert(&item, depth + 1)));
                }
            }
            return PrefValue::Map(entries);
        }
        PrefValue::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|key| (*key).to_string()).collect()
    }

    fn map(entries: &[(&str, i64)]) -> PrefValue {
        PrefValue::Map(
            entries
                .iter()
                .map(|(name, value)| ((*name).to_string(), PrefValue::Int(*value)))
                .collect(),
        )
    }

    #[test]
    fn no_skydive_no_buttons() {
        assert!(skydive_shortcuts(false, None, None).is_empty());
    }

    #[test]
    fn nothing_saved_means_the_documented_default() {
        let list = skydive_shortcuts(true, None, None);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "skydive");
        assert_eq!(list[0].keys, keys(&["⌃", "Space"]));
        assert_eq!(list[0].source, KeysSource::Default);
        assert_eq!(list[1].id, "stop");
        assert_eq!(list[1].keys, keys(&["Esc", "Esc"]));
        assert_eq!(list[1].source, KeysSource::Default);
    }

    #[test]
    fn a_saved_shortcut_is_read_in_every_known_encoding() {
        // Option Space as CGEventFlags (alternate = 1 << 19).
        let flags = map(&[("keyCode", 49), ("modifiers", 1 << 19)]);
        // Control Shift D in Carbon modifiers (controlKey | shiftKey).
        let carbon = map(&[("carbonKeyCode", 2), ("carbonModifiers", 0x1000 | 0x0200)]);
        // Option Command Space: (1 << 19) | (1 << 20).
        let json_data = PrefValue::Bytes(br#"{"keyCode":49,"modifiers":1572864}"#.to_vec());
        let json_text = PrefValue::Text(r#"{"carbonKeyCode":53,"carbonModifiers":0}"#.into());
        // Fn + F and bare Fn / Globe (kVK_Function = 63).
        let fn_chord = map(&[("keyCode", 3), ("modifiers", 1 << 23)]);
        let bare_fn = map(&[("keyCode", 63), ("modifiers", 1 << 23)]);
        for (value, expected) in [
            (flags, keys(&["⌥", "Space"])),
            (carbon, keys(&["⌃", "⇧", "D"])),
            (json_data, keys(&["⌥", "⌘", "Space"])),
            (json_text, keys(&["Esc"])),
            (fn_chord, keys(&["fn", "F"])),
            (bare_fn, keys(&["fn"])),
        ] {
            let list = skydive_shortcuts(true, Some(&value), None);
            assert_eq!(list[0].keys, expected, "{value:?}");
            assert_eq!(list[0].source, KeysSource::Setting);
        }
    }

    #[test]
    fn an_unknown_shape_shows_the_default_marked_unreadable() {
        for value in [
            PrefValue::Text("control-space".into()),
            PrefValue::Bytes(vec![0, 1, 2]),
            PrefValue::Int(49),
            map(&[("keyCode", 999)]),
            map(&[("keyCode", 3), ("modifiers", -1)]),
        ] {
            let list = skydive_shortcuts(true, None, Some(&value));
            assert_eq!(list[1].keys, keys(&["Esc", "Esc"]), "{value:?}");
            assert_eq!(list[1].source, KeysSource::Unreadable, "{value:?}");
            assert_eq!(list[0].source, KeysSource::Default);
        }
    }

    /// Reads this computer's real voice apps (only Skydive's two shortcut keys) and prints what
    /// the phone would get: `cargo test --lib -- --ignored voice_shortcuts::tests::reads_this_computer --nocapture`.
    #[test]
    #[ignore]
    fn reads_this_computer() {
        refresh();
        println!(
            "voiceShortcuts = {}",
            serde_json::to_string(&cached()).unwrap()
        );
    }

    #[test]
    fn apple_dictation_reads_symbolic_hotkey_164_when_enabled_and_postable() {
        let on = PrefValue::Bool(true);
        let off = PrefValue::Bool(false);
        let entry = |enabled: bool, kind: &str, params: Vec<i64>| {
            PrefValue::Map(vec![(
                "164".to_string(),
                PrefValue::Map(vec![
                    ("enabled".to_string(), PrefValue::Bool(enabled)),
                    (
                        "value".to_string(),
                        PrefValue::Map(vec![
                            ("type".to_string(), PrefValue::Text(kind.to_string())),
                            (
                                "parameters".to_string(),
                                PrefValue::Array(params.into_iter().map(PrefValue::Int).collect()),
                            ),
                        ]),
                    ),
                ]),
            )])
        };

        // Dictation master toggle off or missing -> no button even if stale 164 is still enabled.
        assert!(apple_dictation_shortcut(
            Some(&off),
            Some(&entry(true, "standard", vec![65535, 96, 8388608]))
        )
        .is_none());
        assert!(apple_dictation_shortcut(
            Some(&PrefValue::Int(0)),
            Some(&entry(true, "standard", vec![65535, 96, 8388608]))
        )
        .is_none());
        assert!(apple_dictation_shortcut(
            None,
            Some(&entry(true, "standard", vec![65535, 96, 8388608]))
        )
        .is_none());

        // Disabled (like this Mac's real 164: enabled=false, [65535, 65535, 0]) -> no button.
        assert!(apple_dictation_shortcut(
            Some(&on),
            Some(&entry(false, "standard", vec![65535, 65535, 0]))
        )
        .is_none());
        // Enabled standard placeholder 65535 -> no button.
        assert!(apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "standard", vec![65535, 65535, 0]))
        )
        .is_none());
        // Enabled standard F5 with macOS's real implicit function flag (8388608 = 1<<23) -> ["F5"].
        let f5 = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "standard", vec![65535, 96, 8388608])),
        )
        .unwrap();
        assert_eq!(f5.id, "dictation");
        assert_eq!(f5.app, "macOS");
        assert_eq!(f5.keys, keys(&["F5"]));
        assert_eq!(f5.source, KeysSource::Setting);
        // Enabled modifier Control twice -> ["⌃", "⌃"].
        let ctrl2 =
            apple_dictation_shortcut(Some(&on), Some(&entry(true, "modifier", vec![1 << 18, 0])))
                .unwrap();
        assert_eq!(ctrl2.keys, keys(&["⌃", "⌃"]));
        // Enabled modifier Left Command twice (0x00100008) or Either Command twice (0x00100000) -> ["⌘", "⌘"].
        let cmd_left = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "modifier", vec![0x0010_0008, 0])),
        )
        .unwrap();
        assert_eq!(cmd_left.keys, keys(&["⌘", "⌘"]));
        let cmd_any = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "modifier", vec![0x0010_0000, 0])),
        )
        .unwrap();
        assert_eq!(cmd_any.keys, keys(&["⌘", "⌘"]));
        // Enabled modifier Right Command / Control / Option twice -> right-side labels.
        let cmd_right = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "modifier", vec![0x0010_0010, 0])),
        )
        .unwrap();
        assert_eq!(cmd_right.keys, keys(&["Right ⌘", "Right ⌘"]));
        let ctrl_right = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "modifier", vec![0x0004_2000, 0])),
        )
        .unwrap();
        assert_eq!(ctrl_right.keys, keys(&["Right ⌃", "Right ⌃"]));
        let opt_right = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "modifier", vec![0x0008_0040, 0])),
        )
        .unwrap();
        assert_eq!(opt_right.keys, keys(&["Right ⌥", "Right ⌥"]));
        // SecondaryFn (1 << 23) is skipped because Apple's Globe dictation runs below event taps.
        assert!(apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "modifier", vec![1 << 23, 0]))
        )
        .is_none());
    }

    #[test]
    fn real_macos_plist_shapes_strip_implicit_function_bit_and_preserve_right_modifiers() {
        let on = PrefValue::Bool(true);
        let entry = |enabled: bool, kind: &str, params: Vec<i64>| {
            PrefValue::Map(vec![(
                "164".to_string(),
                PrefValue::Map(vec![
                    ("enabled".to_string(), PrefValue::Bool(enabled)),
                    (
                        "value".to_string(),
                        PrefValue::Map(vec![
                            ("type".to_string(), PrefValue::Text(kind.to_string())),
                            (
                                "parameters".to_string(),
                                PrefValue::Array(params.into_iter().map(PrefValue::Int).collect()),
                            ),
                        ]),
                    ),
                ]),
            )])
        };

        // Real entries copied verbatim from this Mac's ~/Library/Preferences/com.apple.symbolichotkeys.plist:
        // id=59 (Cmd+F5): [65535, 96, 9437184] where 9437184 = (1<<23) | (1<<20).
        let cmd_f5 = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "standard", vec![65535, 96, 9437184])),
        )
        .unwrap();
        assert_eq!(cmd_f5.keys, keys(&["⌘", "F5"]));
        // Plain F5 with macOS's automatic NSEventModifierFlagFunction (8388608 = 1<<23):
        let f5_real = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "standard", vec![65535, 96, 8388608])),
        )
        .unwrap();
        assert_eq!(f5_real.keys, keys(&["F5"]));
        // id=79 (Ctrl+Left): [65535, 123, 8650752] where 8650752 = (1<<23) | (1<<18).
        let ctrl_left = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "standard", vec![65535, 123, 8650752])),
        )
        .unwrap();
        assert_eq!(ctrl_left.keys, keys(&["⌃", "←"]));
        // id=80 (Ctrl+Shift+Left): [65535, 123, 8781824] where 8781824 = (1<<23) | (1<<18) | (1<<17).
        let ctrl_shift_left = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "standard", vec![65535, 123, 8781824])),
        )
        .unwrap();
        assert_eq!(ctrl_shift_left.keys, keys(&["⌃", "⇧", "←"]));
        // id=81 (Ctrl+Right): [65535, 124, 8650752], id=82 (Ctrl+Shift+Right): [65535, 124, 8781824].
        assert_eq!(keys_for(124, 8650752).unwrap(), keys(&["⌃", "→"]));
        assert_eq!(keys_for(124, 8781824).unwrap(), keys(&["⌃", "⇧", "→"]));
        // Del (kVK_ForwardDelete = 117) with automatic 1<<23:
        assert_eq!(keys_for(117, 1 << 23).unwrap(), keys(&["Del"]));
        // Whole Apple NSEvent.ModifierFlags.function range (F1..F20, Help, Home, PageUp,
        // ForwardDelete, End, PageDown, Arrows, Function) suppresses implicit "fn",
        // while ordinary letter keys (e.g. F=3, A=0, Space=49) keep real "fn" chords.
        for code in [
            63, 122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79,
            80, 90, 114, 115, 116, 117, 119, 121, 123, 124, 125, 126,
        ] {
            assert!(
                is_implicit_function_flag_key(code),
                "expected function key {code}"
            );
        }
        for code in [0, 3, 49, 51, 53] {
            assert!(
                !is_implicit_function_flag_key(code),
                "unexpected function key {code}"
            );
        }
        assert_eq!(keys_for(3, 1 << 23).unwrap(), keys(&["fn", "F"]));
        // Real Press Right Command Key Twice (kCGEventFlagMaskCommand | NX_DEVICERCMDKEYMASK = 0x00100010):
        let right_cmd = apple_dictation_shortcut(
            Some(&on),
            Some(&entry(true, "modifier", vec![0x0010_0010, 0])),
        )
        .unwrap();
        assert_eq!(right_cmd.keys, keys(&["Right ⌘", "Right ⌘"]));
    }

    #[test]
    fn the_wire_names_are_camel_case() {
        let json = serde_json::to_value(skydive_shortcuts(true, None, None)).unwrap();
        assert_eq!(json[0]["source"], "default");
        assert_eq!(json[0]["app"], "Skydive");
        assert_eq!(json[1]["keys"], serde_json::json!(["Esc", "Esc"]));
    }
}
