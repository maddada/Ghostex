//! Reads Ghostex's terminal config, which is written in Ghostty's config syntax, without the
//! Ghostty library: only the settings Ghostex's terminals use, each ending up as the value Ghostty
//! itself would resolve it to.
//!
//! CDXC:Terminal 2026-12-26 SEE-ALSO: the rules are Ghostty's own, so a Ghostty upgrade
//! (tooling/sync-ghostty.sh) that changes one of them changes it here too: lines in
//! `src/cli/args.zig` (`LineIterator`, `parseIntoField`, `parseAutoStruct`), files, themes and defaults in
//! `src/config/Config.zig`, paths in `src/config/path.zig`, cell sizes in `src/font/Metrics.zig`.
//!
//! CDXC:Terminal 2026-12-26 DECISION: User, on the custom shaders Ghostex's terminals could run on a
//! Mac: "we can remove that fully". A config that still names a shader (`custom-shader`,
//! `custom-shader-animation`) loads like any other: a key that is not in `SETTINGS` is ignored.

use std::{
    collections::{BTreeSet, HashSet},
    env, fs, io,
    path::{Component, Path, PathBuf},
    str::FromStr,
};

use crate::{ghostty_vt, terminal_model::Rgb};

/// The longest line Ghostty reads; a longer one ends the file there.
const MAX_LINE_BYTES: usize = 4094;

/// How a setting's text becomes its value. A setting whose `defaults` is empty is unset by default.
#[derive(Clone, Copy)]
enum Kind {
    /// Every line adds one.
    Fonts,
    /// Every line adds one, as `wght=400`.
    FontAxes,
    Text,
    Number32,
    Number64,
    /// A cell size change: `20%` or a number of pixels.
    CellSize,
    Color,
    /// A colour, or one of these words.
    ColorOr(&'static [&'static str]),
    /// One of these words.
    Choice(&'static [&'static str]),
    Flag,
    CopyOnSelect,
    ScrollSpeed,
    WordCharacters,
    /// Every line adds one; a leading `?` says it may be missing.
    Paths,
    /// A number, or `unlimited`.
    Limit,
    Theme,
}

struct Setting {
    key: &'static str,
    kind: Kind,
    default: Option<&'static str>,
}

const fn setting(key: &'static str, kind: Kind, default: Option<&'static str>) -> Setting {
    Setting { key, kind, default }
}

const CELL_COLORS: &[&str] = &["cell-foreground", "cell-background"];

/// `palette` is not here: it has its own field.
const SETTINGS: &[Setting] = &[
    setting("font-family", Kind::Fonts, None),
    setting(
        "font-size",
        Kind::Number32,
        Some(if cfg!(target_os = "macos") {
            "13"
        } else {
            "12"
        }),
    ),
    setting("font-variation", Kind::FontAxes, None),
    setting("font-variation-bold", Kind::FontAxes, None),
    setting("font-style-bold", Kind::Text, Some("default")),
    setting("bold-color", Kind::ColorOr(&["bright"]), None),
    setting("adjust-cell-width", Kind::CellSize, None),
    setting("adjust-cell-height", Kind::CellSize, None),
    setting("foreground", Kind::Color, Some("#ffffff")),
    setting("background", Kind::Color, Some("#282c34")),
    setting("cursor-color", Kind::ColorOr(CELL_COLORS), None),
    setting("cursor-text", Kind::ColorOr(CELL_COLORS), None),
    setting("selection-foreground", Kind::ColorOr(CELL_COLORS), None),
    setting("selection-background", Kind::ColorOr(CELL_COLORS), None),
    setting(
        "cursor-style",
        Kind::Choice(&["bar", "block", "underline", "block_hollow"]),
        Some("block"),
    ),
    setting("cursor-style-blink", Kind::Flag, None),
    setting("cursor-opacity", Kind::Number64, Some("1")),
    setting(
        "macos-option-as-alt",
        Kind::Choice(&["false", "true", "left", "right"]),
        None,
    ),
    setting(
        "confirm-close-surface",
        Kind::Choice(&["false", "true", "always"]),
        Some("true"),
    ),
    setting(
        "mouse-shift-capture",
        Kind::Choice(&["false", "true", "always", "never"]),
        Some("false"),
    ),
    setting(
        "mouse-scroll-multiplier",
        Kind::ScrollSpeed,
        Some("precision:1,discrete:3"),
    ),
    setting("mouse-hide-while-typing", Kind::Flag, Some("false")),
    setting("selection-clear-on-copy", Kind::Flag, Some("false")),
    setting("selection-clear-on-typing", Kind::Flag, Some("true")),
    setting(
        "selection-word-chars",
        Kind::WordCharacters,
        Some(" \t'\"│`|:;,()[]{}<>$"),
    ),
    setting(
        "copy-on-select",
        Kind::CopyOnSelect,
        Some(if cfg!(target_os = "linux") {
            "primary"
        } else {
            "none"
        }),
    ),
    setting("clipboard-trim-trailing-spaces", Kind::Flag, Some("true")),
    setting(
        "scrollbar",
        Kind::Choice(&["system", "never"]),
        Some("system"),
    ),
    setting("scrollback-limit-bytes", Kind::Limit, Some("50000000")),
    setting("config-file", Kind::Paths, None),
    setting("theme", Kind::Theme, None),
];

/// A setting line, or the end of a file, where the relative paths read so far are resolved.
#[derive(Clone)]
enum Step {
    Set { key: String, value: Option<String> },
    ResolvePaths(PathBuf),
}

/// The settings of one terminal config: the values its file, the files it includes, its theme and
/// Ghostty's defaults come to.
pub(crate) struct GhosttyConfigFile {
    /// In the order of `SETTINGS`.
    values: Vec<Vec<String>>,
    palette: [Rgb; 256],
    /// The settings a line gave a value Ghostty would refuse. A key that is not in `SETTINGS` is
    /// not one: Ghostex's terminals don't use it.
    skipped: BTreeSet<&'static str>,
}

impl GhosttyConfigFile {
    /// `theme_source` holds colour lines that apply before the file, so the file's own colours win
    /// over them. A file that is missing or can't be read leaves Ghostty's defaults.
    pub(crate) fn read(path: &Path, theme_source: Option<&str>) -> Self {
        let mut config = Self::defaults();
        let mut steps = Vec::new();
        if let Some(source) = theme_source {
            config.read_lines(source.as_bytes(), &mut steps);
        }
        config.read_file(path, &mut steps);
        config.read_included_files(&mut steps);

        // A theme is the layer below everything else, but only the finished config says which.
        let Some(theme) = config.value("theme").and_then(read_theme_file) else {
            return config;
        };
        let mut themed = Self::defaults();
        themed.read_lines(&theme, &mut Vec::new());
        for step in &steps {
            themed.apply(step);
        }
        themed
    }

    /// The setting's last value; `None` when it is not set and Ghostty has no default for it.
    pub(crate) fn value(&self, key: &str) -> Option<&str> {
        self.values(key).last().map(String::as_str)
    }

    /// Every value of a setting that can be given more than once.
    pub(crate) fn values(&self, key: &str) -> &[String] {
        position(key).map_or(&[], |index| &self.values[index])
    }

    pub(crate) fn palette(&self) -> [Rgb; 256] {
        self.palette
    }

    pub(crate) fn skipped(&self) -> &BTreeSet<&'static str> {
        &self.skipped
    }

    fn defaults() -> Self {
        Self {
            values: SETTINGS
                .iter()
                .map(|setting| default_values(setting))
                .collect(),
            palette: default_palette(),
            skipped: BTreeSet::new(),
        }
    }

    fn read_file(&mut self, path: &Path, steps: &mut Vec<Step>) {
        // Only a real file: reading a pipe or a device could wait forever.
        let Some(bytes) = fs::metadata(path)
            .ok()
            .filter(fs::Metadata::is_file)
            .and_then(|_| fs::read(path).ok())
        else {
            return;
        };
        let text = bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(bytes.as_slice());
        self.read_lines(text, steps);
        if let Some(folder) = path.parent() {
            self.take(Step::ResolvePaths(folder.to_path_buf()), steps);
        }
    }

    /// `config-file` lines, including those of the files they name; each file is read once.
    fn read_included_files(&mut self, steps: &mut Vec<Step>) {
        let mut read = HashSet::new();
        let mut index = 0;
        while let Some(entry) = self.values("config-file").get(index) {
            let path = PathBuf::from(entry.strip_prefix('?').unwrap_or(entry));
            index += 1;
            if path.is_absolute() && read.insert(path.clone()) {
                self.read_file(&path, steps);
            }
        }
    }

    fn read_lines(&mut self, text: &[u8], steps: &mut Vec<Step>) {
        for line in text.split(|byte| *byte == b'\n') {
            if line.len() > MAX_LINE_BYTES {
                return;
            }
            let line = String::from_utf8_lossy(line);
            let line = line.trim_matches([' ', '\t', '\r']);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = match line.split_once('=') {
                Some((key, value)) => (blank_trimmed(key), Some(unquoted(blank_trimmed(value)))),
                None => (line, None),
            };
            self.take(
                Step::Set {
                    key: key.to_string(),
                    value: value.map(str::to_string),
                },
                steps,
            );
        }
    }

    fn take(&mut self, step: Step, steps: &mut Vec<Step>) {
        self.apply(&step);
        steps.push(step);
    }

    fn apply(&mut self, step: &Step) {
        match step {
            // A value Ghostty would refuse leaves the setting as it was.
            Step::Set { key, value } => {
                if self.set(key, value.as_deref()).is_none() {
                    self.skipped.extend(setting_name(key));
                }
            }
            Step::ResolvePaths(folder) => {
                for (setting, values) in SETTINGS.iter().zip(&mut self.values) {
                    if matches!(setting.kind, Kind::Paths) {
                        for path in values.iter_mut() {
                            *path = resolved_path(path, folder);
                        }
                    }
                }
            }
        }
    }

    fn set(&mut self, key: &str, value: Option<&str>) -> Option<()> {
        match key {
            "palette" => return self.set_palette(value?),
            // Names from before Ghostty 1.2 and 1.4.
            "scrollback-limit" => return self.set("scrollback-limit-bytes", value),
            "bold-is-bright" => {
                if flag(value.unwrap_or("true"))? {
                    self.set("bold-color", Some("bright"))?;
                }
                return Some(());
            }
            "cursor-invert-fg-bg" => {
                if flag(value.unwrap_or("true"))? {
                    self.set("cursor-color", Some("cell-foreground"))?;
                    self.set("cursor-text", Some("cell-background"))?;
                }
                return Some(());
            }
            "selection-invert-fg-bg" => {
                if flag(value.unwrap_or("true"))? {
                    self.set("selection-background", Some("cell-foreground"))?;
                    self.set("selection-foreground", Some("cell-background"))?;
                }
                return Some(());
            }
            _ => {}
        }
        let index = position(key)?;
        let setting = &SETTINGS[index];
        // `key =` goes back to the default.
        if value == Some("") {
            self.values[index] = default_values(setting);
            return Some(());
        }
        // A name with no `=` turns a switch on, and is a mistake for everything else.
        let value = match (value, setting.kind) {
            (Some(value), _) => value,
            (None, Kind::Flag) => "true",
            (None, _) => return None,
        };
        let resolved = match setting.kind {
            Kind::Fonts => {
                self.values[index].push(value.to_string());
                return Some(());
            }
            Kind::FontAxes => {
                self.values[index].push(font_axis(value)?);
                return Some(());
            }
            Kind::Paths => {
                if let Some(path) = path_entry(value) {
                    self.values[index].push(path);
                }
                return Some(());
            }
            Kind::Text => value.to_string(),
            Kind::Number32 => number::<f32>(value)?.to_string(),
            Kind::Number64 => number::<f64>(value)?.to_string(),
            Kind::CellSize => cell_size(value)?,
            Kind::Color => color(value)?,
            Kind::ColorOr(words) if words.contains(&value) => value.to_string(),
            Kind::ColorOr(_) => color(value)?,
            Kind::Choice(words) => words.contains(&value).then(|| value.to_string())?,
            Kind::Flag => flag(value)?.to_string(),
            Kind::CopyOnSelect => copy_on_select(value)?.to_string(),
            Kind::ScrollSpeed => scroll_speed(value, self.value(key)?)?,
            Kind::WordCharacters => unescaped(value)?,
            Kind::Limit => limit(value)?,
            Kind::Theme => light_theme(value)?,
        };
        self.values[index] = vec![resolved];
        Some(())
    }

    fn set_palette(&mut self, value: &str) -> Option<()> {
        if value.is_empty() {
            self.palette = default_palette();
            return Some(());
        }
        let (index, color) = ghostty_vt::parse_palette_entry(value)?;
        self.palette[usize::from(index)] = Rgb {
            r: color.r,
            g: color.g,
            b: color.b,
        };
        Some(())
    }
}

/// The setting's own name, for one Ghostex's terminals use.
fn setting_name(key: &str) -> Option<&'static str> {
    if key == "palette" {
        return Some("palette");
    }
    position(key).map(|index| SETTINGS[index].key)
}

fn position(key: &str) -> Option<usize> {
    SETTINGS.iter().position(|setting| setting.key == key)
}

fn default_values(setting: &Setting) -> Vec<String> {
    setting.default.map(str::to_string).into_iter().collect()
}

fn default_palette() -> [Rgb; 256] {
    ghostty_vt::default_color_palette().map(|color| Rgb {
        r: color.r,
        g: color.g,
        b: color.b,
    })
}

fn blank_trimmed(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}

fn unquoted(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value)
}

fn flag(value: &str) -> Option<bool> {
    match value {
        "1" | "t" | "T" | "true" => Some(true),
        "0" | "f" | "F" | "false" => Some(false),
        _ => None,
    }
}

fn color(value: &str) -> Option<String> {
    let color = ghostty_vt::parse_color(value)?;
    Some(format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b))
}

/// A whole number as Zig reads one: decimal, or with a `0x`, `0o` or `0b` prefix.
fn whole_number(value: &str) -> Option<u64> {
    let digits = value.strip_prefix('+').unwrap_or(value);
    let (digits, radix) = match digits.get(..2) {
        Some("0x" | "0X") => (&digits[2..], 16),
        Some("0o" | "0O") => (&digits[2..], 8),
        Some("0b" | "0B") => (&digits[2..], 2),
        _ => (digits, 10),
    };
    if digits.starts_with(['+', '_']) || digits.ends_with('_') {
        return None;
    }
    u64::from_str_radix(&digits.replace('_', ""), radix).ok()
}

fn limit(value: &str) -> Option<String> {
    if value == "unlimited" {
        return Some(value.to_string());
    }
    Some(match whole_number(value)? {
        u64::MAX => "unlimited".to_string(),
        bytes => bytes.to_string(),
    })
}

/// `true` and `false` are from before Ghostty 1.4.
fn copy_on_select(value: &str) -> Option<&str> {
    match value {
        "none" | "primary" | "clipboard" | "both" => Some(value),
        "true" if cfg!(target_os = "linux") => Some("primary"),
        "true" => Some("clipboard"),
        "false" => Some("none"),
        _ => None,
    }
}

/// `20%` stays a percentage, never below taking the whole size away; anything else is pixels.
fn cell_size(value: &str) -> Option<String> {
    let Some(percent) = value.strip_suffix('%') else {
        return number::<i32>(value).map(|pixels| pixels.to_string());
    };
    let scale = (1.0 + number::<f64>(percent)? / 100.0).max(0.0);
    Some(format!("{}%", (scale - 1.0) * 100.0))
}

fn font_axis(value: &str) -> Option<String> {
    let (axis, amount) = value.split_once('=')?;
    let axis = blank_trimmed(axis);
    let amount = number::<f64>(blank_trimmed(amount))?;
    (axis.len() == 4).then(|| format!("{axis}={amount}"))
}

/// `precision:1,discrete:3`, one of the two, or one number for both.
fn scroll_speed(value: &str, current: &str) -> Option<String> {
    let [precision, discrete] = match number::<f64>(value) {
        Some(both) => [both, both],
        None => {
            let mut speeds = [1.0, 3.0];
            for (name, speed) in fields(current)?.into_iter().chain(fields(value)?) {
                let (slot, default) = match name.as_str() {
                    "precision" => (0, 1.0),
                    "discrete" => (1, 3.0),
                    _ => return None,
                };
                speeds[slot] = match speed.as_str() {
                    "" => default,
                    speed => number(speed)?,
                };
            }
            speeds
        }
    };
    Some(format!(
        "precision:{},discrete:{}",
        precision.max(0.01).min(10_000.0),
        discrete.max(0.01).min(10_000.0),
    ))
}

/// The fields of `name:value,name:value`. A comma in quotes is part of its value, and one may end
/// the line; a field with no name makes the whole line a mistake.
fn fields(text: &str) -> Option<Vec<(String, String)>> {
    let mut fields = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (field, after) = rest.split_at(field_end(rest)?);
        rest = after.strip_prefix(',').unwrap_or(after);
        let (name, value) = field.split_once(':')?;
        let value = blank_trimmed(value);
        let value = match value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
        {
            Some(quoted) => unescaped(quoted)?,
            None => value.to_string(),
        };
        fields.push((blank_trimmed(name).to_string(), value));
    }
    Some(fields)
}

/// Where the first field ends; `None` when a quote in it is never closed.
fn field_end(text: &str) -> Option<usize> {
    let (mut quoted, mut escaped) = (false, false);
    for (index, character) in text.char_indices() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            ',' if !quoted => return Some(index),
            _ => {}
        }
    }
    (!quoted && !escaped).then_some(text.len())
}

/// A number as Zig reads one, where `_` may sit between two digits. Zig's hexadecimal numbers are
/// not read.
fn number<T: FromStr>(value: &str) -> Option<T> {
    let bytes = value.as_bytes();
    let between_digits = |index: usize| {
        index > 0
            && bytes[index - 1].is_ascii_digit()
            && bytes.get(index + 1).is_some_and(u8::is_ascii_digit)
    };
    if !value
        .match_indices('_')
        .all(|(index, _)| between_digits(index))
    {
        return None;
    }
    value.replace('_', "").parse().ok()
}

/// The theme's name, or its light one when it names a light and a dark one. Ghostty starts out
/// light and Ghostex never told it otherwise; Ghostex's own dark and light palettes come from its
/// settings.
fn light_theme(value: &str) -> Option<String> {
    if !value.contains([',', '=', ':']) {
        return Some(blank_trimmed(value).to_string());
    }
    let (mut light, mut dark) = (None, None);
    for (name, theme) in fields(value)? {
        match name.as_str() {
            "light" => light = Some(theme),
            "dark" => dark = Some(theme),
            _ => return None,
        }
    }
    dark.and(light)
}

/// A theme file, by its path or by its name in the Ghostty app's own themes folder.
fn read_theme_file(theme: &str) -> Option<Vec<u8>> {
    if let Some(rest) = theme.strip_prefix("~/") {
        return fs::read(home_folder()?.join(rest)).ok();
    }
    if Path::new(theme).is_absolute() {
        return fs::read(theme).ok();
    }
    if theme.is_empty() || theme.contains('/') {
        return None;
    }
    let config = env::var_os("XDG_CONFIG_HOME")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_folder().map(|home| home.join(".config")))
        .map(|folder| folder.join("ghostty"));
    let resources = env::var_os("GHOSTTY_RESOURCES_DIR")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from);
    [config, resources]
        .into_iter()
        .flatten()
        .map(|folder| folder.join("themes").join(theme))
        .find(|path| path.is_file())
        .and_then(|path| fs::read(path).ok())
}

fn home_folder() -> Option<PathBuf> {
    crate::shared_settings::user_home_dir().map(PathBuf::from)
}

/// A path as the config gives it, without its quotes; `None` when there is nothing in them.
fn path_entry(value: &str) -> Option<String> {
    let (mark, path) = match value.strip_prefix('?') {
        Some(path) => ("?", path),
        None => ("", value),
    };
    let path = unquoted(path);
    (!path.is_empty()).then(|| format!("{mark}{path}"))
}

fn resolved_path(entry: &str, folder: &Path) -> String {
    let (mark, path) = match entry.strip_prefix('?') {
        Some(path) => ("?", path),
        None => ("", entry),
    };
    if Path::new(path).is_absolute() {
        return entry.to_string();
    }
    let resolved = match path.strip_prefix("~/") {
        Some(rest) => home_folder().map(|home| home.join(rest)),
        None => {
            let joined = folder.join(path);
            match fs::canonicalize(&joined) {
                Ok(path) => Some(path),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Some(without_dots(&joined))
                }
                Err(_) => None,
            }
        }
    };
    resolved.map_or_else(String::new, |path| format!("{mark}{}", path.display()))
}

fn without_dots(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            component => clean.push(component),
        }
    }
    clean
}

/// The text with its Zig escapes (`\t`, `\\`, `\x7f`, `\u{2502}`) read.
fn unescaped(value: &str) -> Option<String> {
    let mut text = String::new();
    let mut rest = value.chars();
    while let Some(character) = rest.next() {
        if character != '\\' {
            text.push(character);
            continue;
        }
        text.push(match rest.next()? {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            same @ ('\\' | '\'' | '"') => same,
            'x' => {
                let digits = [rest.next()?, rest.next()?];
                char::from(u8::try_from(hexadecimal(digits.into_iter())?).ok()?)
            }
            'u' => {
                let digits = rest.as_str().strip_prefix('{')?;
                let (digits, after) = digits.split_once('}')?;
                rest = after.chars();
                char::from_u32(hexadecimal(digits.chars())?)?
            }
            _ => return None,
        });
    }
    Some(text)
}

fn hexadecimal(digits: impl Iterator<Item = char>) -> Option<u32> {
    let digits = digits.collect::<String>();
    (!digits.starts_with('+'))
        .then(|| u32::from_str_radix(&digits, 16).ok())
        .flatten()
}
