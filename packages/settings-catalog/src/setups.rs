//! The Dark setup and the Light setup: every look setting is kept once for dark mode and once for
//! light mode, and which one shows is the Appearance choice (`sidebarTheme`: Dark, Light or Auto).
//!
//! CDXC:Theming 2026-12-03 DECISION:
//! User: "let's completely separate this into 2. light mode and dark mode ... basically i wanna work just on light and just on dark fully separate. some things shared between the 2 like font for ex but colors art and stuff like that need to be separate ... i dont wanna show light mode themes when i'm in dark mode configuration ... user can pick either to use dark or light mode (or auto) also separately from configuring these 2." On the Live page (Q5954 to Q5960) they picked: the setups split as the page's table had them, plus the active pane outline colour, the Animated background's speed and brightness and the glass blur and menu blur (Q5958); text strength stays shared. Most of the look was already kept twice (the window colour, theme colours, artwork, glass pictures, videos, animations and tints, terminal palette); `SETUP_SPLIT_KEYS` are the settings that were one value for both and now have a light-mode twin, the dark key keeping its old name. Transparency (`windowGlass`) is on or off in each setup: its old three values (Off, Dark only, Always) gain Light only. Existing users see nothing change (Q5959 "Nothing changes on screen"): `split_setups` copies every old single value into the light twin and turns Same as dark into the light-mode values it stood for, once, before anything reads the settings.
//! SEE-ALSO: apps/desktop/src/shared_settings/setups_split.rs (the one-time run), apps/desktop/src/app/window/settings_modal/tabs/theme/mod.rs (the page), apps/mobile/app/src/theme/setups.ts (the phone's copy of this list).

use serde_json::{Map, Value};

use crate::{default_value, J};

/// Look settings that were one value for both appearances and are now one per setup: the dark
/// key (its old name) and its light-mode twin.
pub const SETUP_SPLIT_KEYS: &[(&str, &str)] = &[
    ("themeSidebarContrast", "themeSidebarContrastLight"),
    ("themeWorkAreaContrast", "themeWorkAreaContrastLight"),
    ("windowArtDim", "windowArtDimLight"),
    ("windowArtBlur", "windowArtBlurLight"),
    ("windowArtStyle", "windowArtStyleLight"),
    ("windowArtMonochrome", "windowArtMonochromeLight"),
    ("windowGlassBlurRadius", "windowGlassBlurRadiusLight"),
    (
        "windowGlassMenuBlurRadius",
        "windowGlassMenuBlurRadiusLight",
    ),
    ("windowGlassLiveSpeed", "windowGlassLiveSpeedLight"),
    (
        "windowGlassLiveBrightness",
        "windowGlassLiveBrightnessLight",
    ),
    (
        "workspaceActivePaneBorderColor",
        "workspaceActivePaneBorderColorLight",
    ),
    ("terminalBackgroundMode", "terminalBackgroundModeLight"),
    ("workspaceBackgroundColor", "workspaceBackgroundColorLight"),
];

/// Look settings that were already kept apart for dark and light mode before the setups: the
/// dark key and the light key.
pub const SETUP_PAIRED_KEYS: &[(&str, &str)] = &[
    ("darkThemePreset", "lightThemePreset"),
    (
        "customSidebarTitlebarBackgroundTintColor",
        "customSidebarTitlebarLightBackgroundTintColor",
    ),
    (
        "customSidebarTitlebarBackgroundDarknessPercent",
        "customSidebarTitlebarLightBackgroundLightnessPercent",
    ),
    ("windowArt", "windowArtLight"),
    ("windowArtImage", "windowArtImageLight"),
    ("windowGlassImageDark", "windowGlassImageLight"),
    ("windowGlassVideoDark", "windowGlassVideoLight"),
    ("windowGlassLiveStyleDark", "windowGlassLiveStyleLight"),
    (
        "windowGlassSidebarOpacityDark",
        "windowGlassSidebarOpacityLight",
    ),
    (
        "windowGlassWorkAreaTintDark",
        "windowGlassWorkAreaTintLight",
    ),
    ("terminalGhosttyTheme", "terminalGhosttyLightTheme"),
];

/// Transparency on in dark mode only (the old Automatic, labelled Dark only).
pub const WINDOW_GLASS_DARK_ONLY: &str = "auto";
/// Transparency on in both setups.
pub const WINDOW_GLASS_BOTH: &str = "frosted";
/// Transparency off in both setups.
pub const WINDOW_GLASS_OFF: &str = "opaque";
/// Transparency on in light mode only (new with the setups).
pub const WINDOW_GLASS_LIGHT_ONLY: &str = "lightOnly";

/// The key `key` (a dark key of `SETUP_SPLIT_KEYS`) is saved under in the `light` setup; any other
/// key is the same in both.
pub fn setup_key(key: &str, light: bool) -> &str {
    if !light {
        return key;
    }
    SETUP_SPLIT_KEYS
        .iter()
        .find(|(dark, _)| *dark == key)
        .map_or(key, |(_, twin)| twin)
}

/// The dark key whose light-mode twin is `key`, when it is one.
pub fn split_dark_key(key: &str) -> Option<&'static str> {
    SETUP_SPLIT_KEYS
        .iter()
        .find(|(_, twin)| *twin == key)
        .map(|(dark, _)| *dark)
}

/// Whether `key` belongs to one setup only (a dark key or light key of either list), and which:
/// `Some(true)` for light mode, `Some(false)` for dark mode, `None` for a shared setting.
pub fn setup_of_key(key: &str) -> Option<bool> {
    for (dark, light) in SETUP_SPLIT_KEYS.iter().chain(SETUP_PAIRED_KEYS) {
        if key == *dark {
            return Some(false);
        }
        if key == *light {
            return Some(true);
        }
    }
    None
}

/// Whether Transparency `value` (a `windowGlass` value, or `None` for the platform default) lets
/// the desktop through in the `light` setup.
pub fn window_glass_on(value: Option<&str>, light: bool) -> bool {
    match value {
        Some(WINDOW_GLASS_BOTH) => true,
        Some(WINDOW_GLASS_OFF) => false,
        Some(WINDOW_GLASS_LIGHT_ONLY) => light,
        _ => !light,
    }
}

/// The `windowGlass` value for Transparency on in dark mode (`dark`) and in light mode (`light`).
pub fn window_glass_value(dark: bool, light: bool) -> &'static str {
    match (dark, light) {
        (true, true) => WINDOW_GLASS_BOTH,
        (true, false) => WINDOW_GLASS_DARK_ONLY,
        (false, true) => WINDOW_GLASS_LIGHT_ONLY,
        (false, false) => WINDOW_GLASS_OFF,
    }
}

/// `windowGlass` as saved in `object`, or the catalog default.
pub fn window_glass_saved(object: &Map<String, Value>) -> Option<String> {
    object
        .get("windowGlass")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            default_value("windowGlass")
                .and_then(J::as_str)
                .map(str::to_string)
        })
}

/// `windowGlass` after turning Transparency `on` or off in the `light` setup only.
pub fn window_glass_with(object: &Map<String, Value>, light: bool, on: bool) -> &'static str {
    let saved = window_glass_saved(object);
    let dark_on = window_glass_on(saved.as_deref(), false);
    let light_on = window_glass_on(saved.as_deref(), true);
    if light {
        window_glass_value(dark_on, on)
    } else {
        window_glass_value(on, light_on)
    }
}

/// What a theme made for the `light` setup changes, in that setup's keys: a split setting goes to
/// its light-mode twin and Transparency turns on or off in that setup only (a theme's `frosted` is
/// on and `opaque` off; `auto` is on in dark mode). `current` is the settings now, which the other
/// setup's Transparency is read from. The Appearance choice (`sidebarTheme`) passes through: the
/// `ghostex theme` verbs still switch to the theme's mode, while Settings, which lists only the
/// setup's own themes, leaves it out.
pub fn setup_changes(
    changes: &Map<String, Value>,
    light: bool,
    current: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in changes {
        if key == "windowGlass" {
            let on = window_glass_on(value.as_str(), light);
            out.insert(
                key.clone(),
                Value::String(window_glass_with(current, light, on).to_string()),
            );
            continue;
        }
        out.insert(setup_key(key, light).to_string(), value.clone());
    }
    out
}

/// Gives the settings of someone who had Ghostex before the setups the same look in both: every
/// setting of `SETUP_SPLIT_KEYS` they saved is copied into its light-mode twin (one never saved
/// takes the twin's default, which is the same), and Same as dark (`windowGlassSameForLightAndDark`)
/// turns into the light-mode picture, video, animation and tints it stood for, then off. A twin
/// already saved is left alone, so it runs safely again on an older computer's synced settings.
/// Returns whether it changed anything.
pub fn split_setups(settings: &mut Map<String, Value>) -> bool {
    let mut changed = false;
    for (dark, twin) in SETUP_SPLIT_KEYS {
        if settings.contains_key(*twin) {
            continue;
        }
        if let Some(value) = settings.get(*dark).cloned() {
            settings.insert((*twin).to_string(), value);
            changed = true;
        }
    }
    if crate::window_glass_same_for_light_and_dark(settings) {
        for (dark, light) in crate::WINDOW_GLASS_LIGHT_DARK_PAIRS {
            let value = settings.get(dark).cloned().or_else(|| {
                default_value(dark).map(|value| crate::ToJson::to_json(value).to_value())
            });
            match value {
                Some(value) => {
                    settings.insert(light.to_string(), value);
                }
                None => {
                    settings.remove(light);
                }
            }
        }
        settings.insert(
            "windowGlassSameForLightAndDark".to_string(),
            Value::Bool(false),
        );
        changed = true;
    }
    changed
}
