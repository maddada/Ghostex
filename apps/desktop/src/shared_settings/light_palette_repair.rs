//! Takes back the dark terminal palette Ghostex saved as the light one by mistake (CDXC:Theming
//! 2026-12-27 on `hydrate_ghostty_theme_selections` in ghostty_themes.rs), once.

use std::fs;

use super::*;
use serde_json::{Map, Value};

const DARK_KEY: &str = "terminalGhosttyTheme";
const LIGHT_KEY: &str = "terminalGhosttyLightTheme";

/// The dark palettes Ghostex has shipped as its default, which a file may still hold as its light
/// palette after the dark one moved on.
const DEFAULT_DARK_PALETTES: &[&str] = &["GitHub Dark", "Ghostex Kanagawa Dragon", "Ghostex Nord"];

/// Puts the light palette back to the light look's own in an existing settings file, its saved
/// themes and the look kept from before trying one. `is_dark` tells whether a palette is dark.
///
/// CDXC:Theming 2026-12-27 WHY:
/// A saved palette does not say who chose it, so only what the mistake left behind is taken back: a dark palette that is also that look's dark palette, or a former dark default, with no Custom light background to go with it, and not named by the user's own line in the terminal config. Any other dark palette in the light look counts as the user's and keeps its own dark background. The marker makes this run once, so picking such a palette for the light look afterwards sticks.
pub fn repair_light_palette_once(is_dark: fn(&str) -> bool) {
    let paths = ghostex_storage_paths();
    let marker = paths.light_palette_repair_marker_file();
    if marker.exists() {
        return;
    }
    let settings_file = shared_sidebar_settings_path();
    let outcome = match ghostex_paths::settings_file::read(&settings_file) {
        Ok(read) => match read.object {
            Some(mut object) => {
                let users = ghostty_themes::configured_palettes().light;
                if repair_settings(&mut object, users.as_deref(), is_dark) {
                    let saved = serde_json::to_vec_pretty(&Value::Object(object))
                        .map_err(std::io::Error::other)
                        .and_then(|bytes| {
                            ghostex_paths::settings_file::save(&settings_file, &bytes)
                        });
                    match saved {
                        Ok(problems) => {
                            for problem in problems {
                                log::error!("Settings file: {problem}");
                            }
                            "a dark palette saved as the light one was taken back"
                        }
                        Err(error) => {
                            eprintln!("Ghostex could not repair the light palette: {error}");
                            return;
                        }
                    }
                } else {
                    "nothing to repair"
                }
            }
            None => "no settings file",
        },
        Err(error) => {
            eprintln!("Ghostex could not read its settings to repair the light palette: {error}");
            return;
        }
    };
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&marker, format!("{outcome}\n"));
}

fn repair_settings(
    object: &mut Map<String, Value>,
    users: Option<&str>,
    is_dark: fn(&str) -> bool,
) -> bool {
    let mut repaired = false;
    if holds_the_mistake(object, users, is_dark) {
        object.remove(LIGHT_KEY);
        repaired = true;
    }
    let saved_themes = object.get_mut("savedThemes").and_then(Value::as_array_mut);
    for look in saved_themes.into_iter().flatten() {
        repaired |= repair_look(look, users, is_dark);
    }
    if let Some(before) = object.get_mut("themeBeforeTrying") {
        repaired |= repair_look(before, users, is_dark);
    }
    repaired
}

/// A look keeps the palette it was saved with, so it takes the light look's default by name.
fn repair_look(look: &mut Value, users: Option<&str>, is_dark: fn(&str) -> bool) -> bool {
    let Some(settings) = look.get_mut("settings").and_then(Value::as_object_mut) else {
        return false;
    };
    if !holds_the_mistake(settings, users, is_dark) {
        return false;
    }
    settings.insert(
        LIGHT_KEY.into(),
        DEFAULT_TERMINAL_GHOSTTY_LIGHT_THEME.into(),
    );
    true
}

fn holds_the_mistake(
    settings: &Map<String, Value>,
    users: Option<&str>,
    is_dark: fn(&str) -> bool,
) -> bool {
    let text = |key: &str| settings.get(key).and_then(Value::as_str);
    let Some(light) = text(LIGHT_KEY).filter(|name| !name.is_empty()) else {
        return false;
    };
    let dark = text(DARK_KEY).unwrap_or(DEFAULT_TERMINAL_GHOSTTY_THEME);
    users != Some(light)
        && text("terminalBackgroundModeLight") != Some("custom")
        && (light == dark || DEFAULT_DARK_PALETTES.contains(&light))
        && is_dark(light)
}
