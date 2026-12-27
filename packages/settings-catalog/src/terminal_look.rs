//! The terminal settings that are part of the app's look. Their rows left the Interface pages for
//! Settings > Terminal on 2026-12-27 (CDXC:Settings in general/terminal.rs), so what used to take
//! every row of an Interface page (a saved theme, `ghostex theme`, Appearance in Sync) takes these
//! as well and carries exactly what it did before.
//!
//! CDXC:Theming 2026-12-27 SEE-ALSO: a saved theme: apps/desktop/src/app/window/settings_modal/tabs/theme/user_themes.rs (`theme_keys`) and server/src/theme/endpoint.rs (`save_current_theme`); `ghostex theme`: server/src/theme/look.rs; Sync: packages/gx-core/src/settings_sync/settings_keys.rs.

/// What a theme sets of the terminal: its theme, palettes and background.
pub const TERMINAL_THEME_KEYS: &[&str] = &[
    "terminalColorScheme",
    "terminalGhosttyTheme",
    "terminalGhosttyLightTheme",
    "terminalBackgroundMode",
    "terminalBackgroundModeLight",
    "workspaceBackgroundColor",
    "workspaceBackgroundColorLight",
    "terminalBackgroundOpacity",
    "terminalBackgroundImage",
    "terminalBackgroundImageOpacity",
];

/// The rest of the terminal's look: its font and text, its size, and where the Commands pane docks
/// and how tall it opens.
const OTHER_LOOK_KEYS: &[&str] = &[
    "terminalFontFamily",
    "terminalFontWeight",
    "terminalBoldUsesHeavierFont",
    "terminalLineHeight",
    "terminalLetterSpacing",
    "terminalFontSize",
    "commandsPanelDefaultHeightPx",
    "commandsPanelSide",
];

/// Every key of the terminal's look.
pub fn look_keys() -> impl Iterator<Item = &'static str> {
    TERMINAL_THEME_KEYS.iter().chain(OTHER_LOOK_KEYS).copied()
}

/// Whether `key` is part of the terminal's look.
pub fn is_look_key(key: &str) -> bool {
    look_keys().any(|look| look == key)
}
