//! A moment written for a person or an agent, with its time as Settings > General > Time format
//! says: `1:30 PM` or `13:30` (CDXC:TimeFormat 2026-12-31 in packages/i18n/src/clock.rs).
//!
//! gxserver, the `ghostex` CLI and what both tell agents write every time of day through here. JSON,
//! logs, file names, the database and what a command takes as input keep their own form.

use std::fmt::Display;
use std::sync::Once;

use chrono::{DateTime, TimeZone, Timelike};
use ghostex_i18n::clock;
use serde_json::Value;

static READ: Once = Once::new();

/// The settings were read, at the server's start or after a change (server/shared_settings_watch.rs).
pub(crate) fn settings_read(settings: Option<&Value>) {
    READ.call_once(|| {});
    clock::set_from_setting(
        settings
            .and_then(|settings| settings.get(clock::SETTING_KEY))
            .and_then(Value::as_str),
    );
}

/// The CLI has no settings watch, so its first time reads the file.
fn ready() {
    READ.call_once(|| {
        if !cfg!(test) {
            let settings = crate::shared_settings_file::read_shared_settings(
                &crate::paths::get_gxserver_paths(None),
            );
            clock::set_from_setting(
                settings
                    .as_ref()
                    .and_then(|settings| settings.get(clock::SETTING_KEY))
                    .and_then(Value::as_str),
            );
        }
    });
}

/// `1:30 PM`, or `13:30`.
pub(crate) fn time(hour: u32, minute: u32) -> String {
    ready();
    clock::time(hour, minute)
}

/// Whether times are written as `13:30`.
pub(crate) fn hour24() -> bool {
    ready();
    clock::hour24()
}

/// `at` as `pattern` writes it: strftime, with `{time}` where its time of day goes
/// (`"%b %-d {time}"` gives `Dec 31 1:30 PM`).
pub(crate) fn moment<Tz: TimeZone>(at: &DateTime<Tz>, pattern: &str) -> String
where
    Tz::Offset: Display,
{
    ready();
    at.format(&clock::pattern(
        pattern,
        at.hour(),
        at.minute(),
        at.second(),
    ))
    .to_string()
}
