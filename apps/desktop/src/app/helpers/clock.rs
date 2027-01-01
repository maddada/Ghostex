//! A moment written for a person, with its time as Settings > General > Time format says: `1:30 PM`
//! or `13:30` (CDXC:TimeFormat 2026-12-31 in packages/i18n/src/clock.rs). The desktop and the
//! browser version write every time of day through here.

use std::fmt::Display;

use chrono::{DateTime, NaiveDateTime, TimeZone, Timelike as _};
use ghostex_i18n::clock;

/// `at` as `pattern` writes it: strftime, with `{time}` where its time of day goes, or `{time:s}`
/// for one with seconds (`"%b %-d, {time}"` gives `Dec 31, 1:30 PM`).
pub(crate) fn moment<Tz: TimeZone>(at: &DateTime<Tz>, pattern: &str) -> String
where
    Tz::Offset: Display,
{
    at.format(&clock::pattern(
        pattern,
        at.hour(),
        at.minute(),
        at.second(),
    ))
    .to_string()
}

/// Redraws every window once after Settings > General > Time format changed, here or on another of
/// the user's computers. The first call only notes how the app started.
pub(crate) fn redraw_when_changed(cx: &mut gpui::App) {
    use std::sync::atomic::{AtomicU8, Ordering};
    static DRAWN: AtomicU8 = AtomicU8::new(0);
    let now = if clock::hour24() { 2 } else { 1 };
    let before = DRAWN.swap(now, Ordering::Relaxed);
    if before != 0 && before != now {
        cx.refresh_windows();
    }
}

/// A saved `HH:MM` as a time field or a sentence shows it; anything else as it is.
pub(crate) fn shown(saved: &str) -> String {
    clock::parse(saved).map_or_else(
        || saved.to_string(),
        |(hour, minute)| clock::time(hour, minute),
    )
}

/// A typed date and time, `2026-12-10 1:30 PM` or `2026-12-10 13:30`, with a `T` between them or
/// seconds after them too.
pub(crate) fn parse_date_and_time(typed: &str) -> Option<NaiveDateTime> {
    let typed = typed.trim();
    // machine-time: the form with seconds is only pasted, never shown.
    for pattern in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(at) = NaiveDateTime::parse_from_str(typed, pattern) {
            return Some(at);
        }
    }
    let (day, time) = typed.split_once([' ', 'T'])?;
    let day = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let (hour, minute) = clock::parse(time)?;
    day.and_hms_opt(hour, minute, 0)
}
