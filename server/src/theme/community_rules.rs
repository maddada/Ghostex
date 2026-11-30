//! What a community theme may set: a short list of the Themes page's look settings and the theme
//! colours of its own appearance, each with the values it may take. Everything a theme carries is
//! checked here before Ghostex shows it, applies it or writes it into a submission.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, on the community themes page: the catalog gets "a new entry kind 'theme'" whose "payload is limited to look settings". A community theme comes from someone else's hands, so it may set only what is listed here: the colours, Colourfulness, terminal palette, terminal background and the background choices that need no file. It cannot name a picture or video on the computer, a font, a size, a layout setting or anything off Settings > Themes, and a dark theme cannot touch light mode (nor a light theme dark mode). A theme with a setting or value outside the list is left out of the catalog as a whole, the way the extension store leaves out an entry it cannot read.
//! SEE-ALSO: Ghostex-extensions `tooling/theme-settings.mjs` (the same list, checked when a theme is reviewed), community_fetch.rs (the catalog), community.rs (apply), community_submit.rs (the values a submission carries).

use ghostex_settings_catalog::theme_roles::{theme_role, THEME_ROLES};
use serde_json::{Map, Value};

use super::look;
use crate::ghostex_cli::settings as catalog;

/// The most settings one theme may carry.
pub(crate) const MAX_SETTINGS: usize = 80;

/// How a setting's value must read, on top of what the settings catalog accepts for it.
#[derive(Clone, Copy)]
pub(crate) enum Rule {
    /// A number in this range.
    Number(f64, f64),
    /// One of these values.
    Choice(&'static [&'static str]),
    /// `#rrggbb`: the window colour of a Custom dark or light mode. Not one a removed preset
    /// wrote, which every Ghostex puts back to Default on its next settings read
    /// (`is_removed_preset_window_colour` in the settings catalog).
    WindowColour,
    /// `#rrggbb`, or empty.
    ColourOrEmpty,
    /// `true` or `false`.
    Boolean,
    /// One of the names this Ghostex lists for the setting (a terminal palette).
    Listed,
    /// One of Ghostex's own artworks by id, or `none`.
    BuiltInArtwork,
}

const LIVE_STYLES: &[&str] = &[
    "aurora", "ink", "drift", "nebula", "silk", "bokeh", "waves", "mesh",
];

/// Settings a theme of either mode may set.
pub(crate) const SHARED: &[(&str, Rule)] = &[
    ("themeSidebarContrast", Rule::Number(-100.0, 100.0)),
    ("themeWorkAreaContrast", Rule::Number(-100.0, 100.0)),
    ("windowArtDim", Rule::Number(0.0, 90.0)),
    ("windowArtBlur", Rule::Number(0.0, 40.0)),
    (
        "windowArtStyle",
        Rule::Choice(&["picture", "ascii", "dither"]),
    ),
    ("windowArtMonochrome", Rule::Boolean),
    ("windowGlass", Rule::Choice(&["auto", "frosted", "opaque"])),
    (
        "windowGlassSource",
        Rule::Choice(&["desktopAndWindows", "wallpaper", "live"]),
    ),
    ("windowGlassLiveSpeed", Rule::Number(0.0, 4.0)),
    ("windowGlassLiveBrightness", Rule::Number(0.0, 100.0)),
    (
        "sessionChatTheme",
        Rule::Choice(&["app", "system", "light", "dark"]),
    ),
    (
        "terminalColorScheme",
        Rule::Choice(&["app", "system", "light", "dark"]),
    ),
    (
        "terminalBackgroundMode",
        Rule::Choice(&["pure", "theme", "custom"]),
    ),
    ("workspaceBackgroundColor", Rule::ColourOrEmpty),
    ("terminalBackgroundOpacity", Rule::Number(0.0, 100.0)),
];

/// Settings only a dark theme may set.
pub(crate) const DARK: &[(&str, Rule)] = &[
    ("darkThemePreset", Rule::Listed),
    (
        "customSidebarTitlebarBackgroundTintColor",
        Rule::WindowColour,
    ),
    (
        "customSidebarTitlebarBackgroundDarknessPercent",
        Rule::Number(85.0, 100.0),
    ),
    ("windowArt", Rule::BuiltInArtwork),
    ("windowGlassLiveStyleDark", Rule::Choice(LIVE_STYLES)),
    ("windowGlassSidebarOpacityDark", Rule::Number(0.0, 100.0)),
    ("windowGlassWorkAreaTintDark", Rule::Number(0.0, 100.0)),
    ("terminalGhosttyTheme", Rule::Listed),
];

/// Settings only a light theme may set.
pub(crate) const LIGHT: &[(&str, Rule)] = &[
    ("lightThemePreset", Rule::Listed),
    (
        "customSidebarTitlebarLightBackgroundTintColor",
        Rule::WindowColour,
    ),
    (
        "customSidebarTitlebarLightBackgroundLightnessPercent",
        Rule::Number(80.0, 100.0),
    ),
    ("windowArtLight", Rule::BuiltInArtwork),
    ("windowGlassLiveStyleLight", Rule::Choice(LIVE_STYLES)),
    ("windowGlassSidebarOpacityLight", Rule::Number(0.0, 100.0)),
    ("windowGlassWorkAreaTintLight", Rule::Number(0.0, 100.0)),
    ("terminalGhosttyLightTheme", Rule::Listed),
];

/// The settings a theme of this mode may set, shared ones last.
pub(crate) fn own_settings(dark: bool) -> impl Iterator<Item = &'static (&'static str, Rule)> {
    (if dark { DARK } else { LIGHT }).iter().chain(SHARED)
}

/// `dark` or `light`.
pub(crate) fn appearance(dark: bool) -> &'static str {
    if dark {
        "dark"
    } else {
        "light"
    }
}

/// The setting that names the artwork of this mode.
pub(crate) fn art_key(dark: bool) -> &'static str {
    if dark {
        "windowArt"
    } else {
        "windowArtLight"
    }
}

/// The longest value a theme may write for one setting.
const MAX_VALUE_CHARS: usize = 80;

/// `#rrggbb`.
fn is_hex_colour(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|digits| digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A plain decimal number as both validators read it: an optional minus, up to four digits with no
/// leading zero, and up to three decimals (`-24`, `0.5`, `100`). Nothing else `parse::<f64>` or
/// JavaScript's `Number()` would also take (`0x10`, `1e2`, `+5`, `.5`, `inf`).
fn decimal(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, decimals) = match digits.split_once('.') {
        Some((whole, decimals)) => (whole, Some(decimals)),
        None => (digits, None),
    };
    let all_digits = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    let whole_reads =
        all_digits(whole) && whole.len() <= 4 && (whole == "0" || !whole.starts_with('0'));
    let decimals_read = decimals.is_none_or(|part| all_digits(part) && part.len() <= 3);
    (whole_reads && decimals_read)
        .then(|| text.parse::<f64>().ok())
        .flatten()
}

/// `6%`, `12.5%`, `100%`: a number from 0 to 100 with at most one decimal, then `%`.
fn is_percent(text: &str) -> bool {
    text.strip_suffix('%').is_some_and(|number| {
        !number.starts_with('-')
            && number
                .split_once('.')
                .is_none_or(|(_, decimals)| decimals.len() == 1)
            && decimal(number).is_some_and(|value| (0.0..=100.0).contains(&value))
    })
}

/// A theme colour as a community theme may write it: `default`, an opacity of the text colour
/// (`6%`), a step off the window colour (`base+4%`, `base-10%`, `base+4%/80%`), or a colour
/// (`#rgb`, `#rrggbb`, `#rrggbbaa`). Stricter than what `ghostex theme set` reads, and the same as
/// the extensions repository's check, so a value one accepts the other does too.
fn is_theme_colour_value(text: &str) -> bool {
    if text == "default" || is_percent(text) {
        return true;
    }
    if let Some(digits) = text.strip_prefix('#') {
        return matches!(digits.len(), 3 | 6 | 8) && digits.chars().all(|c| c.is_ascii_hexdigit());
    }
    let Some(step) = text.strip_prefix("base") else {
        return false;
    };
    let (step, alpha) = match step.split_once('/') {
        Some((step, alpha)) => (step, Some(alpha)),
        None => (step, None),
    };
    step.strip_prefix(['+', '-']).is_some_and(is_percent) && alpha.is_none_or(is_percent)
}

/// `raw` as the value `key` takes, or why a theme of this mode may not set it.
///
/// CDXC:Theming 2026-11-29 WHY: the security review of PR 878 found the extensions repository's check and this one read values differently (JavaScript's `trim()` drops an invisible U+FEFF that Rust's keeps, `Number()` takes `0x10`), so a value could pass the review there and be refused, or worse, here. Both now read a value the same strict way: it must be printable ASCII, exactly its trimmed form and short, a number is a plain decimal, and a theme colour is one of four written forms. Only then does it reach the settings catalog's own parsers.
fn checked(key: &str, raw: &str, dark: bool) -> Result<String, String> {
    let refused = || format!("\"{raw}\" is not a value \"{key}\" may take in a community theme.");
    // Printable ASCII only (every palette name Ghostex lists is), with nothing to trim.
    let plain = raw.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    if !plain || raw != raw.trim() || raw.len() > MAX_VALUE_CHARS {
        return Err(refused());
    }
    if let Some((named, role)) = key.split_once('.') {
        if named != appearance(dark) || theme_role(role).is_none() {
            return Err(format!(
                "\"{key}\" is not a theme colour of a {} theme.",
                appearance(dark)
            ));
        }
        if !is_theme_colour_value(raw) {
            return Err(refused());
        }
        return Ok(match look::role_value(raw)? {
            Value::String(value) => value,
            _ => "default".to_string(),
        });
    }
    let rule = own_settings(dark)
        .find(|(name, _)| *name == key)
        .map(|(_, rule)| *rule)
        .ok_or_else(|| format!("\"{key}\" is not a setting a community theme may carry."))?;
    match rule {
        Rule::Number(min, max) => {
            let number = decimal(raw).ok_or_else(refused)?;
            if number < min || number > max {
                return Err(refused());
            }
        }
        Rule::Choice(values) => {
            if !values.contains(&raw) {
                return Err(refused());
            }
        }
        Rule::WindowColour => {
            if !is_hex_colour(raw)
                || ghostex_settings_catalog::is_removed_preset_window_colour(dark, raw)
            {
                return Err(refused());
            }
        }
        Rule::ColourOrEmpty => {
            if !raw.is_empty() && !is_hex_colour(raw) {
                return Err(refused());
            }
        }
        Rule::Boolean => {
            if raw != "true" && raw != "false" {
                return Err(refused());
            }
        }
        Rule::Listed => {}
        Rule::BuiltInArtwork => {
            if raw != "none" && ghostex_settings_catalog::artwork_by_id(raw).is_none() {
                return Err(refused());
            }
        }
    }
    // What this Ghostex's own Settings accept for the key: its options, range and type.
    let entry = catalog::find_entry(key).map_err(|failure| failure.to_string())?;
    if entry.value_type == "string" {
        return Ok(raw.to_string());
    }
    let value = catalog::parse_value(entry, raw).map_err(|failure| failure.to_string())?;
    Ok(match value {
        Value::String(text) => text,
        other => catalog::format_value(&other),
    })
}

/// A theme's settings (`{ key: "value" }`, written as `ghostex theme set` takes them), checked:
/// the same pairs in their order, or the first thing a theme of this mode may not carry.
pub(crate) fn checked_settings(
    settings: &Map<String, Value>,
    dark: bool,
) -> Result<Vec<(String, String)>, String> {
    if settings.is_empty() {
        return Err("The theme sets nothing.".to_string());
    }
    if settings.len() > MAX_SETTINGS {
        return Err(format!("The theme sets more than {MAX_SETTINGS} things."));
    }
    settings
        .iter()
        .map(|(key, value)| {
            let raw = value
                .as_str()
                .ok_or_else(|| format!("\"{key}\" is not written as text."))?;
            Ok((key.clone(), checked(key, raw, dark)?))
        })
        .collect()
}

/// Whether a theme of this mode may carry `key` with the value `raw`.
pub(crate) fn allows(key: &str, raw: &str, dark: bool) -> bool {
    checked(key, raw, dark).is_ok()
}

/// The theme colours of one appearance, as a theme names them (`dark.text`).
pub(crate) fn colour_keys(dark: bool) -> impl Iterator<Item = (String, &'static str)> {
    THEME_ROLES
        .iter()
        .map(move |role| (format!("{}.{}", appearance(dark), role.id), role.id))
}
