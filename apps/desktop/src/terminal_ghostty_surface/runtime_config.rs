//! What Ghostex's terminals take from its terminal config on macOS (`config_file.rs` reads it).

use std::{collections::BTreeSet, path::Path, sync::Mutex};

use crate::{
    ghostty_vt::VtOptionAsAlt,
    shared_settings::SharedTerminalConfirmCloseSurface,
    terminal_element::{
        TerminalBoldColor, TerminalConfiguredColor, TerminalCursorShape, TerminalMetricAdjustment,
        TerminalMouseShiftCapture, TerminalViewSettings,
    },
    terminal_gpui_engine::{
        GpuiTerminalColorDefaults, GpuiTerminalEngineConfig,
        gpui_engine_terminal_font_config_from_parts, split_cursor_color,
    },
    terminal_model::Rgb,
};

use super::GhosttyConfigFile;

/// A setting the terminal can't use, though Ghostty takes its value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ConfigOptionInvalid;

pub(crate) fn load_default_ghostty_background_color() -> Option<Rgb> {
    let path = crate::shared_settings::ghostex_terminal_config_path();
    let config = GhosttyConfigFile::read(&path, None);
    parse_rgb(config.value("background")).ok()
}

/// The terminal settings in Ghostex's own terminal config
/// (`shared_settings::ghostex_terminal_config_path`), never the Ghostty app's. Themes, defaults and
/// recursive `config-file` entries are resolved first.
///
/// `selected_theme_source` is the embedded theme picked in Settings. It is the layer under the
/// config, as Ghostty puts a theme's colours under explicitly configured foreground, background and
/// palette values: read after the config it would, for example, replace a user's white foreground
/// with GitHub Dark's gray one.
pub(crate) fn load_ghostty_terminal_engine_config_from_path(
    path: &Path,
    selected_theme_source: Option<&str>,
) -> Result<GpuiTerminalEngineConfig, ConfigOptionInvalid> {
    let config = GhosttyConfigFile::read(path, selected_theme_source);
    log_skipped_settings(config.skipped());
    engine_config(&config)
}

/// One warning naming the settings whose value could not be read, never the value. The config is
/// read for every new terminal, so the same names are logged once until they change.
fn log_skipped_settings(skipped: &BTreeSet<&'static str>) {
    static LOGGED: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut logged = LOGGED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if *logged == *skipped {
        return;
    }
    if !skipped.is_empty() {
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.terminalEngine.configSettingsSkipped",
            serde_json::json!({ "level": "warning", "settings": skipped }),
        );
    }
    logged.clone_from(skipped);
}

fn engine_config(
    config: &GhosttyConfigFile,
) -> Result<GpuiTerminalEngineConfig, ConfigOptionInvalid> {
    let value = |key: &str| config.value(key);
    let font_family = config
        .values("font-family")
        .first()
        .map_or("JetBrains Mono", String::as_str);
    let font_size = parse_config_f32(value("font-size"))?;
    let font_weight = config
        .values("font-variation")
        .iter()
        .filter_map(|value| value.strip_prefix("wght="))
        .filter_map(|value| value.parse::<f32>().ok())
        .next_back()
        .unwrap_or(400.0);
    let mut font = gpui_engine_terminal_font_config_from_parts(font_family, font_size, font_weight);
    font.bold_color = value("bold-color")
        .map(|value| match value {
            "bright" => Ok(TerminalBoldColor::Bright),
            value => parse_rgb_value(value).map(TerminalBoldColor::Rgb),
        })
        .transpose()?;
    let ghostty_bold_weight = parse_ghostty_bold_weight(
        value("font-style-bold"),
        config.values("font-variation-bold"),
        font_weight,
    );
    font.cell_width_adjustment = parse_metric_adjustment(value("adjust-cell-width"))?;
    font.cell_height_adjustment = parse_metric_adjustment(value("adjust-cell-height"))?;

    let foreground = parse_rgb(value("foreground"))?;
    let background = parse_rgb(value("background"))?;
    let (cursor, cursor_color) = split_cursor_color(
        value("cursor-color")
            .map(parse_terminal_configured_color)
            .transpose()?,
    );
    let cursor_shape = match value("cursor-style").unwrap_or("block") {
        "bar" => TerminalCursorShape::Bar,
        "underline" => TerminalCursorShape::Underline,
        "block" | "block_hollow" => TerminalCursorShape::Block,
        _ => return Err(ConfigOptionInvalid),
    };
    let option_as_alt = match value("macos-option-as-alt").unwrap_or("false") {
        "false" => VtOptionAsAlt::False,
        "true" => VtOptionAsAlt::True,
        "left" => VtOptionAsAlt::Left,
        "right" => VtOptionAsAlt::Right,
        _ => return Err(ConfigOptionInvalid),
    };
    let confirm_close_surface = match value("confirm-close-surface").unwrap_or("false") {
        "false" => SharedTerminalConfirmCloseSurface::False,
        "true" => SharedTerminalConfirmCloseSurface::True,
        "always" => SharedTerminalConfirmCloseSurface::Always,
        _ => return Err(ConfigOptionInvalid),
    };
    let mouse_shift_capture = match value("mouse-shift-capture").unwrap_or("false") {
        "false" => TerminalMouseShiftCapture::False,
        "true" => TerminalMouseShiftCapture::True,
        "always" => TerminalMouseShiftCapture::Always,
        "never" => TerminalMouseShiftCapture::Never,
        _ => return Err(ConfigOptionInvalid),
    };
    let (mouse_scroll_precision, mouse_scroll_discrete) =
        parse_mouse_scroll_multiplier(value("mouse-scroll-multiplier"))?;

    Ok(GpuiTerminalEngineConfig {
        font,
        view: TerminalViewSettings {
            light_theme: false,
            cursor_shape,
            // From shared Settings; Ghostty's own `background-image` is not read.
            background_image: None,
            background_alpha: 1.0,
            cursor_blink: parse_config_bool(value("cursor-style-blink").unwrap_or("false"))?,
            cursor_opacity: parse_config_f32(value("cursor-opacity"))?,
            cursor_color,
            cursor_text: value("cursor-text")
                .map(parse_terminal_configured_color)
                .transpose()?,
            selection_foreground: value("selection-foreground")
                .map(parse_terminal_configured_color)
                .transpose()?,
            selection_background: value("selection-background")
                .map(parse_terminal_configured_color)
                .transpose()?,
            selection_clear_on_copy: parse_config_bool(
                value("selection-clear-on-copy").unwrap_or("false"),
            )?,
            selection_clear_on_typing: parse_config_bool(
                value("selection-clear-on-typing").unwrap_or("true"),
            )?,
            selection_word_chars: value("selection-word-chars")
                .unwrap_or(" \t'\"│`|:;,()[]{}<>$")
                .to_string(),
            // CDXC:Clipboard 2026-09-27 WHY: Ghostty 1.4 renamed the copy-on-select values to none | primary | clipboard | both and finalizes the legacy `true` as `clipboard` on macOS, so the formatted config can no longer tell Ghostex's `true` (selection clipboard) from `clipboard` (system and selection). Both now copy to the system clipboard and keep middle-click paste; `primary` is selection-only; `none`/`false` is off.
            copy_on_select: matches!(value("copy-on-select"), Some("clipboard" | "both")),
            selection_clipboard_enabled: matches!(
                value("copy-on-select"),
                Some("true" | "primary" | "clipboard" | "both")
            ),
            clipboard_trim_trailing_spaces: parse_config_bool(
                value("clipboard-trim-trailing-spaces").unwrap_or("true"),
            )?,
            mouse_hide_while_typing: parse_config_bool(
                value("mouse-hide-while-typing").unwrap_or("false"),
            )?,
            mouse_scroll_precision,
            mouse_scroll_discrete,
            mouse_shift_capture,
            scrollbar_visible: value("scrollbar").unwrap_or("system") != "never",
            // This is app-owned rather than a Ghostty config key. Callers
            // overwrite it from shared Settings after loading the finalized
            // Ghostty config.
            scroll_to_bottom_when_typing: true,
        },
        colors: Some(GpuiTerminalColorDefaults {
            foreground,
            background,
            cursor,
            palette: config.palette(),
        }),
        // Ghostty 1.4 renamed `scrollback-limit` to `scrollback-limit-bytes`;
        // the canonical formatter emits only the new key, either as a byte
        // count or as the `unlimited` sentinel (integer max upstream).
        scrollback_limit_bytes: match value("scrollback-limit-bytes").ok_or(ConfigOptionInvalid)? {
            "unlimited" => u64::MAX,
            value => value.parse::<u64>().map_err(|_| ConfigOptionInvalid)?,
        },
        option_as_alt,
        confirm_close_surface,
        ghostty_bold_weight,
    })
}

/// The bold weight Ghostty's own bold keys ask for, `None` when neither is
/// set. `font-style-bold = false` draws bold with the regular face (and so the
/// regular `font-variation`), a `wght` in `font-variation-bold` is the bold
/// face's weight, and a named style maps to its standard weight. Ghostty uses a
/// named style only with `font-family-bold`; Ghostex draws one family, so the
/// name applies to it.
fn parse_ghostty_bold_weight(
    font_style_bold: Option<&str>,
    font_variation_bold: &[String],
    regular_weight: f32,
) -> Option<gpui::FontWeight> {
    if font_style_bold == Some("false") {
        return Some(gpui::FontWeight(regular_weight));
    }
    let variation = font_variation_bold
        .iter()
        .filter_map(|value| value.strip_prefix("wght="))
        .filter_map(|value| value.parse::<f32>().ok())
        .next_back();
    if let Some(weight) = variation {
        return Some(gpui::FontWeight(weight));
    }
    let name = font_style_bold?
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    let weight = match name.as_str() {
        "thin" | "hairline" => 100.0,
        "extralight" | "ultralight" => 200.0,
        "light" => 300.0,
        "regular" | "normal" | "book" | "roman" => 400.0,
        "medium" => 500.0,
        "semibold" | "demibold" => 600.0,
        "bold" => 700.0,
        "extrabold" | "ultrabold" => 800.0,
        "black" | "heavy" => 900.0,
        _ => return None,
    };
    Some(gpui::FontWeight(weight))
}

fn parse_rgb(value: Option<&str>) -> Result<Rgb, ConfigOptionInvalid> {
    parse_rgb_value(value.ok_or(ConfigOptionInvalid)?)
}

fn parse_rgb_value(value: &str) -> Result<Rgb, ConfigOptionInvalid> {
    crate::terminal_gpui_engine::parse_theme_rgb(value).ok_or(ConfigOptionInvalid)
}

fn parse_terminal_configured_color(
    value: &str,
) -> Result<TerminalConfiguredColor, ConfigOptionInvalid> {
    crate::terminal_gpui_engine::parse_terminal_configured_color(value).ok_or(ConfigOptionInvalid)
}

fn parse_config_bool(value: &str) -> Result<bool, ConfigOptionInvalid> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(ConfigOptionInvalid),
    }
}

fn parse_config_f32(value: Option<&str>) -> Result<f32, ConfigOptionInvalid> {
    value
        .ok_or(ConfigOptionInvalid)?
        .parse::<f32>()
        .map_err(|_| ConfigOptionInvalid)
}

fn parse_metric_adjustment(
    value: Option<&str>,
) -> Result<TerminalMetricAdjustment, ConfigOptionInvalid> {
    let Some(value) = value else {
        return Ok(TerminalMetricAdjustment::None);
    };
    if let Some(percent) = value.strip_suffix('%') {
        return percent
            .parse::<f32>()
            .map(|value| TerminalMetricAdjustment::Percent(value / 100.0))
            .map_err(|_| ConfigOptionInvalid);
    }
    value
        .parse::<f32>()
        .map(TerminalMetricAdjustment::Absolute)
        .map_err(|_| ConfigOptionInvalid)
}

fn parse_mouse_scroll_multiplier(value: Option<&str>) -> Result<(f32, f32), ConfigOptionInvalid> {
    let mut precision = 1.0;
    let mut discrete = 3.0;
    for part in value.unwrap_or("precision:1,discrete:3").split(',') {
        let Some((key, value)) = part.split_once(':') else {
            let value = part.parse::<f32>().map_err(|_| ConfigOptionInvalid)?;
            return Ok((value, value));
        };
        let value = value.parse::<f32>().map_err(|_| ConfigOptionInvalid)?;
        match key {
            "precision" => precision = value,
            "discrete" => discrete = value,
            _ => return Err(ConfigOptionInvalid),
        }
    }
    Ok((precision, discrete))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

    /// The config these lines come to, and the settings that were skipped.
    fn read(lines: &str) -> (GpuiTerminalEngineConfig, Vec<&'static str>) {
        let config = GhosttyConfigFile::read(Path::new("/nonexistent"), Some(lines));
        let skipped = config.skipped().iter().copied().collect();
        (engine_config(&config).expect("a readable config"), skipped)
    }

    #[test]
    fn every_cursor_and_selection_colour_takes_both_cell_words_and_a_colour() {
        for (value, expected) in [
            ("cell-foreground", TerminalConfiguredColor::CellForeground),
            ("cell-background", TerminalConfiguredColor::CellBackground),
            ("#ff0000", TerminalConfiguredColor::Rgb(RED)),
        ] {
            let (config, skipped) = read(&format!(
                "cursor-color = {value}\ncursor-text = {value}\n\
                 selection-foreground = {value}\nselection-background = {value}\n"
            ));
            let plain = expected == TerminalConfiguredColor::Rgb(RED);
            let colors = config.colors.as_ref().expect("colours");
            assert!(skipped.is_empty(), "{value}");
            assert_eq!(colors.cursor, plain.then_some(RED), "{value}");
            assert_eq!(config.view.cursor_color, (!plain).then_some(expected));
            assert_eq!(config.view.cursor_text, Some(expected), "{value}");
            assert_eq!(config.view.selection_foreground, Some(expected), "{value}");
            assert_eq!(config.view.selection_background, Some(expected), "{value}");
        }
    }

    #[test]
    fn the_two_invert_switches_set_both_of_their_colours() {
        let (config, _) = read("cursor-invert-fg-bg = true\nselection-invert-fg-bg = true\n");
        let foreground = Some(TerminalConfiguredColor::CellForeground);
        let background = Some(TerminalConfiguredColor::CellBackground);
        assert_eq!(config.view.cursor_color, foreground);
        assert_eq!(config.view.cursor_text, background);
        assert_eq!(config.view.selection_background, foreground);
        assert_eq!(config.view.selection_foreground, background);
    }

    #[test]
    fn a_value_that_cannot_be_read_costs_only_its_own_setting() {
        for (key, value) in [
            ("cursor-color", "a-later-word"),
            ("cursor-text", "caf\u{e9}1"),
            ("cursor-style", "sparkle"),
            ("font-size", "large"),
            ("scrollback-limit-bytes", "plenty"),
        ] {
            let (config, skipped) = read(&format!(
                "font-family = Fira Code\nforeground = #ff0000\n\
                 selection-background = cell-foreground\npalette = 1=#ff0000\n{key} = {value}\n"
            ));
            assert_eq!(skipped, [key]);
            assert_eq!(config.font.family.as_ref(), "Fira Code", "{key}");
            let colors = config.colors.expect("colours");
            assert_eq!(colors.foreground, RED, "{key}");
            assert_eq!(colors.palette[1], RED, "{key}");
            assert_eq!(colors.cursor, None, "{key}");
            assert_eq!(
                config.view.selection_background,
                Some(TerminalConfiguredColor::CellForeground),
                "{key}"
            );
        }
    }
}
