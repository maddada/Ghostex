//! Settings while the window shows Gx Air: five simple pages over the very same settings as Gx Max's.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: Gx Air has settings of its own that "just show the important stuff", with the way back to Gx Max in them. A page that has no simple form (a link to Permissions, say) shows Gx Max's own page in this frame.

mod general;
mod main_computer;
mod parts;
mod shell;

pub(crate) use general::AirGeneral;
pub(crate) use parts::*;
pub(crate) use shell::AirFrame;

use super::model::SettingsTabId;

/// When a quiet project goes under Archived (`gxAirArchiveAfter`), also on Settings > Bots mode.
pub(crate) const ARCHIVE_CHOICES: [(&str, &str); 6] = [
    ("After 1 day", "1"),
    ("After 3 days", "3"),
    ("After 7 days", "7"),
    ("After 14 days", "14"),
    ("After 30 days", "30"),
    ("Never", "never"),
];

/// The pages of the list, each with its name and picture. General stands in for Experience, the first page
/// of Gx Max's list.
const PAGES: [(SettingsTabId, &str, &str); 5] = [
    (
        SettingsTabId::Experience,
        "General",
        "titlebar/settings.svg",
    ),
    (
        SettingsTabId::Accounts,
        "Accounts",
        "titlebar/user-circle.svg",
    ),
    (
        SettingsTabId::Remote,
        "Computers",
        "modals/settings/device-desktop.svg",
    ),
    (
        SettingsTabId::CloudBoxes,
        "Cloud boxes",
        "modals/settings/cloud.svg",
    ),
    (
        SettingsTabId::DevicesPairing,
        "Phone",
        "modals/settings/device-mobile.svg",
    ),
];

/// The first page.
pub(crate) const GENERAL: SettingsTabId = SettingsTabId::Experience;

pub(crate) fn page_title(tab: SettingsTabId) -> Option<&'static str> {
    PAGES
        .iter()
        .find(|(page, ..)| *page == tab)
        .map(|(_, title, _)| *title)
}
