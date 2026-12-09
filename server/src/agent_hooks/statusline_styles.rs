//! The line the Chat Status Line command prints, with the colours and text styles it asked for.
//!
//! CDXC:SessionChat 2026-12-09 WHY:
//! A Claude Code `statusLine` script colours its parts (an account in green, a warning badge), and
//! the Status command item showed them all as plain text. Its first line keeps a fixed set of SGR
//! codes: reset, bold, dim, italic, underline and their resets, and foreground and background
//! colours (16 named, 256 and 24-bit). Everything else is still removed (other CSI sequences, OSC
//! titles and links, DCS, blink, reverse, conceal, strikethrough), so a command can only colour
//! its own text, never move the cursor, hide text or reach the clipboard. The helper stores the
//! line as canonical SGR under the same payload key, so an older gxserver strips it to plain text;
//! gxserver sends the plain line as `statusCommand` and the styled runs as `statusCommandSpans`.
//! SEE-ALSO: server/src/session_chat_options/selection_sources.rs (`statusCommandSpans`),
//! packages/gx-chat-core/src/menus/context/preferences.rs (the item's `spans`),
//! apps/desktop/src/app/native_chat/context_meter.rs (draws them),
//! apps/mobile/app/src/chat/native/composer/StatusLine.tsx (the phone, plain text for now).

use serde_json::{Map, Value};

/// The most visible characters the line keeps.
const MAX_CHARS: usize = 120;
/// The most styled runs the line keeps; the rest of the line is plain.
const MAX_STYLED_RUNS: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Color {
    #[default]
    Unset,
    /// One of the 16 named ANSI colours, which the renderers map to their theme.
    Named(u8),
    Rgb([u8; 3]),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Style {
    fg: Color,
    bg: Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
}

/// The command's first non-empty line as styled runs, trimmed and cut to [`MAX_CHARS`] visible
/// characters.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DisplayLine(Vec<(Style, String)>);

/// The first line with a visible character, keeping the styles above (a style set on an earlier
/// line carries into it). Escapes are removed from the whole output first, so one that holds a
/// line break (an OSC title) never splits into two lines. gxserver applies it again to the stored
/// value before the chat gets it, which gives the same line.
pub(crate) fn first_display_line(output: &str) -> Option<DisplayLine> {
    let cleaned = crate::platform::shell::strip_terminal_escapes_keeping_sgr(output);
    let mut style = Style::default();
    let mut line: Vec<(Style, char)> = Vec::new();
    let mut chars = cleaned.chars();
    loop {
        match chars.next() {
            // Only `ESC [ <digits ; :> m` is left after cleaning.
            Some('\u{1b}') => {
                let params: String = chars.by_ref().skip(1).take_while(|c| *c != 'm').collect();
                style.apply(&params);
            }
            Some(c) if c != '\n' => line.push((style, c)),
            end => {
                if line.iter().any(|(_, c)| !c.is_whitespace()) {
                    return Some(DisplayLine::new(&line));
                }
                end?;
                line.clear();
            }
        }
    }
}

impl DisplayLine {
    fn new(line: &[(Style, char)]) -> Self {
        let start = line
            .iter()
            .position(|(_, c)| !c.is_whitespace())
            .unwrap_or(0);
        let end = line
            .iter()
            .rposition(|(_, c)| !c.is_whitespace())
            .map_or(0, |end| end + 1);
        let mut runs: Vec<(Style, String)> = Vec::new();
        for &(style, c) in line[start..end].iter().take(MAX_CHARS) {
            let style = if runs.len() >= MAX_STYLED_RUNS
                && runs.last().is_some_and(|(last, _)| *last != style)
            {
                Style::default()
            } else {
                style
            };
            match runs.last_mut() {
                Some((last, text)) if *last == style => text.push(c),
                _ => runs.push((style, c.to_string())),
            }
        }
        Self(runs)
    }

    /// The line without its styles, what `statusCommand` holds.
    pub(crate) fn plain(&self) -> String {
        self.0.iter().map(|(_, text)| text.as_str()).collect()
    }

    /// The line as canonical SGR, what the helper stores: a line without styles has no escapes.
    pub(crate) fn to_sgr(&self) -> String {
        let mut out = String::new();
        let mut current = Style::default();
        for (style, text) in &self.0 {
            if *style != current {
                out.push_str(&style.sgr());
                current = *style;
            }
            out.push_str(text);
        }
        if current != Style::default() {
            out.push_str("\u{1b}[0m");
        }
        out
    }

    /// `statusCommandSpans`: `[{text, fg?, bg?, bold?, dim?, italic?, underline?}]`, a colour
    /// being 0-15 (named) or `#rrggbb`; `None` when nothing is styled.
    pub(crate) fn spans_json(&self) -> Option<Value> {
        if self.0.iter().all(|(style, _)| *style == Style::default()) {
            return None;
        }
        let json = |color: Color| match color {
            Color::Unset => None,
            Color::Named(index) => Some(Value::from(index)),
            Color::Rgb([r, g, b]) => Some(Value::from(format!("#{r:02x}{g:02x}{b:02x}"))),
        };
        Some(Value::Array(
            self.0
                .iter()
                .map(|(style, text)| {
                    let mut span = Map::new();
                    span.insert("text".into(), Value::from(text.as_str()));
                    for (key, color) in [("fg", style.fg), ("bg", style.bg)] {
                        if let Some(color) = json(color) {
                            span.insert(key.into(), color);
                        }
                    }
                    for (key, on) in [
                        ("bold", style.bold),
                        ("dim", style.dim),
                        ("italic", style.italic),
                        ("underline", style.underline),
                    ] {
                        if on {
                            span.insert(key.into(), Value::Bool(true));
                        }
                    }
                    Value::Object(span)
                })
                .collect(),
        ))
    }
}

impl Style {
    /// Applies one SGR parameter list; codes outside the allowlist, and colours with missing or
    /// out-of-range parts, change nothing.
    fn apply(&mut self, params: &str) {
        let mut codes = params.split(';');
        while let Some(code) = codes.next() {
            let mut parts = code.split(':');
            // An empty parameter is 0, as in `ESC [ m`.
            let Ok(number) = parts.next().map_or(Ok(0), |n| match n {
                "" => Ok(0),
                n => n.parse::<u16>(),
            }) else {
                continue;
            };
            match number {
                0 => *self = Style::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                // `4:0` is "no underline"; the other underline shapes draw one line.
                4 => self.underline = parts.next() != Some("0"),
                22 => (self.bold, self.dim) = (false, false),
                23 => self.italic = false,
                24 => self.underline = false,
                30..=37 => self.fg = Color::Named((number - 30) as u8),
                90..=97 => self.fg = Color::Named((number - 90 + 8) as u8),
                39 => self.fg = Color::Unset,
                40..=47 => self.bg = Color::Named((number - 40) as u8),
                100..=107 => self.bg = Color::Named((number - 100 + 8) as u8),
                49 => self.bg = Color::Unset,
                38 | 48 => {
                    let color = if code.contains(':') {
                        extended_color(&parts.collect::<Vec<_>>(), true)
                    } else {
                        // `38;5;n` and `38;2;r;g;b` take the parameters after them.
                        let kind = codes.next();
                        let count = match kind {
                            Some("5") => 1,
                            Some("2") => 3,
                            _ => 0,
                        };
                        let mut rest: Vec<&str> = kind.into_iter().collect();
                        rest.extend(codes.by_ref().take(count));
                        extended_color(&rest, false)
                    };
                    if let Some(color) = color {
                        if number == 38 {
                            self.fg = color;
                        } else {
                            self.bg = color;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The SGR that sets exactly this style from any other: a reset, then each part.
    fn sgr(&self) -> String {
        let mut codes = vec!["0".to_string()];
        for (on, code) in [
            (self.bold, "1"),
            (self.dim, "2"),
            (self.italic, "3"),
            (self.underline, "4"),
        ] {
            if on {
                codes.push(code.to_string());
            }
        }
        for (color, base, bright, extended) in [(self.fg, 30, 90, 38), (self.bg, 40, 100, 48)] {
            match color {
                Color::Unset => {}
                Color::Named(index @ 0..=7) => codes.push((base + index as u16).to_string()),
                Color::Named(index) => codes.push((bright + index as u16 - 8).to_string()),
                Color::Rgb([r, g, b]) => codes.push(format!("{extended};2;{r};{g};{b}")),
            }
        }
        format!("\u{1b}[{}m", codes.join(";"))
    }
}

/// `5;n` or `2;r;g;b` (the colon form may hold a colour space id first: `2::r:g:b`, `2:id:r:g:b`).
fn extended_color(parts: &[&str], colon: bool) -> Option<Color> {
    let byte = |part: Option<&&str>| part.and_then(|part| part.parse::<u8>().ok());
    match parts.first().copied() {
        Some("5") => byte(parts.get(1)).map(indexed_color),
        Some("2") => {
            let at = if colon && parts.len() >= 5 { 2 } else { 1 };
            Some(Color::Rgb([
                byte(parts.get(at))?,
                byte(parts.get(at + 1))?,
                byte(parts.get(at + 2))?,
            ]))
        }
        _ => None,
    }
}

/// A 256-colour index: 0-15 stay named, the rest are the standard cube and grey ramp.
fn indexed_color(index: u8) -> Color {
    match index {
        0..=15 => Color::Named(index),
        16..=231 => {
            let level = |value: u8| if value == 0 { 0 } else { 55 + 40 * value };
            let cube = index - 16;
            Color::Rgb([level(cube / 36), level(cube / 6 % 6), level(cube % 6)])
        }
        _ => {
            let grey = 8 + 10 * (index - 232);
            Color::Rgb([grey, grey, grey])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The status command's output is untrusted: each case gives the plain line and the spans,
    /// and the stored SGR form must read back to the same line.
    #[test]
    fn keeps_only_allowed_styles() {
        let red = "\u{1b}[1;31m";
        let long = format!("{red}a\u{1b}[32mb").repeat(100);
        let cases: Vec<(&str, Option<&str>, Option<Value>)> = vec![
            ("  plain line  \nsecond", Some("plain line"), None),
            ("\n \t\n", None, None),
            (
                "\u{1b}[0m\n\u{1b}[1;31mred\u{1b}[0m plain",
                Some("red plain"),
                Some(json!([{"text": "red", "fg": 1, "bold": true}, {"text": " plain"}])),
            ),
            (
                "\u{1b}[92m\n  green",
                Some("green"),
                Some(json!([{"text": "green", "fg": 10}])),
            ),
            (
                "\u{1b}[5;7;8;9mtext\u{1b}]0;title\u{7}\u{1b}[2Jx",
                Some("textx"),
                None,
            ),
            (
                "\u{1b}[38;5mA\u{1b}[38;2;300;0;0mB\u{1b}[38;2;1;2mC\u{1b}[99999999mD",
                Some("ABCD"),
                None,
            ),
            (
                "\u{1b}[38;5;196mX\u{1b}[48:2::0:0:255;3mY\u{1b}[22;23;39;49mZ\u{1b}[31",
                Some("XYZ"),
                Some(json!([
                    {"text": "X", "fg": "#ff0000"},
                    {"text": "Y", "fg": "#ff0000", "bg": "#0000ff", "italic": true},
                    {"text": "Z"},
                ])),
            ),
            (
                "\u{1b}[2;4mdim\u{1b}[4:0;48;5;244m!",
                Some("dim!"),
                Some(json!([
                    {"text": "dim", "dim": true, "underline": true},
                    {"text": "!", "bg": "#808080", "dim": true},
                ])),
            ),
        ];
        for (output, plain, spans) in cases {
            let line = first_display_line(output);
            assert_eq!(
                line.as_ref().map(DisplayLine::plain).as_deref(),
                plain,
                "{output:?}"
            );
            assert_eq!(
                line.as_ref().and_then(DisplayLine::spans_json),
                spans,
                "{output:?}"
            );
            if let Some(line) = line {
                assert_eq!(first_display_line(&line.to_sgr()), Some(line), "{output:?}");
            }
        }
        let line = first_display_line(&long).unwrap();
        assert_eq!(line.plain().chars().count(), MAX_CHARS);
        assert_eq!(line.0.len(), MAX_STYLED_RUNS + 1);
        assert_eq!(line.0.last().unwrap().0, Style::default());
        assert_eq!(first_display_line(&line.to_sgr()), Some(line));
    }
}
