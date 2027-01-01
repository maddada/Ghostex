//! The timestamp label and tooltip under a message.
//!
//! Ported from `packages/shared/session-chat-presentation/message-time.ts`.
//!
//! The TypeScript read the host's timezone through `Date`'s local accessors. The core cannot, so
//! the boundary is computed from [`ChatContext::utc_offset_minutes`] instead
//! (`docs/2026-09-21/rust-chat/FAMILIES.md`, family b's open question, answered). One offset is
//! applied to both stamps, which is also what the rounded day difference below was already written
//! to survive.

use serde_json::{json, Value};

use crate::state::{ChatContext, ClockFormat, DateOrder};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const MS_PER_DAY: i64 = 86_400_000;

/// A local calendar date and time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    /// 1 to 12, the way a calendar writes it; `Date.getMonth()` is this minus one.
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// Days since the epoch in local time, which is what the day boundary compares.
    pub local_day: i64,
}

/// Civil date from days since 1970-01-01, Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// The local wall clock for an epoch stamp under `utc_offset_minutes`.
pub fn civil(epoch_ms: i64, utc_offset_minutes: i32) -> Civil {
    let local = epoch_ms + i64::from(utc_offset_minutes) * 60_000;
    let local_day = local.div_euclid(MS_PER_DAY);
    let time_of_day = local.rem_euclid(MS_PER_DAY);
    let (year, month, day) = civil_from_days(local_day);
    Civil {
        year,
        month,
        day,
        hour: (time_of_day / 3_600_000) as u32,
        minute: (time_of_day / 60_000 % 60) as u32,
        local_day,
    }
}

fn clock_time(at: Civil, format: &ClockFormat) -> String {
    format.clock(at.hour, at.minute)
}

/// The local clock time of an epoch stamp, `6:20 PM` or `18:20`.
pub(crate) fn clock_label(epoch_ms: i64, context: &ChatContext) -> String {
    clock_time(
        civil(epoch_ms, context.utc_offset_minutes),
        &context.clock_format,
    )
}

/// The heading of a day in a chat that has them: "Today", "Yesterday", "Monday, 28 December", with
/// the year once it differs.
pub(crate) fn day_heading(at: Civil, context: &ChatContext) -> String {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let today = civil(context.now_millis(), context.utc_offset_minutes);
    match today.local_day - at.local_day {
        ..=0 => return "Today".to_string(),
        1 => return "Yesterday".to_string(),
        _ => {}
    }
    // 1970-01-01 was a Thursday.
    let weekday = DAYS[(at.local_day + 4).rem_euclid(7) as usize];
    let month = MONTHS[(at.month - 1) as usize];
    let date = match context.clock_format.date_order {
        DateOrder::DayMonth => format!("{} {month}", at.day),
        DateOrder::MonthDay | DateOrder::YearMonthDay => format!("{month} {}", at.day),
    };
    if at.year == today.year {
        format!("{weekday}, {date}")
    } else {
        format!("{weekday}, {date} {}", at.year)
    }
}

fn ordinal_suffix(day: u32) -> &'static str {
    if (11..=13).contains(&(day % 100)) {
        return "th";
    }
    match day % 10 {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    }
}

/// How long ago `at_ms` was, as the Chat Resources list words it: "now" under a minute, "4m", "23h",
/// "6d", "7w", then "1y", never more than three characters. Elapsed time, not calendar days,
/// so it needs no timezone and both renderers can recompute it as the clock moves.
///
/// CDXC:SessionChat 2026-10-28 DECISION:
/// User, of the Chat Resources rows: "i wanna see how long ago the question was sent to me". The row's right end says this instead of the clock time (the hover still has the full date and time), and the open list keeps it current. The phone mirrors this in questionAge.ts (`ageLabel`).
///
/// CDXC:Inbox 2026-12-29 DECISION:
/// User: "i want time to have specific max width so all the times have same width always like 3 chars max for time for yesterday for example it can say 1d and 2d etc 7w stuff like that". Days from the first full one, weeks from the seventh day and years after that. Supersedes the 2026-12-26 hours for the day before ("26h").
pub fn age_label(now_ms: i64, at_ms: i64) -> String {
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    match minutes {
        0 => "now".to_string(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        1440..=10_079 => format!("{}d", minutes / 1440),
        10_080..=525_599 => format!("{}w", minutes / 10_080),
        _ => format!("{}y", minutes / 525_600),
    }
}

/// When [`age_label`] of `at_ms` next reads differently, seen from `now_ms`: the next minute for
/// the first hour, then the next hour, day, week and year. What a
/// kept list of ages waits for, instead of building itself again every minute of every row.
pub fn age_label_changes_at(now_ms: i64, at_ms: i64) -> i64 {
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    let next = match minutes {
        0..=59 => minutes + 1,
        60..=1439 => (minutes / 60 + 1) * 60,
        1440..=10_079 => (minutes / 1440 + 1) * 1440,
        // The 52nd week ends a day early, at the first year.
        10_080..=525_599 => ((minutes / 10_080 + 1) * 10_080).min(525_600),
        _ => (minutes / 525_600 + 1) * 525_600,
    };
    at_ms + next * 60_000
}

/// CDXC:SessionChat 2026-09-19 WHY:
/// The label under a message is a day-aware timestamp: today `5:48 AM`, yesterday
/// `yesterday at 5:48 AM`, older `26/07 5:48 AM`, with the year once it differs; the hover title is
/// `5:48 AM, 26th July 2026`. Both renderers read the same function so the two transcripts cannot
/// word a stamp differently. Since 2026-12-08 the clock and the date order are the host's
/// [`ClockFormat`] (GitHub #1417): `07/26 17:48` and `17:48, July 26, 2026` for a US region on a
/// 24-hour clock.
pub fn message_time(timestamp: Option<i64>, context: &ChatContext) -> Value {
    let Some(timestamp) = timestamp else {
        return Value::Null;
    };
    let at = civil(timestamp, context.utc_offset_minutes);
    let today = civil(context.now_millis(), context.utc_offset_minutes);
    let format = &context.clock_format;
    let time = clock_time(at, format);
    // Rounded in the TypeScript so a 23- or 25-hour DST day still counts as one calendar day; with
    // one offset for both stamps the rounding is exact and this is the plain day difference.
    let day_difference = today.local_day - at.local_day;
    let label = if day_difference <= 0 {
        time.clone()
    } else if day_difference == 1 {
        format!("yesterday at {time}")
    } else if at.year == today.year {
        format!("{} {time}", format.short_date(at.month, at.day))
    } else {
        format!(
            "{} {time}",
            format.date_with_year(at.year, at.month, at.day)
        )
    };
    let month = MONTHS[(at.month - 1) as usize];
    let date = match format.date_order {
        DateOrder::DayMonth => format!("{}{} {month} {}", at.day, ordinal_suffix(at.day), at.year),
        DateOrder::MonthDay => format!("{month} {}, {}", at.day, at.year),
        DateOrder::YearMonthDay => format!("{} {month} {}", at.year, at.day),
    };
    json!({
        "label": label,
        "title": format!("{time}, {date}"),
    })
}

#[cfg(test)]
mod age_tests {
    use super::{age_label, age_label_changes_at};

    /// The label holds until the moment given and reads differently from it on, at every age.
    #[test]
    fn the_age_changes_exactly_when_it_is_said_to() {
        let at = 1_000_000_000_000;
        let minute = 60_000;
        for elapsed in [
            -5_000,
            0,
            59_999,
            minute,
            59 * minute + 59_999,
            60 * minute,
            61 * minute,
            23 * 60 * minute + 30 * minute,
            24 * 60 * minute,
            47 * 60 * minute,
            48 * 60 * minute,
            6 * 24 * 60 * minute,
            10 * 24 * 60 * minute + 7,
            364 * 24 * 60 * minute,
            365 * 24 * 60 * minute,
            800 * 24 * 60 * minute,
        ] {
            let now = at + elapsed;
            let changes = age_label_changes_at(now, at);
            assert!(changes > now, "after {elapsed} ms the next change is ahead");
            assert_eq!(
                age_label(changes - 1, at),
                age_label(now, at),
                "after {elapsed} ms the label holds until then"
            );
            assert_ne!(
                age_label(changes, at),
                age_label(now, at),
                "after {elapsed} ms the label changes then"
            );
        }
    }

    #[test]
    fn the_age_reads_now_then_one_unit_in_three_characters() {
        let at = 1_000_000_000_000;
        let ago = |ms: i64| age_label(at + ms, at);
        assert_eq!(ago(0), "now");
        assert_eq!(ago(59_999), "now");
        assert_eq!(ago(60_000), "1m");
        assert_eq!(ago(4 * 60_000 + 30_000), "4m");
        assert_eq!(ago(59 * 60_000), "59m");
        assert_eq!(ago(60 * 60_000), "1h");
        assert_eq!(ago(23 * 3_600_000 + 59 * 60_000), "23h");
        assert_eq!(ago(24 * 3_600_000), "1d");
        assert_eq!(ago(47 * 3_600_000), "1d");
        assert_eq!(ago(48 * 3_600_000), "2d");
        assert_eq!(ago(6 * 86_400_000), "6d");
        assert_eq!(ago(7 * 86_400_000), "1w");
        assert_eq!(ago(52 * 86_400_000), "7w");
        assert_eq!(ago(364 * 86_400_000), "52w");
        assert_eq!(ago(365 * 86_400_000), "1y");
        assert!((0..800).all(|day| ago(day * 86_400_000).len() <= 3));
        assert_eq!(
            age_label(at - 5_000, at),
            "now",
            "a clock behind the stamp reads now"
        );
    }
}

#[cfg(test)]
mod clock_format_tests {
    use super::message_time;
    use crate::state::{ChatContext, ClockFormat, DateOrder};

    /// GitHub #1417: December 4, 20:13 for a US region on a 24-hour clock, seen a few days later.
    #[test]
    fn a_us_region_on_a_24_hour_clock_reads_month_first_and_24_hour() {
        // 2026-12-04T20:13:00Z, read on 2026-12-08 at noon, in UTC.
        let at = 1_796_415_180_000;
        let now = 1_796_731_200_000;
        let format = ClockFormat {
            hour24: true,
            date_order: DateOrder::MonthDay,
            date_separator: '/',
            ..ClockFormat::default()
        };
        let context = ChatContext::at(now as f64).with_clock_format(format);
        let time = message_time(Some(at), &context);
        assert_eq!(time["label"], "12/04 20:13");
        assert_eq!(time["title"], "20:13, December 4, 2026");
        let today = message_time(Some(now - 4 * 3_600_000 - 31 * 60_000), &context);
        assert_eq!(today["label"], "07:29");
        // The default is the old look, for a host that has not wired its format.
        let old = message_time(Some(at), &ChatContext::at(now as f64));
        assert_eq!(old["label"], "04/12 8:13 PM");
        assert_eq!(old["title"], "8:13 PM, 4th December 2026");
    }
}
