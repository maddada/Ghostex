//! The one place that writes a time of day a person reads: `1:30 PM` or `13:30`.
//!
//! CDXC:TimeFormat 2026-12-31 DECISION:
//! User: "pls in settings general add ability to set PM vs 24h time and if we pick pm (default) then
//! please everywhere set it to show pm not 24h (i hate 24h time personally)". Settings > General >
//! Time format ([`SETTING_KEY`]) decides it for everyone, new and existing users: `1:30 PM` unless
//! they pick `13:30`. The computer's own 24-hour switch no longer does (it did for chat times,
//! GitHub #1417); its date order still stands, and dates stay as they were.
//!
//! Every clock time a person or an agent reads goes through [`time`] or [`pattern`]: the server
//! through `server/src/clock_text.rs`, the desktop and the browser version through
//! `apps/desktop/src/app/helpers/clock.rs`, the chat core through `ClockFormat::clock`, and the
//! phone through `src/time/clock.ts`. Machine output keeps its own form: ISO times, JSON, logs, file
//! names, the database, and what a command or a time field takes as input. `cargo xtask typecheck`
//! refuses a new `%H:%M` or `%p` elsewhere (tooling/xtask/src/clock_times.rs).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{language, Language};

/// The settings key the choice is saved under.
pub const SETTING_KEY: &str = "timeFormat";
/// `1:30 PM`, the default.
pub const TWELVE_HOUR: &str = "12h";
/// `13:30`.
pub const TWENTY_FOUR_HOUR: &str = "24h";

static HOUR24: AtomicBool = AtomicBool::new(false);

/// Whether times are written as `13:30`.
pub fn hour24() -> bool {
    HOUR24.load(Ordering::Relaxed)
}

/// Switches to the format a settings object saves under [`SETTING_KEY`]; true when it changed.
pub fn set_from_setting(value: Option<&str>) -> bool {
    let hour24 = value == Some(TWENTY_FOUR_HOUR);
    HOUR24.swap(hour24, Ordering::Relaxed) != hour24
}

/// [`set_from_setting`] from the settings file's object, for a program without a settings watch.
pub fn set_from_settings(settings: Option<&serde_json::Map<String, serde_json::Value>>) -> bool {
    set_from_setting(
        settings
            .and_then(|settings| settings.get(SETTING_KEY))
            .and_then(serde_json::Value::as_str),
    )
}

/// How a language writes AM and PM, and on which side of the time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Meridiem {
    /// `1:30 PM`: English, and the languages that have no word of their own in use.
    #[default]
    AmPm,
    /// `1:30 p. m.`
    Spanish,
    /// `下午1:30`
    Chinese,
    /// `午後1:30`
    Japanese,
    /// `ÖS 1:30`
    Turkish,
}

impl Meridiem {
    pub const ALL: [Meridiem; 5] = [
        Meridiem::AmPm,
        Meridiem::Spanish,
        Meridiem::Chinese,
        Meridiem::Japanese,
        Meridiem::Turkish,
    ];

    pub fn of(language: Language) -> Meridiem {
        match language {
            Language::Spanish => Meridiem::Spanish,
            Language::ChineseSimplified => Meridiem::Chinese,
            Language::Japanese => Meridiem::Japanese,
            Language::Turkish => Meridiem::Turkish,
            _ => Meridiem::AmPm,
        }
    }

    /// The name the phone sends it under (`src/time/clock.ts`).
    pub fn code(self) -> &'static str {
        match self {
            Meridiem::AmPm => "amPm",
            Meridiem::Spanish => "spanish",
            Meridiem::Chinese => "chinese",
            Meridiem::Japanese => "japanese",
            Meridiem::Turkish => "turkish",
        }
    }

    /// The one with this [`code`](Self::code); one this build doesn't know writes `AM`/`PM`.
    pub fn from_code(code: &str) -> Meridiem {
        Meridiem::ALL
            .into_iter()
            .find(|meridiem| meridiem.code() == code)
            .unwrap_or_default()
    }

    /// What goes before and after a morning's or an afternoon's time, spaces included.
    pub fn around(self, afternoon: bool) -> (&'static str, &'static str) {
        match (self, afternoon) {
            (Meridiem::AmPm, false) => ("", " AM"),
            (Meridiem::AmPm, true) => ("", " PM"),
            (Meridiem::Spanish, false) => ("", " a. m."),
            (Meridiem::Spanish, true) => ("", " p. m."),
            (Meridiem::Chinese, false) => ("上午", ""),
            (Meridiem::Chinese, true) => ("下午", ""),
            (Meridiem::Japanese, false) => ("午前", ""),
            (Meridiem::Japanese, true) => ("午後", ""),
            (Meridiem::Turkish, false) => ("ÖÖ ", ""),
            (Meridiem::Turkish, true) => ("ÖS ", ""),
        }
    }
}

thread_local! {
    static GIVEN: Cell<Option<(bool, Meridiem)>> = const { Cell::new(None) };
}

/// Runs `work` with times written this way, whatever this process's settings and language say: for
/// a host that hands its format in with the call, as the phone does with a chart.
pub fn with_format<R>(hour24: bool, meridiem: Meridiem, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<(bool, Meridiem)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            GIVEN.set(self.0);
        }
    }
    let _restore = Restore(GIVEN.replace(Some((hour24, meridiem))));
    work()
}

fn format_now() -> (bool, Meridiem) {
    GIVEN
        .get()
        .unwrap_or_else(|| (hour24(), Meridiem::of(language())))
}

/// A time of day written out: `1:30 PM` or `13:30`, with `:05` after the minutes when `second` is
/// given.
pub fn write(
    hour24: bool,
    meridiem: Meridiem,
    hour: u32,
    minute: u32,
    second: Option<u32>,
) -> String {
    let second = second.map_or(String::new(), |second| format!(":{second:02}"));
    if hour24 {
        return format!("{hour:02}:{minute:02}{second}");
    }
    let (before, after) = meridiem.around(hour >= 12);
    let hour = match hour % 12 {
        0 => 12,
        hour => hour,
    };
    format!("{before}{hour}:{minute:02}{second}{after}")
}

/// A time of day as Settings says, in the app's language: `1:30 PM` or `13:30`.
pub fn time(hour: u32, minute: u32) -> String {
    let (hour24, meridiem) = format_now();
    write(hour24, meridiem, hour, minute, None)
}

/// [`time`] with its seconds: `1:30:05 PM` or `13:30:05`.
pub fn time_with_seconds(hour: u32, minute: u32, second: u32) -> String {
    let (hour24, meridiem) = format_now();
    write(hour24, meridiem, hour, minute, Some(second))
}

/// A strftime pattern with the time put in for its `{time}` or `{time:s}` (with seconds), ready
/// for the date library to fill in the rest: `"%b %-d {time}"` gives `"%b %-d 1:30 PM"`.
pub fn pattern(pattern: &str, hour: u32, minute: u32, second: u32) -> String {
    pattern
        .replace("{time:s}", &time_with_seconds(hour, minute, second))
        .replace("{time}", &time(hour, minute))
}

/// A time of day somebody typed, whichever way Settings writes it: `13:30`, `1:30 PM`, `1:30pm`,
/// `1 pm`, `1.30 p.m.`, or with this language's own words. `None` for anything else.
pub fn parse(text: &str) -> Option<(u32, u32)> {
    let text = text.trim().to_lowercase();
    let words = |afternoon: bool| {
        Meridiem::ALL
            .into_iter()
            .flat_map(move |meridiem| {
                let (before, after) = meridiem.around(afternoon);
                [before, after]
            })
            .map(squeezed)
            .chain([if afternoon { "p" } else { "a" }.to_string()])
            .filter(|word| !word.is_empty())
    };
    let squeezed_text = squeezed(&text);
    // The longest word first, so "pm" is not read as an "m" left over after "p".
    let mut found: Option<(bool, String)> = None;
    for afternoon in [false, true] {
        for word in words(afternoon) {
            let rest = squeezed_text
                .strip_suffix(word.as_str())
                .or_else(|| squeezed_text.strip_prefix(word.as_str()));
            if let Some(rest) = rest {
                if found
                    .as_ref()
                    .is_none_or(|(_, kept)| rest.len() < kept.len())
                {
                    found = Some((afternoon, rest.to_string()));
                }
            }
        }
    }
    let digits = found
        .as_ref()
        .map_or(squeezed_text.as_str(), |(_, rest)| rest);
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (number(hour)?, number(minute)?),
        Some(_) => return None,
        // An hour alone needs its AM or PM: "9" could be either.
        None if found.is_some() => (number(digits)?, 0),
        None => return None,
    };
    if minute > 59 {
        return None;
    }
    match found {
        Some((afternoon, _)) if (1..=12).contains(&hour) => {
            Some((hour % 12 + if afternoon { 12 } else { 0 }, minute))
        }
        // Midnight as some write it: "0:30 AM".
        Some((false, _)) if hour == 0 => Some((0, minute)),
        // "13:30 PM" says the same thing twice, which is clear enough.
        Some((true, _)) if (13..=23).contains(&hour) => Some((hour, minute)),
        None if hour <= 23 => Some((hour, minute)),
        _ => None,
    }
}

fn number(text: &str) -> Option<u32> {
    ((1..=2).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())?
}

/// Lowercase without spaces, and with the dots of "p.m." gone and the one in "1.30" a colon.
fn squeezed(text: &str) -> String {
    let characters: Vec<char> = text
        .to_lowercase()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let digit = |index: usize| {
        characters
            .get(index)
            .is_some_and(|character: &char| character.is_ascii_digit())
    };
    let mut out = String::new();
    for (index, character) in characters.iter().enumerate() {
        match character {
            '.' if index > 0 && digit(index - 1) && digit(index + 1) => out.push(':'),
            '.' => {}
            '：' => out.push(':'),
            character => out.push(*character),
        }
    }
    out
}

/// `text` with each English `1:30 PM` in it written the app's way. A sentence the server finished
/// comes in English with its times already in it ([`crate::tr_sent`]).
pub(crate) fn in_language(text: &str) -> String {
    let meridiem = Meridiem::of(language());
    if meridiem == Meridiem::AmPm {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = [" AM", " PM"]
        .iter()
        .filter_map(|word| rest.find(word))
        .min()
    {
        let (before, after) = rest.split_at(at);
        let clock_start = before
            .rfind(|character: char| !character.is_ascii_digit() && character != ':')
            .map_or(0, |index| {
                index + before[index..].chars().next().map_or(1, char::len_utf8)
            });
        let clock = &before[clock_start..];
        let ends = !after[3..].starts_with(|next: char| next.is_alphanumeric());
        if ends && clock.contains(':') && parse(clock).is_some() {
            let (word_before, word_after) = meridiem.around(after.starts_with(" PM"));
            out.push_str(&before[..clock_start]);
            out.push_str(word_before);
            out.push_str(clock);
            out.push_str(word_after);
        } else {
            out.push_str(before);
            out.push_str(&after[..3]);
        }
        rest = &after[3..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_both_ways() {
        let twelve = |hour, minute| write(false, Meridiem::AmPm, hour, minute, None);
        assert_eq!(twelve(0, 0), "12:00 AM");
        assert_eq!(twelve(9, 5), "9:05 AM");
        assert_eq!(twelve(12, 0), "12:00 PM");
        assert_eq!(twelve(13, 30), "1:30 PM");
        assert_eq!(write(true, Meridiem::Turkish, 9, 5, None), "09:05");
        assert_eq!(write(false, Meridiem::AmPm, 13, 30, Some(5)), "1:30:05 PM");
        assert_eq!(write(false, Meridiem::Spanish, 13, 30, None), "1:30 p. m.");
        assert_eq!(write(false, Meridiem::Chinese, 0, 30, None), "上午12:30");
        assert_eq!(write(false, Meridiem::Japanese, 13, 30, None), "午後1:30");
        assert_eq!(write(false, Meridiem::Turkish, 13, 30, None), "ÖS 1:30");
    }

    #[test]
    fn reads_both_ways() {
        for text in [
            "13:30",
            "1:30 PM",
            "1:30pm",
            "1.30 p.m.",
            "1:30 p. m.",
            "下午1:30",
            "午後1:30",
            "ÖS 1:30",
        ] {
            assert_eq!(parse(text), Some((13, 30)), "{text}");
        }
        assert_eq!(parse("1 pm"), Some((13, 0)));
        assert_eq!(parse("12 am"), Some((0, 0)));
        assert_eq!(parse("0:30 AM"), Some((0, 30)));
        assert_eq!(parse("12:15 PM"), Some((12, 15)));
        assert_eq!(parse("9:05"), Some((9, 5)));
        for text in ["", "9", "25:00", "9:5", "9:60", "0:30 PM", "soon", "pm"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn every_language_reads_what_it_writes() {
        for meridiem in Meridiem::ALL {
            for hour in 0..24 {
                let text = write(false, meridiem, hour, 7, None);
                assert_eq!(parse(&text), Some((hour, 7)), "{text}");
            }
        }
    }

    #[test]
    fn a_format_handed_in_holds_for_that_call_alone() {
        let before = time(13, 30);
        assert_eq!(with_format(true, Meridiem::AmPm, || time(13, 30)), "13:30");
        assert_eq!(
            with_format(false, Meridiem::from_code("japanese"), || time(13, 30)),
            "午後1:30"
        );
        assert_eq!(time(13, 30), before);
        assert_eq!(Meridiem::from_code("unknown"), Meridiem::AmPm);
    }
}
