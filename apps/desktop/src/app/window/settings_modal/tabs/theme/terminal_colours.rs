//! Settings > Terminal's Colors: Terminal theme, the palette of the setup on show, the terminal's
//! background (terminal_background.rs) and, on macOS, Terminal shaders. A group of Themes
//! (Terminal colours) and a switch of Extensions until CDXC:Settings 2026-12-27 in the settings
//! catalog's general/terminal.rs.
use super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::fields::{reset_key, searchable_select_field, toggle_field};
use super::{
    GHOSTTY_THEME_UNMANAGED_VALUE, ThemeCx, ThemeTab, palette_dark_dropdown, palette_light_dropdown,
};
use gpui::{AnyElement, Context, Window};
use serde_json::json;

const SHADERS_KEY: &str = "terminalShadersEnabled";

impl ThemeTab {
    pub(super) fn terminal_colour_rows(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = t.p;
        let values = t.values.clone();
        let visible_fn = t.visible.clone();
        let visible = |key: &str| visible_fn(key);
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(self.appearance_override_row(t, "terminalColorScheme", window, cx));
        let base = settings_catalog().options(module::SETTINGS, "GHOSTTY_THEME_SETTING_OPTIONS");
        // `getGhosttyThemeSettingOptions`: a configured theme outside the bundled list stays listed.
        let with_current = |current: &str| {
            let mut options = base.clone();
            if !current.is_empty() && !options.iter().any(|option| option.value == current) {
                options.insert(
                    0,
                    SettingOption {
                        label: current.to_string(),
                        value: current.to_string(),
                    },
                );
            }
            options
        };
        // Only the setup on show's palette (CDXC:Theming 2026-12-03 in setups.rs).
        let light = self.store.read(cx).setup_light();
        if !light && visible("terminalGhosttyTheme") {
            let current = values.string("terminalGhosttyTheme");
            let options = with_current(&current);
            let shown_value = if current.is_empty() {
                GHOSTTY_THEME_UNMANAGED_VALUE.to_string()
            } else {
                current
            };
            rows.push(searchable_select_field(
                self,
                &p,
                "terminalGhosttyTheme",
                t.spec(
                    "terminalGhosttyTheme",
                    "Terminal palette",
                    "Uses the dark theme set in Ghostex's terminal config, or Ghostex Nord when none is set.",
                ),
                Some(reset_key::<Self>("terminalGhosttyTheme")),
                &options,
                &shown_value,
                palette_dark_dropdown,
                |page: &mut Self, next, _window, cx| {
                    let value = if next == GHOSTTY_THEME_UNMANAGED_VALUE {
                        String::new()
                    } else {
                        next
                    };
                    page.save("terminalGhosttyTheme", json!(value), cx);
                },
                window,
                cx,
            ));
        }
        if light && visible("terminalGhosttyLightTheme") {
            let current = values.string("terminalGhosttyLightTheme");
            let options: Vec<SettingOption> = with_current(&current)
                .into_iter()
                .filter(|option| option.value != GHOSTTY_THEME_UNMANAGED_VALUE)
                .collect();
            rows.push(searchable_select_field(
                self,
                &p,
                "terminalGhosttyLightTheme",
                t.spec(
                    "terminalGhosttyLightTheme",
                    "Terminal palette",
                    "Uses the light theme set in Ghostex's terminal config, or Ghostex Everforest Light when none is set.",
                ),
                Some(reset_key::<Self>("terminalGhosttyLightTheme")),
                &options,
                &current,
                palette_light_dropdown,
                |page: &mut Self, next, _window, cx| {
                    page.save("terminalGhosttyLightTheme", json!(next), cx)
                },
                window,
                cx,
            ));
        }
        rows.extend(self.terminal_background_rows(t, window, cx));
        if t.visible(SHADERS_KEY) {
            rows.push(toggle_field(
                self,
                &p,
                SHADERS_KEY,
                t.spec(
                    SHADERS_KEY,
                    "Terminal shaders",
                    "Apply the shaders from Ghostex's terminal config in order. They draw the background too, so Terminal background is hidden while this is on. Tested on Apple Silicon, not yet on Intel Macs. Turn off to restore ordinary rendering in the same sessions.",
                ),
                values.bool(SHADERS_KEY),
                cx,
            ));
        }
        rows
    }
}
