//! How long a snooze lasts: the one list every Snooze menu shows, the fields a snooze sends to
//! gxserver, and how a snooze with no end is written. Used by gxserver, the chat core, the sidebar
//! core and the desktop, so a length is added or changed here only (the phone's session menu keeps
//! a copy in apps/mobile/app/src/contract/unified/snooze.ts).
//!
//! CDXC:Snooze 2026-12-22 DECISION:
//! User: "i want a custom snooze option please instead of 1 week and i want indefinite also so it's
//! 1h 1d indefinite <separator line> custom". Every Snooze menu is 1 hour, 1 day, Indefinite, a
//! line, Custom… (asks, forms, pages, Snooze all, Catch up and sessions). Supersedes the 1 hour,
//! 6 hours, 24 hours and 1 week of 2026-11-10. A snooze made with an older length keeps its end.
//!
//! CDXC:Snooze 2026-12-22 WHY:
//! A snooze with no end is stored as a real date, [`INDEFINITE_ISO`], in the fields that already
//! hold a snooze's end (`snoozedUntil`, the For later ends). Apps, phones and connected computers
//! from before it read a missing or empty end as "not snoozed" and would bring the item back at
//! once, and so would an older gxserver after going back a version. Everything from now on
//! recognises the date with [`is_indefinite`], says it is snoozed indefinitely and never shows it or
//! waits for it. 2200 and not 9999: a timer in 64-bit nanoseconds (an older app waiting for the
//! end) overflows after 292 years.
use serde_json::{json, Map, Value};

/// 2200-01-01T00:00:00Z: the end of a snooze that has none.
pub const INDEFINITE_MS: i64 = 7_258_118_400_000;
/// [`INDEFINITE_MS`] as gxserver stores it.
pub const INDEFINITE_ISO: &str = "2200-01-01T00:00:00.000Z";
/// What an item snoozed with no end says beside its title, where another says until when.
pub const INDEFINITE_LABEL: &str = "Snoozed indefinitely";
/// What an Inbox row snoozed with no end says where another says when it is back ("back in 2d").
///
/// CDXC:Snooze 2026-12-22 DECISION: User, of "Snoozed indefinitely" on an Inbox item: "please
/// make that shorter just say "indefinitely" for that one". The row sits under Snoozed already.
pub const INDEFINITE_ROW_LABEL: &str = "Indefinitely";

const MINUTE_MS: i64 = 60_000;
pub const HOUR_MS: i64 = 60 * MINUTE_MS;
/// The longest `hours` any gxserver takes; one from before custom ends knows no other field.
pub const MAX_HOURS: u64 = 24 * 14;
/// The furthest custom end: ten years.
const MAX_CUSTOM_MS: i64 = 3_653 * 24 * HOUR_MS;

/// Whether a snooze's end means "until the user brings it back".
pub fn is_indefinite(until_ms: i64) -> bool {
    until_ms >= INDEFINITE_MS
}

/// How long to snooze for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnoozeFor {
    Hours(u64),
    /// Until this moment (epoch milliseconds), picked in Custom….
    Until(i64),
    Indefinite,
}

/// One row of a Snooze menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnoozeChoice {
    pub label: &'static str,
    pub length: SnoozeFor,
}

/// The lengths above the line; [`CUSTOM_LABEL`] is the row below it.
pub const SNOOZE_CHOICES: [SnoozeChoice; 3] = [
    SnoozeChoice {
        label: "1 hour",
        length: SnoozeFor::Hours(1),
    },
    SnoozeChoice {
        label: "1 day",
        length: SnoozeFor::Hours(24),
    },
    SnoozeChoice {
        label: "Indefinite",
        length: SnoozeFor::Indefinite,
    },
];
pub const CUSTOM_LABEL: &str = "Custom…";

pub const PAST_ERROR: &str = "Pick a time in the future.";
pub const TOO_FAR_ERROR: &str = "Pick a time within 10 years.";
const HOURS_ERROR: &str = "Say for how many hours (1 to 336).";

impl SnoozeFor {
    /// The length a command or a request names, `None` when it names none: `snoozeIndefinite`,
    /// else `snoozeUntil` (epoch milliseconds), else `hours`, which every client sends as well for
    /// a gxserver that knows only that.
    pub fn from_params(params: &Map<String, Value>) -> Option<SnoozeFor> {
        if params.get("snoozeIndefinite") == Some(&Value::Bool(true)) {
            return Some(SnoozeFor::Indefinite);
        }
        if let Some(until) = params.get("snoozeUntil").and_then(as_ms) {
            return Some(SnoozeFor::Until(until));
        }
        params
            .get("hours")
            .and_then(Value::as_u64)
            .map(SnoozeFor::Hours)
    }

    /// When a snooze started at `now_ms` ends ([`INDEFINITE_MS`] for one that does not), or why it
    /// is refused.
    pub fn ends_at(self, now_ms: i64) -> Result<i64, &'static str> {
        match self {
            SnoozeFor::Indefinite => Ok(INDEFINITE_MS),
            SnoozeFor::Hours(hours) if (1..=MAX_HOURS).contains(&hours) => {
                Ok(now_ms + hours as i64 * HOUR_MS)
            }
            SnoozeFor::Hours(_) => Err(HOURS_ERROR),
            SnoozeFor::Until(until) if until <= now_ms => Err(PAST_ERROR),
            SnoozeFor::Until(until) if until > now_ms + MAX_CUSTOM_MS => Err(TOO_FAR_ERROR),
            SnoozeFor::Until(until) => Ok(until),
        }
    }

    /// Writes the length into a request, with the nearest whole `hours` a gxserver from before
    /// custom ends takes: there a custom end rounds up to the hour and one past 14 days, or with
    /// no end, comes back after 14 days.
    pub fn write(self, params: &mut Map<String, Value>, now_ms: i64) {
        let hours = match self {
            SnoozeFor::Hours(hours) => hours.clamp(1, MAX_HOURS),
            SnoozeFor::Indefinite => {
                params.insert("snoozeIndefinite".to_string(), json!(true));
                MAX_HOURS
            }
            SnoozeFor::Until(until) => {
                params.insert("snoozeUntil".to_string(), json!(until));
                let wait = until.saturating_sub(now_ms).max(0);
                ((wait + HOUR_MS - 1) / HOUR_MS).clamp(1, MAX_HOURS as i64) as u64
            }
        };
        params.insert("hours".to_string(), json!(hours));
    }
}

/// JavaScript sends whole numbers as floats at times.
fn as_ms(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number as i64))
}

/// A Snooze menu's rows for the command that snoozes one item (`command` without its length):
/// `{label, command}` for each length (`indefinite: true` on that one), `{separator: true}`, then `{label, custom: true, command}`,
/// whose command [`with_custom_end`] completes once an end is picked.
pub fn menu_rows(command: &Value) -> Value {
    let mut rows: Vec<Value> = SNOOZE_CHOICES
        .iter()
        .map(|choice| {
            let mut command = command.clone();
            if let Some(fields) = command.as_object_mut() {
                match choice.length {
                    SnoozeFor::Hours(hours) => fields.insert("hours".to_string(), json!(hours)),
                    _ => fields.insert("snoozeIndefinite".to_string(), json!(true)),
                };
            }
            let mut row = json!({ "label": choice.label, "command": command });
            if choice.length == SnoozeFor::Indefinite {
                row["indefinite"] = json!(true);
            }
            row
        })
        .collect();
    rows.push(json!({ "separator": true }));
    rows.push(json!({ "label": CUSTOM_LABEL, "custom": true, "command": command }));
    Value::Array(rows)
}

/// A Custom… row's command with the picked end in it. A command that wraps the snooze it runs
/// (`command: {…}`, as Catch up's and the ask window's do) gets it in the wrapped one.
pub fn with_custom_end(command: &Value, until_ms: i64) -> Value {
    let mut command = command.clone();
    if command["command"].is_object() {
        command["command"] = with_custom_end(&command["command"], until_ms);
    } else if let Some(fields) = command.as_object_mut() {
        fields.insert("snoozeUntil".to_string(), json!(until_ms));
    }
    command
}

/// The units Custom… counts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnoozeUnit {
    Minutes,
    Hours,
    Days,
    Weeks,
}

impl SnoozeUnit {
    pub const ALL: [SnoozeUnit; 4] = [
        SnoozeUnit::Minutes,
        SnoozeUnit::Hours,
        SnoozeUnit::Days,
        SnoozeUnit::Weeks,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SnoozeUnit::Minutes => "minutes",
            SnoozeUnit::Hours => "hours",
            SnoozeUnit::Days => "days",
            SnoozeUnit::Weeks => "weeks",
        }
    }

    pub fn millis(self) -> i64 {
        match self {
            SnoozeUnit::Minutes => MINUTE_MS,
            SnoozeUnit::Hours => HOUR_MS,
            SnoozeUnit::Days => 24 * HOUR_MS,
            SnoozeUnit::Weeks => 7 * 24 * HOUR_MS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_000_000_000;

    fn params(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn the_menu_is_one_hour_one_day_indefinite_a_line_and_custom() {
        let rows = menu_rows(&json!({ "type": "snoozeQuestion", "id": "a" }));
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0]["label"], "1 hour");
        assert_eq!(rows[1]["label"], "1 day");
        assert_eq!(rows[2]["label"], "Indefinite");
        assert_eq!(rows[3]["separator"], true);
        assert_eq!(rows[4]["label"], "Custom…");
        let ends: Vec<_> = rows[..3]
            .iter()
            .map(|row| {
                SnoozeFor::from_params(row["command"].as_object().unwrap())
                    .unwrap()
                    .ends_at(NOW)
                    .unwrap()
            })
            .collect();
        assert_eq!(ends, [NOW + HOUR_MS, NOW + 24 * HOUR_MS, INDEFINITE_MS]);
        assert_eq!(
            SnoozeFor::from_params(rows[4]["command"].as_object().unwrap()),
            None
        );
    }

    #[test]
    fn a_custom_end_in_the_past_or_too_far_is_refused() {
        assert_eq!(SnoozeFor::Until(NOW).ends_at(NOW), Err(PAST_ERROR));
        assert_eq!(SnoozeFor::Until(NOW - 1).ends_at(NOW), Err(PAST_ERROR));
        assert_eq!(SnoozeFor::Until(NOW + 1).ends_at(NOW), Ok(NOW + 1));
        assert_eq!(
            SnoozeFor::Until(INDEFINITE_MS).ends_at(NOW),
            Err(TOO_FAR_ERROR)
        );
        assert!(SnoozeFor::Hours(0).ends_at(NOW).is_err());
        assert!(SnoozeFor::Hours(337).ends_at(NOW).is_err());
    }

    #[test]
    fn every_request_carries_hours_an_older_gxserver_takes() {
        for (length, hours) in [
            (SnoozeFor::Hours(1), 1),
            (SnoozeFor::Indefinite, 336),
            (SnoozeFor::Until(NOW + 90 * MINUTE_MS), 2),
            (SnoozeFor::Until(NOW + 60 * 24 * HOUR_MS), 336),
        ] {
            let mut sent = Map::new();
            length.write(&mut sent, NOW);
            assert_eq!(sent["hours"], hours);
            assert_eq!(SnoozeFor::from_params(&sent), Some(length));
        }
        // What an older client sends.
        assert_eq!(
            SnoozeFor::from_params(&params(json!({ "hours": 168 }))),
            Some(SnoozeFor::Hours(168))
        );
    }

    #[test]
    fn a_custom_end_reaches_the_wrapped_command() {
        let wrapped = json!({ "op": "settle", "command": { "type": "snoozeQuestion" } });
        let command = with_custom_end(&wrapped, NOW);
        assert_eq!(command["command"]["snoozeUntil"], NOW);
        assert!(command["snoozeUntil"].is_null());
    }
}
