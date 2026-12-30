//! How many rows the lists of Settings > Devices have before one of its pages was ever opened: the
//! numbers that the pages remember themselves (`RemoteTab::remember_rows`).
use super::super::super::store::SettingsStore;
use super::paired_devices::{COMPUTERS, PHONES};
use super::reach::{FALLS_BACK, NO_HELPER};
use super::remote_screen::{ALLOWED, NOT_GIVEN};
use super::remote_screen_mic::{LEFT_INSTALLED, microphone_is_used};
use super::{current_machine::SSH_OFF, server_links::LINKED};
use serde_json::Value;

/// The pages' own reads need the owner's session, whose key a Mac may ask the Keychain for, and
/// start other programs.
pub(crate) const SHAPE: &str = "/api/readDevicesShape";

/// Those that every answer has. gxserver may not know yet whether SSH is off, and what macOS allows.
pub(crate) const LISTS: &[&str] = &[
    PHONES,
    COMPUTERS,
    LINKED,
    NO_HELPER,
    FALLS_BACK,
    ALLOWED,
    LEFT_INSTALLED,
];

/// For `SettingsStore::remember_rows`; without what `answer` doesn't say.
pub(crate) fn shape(store: &SettingsStore, answer: &Value) -> Vec<(&'static str, usize)> {
    let count = |name: &str| answer[name].as_u64().map(|rows| rows as usize);
    // While it is used, its row is there anyway.
    let left = if microphone_is_used(store) {
        Some(0)
    } else {
        count("microphoneInstalled")
    };
    let lists = [
        (PHONES, count("phones")),
        (COMPUTERS, count("computersLetIn")),
        (LINKED, count("links")),
        (SSH_OFF, count("sshOff")),
        (NO_HELPER, count("helperMissing")),
        (FALLS_BACK, count("fallsBack")),
        (ALLOWED, count("screenAllowed")),
        (NOT_GIVEN, count("screenPermissionsMissing")),
        (LEFT_INSTALLED, left),
    ];
    let known = lists.into_iter();
    known
        .filter_map(|(list, rows)| Some((list, rows?)))
        .collect()
}
