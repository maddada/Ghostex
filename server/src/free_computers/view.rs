//! The words and rows every client shows for a computer, written once here so `ghostex
//! computers`, the Devices page, the web build and the phone say the same.

use chrono::{Local, TimeZone};
use serde_json::{json, Value};

use super::presence::{now_ms, Use};
use super::rules::{NewWork, Rule, REASON_MEMORY, REASON_STORAGE};

/// "14:05", with the day when it was not today: "Mon 22:10".
pub(crate) fn clock(ms: i64) -> String {
    let Some(at) = Local.timestamp_millis_opt(ms).single() else {
        return "earlier".to_string();
    };
    let today = Local::now().date_naive();
    let days = (today - at.date_naive()).num_days();
    if days == 0 {
        at.format("%H:%M").to_string()
    } else if days < 7 {
        at.format("%a %H:%M").to_string()
    } else {
        at.format("%-d %b").to_string()
    }
}

/// "44 GB", "2.4 TB", "512 MB".
pub(crate) fn size(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1024.0)
    } else if gb >= 9.95 {
        format!("{gb:.0} GB")
    } else if gb >= 0.95 {
        format!("{gb:.1} GB").replace(".0 GB", " GB")
    } else {
        format!("{:.0} MB", gb * 1024.0)
    }
}

/// "8 s ago", "now".
pub(crate) fn age(ms: i64) -> String {
    match ms / 1_000 {
        ..=1 => "now".to_string(),
        seconds @ 2..=89 => format!("{seconds} s ago"),
        seconds @ 90..=5_399 => format!("{} min ago", seconds / 60),
        seconds => format!("{} h ago", seconds / 3_600),
    }
}

/// The line under a computer's name: whether it is free, and since when.
pub(super) fn status_line(state: Use, since: Option<i64>, rule: Rule, work: &NewWork) -> String {
    let since = since.map(clock);
    let low = work
        .reason()
        .filter(|reason| [REASON_MEMORY, REASON_STORAGE].contains(reason));
    match (state, since) {
        (Use::InUse, Some(since)) => format!("In use since {since}"),
        (Use::InUse, None) => "In use".to_string(),
        (Use::NotSure, _) => "Can't tell if it's in use".to_string(),
        // "Free" would promise agents a computer the user keeps for themselves.
        (Use::Away, Some(since)) if rule == Rule::Never => format!("Away since {since}"),
        (Use::Away, None) if rule == Rule::Never => "Not in use".to_string(),
        (Use::Away, Some(since)) => match low {
            Some(low) => format!("Away since {since}, {low}"),
            None => format!("Free, away since {since}"),
        },
        (Use::Away, None) => match low {
            Some(low) => format!("Not in use, {low}"),
            None => "Free".to_string(),
        },
    }
}

/// The readings a client lists when a computer is opened: `[{ label, value }]`.
pub(super) fn facts(reading: &Value) -> Vec<Value> {
    let number = |key: &str| reading.get(key).and_then(Value::as_u64);
    let mut facts = Vec::new();
    let mut fact = |label: &str, value: String| {
        facts.push(json!({ "label": label, "value": value }));
    };
    let of = |free: Option<u64>, total: Option<u64>| -> Option<String> {
        let free = size(free?);
        Some(match total.filter(|total| *total > 0) {
            Some(total) => format!("{free} free of {}", size(total)),
            None => format!("{free} free"),
        })
    };
    if let Some(cpu) = reading.get("cpuPercent").and_then(Value::as_f64) {
        fact("Processor", format!("{cpu:.0}% busy"));
    }
    if let Some(text) = of(number("memoryFreeBytes"), number("memoryTotalBytes")) {
        fact("Memory", text);
    }
    if let Some(text) = of(number("storageFreeBytes"), number("storageTotalBytes")) {
        fact("Storage", text);
    }
    let cards: Vec<String> = graphics(reading)
        .into_iter()
        .map(|(name, free, total)| match of(free, total) {
            Some(text) => format!("{name}, {text}"),
            None => name,
        })
        .collect();
    if !cards.is_empty() {
        fact("Graphics card", cards.join("; "));
    }
    if let Some(text) = power(reading) {
        fact("Power", text);
    }
    if let Some(running) = number("running") {
        fact(
            "Running now",
            match running {
                0 => "Nothing".to_string(),
                1 => "1 session".to_string(),
                n => format!("{n} sessions"),
            },
        );
    }
    facts
}

pub(crate) fn graphics(reading: &Value) -> Vec<(String, Option<u64>, Option<u64>)> {
    reading
        .get("graphics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|card| {
            Some((
                card.get("name")?.as_str()?.to_string(),
                card.get("freeBytes").and_then(Value::as_u64),
                card.get("totalBytes").and_then(Value::as_u64),
            ))
        })
        .collect()
}

pub(crate) fn power(reading: &Value) -> Option<String> {
    let battery = reading.get("batteryPercent").and_then(Value::as_u64);
    match (reading.get("pluggedIn").and_then(Value::as_bool), battery) {
        (Some(true), _) => Some("Plugged in".to_string()),
        (Some(false), Some(percent)) => Some(format!("Battery, {percent}%")),
        (Some(false), None) => Some("On battery".to_string()),
        (None, Some(percent)) => Some(format!("Battery, {percent}%")),
        (None, None) => None,
    }
}

/// How old a reading is now, from the age it came with and when it arrived.
pub(super) fn age_ms(reading: &Value, got_at: i64) -> i64 {
    let age = reading.get("ageMs").and_then(Value::as_i64).unwrap_or(0);
    age.max(0) + (now_ms() - got_at).max(0)
}
