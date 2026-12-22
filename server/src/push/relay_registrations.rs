//! The registrations of the phones that take their pushes straight from Apple through the push
//! relay (`apnsToken` in `/api/registerPushToken`, push/relay_alert.rs), kept in their own file.
//!
//! CDXC:Notifications 2026-12-04 WHY: these registrations live in `push-relay-registrations.json`, as the sound files and the separate choices live in files of their own (push/sounds.rs, push/alert_kinds.rs), not in `push-registrations.json`: that file is read with unknown fields refused and Expo tokens only, so a phone on the relay there would make an older gxserver (after going back a version) read every phone's registration as damaged and stop all pushes. An APNs device token and the pairing key that seals the phone's alert text are send credentials, so the file has the same lock, folder and permissions as `push-registrations.json`. A phone that moves between Expo and the relay is written to its new file before it leaves the old one, so a write cut off in between leaves it in both files, never in neither, and the store reads it as its later registration. Like push/sounds.rs and push/alert_kinds.rs, the file refuses keys it does not know. A damaged file, one with such a key included, stops only the phones on the relay: Expo phones keep their pushes, the damage is logged, and the file stays as it is until it is deleted. At every start gxserver drops the entries of phones that are no longer paired: an older gxserver after going back unpairs a phone without knowing this file, and the entry would keep that phone's token and key here. Until that cleanup has run, no push goes to a relay phone bound to a paired device (push/runtime.rs, `relay_cleanup_done`).

use std::{fmt, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;

use super::registration::{paired_device_exists, PushTokenError};
use super::store::{registrations_are_valid, PushRegistration, PushRegistrationStore};

pub(crate) const RELAY_REGISTRATIONS_FILE_NAME: &str = "push-relay-registrations.json";
pub(crate) const RELAY_REGISTRATIONS_TEMP_FILE_NAME: &str = "push-relay-registrations.json.tmp";
const RELAY_REGISTRATIONS_VERSION: u32 = 1;

/// Which of Apple's push services an APNs device token belongs to: the one for apps signed for the App
/// Store and TestFlight, or the development one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ApnsEnvironment {
    Production,
    Sandbox,
}

impl ApnsEnvironment {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Sandbox => "sandbox",
        }
    }
}

/// How a phone that takes its pushes straight from Apple is reached: through the push relay, in the
/// token's environment, with the alert's text sealed with the key the phone made for this computer.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ApnsRoute {
    pub(crate) environment: ApnsEnvironment,
    /// Standard base64 of the 32-byte pairing key; none from a phone that sent none, whose alerts
    /// then carry only the relay's fixed words.
    pub(crate) pairing_key: Option<String>,
}

// The pairing key opens every alert's text, so a debug print never shows it.
impl fmt::Debug for ApnsRoute {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ApnsRoute")
            .field("environment", &self.environment)
            .field(
                "pairing_key",
                &self.pairing_key.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// What the store read from `push-relay-registrations.json`, beside its registrations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RelayFile {
    /// The file could not be read or is damaged, a key it does not know included: its phones are
    /// missing from the store and a write leaves the file alone. Until it reads again or is
    /// deleted, a phone can neither register for the relay nor sign off.
    pub(crate) damaged: bool,
}

/// One phone's entry: its registration in the form `push-registrations.json` uses, and its route.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EntryIn {
    registration: PushRegistration,
    environment: ApnsEnvironment,
    #[serde(default)]
    pairing_key: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EntryOut<'a> {
    registration: &'a PushRegistration,
    environment: ApnsEnvironment,
    #[serde(skip_serializing_if = "Option::is_none")]
    pairing_key: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileIn {
    version: u32,
    registrations: Vec<EntryIn>,
}

#[derive(Serialize)]
struct FileOut<'a> {
    version: u32,
    registrations: Vec<EntryOut<'a>>,
}

/// The registrations of the phones on the relay, each with its route: none when the file is
/// missing, `None` when it cannot be read or is damaged.
pub(crate) fn read_relay_registrations(file: &Path) -> Option<Vec<PushRegistration>> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let stored: FileIn = serde_json::from_slice(&bytes).ok()?;
    if stored.version != RELAY_REGISTRATIONS_VERSION {
        return None;
    }
    let registrations: Vec<PushRegistration> = stored
        .registrations
        .into_iter()
        .map(|entry| PushRegistration {
            apns: Some(ApnsRoute {
                environment: entry.environment,
                pairing_key: entry.pairing_key,
            }),
            ..entry.registration
        })
        .collect();
    registrations_are_valid(&registrations).then_some(registrations)
}

/// The bytes `push-relay-registrations.json` holds for the phones of `registrations` that are on the
/// relay, or `None` when the file should not exist (no such phone).
pub(crate) fn relay_registrations_bytes(
    registrations: &[PushRegistration],
) -> io::Result<Option<Vec<u8>>> {
    let entries: Vec<EntryOut<'_>> = registrations
        .iter()
        .filter_map(|registration| {
            let route = registration.apns.as_ref()?;
            Some(EntryOut {
                registration,
                environment: route.environment,
                pairing_key: route.pairing_key.as_deref(),
            })
        })
        .collect();
    if entries.is_empty() {
        return Ok(None);
    }
    serde_json::to_vec(&FileOut {
        version: RELAY_REGISTRATIONS_VERSION,
        registrations: entries,
    })
    .map(Some)
    .map_err(io::Error::from)
}

/// Whether the paired device a phone on the relay is bound to still exists; a registration made
/// without a paired device and an Expo registration always stand. An error when the paired devices
/// could not be read.
///
/// CDXC:Notifications 2026-12-22 WHY: removing a phone must end its pushes, but while `push-relay-registrations.json` cannot be read, Remove finds no entry there to delete. Once the file read again, the leftover entry got alerts until the next start and refused the phone's registration under its new pairing. Failing Remove instead would leave a lost phone paired, so an entry whose pairing is gone counts for nothing: the sender asks this before every push, and `/api/registerPushToken` passes over such an entry. Expo registrations need no such check, since Remove fails while their file cannot be read.
/// SEE-ALSO: `registered_phones` in server/src/live_activity/runtime.rs, the same rule for the Live Activity.
pub(crate) fn pairing_stands(
    paths: &GxserverPaths,
    registration: &PushRegistration,
) -> Result<bool, PushTokenError> {
    match (&registration.apns, &registration.device_id) {
        (Some(_), Some(device_id)) => paired_device_exists(paths, device_id),
        _ => Ok(true),
    }
}

/// Drops the registrations of phones on the relay whose paired device is gone, at gxserver's start
/// and, after a failure, before each fan-out until it succeeds; a registration made without a
/// paired device stays. Returns how many it dropped, or `None` when
/// the store or the paired phones could not be read or the store could not be written.
pub(crate) fn drop_unpaired_relay_registrations(paths: &GxserverPaths) -> Option<usize> {
    let store = PushRegistrationStore::open(paths);
    let mut data = store.read().ok()?;
    let mut unpaired = Vec::new();
    for registration in &data.registrations {
        if !pairing_stands(paths, registration).ok()? {
            unpaired.push(registration.machine_id.clone());
        }
    }
    if unpaired.is_empty() {
        return Some(0);
    }
    data.registrations
        .retain(|registration| !unpaired.contains(&registration.machine_id));
    store.write(&data).ok()?;
    Some(unpaired.len())
}

/// The registrations of both files as one list, `push-registrations.json`'s first. Each file is
/// free of conflicts on its own; a computer id, token or paired phone in both (left by a write cut
/// off between the two files, or registered again by an older gxserver after going back) is kept
/// once, as its later registration, the relay file's on a tie.
pub(crate) fn merge_registrations(
    main: Vec<PushRegistration>,
    relay: Vec<PushRegistration>,
) -> Vec<PushRegistration> {
    let registered_at = |registration: &PushRegistration| {
        chrono::DateTime::parse_from_rfc3339(&registration.registered_at).ok()
    };
    let main_kept: Vec<bool> = main
        .iter()
        .map(|entry| {
            relay
                .iter()
                .filter(|other| conflict(entry, other))
                .all(|other| registered_at(entry) > registered_at(other))
        })
        .collect();
    let relay_kept: Vec<bool> = relay
        .iter()
        .map(|entry| {
            main.iter()
                .filter(|other| conflict(entry, other))
                .all(|other| registered_at(entry) >= registered_at(other))
        })
        .collect();
    main.into_iter()
        .zip(main_kept)
        .chain(relay.into_iter().zip(relay_kept))
        .filter_map(|(registration, keep)| keep.then_some(registration))
        .collect()
}

/// Whether two registrations claim the same computer id, token or paired phone.
fn conflict(a: &PushRegistration, b: &PushRegistration) -> bool {
    a.machine_id == b.machine_id
        || a.token == b.token
        || (a.device_id.is_some() && a.device_id == b.device_id)
}
