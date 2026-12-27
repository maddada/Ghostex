use std::{collections::HashSet, fs, path::Path};

use serde_json::{Map, Value};

/// CDXC:Theming 2026-10-14 DECISION:
/// User: separate Ghostex's Ghostty config from the Ghostty app's, importing "fonts and a few things like that from Ghostty itself, but not the theme". Supersedes the 2026-09-14 decision to show the Ghostty app's theme: the palette selectors now follow the theme set in Ghostex's own terminal config, and the catalog defaults apply when it sets none (Ghostex Kanagawa Dragon in dark mode since 2026-11-20, GitHub Light Default in light mode).
///
/// CDXC:Theming 2026-12-27 WHY:
/// Settings writes the dark palette as one plain `theme = <name>` line, which Ghostty reads as the theme of both looks. Taking that line for the light palette too put Ghostex Nord's pale text on the light look's background, and the next save kept it. What tells the two apart is where the line stands: between Ghostex's own markers a plain line is only the dark palette, and any other line is the user's and names the palette of both looks. A palette the user wrote stays theirs, and one that does not suit the look keeps its own background (`palette_kept_background` in terminal_gpui_engine.rs).
/// The dark palette setting always follows the config; a light palette saved in Settings wins over the config's.
pub(super) fn hydrate_ghostty_theme_selections(object: &mut Map<String, Value>) {
    let configured = configured_palettes();
    if let Some(dark) = configured.dark {
        object.insert("terminalGhosttyTheme".into(), Value::String(dark));
    }
    if object
        .get("terminalGhosttyLightTheme")
        .and_then(Value::as_str)
        .is_none_or(|name| name.is_empty())
        && let Some(light) = configured.light
    {
        object.insert("terminalGhosttyLightTheme".into(), Value::String(light));
    }
}

/// Takes the light palette that only came from the terminal config back out of what a save writes,
/// so the light look keeps following the user's line when they change it. A light palette already in
/// the file was saved on purpose and stays.
pub(super) fn leave_out_configured_light_palette(
    object: &mut Map<String, Value>,
    existing_file: Option<&[u8]>,
) {
    let Some(light) = configured_palettes().light else {
        return;
    };
    let saved_before = existing_file
        .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(bytes).ok())
        .is_some_and(|file| file.contains_key("terminalGhosttyLightTheme"));
    if !saved_before
        && object
            .get("terminalGhosttyLightTheme")
            .and_then(Value::as_str)
            == Some(&light)
    {
        object.remove("terminalGhosttyLightTheme");
    }
}

/// The palettes Ghostex's terminal config names for each look.
#[derive(Default)]
pub(super) struct ConfiguredPalettes {
    pub(super) dark: Option<String>,
    pub(super) light: Option<String>,
}

pub(super) fn configured_palettes() -> ConfiguredPalettes {
    let mut palettes = ConfiguredPalettes::default();
    read_configured_palettes(
        &super::ghostex_terminal_config_path(),
        &mut HashSet::new(),
        &mut palettes,
    );
    palettes
}

impl ConfiguredPalettes {
    /// Takes one `theme` line; a later line replaces what an earlier one named.
    fn take_line(&mut self, theme: &str, managed: bool) {
        if theme.is_empty() {
            *self = Self::default();
            return;
        }
        let named = |look: &str| {
            theme
                .split(',')
                .filter_map(|part| part.trim().strip_prefix(look))
                .map(|name| name.trim().to_string())
                .rfind(|name| !name.is_empty())
        };
        let (dark, light) = (named("dark:"), named("light:"));
        if dark.is_none() && light.is_none() {
            self.dark = Some(theme.to_string());
            if !managed {
                self.light = Some(theme.to_string());
            }
            return;
        }
        self.dark = dark.or(self.dark.take());
        self.light = light.or(self.light.take());
    }
}

fn read_configured_palettes(
    path: &Path,
    visiting: &mut HashSet<std::path::PathBuf>,
    palettes: &mut ConfiguredPalettes,
) {
    let Ok(path) = fs::canonicalize(path) else {
        return;
    };
    if !visiting.insert(path.clone()) {
        return;
    }
    let mut includes = Vec::new();
    let mut managed = false;
    for line in fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
    {
        if line == super::GHOSTEX_GHOSTTY_CONFIG_BLOCK_START {
            managed = true;
        } else if line == super::GHOSTEX_GHOSTTY_CONFIG_BLOCK_END {
            managed = false;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(value);
        match key.trim() {
            "theme" => palettes.take_line(value, managed),
            "config-file" if value.is_empty() => includes.clear(),
            "config-file" => {
                let value = value.strip_prefix('?').unwrap_or(value);
                let include = if let Some(relative) = value.strip_prefix("~/") {
                    super::user_home_dir().map(|home| std::path::PathBuf::from(home).join(relative))
                } else {
                    path.parent().map(|folder| folder.join(value))
                };
                includes.extend(include);
            }
            _ => {}
        }
    }
    // Ghostty loads recursive config files after the containing file.
    for include in includes {
        read_configured_palettes(&include, visiting, palettes);
    }
    visiting.remove(&path);
}
