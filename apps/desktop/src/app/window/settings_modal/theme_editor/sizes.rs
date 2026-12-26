//! The window's sizes, icons and the names its rows are saved under.

use super::*;

/// Width and height of the compact floating Theme Editor window.
pub(crate) const THEME_EDITOR_WIDTH: f32 = 320.0;
pub(crate) const THEME_EDITOR_HEIGHT: f32 = 640.0;

pub(super) const HEADER_HEIGHT: f32 = 40.0;
pub(super) const FOOTER_HEIGHT: f32 = 38.0;
pub(super) const INITIAL_THEME_TILES: usize = 8;
pub(super) const DRAG_THRESHOLD: f32 = 3.0;

pub(super) const ICON_GRIP: &str = "modals/settings/grip-vertical.svg";
pub(super) const ICON_UNDO: &str = "modals/settings/arrow-back-up.svg";
pub(super) const ICON_CLOSE: &str = "modals/settings/x.svg";
pub(super) const ICON_SETTINGS: &str = "modals/settings/settings.svg";
pub(super) const ICON_CHEVRON_RIGHT: &str = "modals/settings/chevron-right.svg";
pub(super) const ICON_CHEVRON_DOWN: &str = "modals/settings/chevron-down.svg";
pub(super) const ICON_PLUS: &str = "modals/settings/plus.svg";
pub(super) const ICON_RESET: &str = "modals/settings/refresh.svg";

pub(super) const ACCENT_DOTS: [&str; 8] = [
    "#86d3f8", "#7cb8f7", "#d8664f", "#7ecdc5", "#a7c080", "#d8a657", "#d69bb5", "#bd93f9",
];

pub(super) const FINE_TUNE_ROLES: [(&str, &str); 12] = [
    ("userMessage", "Your messages"),
    ("chatBox", "Chat box"),
    ("surface", "Cards"),
    ("control", "Controls"),
    ("menu", "Menus"),
    ("text", "Text"),
    ("mutedText", "Grey text"),
    ("link", "Links"),
    ("border", "Borders"),
    ("success", "Success"),
    ("warning", "Warning"),
    ("danger", "Danger"),
];

pub(super) const THEME_ENDPOINT: &str = "/api/theme";
pub(super) const THEME_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) fn custom_tint_key(dark: bool) -> &'static str {
    if dark {
        "customSidebarTitlebarBackgroundTintColor"
    } else {
        "customSidebarTitlebarLightBackgroundTintColor"
    }
}

pub(super) fn role_picker_key(role: &str, light: bool) -> &'static str {
    use std::cell::RefCell;
    thread_local! {
        static KEYS: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new());
    }
    let mode = if light { "light" } else { "dark" };
    let key = format!("float-theme-role-{role}-{mode}");
    KEYS.with(|keys| {
        *keys
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| Box::leak(key.into_boxed_str()))
    })
}

pub(super) fn rgb_hex(hex: &str) -> gpui::Rgba {
    let clean = hex.trim().trim_start_matches('#');
    let parsed = u32::from_str_radix(clean, 16).unwrap_or(0x86d3f8);
    gpui::rgb(parsed)
}
