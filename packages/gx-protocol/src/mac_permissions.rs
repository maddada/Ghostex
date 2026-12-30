//! What macOS lets Ghostex do on one Mac: the rows of Settings > System > Permissions, as the app on
//! that Mac reads them (`/api/macPermissions`), so another computer and the phone show the same
//! list with the same words.
//!
//! CDXC:MacPermissions 2026-12-24 DECISION:
//! User: "can we PLEASE have a great page for managing all the macOS permissions that ghostex needs? I see the computer use page in settings has some of those but not all so i don't know how to give this screen recording permissions easily". Then, on the design page: one list named by what each permission is for, with one button that walks through what is missing (Q2563); the first page under System (Q2564); called Permissions since 2026-12-28 (macOS Permissions before, Q2565), with the agents' page named Agent Permissions; Computer Use keeps one line that opens it (Q2566); one small notice, once, when a permission that was on goes away (Q2567).
//! SEE-ALSO: server/src/mac_permissions.rs, apps/desktop/src/app/mac_permissions/, apps/desktop/src/app/window/settings_modal/tabs/mac_permissions.rs, apps/mobile/app/src/screens/settings/MacPermissionsScreen.tsx.

use serde::{Deserialize, Serialize};

use crate::remote_screen::{macos_privacy_names, MacosVersion};

/// The endpoint every client reads the list from.
pub const MAC_PERMISSIONS_ENDPOINT: &str = "/api/macPermissions";
/// The page's id in Settings (`ghostex settings open --tab macPermissions`).
pub const MAC_PERMISSIONS_SETTINGS_TAB: &str = "macPermissions";
/// The capability of a gxserver that has the endpoint.
pub const MAC_PERMISSIONS_CAPABILITY: &str = "macPermissions";

/// One thing macOS lets Ghostex do, named by what it is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MacPermissionId {
    Screenshots,
    RemoteScreen,
    ComputerUse,
    Spaceo,
    Freefall,
    Microphone,
    Notifications,
    Folders,
    StartWithMac,
    /// A row a newer Ghostex has and this one doesn't know.
    #[serde(other)]
    Unknown,
}

/// The three headings of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MacPermissionGroup {
    ScreenAndApps,
    VoiceAndAlerts,
    FilesAndStartup,
}

impl MacPermissionGroup {
    pub const ALL: [Self; 3] = [
        Self::ScreenAndApps,
        Self::VoiceAndAlerts,
        Self::FilesAndStartup,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::ScreenAndApps => "Screen and apps",
            Self::VoiceAndAlerts => "Voice and alerts",
            Self::FilesAndStartup => "Files and startup",
        }
    }
}

impl MacPermissionId {
    /// The list's order, which is also the order Allow all walks through.
    pub const ALL: [Self; 9] = [
        Self::Screenshots,
        Self::RemoteScreen,
        Self::ComputerUse,
        Self::Spaceo,
        Self::Freefall,
        Self::Microphone,
        Self::Notifications,
        Self::Folders,
        Self::StartWithMac,
    ];

    /// The id on the wire and in deep links.
    pub fn id(self) -> &'static str {
        match self {
            Self::Screenshots => "screenshots",
            Self::RemoteScreen => "remoteScreen",
            Self::ComputerUse => "computerUse",
            Self::Spaceo => "spaceo",
            Self::Freefall => "freefall",
            Self::Microphone => "microphone",
            Self::Notifications => "notifications",
            Self::Folders => "folders",
            Self::StartWithMac => "startWithMac",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|permission| permission.id() == id)
    }

    pub fn group(self) -> MacPermissionGroup {
        match self {
            Self::Screenshots
            | Self::RemoteScreen
            | Self::ComputerUse
            | Self::Spaceo
            | Self::Freefall => MacPermissionGroup::ScreenAndApps,
            Self::Microphone | Self::Notifications => MacPermissionGroup::VoiceAndAlerts,
            Self::Folders | Self::StartWithMac | Self::Unknown => {
                MacPermissionGroup::FilesAndStartup
            }
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Screenshots => "Screenshots",
            Self::RemoteScreen => "Remote screen",
            Self::ComputerUse => "Computer Use",
            Self::Spaceo => "SpaceO",
            Self::Freefall => "Freefall",
            Self::Microphone => "Microphone",
            Self::Notifications => "Notifications",
            Self::Folders => "All your folders",
            Self::StartWithMac => "Start with this Mac",
            Self::Unknown => "Another permission",
        }
    }

    /// What it lets you do, under its title.
    pub fn detail(self) -> &'static str {
        match self {
            Self::Screenshots => "Capture, and agents that look at this screen",
            Self::RemoteScreen => "See and use this Mac from your other devices",
            Self::ComputerUse => "Agents see, click and type in your apps",
            Self::Spaceo => "Agents use apps on a screen of their own",
            Self::Freefall => "Sees your screen, clicks and types for you",
            Self::Microphone => "Dictation and Voice Agent",
            Self::Notifications => "Know when an agent finishes or needs you",
            Self::Folders => {
                "Agents open any folder without macOS asking. Includes Mail and Messages."
            }
            Self::StartWithMac => "Agents come back by themselves after a restart",
            Self::Unknown => "Update Ghostex here to see what it is for",
        }
    }

    /// The app macOS lists for it.
    pub fn listed_as(self) -> &'static str {
        match self {
            Self::RemoteScreen => "GhostexScreen",
            Self::ComputerUse => "Cua Driver",
            Self::Spaceo => "spaceo",
            _ => "Ghostex",
        }
    }

    /// macOS lists Ghostex itself for it, and may ask to restart Ghostex when it is switched on.
    pub fn held_by_ghostex(self) -> bool {
        matches!(
            self,
            Self::Screenshots | Self::Freefall | Self::Microphone | Self::Folders
        )
    }

    /// Only a convenience: Ghostex works without it, macOS just asks more often.
    pub fn optional(self) -> bool {
        self == Self::Folders
    }

    /// What the notice says when it was on and macOS turned it off.
    pub fn stopped_title(self) -> &'static str {
        match self {
            Self::Screenshots => "Screenshots stopped working",
            Self::RemoteScreen => "Remote screen stopped working",
            Self::ComputerUse => "Computer Use stopped working",
            Self::Spaceo => "SpaceO stopped working",
            Self::Freefall => "Freefall stopped working",
            Self::Microphone => "Microphone is off",
            Self::Notifications => "Notifications are off",
            Self::Folders => "Folder access is off",
            Self::StartWithMac => "Ghostex won't start with this Mac",
            Self::Unknown => "A permission is off",
        }
    }

    /// The notice's one line under [`Self::stopped_title`].
    pub fn stopped_detail(self) -> &'static str {
        match self {
            Self::RemoteScreen => "macOS turned it off for GhostexScreen.",
            Self::ComputerUse => "macOS turned it off for Cua Driver.",
            Self::Spaceo => "macOS turned it off for spaceo.",
            Self::StartWithMac => "macOS turned off its login item.",
            _ => "macOS turned it off for Ghostex.",
        }
    }

    /// The names System Settings gives the lists it needs, as this Mac's macOS spells them.
    pub fn lists(self, macos: Option<MacosVersion>) -> Vec<&'static str> {
        let names = macos_privacy_names(macos);
        match self {
            Self::Screenshots => vec![names.screen_recording],
            Self::RemoteScreen | Self::ComputerUse | Self::Spaceo | Self::Freefall => {
                vec![names.screen_recording, names.accessibility]
            }
            Self::Microphone => vec!["Microphone"],
            Self::Notifications => vec!["Notifications"],
            Self::Folders => vec!["Full Disk Access"],
            Self::StartWithMac => vec!["Login Items & Extensions"],
            Self::Unknown => Vec::new(),
        }
    }
}

/// What macOS says about one row now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MacPermissionState {
    Allowed,
    NotAllowed,
    /// macOS lists an older copy of the app, so its switch does nothing for this one.
    OutOfDate,
    /// macOS allows it, but what uses it started before that.
    NeedsRestart,
    /// It can't be read (also a state a newer Ghostex has and this one doesn't know).
    #[default]
    #[serde(other)]
    Unknown,
}

impl MacPermissionState {
    /// The word beside the dot.
    pub fn word(self, permission: MacPermissionId) -> &'static str {
        match self {
            Self::Allowed => "Allowed",
            Self::NotAllowed if permission.optional() => "Optional",
            Self::NotAllowed => "Not allowed",
            Self::OutOfDate => "Out of date",
            Self::NeedsRestart => "Needs restart",
            Self::Unknown => "Can't check",
        }
    }

    /// The user still has to allow it.
    pub fn missing(self) -> bool {
        matches!(self, Self::NotAllowed | Self::OutOfDate)
    }
}

/// One row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacPermissionRow {
    pub id: MacPermissionId,
    #[serde(default)]
    pub state: MacPermissionState,
    /// macOS asked once and was told no: only the switch in System Settings turns it on now.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
}

impl MacPermissionRow {
    /// The line under the row's title.
    pub fn detail(&self) -> String {
        match self.state {
            MacPermissionState::OutOfDate => format!(
                "macOS still lists an older {}. Allow swaps it for this one.",
                self.id.listed_as()
            ),
            _ => self.id.detail().to_string(),
        }
    }
}

/// One Mac's whole list. Only what is in use is on it: no Remote screen row while Remote screen is
/// off, no Computer Use row before it is installed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MacPermissions {
    pub rows: Vec<MacPermissionRow>,
    pub macos_major: Option<u32>,
    /// `None` from a Ghostex older than this field.
    pub macos_minor: Option<u32>,
    /// When the app on that Mac last read them.
    pub read_at_ms: u64,
}

impl MacPermissions {
    pub fn macos(&self) -> Option<MacosVersion> {
        Some(MacosVersion {
            major: self.macos_major?,
            minor: self.macos_minor,
        })
    }

    pub fn state(&self, id: MacPermissionId) -> Option<MacPermissionState> {
        self.rows
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.state)
    }

    /// The rows still to allow, in the order Allow all walks through: what is needed first, the
    /// optional ones last.
    pub fn missing(&self) -> Vec<MacPermissionId> {
        let mut missing: Vec<_> = MacPermissionId::ALL
            .into_iter()
            .filter(|id| self.state(*id).is_some_and(MacPermissionState::missing))
            .collect();
        missing.sort_by_key(|id| id.optional());
        missing
    }

    pub fn needs_restart(&self, id: MacPermissionId) -> bool {
        self.state(id) == Some(MacPermissionState::NeedsRestart)
    }

    /// Ghostex itself has to restart: the permissions it holds that a running app can't pick up.
    pub fn ghostex_needs_restart(&self) -> bool {
        MacPermissionId::ALL
            .into_iter()
            .any(|id| id.held_by_ghostex() && self.needs_restart(id))
    }

    /// The card on top of the list. `None` when the list says it all: one thing is missing, and
    /// its own row has the button, or a row can't be read.
    pub fn summary(&self) -> Option<MacPermissionsSummary> {
        let missing = self.missing();
        let needed = missing.iter().filter(|id| !id.optional()).count();
        let restart = self.ghostex_needs_restart();
        if needed > 1 || (needed == 1 && restart) {
            return Some(MacPermissionsSummary::Missing(missing.len()));
        }
        if needed == 1 {
            return None;
        }
        if restart {
            return Some(MacPermissionsSummary::NeedsRestart);
        }
        (!self.rows.is_empty()
            && self
                .rows
                .iter()
                .all(|row| row.state == MacPermissionState::Allowed || missing.contains(&row.id)))
        .then_some(if missing.is_empty() {
            MacPermissionsSummary::AllAllowed
        } else {
            MacPermissionsSummary::AllNeededAllowed
        })
    }

    /// The same card for a Mac you look at from somewhere else, where no row has a button.
    pub fn summary_elsewhere(&self) -> Option<MacPermissionsSummary> {
        match self
            .missing()
            .into_iter()
            .filter(|id| !id.optional())
            .count()
        {
            0 => self.summary(),
            needed => Some(MacPermissionsSummary::Missing(needed)),
        }
    }

    /// The rows that were on in `before` and are off now. A row that is gone (its feature was
    /// turned off) or that can't be read any more never counts, nor one that only needs a restart.
    pub fn went_away_since(&self, before: &MacPermissions) -> Vec<MacPermissionId> {
        self.missing()
            .into_iter()
            .filter(|id| before.state(*id) == Some(MacPermissionState::Allowed))
            .collect()
    }

    /// This list with `rows` read again; a row that is new takes its place in the list's order.
    pub fn with_rows(mut self, rows: &[MacPermissionRow]) -> Self {
        for row in rows {
            match self.rows.iter_mut().find(|old| old.id == row.id) {
                Some(old) => *old = *row,
                None => self.rows.push(*row),
            }
        }
        let place = |id| MacPermissionId::ALL.iter().position(|known| *known == id);
        self.rows.sort_by_key(|row| place(row.id));
        self
    }

    /// What to compare the next list with: a row that can't be read now stays as it was `before`,
    /// so one failed check never hides that a permission went away.
    pub fn remembering(&self, before: &MacPermissions) -> MacPermissions {
        let mut kept = self.clone();
        for row in &mut kept.rows {
            if row.state == MacPermissionState::Unknown {
                row.state = before.state(row.id).unwrap_or_default();
            }
        }
        kept
    }

    /// The same list, whenever it was read.
    pub fn same_as(&self, other: &MacPermissions) -> bool {
        self.rows == other.rows && self.macos() == other.macos()
    }
}

/// What the card on top of the page says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacPermissionsSummary {
    Missing(usize),
    NeedsRestart,
    AllAllowed,
    /// Only something optional is left.
    AllNeededAllowed,
}

impl MacPermissionsSummary {
    /// `other_mac` is the shown Mac's name when it isn't this one.
    pub fn title(self, other_mac: Option<&str>) -> String {
        match (self, other_mac) {
            (Self::Missing(1), None) => "1 thing to allow".to_string(),
            (Self::Missing(count), None) => format!("{count} things to allow"),
            (Self::Missing(1), Some(name)) => format!("1 thing is off on {name}"),
            (Self::Missing(count), Some(name)) => format!("{count} things are off on {name}"),
            (Self::NeedsRestart, None) => "Restart Ghostex to finish".to_string(),
            (Self::NeedsRestart, Some(name)) => format!("Restart Ghostex on {name} to finish"),
            (Self::AllAllowed, _) => "Everything is allowed".to_string(),
            (Self::AllNeededAllowed, _) => "Everything you need is allowed".to_string(),
        }
    }

    pub fn body(self, other_mac: Option<&str>) -> String {
        match (self, other_mac) {
            (Self::Missing(_), None) => {
                "One after the other. Ghostex restarts once, at the end.".to_string()
            }
            (Self::Missing(_), Some(_)) => "macOS only takes these at that Mac.".to_string(),
            (Self::NeedsRestart, _) => "Your agents keep working.".to_string(),
            (_, None) => "Nothing left to do on this Mac.".to_string(),
            (_, Some(name)) => format!("Nothing left to do on {name}."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MacPermissionId::*;
    use MacPermissionState::*;

    fn list(rows: &[(MacPermissionId, MacPermissionState)]) -> MacPermissions {
        MacPermissions {
            rows: rows
                .iter()
                .map(|(id, state)| MacPermissionRow {
                    id: *id,
                    state: *state,
                    refused: false,
                })
                .collect(),
            macos_major: Some(27),
            macos_minor: Some(3),
            read_at_ms: 1,
        }
    }

    #[test]
    fn the_card_counts_what_is_missing_before_it_asks_for_a_restart() {
        let now = list(&[
            (Folders, NotAllowed),
            (Screenshots, NeedsRestart),
            (Microphone, OutOfDate),
        ]);
        assert_eq!(now.missing(), vec![Microphone, Folders]);
        assert_eq!(now.summary(), Some(MacPermissionsSummary::Missing(2)));
        let now = list(&[(Screenshots, NeedsRestart), (Microphone, Allowed)]);
        assert_eq!(now.summary(), Some(MacPermissionsSummary::NeedsRestart));
        let now = list(&[(Screenshots, Allowed), (Microphone, Allowed)]);
        assert_eq!(now.summary(), Some(MacPermissionsSummary::AllAllowed));
    }

    #[test]
    fn what_is_optional_comes_last_and_never_counts_as_unfinished() {
        let now = list(&[(Folders, NotAllowed), (StartWithMac, NotAllowed)]);
        assert_eq!(now.missing(), vec![StartWithMac, Folders]);
        let now = list(&[(Screenshots, Allowed), (Folders, NotAllowed)]);
        assert_eq!(now.summary(), Some(MacPermissionsSummary::AllNeededAllowed));
        assert_eq!(now.summary_elsewhere(), now.summary());
    }

    #[test]
    fn one_missing_row_needs_no_card_here_but_does_elsewhere() {
        let now = list(&[(Screenshots, NotAllowed), (Folders, NotAllowed)]);
        assert_eq!(now.summary(), None);
        assert_eq!(
            now.summary_elsewhere()
                .map(|card| card.title(Some("Mac mini"))),
            Some("1 thing is off on Mac mini".to_string())
        );
    }

    #[test]
    fn a_row_that_cannot_be_read_never_says_everything_is_allowed() {
        assert_eq!(
            list(&[
                (Screenshots, Allowed),
                (Microphone, MacPermissionState::Unknown)
            ])
            .summary(),
            None
        );
        assert_eq!(MacPermissions::default().summary(), None);
    }

    #[test]
    fn only_a_permission_that_was_on_and_is_off_now_went_away() {
        let before = list(&[
            (Screenshots, Allowed),
            (RemoteScreen, Allowed),
            (Microphone, Allowed),
            (Notifications, NotAllowed),
            (Folders, Allowed),
        ]);
        let now = list(&[
            (Screenshots, NotAllowed),
            (Microphone, MacPermissionState::Unknown),
            (Notifications, NotAllowed),
            (Folders, NeedsRestart),
        ]);
        assert_eq!(now.went_away_since(&before), vec![Screenshots]);
        assert!(now.went_away_since(&MacPermissions::default()).is_empty());
    }

    #[test]
    fn a_failed_check_never_hides_that_a_permission_went_away() {
        let before = list(&[(Screenshots, Allowed), (Microphone, NotAllowed)]);
        let unread = list(&[
            (Screenshots, MacPermissionState::Unknown),
            (Microphone, Allowed),
        ]);
        let kept = unread.remembering(&before);
        assert_eq!(kept.state(Screenshots), Some(Allowed));
        assert_eq!(kept.state(Microphone), Some(Allowed));
        let now = list(&[(Screenshots, NotAllowed), (Microphone, Allowed)]);
        assert_eq!(now.went_away_since(&kept), vec![Screenshots]);
    }

    #[test]
    fn rows_read_again_take_their_place() {
        let row = |id, state| MacPermissionRow {
            id,
            state,
            refused: false,
        };
        let now = list(&[(Screenshots, NotAllowed), (Microphone, Allowed)])
            .with_rows(&[row(RemoteScreen, Allowed), row(Screenshots, NeedsRestart)]);
        assert_eq!(
            now.rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![Screenshots, RemoteScreen, Microphone]
        );
        assert!(now.ghostex_needs_restart());
    }

    #[test]
    fn rows_and_states_of_a_newer_ghostex_are_read() {
        let read: MacPermissions = serde_json::from_value(serde_json::json!({
            "rows": [
                { "id": "screenshots", "state": "allowed" },
                { "id": "camera", "state": "sometimes", "extra": 1 }
            ],
            "macosMajor": 28,
            "readAtMs": 5
        }))
        .unwrap();
        assert_eq!(read.state(Screenshots), Some(Allowed));
        assert_eq!(read.rows[1].id, MacPermissionId::Unknown);
        assert_eq!(read.rows[1].state, MacPermissionState::Unknown);
    }

    #[test]
    fn every_id_round_trips() {
        for id in MacPermissionId::ALL {
            assert_eq!(MacPermissionId::from_id(id.id()), Some(id));
            assert_eq!(serde_json::to_value(id).unwrap(), id.id());
        }
    }
}
