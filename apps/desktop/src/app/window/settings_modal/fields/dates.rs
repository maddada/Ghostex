//! Days and times as Settings writes them: with English month names in English, and without month
//! names in every other language, as the Achievements page writes its days.
use chrono::{DateTime, Datelike as _, Local, NaiveDate};
use ghostex_i18n::{Language, language, tr};

/// A moment as `english` writes it (strftime); in another language 2027-12-28, with the time after
/// it when `english` has one.
pub(crate) fn date(at: DateTime<Local>, english: &str) -> String {
    let format = if language() == Language::English {
        english
    } else if english.contains("%M") {
        "%Y-%m-%d %H:%M"
    } else {
        "%Y-%m-%d"
    };
    at.format(format).to_string()
}

/// [`date`] for a day without a time.
pub(crate) fn day(day: NaiveDate, english: &str) -> String {
    let format = if language() == Language::English {
        english
    } else {
        "%Y-%m-%d"
    };
    day.format(format).to_string()
}

/// "Fri", in the app's language.
pub(crate) fn weekday(at: DateTime<Local>) -> &'static str {
    const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    tr(WEEKDAYS[at.weekday().num_days_from_monday() as usize])
}

/// "Fri 21:29", with the day in the app's language.
pub(crate) fn day_and_time(at: DateTime<Local>) -> String {
    format!("{} {}", weekday(at), at.format("%-H:%M"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    #[test]
    fn english_keeps_its_own_way_to_write_a_day() {
        let at = Local.with_ymd_and_hms(2027, 12, 28, 9, 5, 0).unwrap();
        assert_eq!(date(at, "%-d %b, %H:%M"), "28 Dec, 09:05");
        assert_eq!(day(at.date_naive(), "%-d %B %Y"), "28 December 2027");
        assert_eq!(day_and_time(at), "Tue 9:05");
    }
}
