//! What the host tells the core about the world outside it, once per turn.
//!
//! The core reads no clock and knows no timezone, so both arrive here. The same values therefore
//! always produce the same document, including the "Today" and "Yesterday" boundaries the
//! transcript computes against local midnight.

use ghostex_i18n::clock::Meridiem;
use serde::{Deserialize, Serialize};

/// Which locale-formatted rendering of a stamp a [`FormattedTime`] carries.
///
/// One variant per place the brain calls a locale formatter. There are exactly two today, both
/// `new Date(stamp).toLocaleString()` with V8's default arguments, and the brain has no `Intl.*`
/// call anywhere else (`docs/2026-09-21/rust-chat/SEAM.md` section 7.5).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FormattedTimeStyle {
    /// `new Date(startedAt).toLocaleString()`, the Codex context panel's "Started" row.
    ContextStartedAt,
    /// `new Date(stamp).toLocaleString()`, the account panel's recovery line.
    AccountDateTime,
}

/// One stamp the host has already rendered in the user's own locale.
///
/// The core cannot read a locale any more than it can read a clock, so a host that wants the
/// user's format rather than the crate's `en-US` fallback passes the rendering in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormattedTime {
    /// Which rendering this is.
    pub style: FormattedTimeStyle,
    /// The epoch milliseconds that were formatted.
    pub stamp_ms: i64,
    /// What the host's locale printed.
    pub text: String,
}

/// Which way round the user's region writes a short date.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DateOrder {
    /// `04/12`, `04/12/2025`: most of the world.
    #[default]
    DayMonth,
    /// `12/04`, `12/04/2025`: the United States and a few others.
    MonthDay,
    /// `12/04`, `2025/12/04`: China, Japan, Korea, Hungary, ISO.
    YearMonthDay,
}

/// How the user's computer or phone writes a date and a clock time.
///
/// CDXC:SessionChat 2026-12-08 WHY:
/// GitHub #1417: a US user with 24-hour time on saw December 4 as "04/12" and every time as
/// "8:13 PM", because the core wrote a fixed day/month and a 12-hour clock. The core reads no
/// locale, so the host reads the OS region and 24-hour switch (macOS, Linux, Windows, the browser,
/// the phone) and passes the result here; every chat time the core words goes through
/// [`ClockFormat::clock`] and [`ClockFormat::short_date`]. The default is the old look, for a host
/// that has not wired it.
///
/// CDXC:TimeFormat 2026-12-31 SEE-ALSO: the date order still comes from the region, but `hour24` is
/// what Settings > General > Time format says, on every host (the user's decision is in
/// packages/i18n/src/clock.rs), and `meridiem` how the app's language writes AM and PM.
/// SEE-ALSO: apps/desktop/src/app/gx_chat/platform.rs (desktop and web hosts),
/// apps/mobile/app/src/chat/rust/clockFormat.ts (the phone), packages/gx-chat-json/src/context_json.rs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClockFormat {
    /// `20:13` rather than `8:13 PM`.
    pub hour24: bool,
    /// Day, month and year order of a short date.
    pub date_order: DateOrder,
    /// What goes between a short date's numbers: `/`, `.` or `-`.
    pub date_separator: char,
    /// How the app's language writes AM and PM.
    #[serde(with = "meridiem_code")]
    pub meridiem: Meridiem,
}

/// [`Meridiem`] by its code; one this core doesn't know reads as `AM`/`PM`.
mod meridiem_code {
    use super::Meridiem;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(meridiem: &Meridiem, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(meridiem.code())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Meridiem, D::Error> {
        let code = String::deserialize(from)?;
        Ok(Meridiem::ALL
            .into_iter()
            .find(|meridiem| meridiem.code() == code)
            .unwrap_or_default())
    }
}

impl Default for ClockFormat {
    fn default() -> Self {
        Self {
            hour24: false,
            date_order: DateOrder::DayMonth,
            date_separator: '/',
            meridiem: Meridiem::AmPm,
        }
    }
}

impl ClockFormat {
    /// A time of day: `8:13 PM`, or `20:13` on a 24-hour clock.
    pub fn clock(&self, hour: u32, minute: u32) -> String {
        ghostex_i18n::clock::write(self.hour24, self.meridiem, hour, minute, None)
    }

    /// [`Self::clock`] with its seconds: `8:13:05 PM` or `20:13:05`.
    pub fn clock_with_seconds(&self, hour: u32, minute: u32, second: u32) -> String {
        ghostex_i18n::clock::write(self.hour24, self.meridiem, hour, minute, Some(second))
    }

    /// This region's dates with the time of day as Settings and the app's language say.
    pub fn with_time_from_settings(mut self) -> Self {
        self.hour24 = ghostex_i18n::clock::hour24();
        self.meridiem = Meridiem::of(ghostex_i18n::language());
        self
    }

    /// A date without its year in the region's order: `04/12`, `12/04` or `04.12`.
    pub fn short_date(&self, month: u32, day: u32) -> String {
        let sep = self.date_separator;
        match self.date_order {
            DateOrder::DayMonth => format!("{day:02}{sep}{month:02}"),
            DateOrder::MonthDay | DateOrder::YearMonthDay => format!("{month:02}{sep}{day:02}"),
        }
    }

    /// The format an OS's own short date and time patterns describe: strftime (`%m/%d/%Y` and
    /// `%r`, from Linux's `locale`), or ICU and Windows letters (`dd.MM.yyyy` and `HH:mm`, `M/d/yyyy`
    /// and `h:mm tt`). What a pattern does not settle keeps `fallback`'s answer.
    pub fn from_patterns(date: &str, time: &str, fallback: ClockFormat) -> Self {
        let mut format = fallback;
        if let Some((order, separator)) = date_pattern_order(date) {
            format.date_order = order;
            format.date_separator = separator;
        }
        if let Some(hour24) = time_pattern_hour24(time) {
            format.hour24 = hour24;
        }
        format
    }

    /// The usual format of a locale name (`en_US`, `de-DE`, `ja_JP.UTF-8`), for a host whose OS
    /// gives only the region: day/month and 24-hour unless the region writes otherwise.
    pub fn for_locale(name: &str) -> Self {
        let name = name.split(['.', '@']).next().unwrap_or_default();
        let mut parts = name.split(['_', '-']);
        let language = parts.next().unwrap_or_default().to_ascii_lowercase();
        let region = parts
            .rfind(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
            .map(str::to_ascii_uppercase)
            .unwrap_or_default();
        let region = region.as_str();
        let language = language.as_str();
        let month_day = matches!(
            region,
            "US" | "PH" | "PR" | "AS" | "GU" | "MP" | "UM" | "VI" | "FM" | "MH" | "PW" | "BZ"
        );
        let year_first = matches!(
            region,
            "CN" | "JP" | "KR" | "TW" | "HU" | "LT" | "MN" | "SE" | "CA" | "ZA" | "IR" | "KP"
        ) || (region.is_empty()
            && matches!(language, "zh" | "ja" | "ko" | "hu" | "lt" | "mn" | "sv"));
        let hour12 = matches!(
            region,
            "US" | "CA"
                | "AU"
                | "NZ"
                | "IN"
                | "PH"
                | "PK"
                | "BD"
                | "EG"
                | "SA"
                | "KR"
                | "TW"
                | "MY"
                | "JO"
                | "PR"
                | "IE"
        ) && !(region == "CA" && language == "fr");
        let dotted = matches!(
            region,
            "DE" | "AT"
                | "CH"
                | "LI"
                | "RU"
                | "UA"
                | "BY"
                | "KZ"
                | "PL"
                | "CZ"
                | "SK"
                | "FI"
                | "NO"
                | "DK"
                | "TR"
                | "RO"
                | "BG"
                | "HR"
                | "RS"
                | "SI"
                | "EE"
                | "LV"
                | "AZ"
                | "IS"
                | "HU"
                | "MK"
                | "BA"
                | "ME"
                | "AM"
                | "GE"
        );
        let dashed = matches!(region, "NL" | "SE" | "LT" | "CA" | "CN" | "DK");
        ClockFormat {
            hour24: !hour12,
            date_order: if year_first {
                DateOrder::YearMonthDay
            } else if month_day {
                DateOrder::MonthDay
            } else {
                DateOrder::DayMonth
            },
            date_separator: if region == "DK" {
                '.'
            } else if dashed {
                '-'
            } else if dotted {
                '.'
            } else {
                '/'
            },
            meridiem: Meridiem::AmPm,
        }
    }

    /// A date with its year in the region's order: `04/12/2025`, `12/04/2025` or `2025/12/04`.
    pub fn date_with_year(&self, year: i64, month: u32, day: u32) -> String {
        let sep = self.date_separator;
        match self.date_order {
            DateOrder::DayMonth => format!("{day:02}{sep}{month:02}{sep}{year}"),
            DateOrder::MonthDay => format!("{month:02}{sep}{day:02}{sep}{year}"),
            DateOrder::YearMonthDay => format!("{year}{sep}{month:02}{sep}{day:02}"),
        }
    }
}

/// Day, month and year order and the separator of a short date pattern, `None` when it names no
/// day and month.
fn date_pattern_order(pattern: &str) -> Option<(DateOrder, char)> {
    let mut fields: Vec<char> = Vec::new();
    let mut separator = None;
    let mut chars = pattern.chars().peekable();
    let push = |field: char, fields: &mut Vec<char>| {
        if fields.last() != Some(&field) {
            fields.push(field);
        }
    };
    while let Some(c) = chars.next() {
        if c == '%' {
            // strftime: skip GNU's `-`, `_`, `0`, `^`, `#` flags and `E`/`O` modifiers.
            while matches!(chars.peek(), Some('-' | '_' | '0' | '^' | '#' | 'E' | 'O')) {
                chars.next();
            }
            match chars.next() {
                Some('d' | 'e') => push('d', &mut fields),
                Some('m' | 'b' | 'B' | 'h') => push('m', &mut fields),
                Some('y' | 'Y' | 'C' | 'G' | 'g') => push('y', &mut fields),
                Some('D') => {
                    for field in ['m', 'd', 'y'] {
                        push(field, &mut fields);
                    }
                    separator.get_or_insert('/');
                }
                Some('F') => {
                    for field in ['y', 'm', 'd'] {
                        push(field, &mut fields);
                    }
                    separator.get_or_insert('-');
                }
                _ => {}
            }
            continue;
        }
        match c {
            'd' => push('d', &mut fields),
            'M' | 'L' => push('m', &mut fields),
            'y' | 'Y' | 'u' => push('y', &mut fields),
            '/' | '.' | '-' if !fields.is_empty() => {
                separator.get_or_insert(c);
            }
            _ => {}
        }
    }
    let day = fields.iter().position(|field| *field == 'd')?;
    let month = fields.iter().position(|field| *field == 'm')?;
    let year = fields.iter().position(|field| *field == 'y');
    let order = if year.is_some_and(|year| year < month && year < day) {
        DateOrder::YearMonthDay
    } else if month < day {
        DateOrder::MonthDay
    } else {
        DateOrder::DayMonth
    };
    Some((order, separator.unwrap_or('/')))
}

/// Whether a time pattern is on a 24-hour clock, `None` when it names no hour.
fn time_pattern_hour24(pattern: &str) -> Option<bool> {
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            while matches!(chars.peek(), Some('-' | '_' | '0' | '^' | '#' | 'E' | 'O')) {
                chars.next();
            }
            match chars.next() {
                Some('H' | 'k' | 'T' | 'R') => return Some(true),
                Some('I' | 'l' | 'r' | 'p' | 'P') => return Some(false),
                _ => {}
            }
            continue;
        }
        match c {
            'H' | 'k' => return Some(true),
            'h' | 'K' => return Some(false),
            _ => {}
        }
    }
    None
}

/// The host's clock and locale for this turn.
///
/// Not `Copy`: [`ChatContext::formatted_times`] owns its strings. Pass it by reference inside the
/// crate and build it with [`ChatContext::at`] plus the `with_*` setters outside it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatContext {
    /// Epoch milliseconds, the same number `Date.now()` returns.
    ///
    /// Every deadline, elapsed label, retry backoff and settle hold is measured against it.
    pub now_ms: f64,
    /// Minutes to add to UTC to get the user's local time, the negation of
    /// `Date.prototype.getTimezoneOffset()`.
    ///
    /// `crate::transcript::message_time` (ported from
    /// `packages/shared/session-chat-presentation/message-time.ts`) groups rows by local midnight,
    /// which is the only timezone-dependent rule in the brain.
    pub utc_offset_minutes: i32,
    /// The host's uniform random draws for this turn, in `[0, 1)`, consumed in order.
    ///
    /// The core generates no random values. The one rule that needs them is the working strip's
    /// stint word (`pickSessionChatWorkingWord`), and it can draw twice in a single turn: the
    /// `useState` initializer, then the `useEffect` that immediately replaces it when the first
    /// computation already sees a working session. Two slots is therefore the whole supply.
    pub random_units: [f64; 2],
    /// The host's fresh random ids for this turn, consumed in order.
    ///
    /// The core mints no identities either. Two rules need one: the model-selection intent
    /// (`crypto.randomUUID()` in `model-selection.ts`) and the model picker's request id. A host
    /// passes two draws of 128 random bits and [`ChatContext::random_id`] lays them out as a
    /// version 4 UUID.
    ///
    /// Numbers rather than strings so this type stays UniFFI friendly.
    pub random_ids: [u128; 2],
    /// Stamps the host has already rendered in the user's locale, for this turn.
    ///
    /// Empty is the normal case and means "use the crate's own `en-US` rendering", which is what
    /// the TypeScript brain printed under V8's default. A desktop
    /// or mobile host that wants the user's real locale fills the entries it knows the stamps for;
    /// anything it leaves out falls back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub formatted_times: Vec<FormattedTime>,
    /// Every clock value the brain read during this turn, in order, when the host knows them.
    ///
    /// The TypeScript read `Date.now()` more than once inside one call, and some of those reads
    /// were LATCHED: the stall watchdog's `now`, a `setNow(Date.now())` inside an interval's
    /// callback, the `useState(Date.now)` of the first render. They are not the first read of the
    /// call, so a core that measures everything against [`ChatContext::now_ms`] lands a
    /// millisecond early on a fraction of turns, and a latched millisecond is republished for the
    /// rest of the session. The replay that checked the port passed the recording's `c` queue here
    /// (index 0 is `now_ms` itself) and the core takes the k-th read where the TypeScript took it
    /// ([`crate::state::CoreState::read_clock`]). Empty for a live host, whose reads all answer
    /// `now_ms`: nothing here changes behaviour, only the millisecond.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clock_reads: Vec<f64>,
    /// How the user's region writes dates and times ([`ClockFormat`]).
    #[serde(default)]
    pub clock_format: ClockFormat,
    /// How long an answer from the Inbox, Catch up or a notice waits behind its Undo, from the
    /// Unsend setting (`composer::unsend::answer_wait_from_settings`). `None` from a
    /// host that shows no Undo, where nothing ever waits.
    #[serde(default)]
    pub undo_ms: Option<u64>,
}

impl ChatContext {
    /// A context at `now_ms` in UTC, for a host that has not wired its offset yet.
    ///
    /// This is the constructor every caller should start from. Build the rest with the `with_*`
    /// setters rather than an exhaustive struct literal: a field added here then costs the host
    /// nothing, where a literal stops compiling. See "API changes for the host" in
    /// `docs/2026-09-21/rust-chat/PROGRESS.md`.
    pub fn at(now_ms: f64) -> Self {
        Self {
            now_ms,
            utc_offset_minutes: 0,
            random_units: [0.0; 2],
            random_ids: [0; 2],
            formatted_times: Vec::new(),
            clock_reads: Vec::new(),
            clock_format: ClockFormat::default(),
            undo_ms: None,
        }
    }

    /// The same context with how long an answer can be undone.
    #[must_use]
    pub fn with_undo_ms(mut self, undo_ms: u64) -> Self {
        self.undo_ms = Some(undo_ms);
        self
    }

    /// The same context with the user's date and clock format.
    #[must_use]
    pub fn with_clock_format(mut self, format: ClockFormat) -> Self {
        self.clock_format = format;
        self
    }

    /// The same context with every clock read of this turn, in order, `now_ms` first.
    #[must_use]
    pub fn with_clock_reads(mut self, reads: Vec<f64>) -> Self {
        self.clock_reads = reads;
        self
    }

    /// The `index`-th clock read of this turn.
    ///
    /// Past the end of what the host recorded, the LAST read: it is the latest clock the turn
    /// saw, which is what a read the TypeScript made after it would have returned. With no reads
    /// at all (a live host), `now_ms`.
    pub fn clock_read(&self, index: usize) -> f64 {
        self.clock_reads
            .get(index)
            .or_else(|| self.clock_reads.last())
            .copied()
            .unwrap_or(self.now_ms)
    }

    /// The same context with the host's offset east of UTC, in minutes.
    #[must_use]
    pub fn with_utc_offset_minutes(mut self, minutes: i32) -> Self {
        self.utc_offset_minutes = minutes;
        self
    }

    /// The same context with this turn's two uniform draws in `[0, 1)`.
    #[must_use]
    pub fn with_random_units(mut self, units: [f64; 2]) -> Self {
        self.random_units = units;
        self
    }

    /// The same context with this turn's two 128-bit identity draws.
    #[must_use]
    pub fn with_random_ids(mut self, ids: [u128; 2]) -> Self {
        self.random_ids = ids;
        self
    }

    /// The same context with the host's locale-formatted times for this turn.
    #[must_use]
    pub fn with_formatted_times(mut self, times: Vec<FormattedTime>) -> Self {
        self.formatted_times = times;
        self
    }

    /// The host's rendering of `stamp_ms` in `style`, or `None` when the host supplied none.
    ///
    /// A caller that gets `None` falls back to the crate's own `en-US` formatter (V8's default
    /// under Bun), which is what a host that has not wired its locale gets.
    pub fn formatted_time(&self, style: FormattedTimeStyle, stamp_ms: i64) -> Option<&str> {
        self.formatted_times
            .iter()
            .find(|entry| entry.style == style && entry.stamp_ms == stamp_ms)
            .map(|entry| entry.text.as_str())
    }

    /// One of the turn's random ids, as the canonical lowercase UUID text.
    ///
    /// The version and variant bits are forced the way `crypto.randomUUID()` sets them, so a host
    /// may pass raw entropy and still get a valid version 4 UUID, and a UUID parsed back to a
    /// number prints as itself.
    pub fn random_id(&self, slot: usize) -> String {
        let bits = self.random_ids.get(slot).copied().unwrap_or_default();
        let bytes = bits.to_be_bytes();
        let mut out = String::with_capacity(36);
        for (index, byte) in bytes.iter().enumerate() {
            if matches!(index, 4 | 6 | 8 | 10) {
                out.push('-');
            }
            let byte = match index {
                6 => (byte & 0x0f) | 0x40,
                8 => (byte & 0x3f) | 0x80,
                _ => *byte,
            };
            out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
            out.push(char::from_digit(u32::from(byte & 0x0f), 16).unwrap_or('0'));
        }
        out
    }

    /// `now_ms` as the integer milliseconds every stored timestamp is compared against.
    ///
    /// Rounded rather than truncated so a host that passes a fractional clock cannot drift a
    /// comparison by a millisecond against one that passes whole numbers.
    pub fn now_millis(&self) -> i64 {
        self.now_ms.round() as i64
    }
}

#[cfg(test)]
mod clock_format_tests {
    use super::{ClockFormat, DateOrder};

    fn format(hour24: bool, date_order: DateOrder, date_separator: char) -> ClockFormat {
        ClockFormat {
            hour24,
            date_order,
            date_separator,
            meridiem: Meridiem::AmPm,
        }
    }

    #[test]
    fn os_patterns_read_as_their_order_and_clock() {
        let base = ClockFormat::default();
        let read = |date, time| ClockFormat::from_patterns(date, time, base);
        // Linux `locale d_fmt t_fmt`.
        assert_eq!(
            read("%m/%d/%Y", "%r"),
            format(false, DateOrder::MonthDay, '/')
        );
        assert_eq!(
            read("%d.%m.%Y", "%T"),
            format(true, DateOrder::DayMonth, '.')
        );
        assert_eq!(
            read("%Y年%m月%d日", "%H時%M分%S秒"),
            format(true, DateOrder::YearMonthDay, '/')
        );
        assert_eq!(read("%F", "%R"), format(true, DateOrder::YearMonthDay, '-'));
        // Windows and ICU.
        assert_eq!(
            read("M/d/yyyy", "HH:mm"),
            format(true, DateOrder::MonthDay, '/')
        );
        assert_eq!(
            read("dd-MM-yyyy", "h:mm tt"),
            format(false, DateOrder::DayMonth, '-')
        );
        assert_eq!(
            read("y. MM. dd.", "H:mm"),
            format(true, DateOrder::YearMonthDay, '.')
        );
        // Nothing to read keeps the fallback.
        assert_eq!(read("", ""), base);
    }

    #[test]
    fn locale_names_read_as_their_regions_usual_format() {
        assert_eq!(
            ClockFormat::for_locale("en_US"),
            format(false, DateOrder::MonthDay, '/')
        );
        assert_eq!(
            ClockFormat::for_locale("en_GB.UTF-8"),
            format(true, DateOrder::DayMonth, '/')
        );
        assert_eq!(
            ClockFormat::for_locale("de-DE"),
            format(true, DateOrder::DayMonth, '.')
        );
        assert_eq!(
            ClockFormat::for_locale("ja_JP"),
            format(true, DateOrder::YearMonthDay, '/')
        );
    }
}
