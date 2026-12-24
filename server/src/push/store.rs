use std::{
    collections::BTreeMap,
    fmt, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::paths::GxserverPaths;

use super::alert_kinds::{
    alert_kinds_bytes, alert_kinds_of, apply_alert_kinds, read_alert_kinds, SplitAlertChoices,
    ALERT_KINDS_FILE_NAME, ALERT_KINDS_TEMP_FILE_NAME,
};
use super::channels::{
    push_channels_bytes, read_push_channels, PushChannels, CHANNELS_FILE_NAME,
    CHANNELS_TEMP_FILE_NAME,
};
use super::limiter::PhoneBudget;
use super::registration::{is_expo_push_token, is_printable_id, DEVICE_ID_MAX, MACHINE_ID_MAX};
use super::sounds::{
    push_sounds_bytes, read_push_sounds, PushSounds, SOUNDS_FILE_NAME, SOUNDS_TEMP_FILE_NAME,
};

const STORE_FILE_NAME: &str = "push-registrations.json";
const STORE_TEMP_FILE_NAME: &str = "push-registrations.json.tmp";
const STORE_VERSION: u32 = 1;
/// Expo ticket ids are UUIDs; anything longer is not one.
pub(crate) const RECEIPT_ID_MAX: usize = 128;

/// The phone's three category switches; a kind that is off is never pushed to that phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PushKinds {
    pub(crate) finished: bool,
    pub(crate) waiting: bool,
    pub(crate) error: bool,
}

/// How the phone wants a kind of notice: with its sound, shown without a sound, or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AlertChoice {
    Sound,
    Silent,
    Off,
}

impl AlertChoice {
    /// The more alerting of two choices (`sound` > `silent` > `off`).
    pub(crate) fn more_alerting(self, other: Self) -> Self {
        match (self, other) {
            (Self::Sound, _) | (_, Self::Sound) => Self::Sound,
            (Self::Silent, _) | (_, Self::Silent) => Self::Silent,
            (Self::Off, Self::Off) => Self::Off,
        }
    }

    /// The less alerting of two choices (`off` < `silent` < `sound`).
    pub(crate) fn less_alerting(self, other: Self) -> Self {
        match (self, other) {
            (Self::Off, _) | (_, Self::Off) => Self::Off,
            (Self::Silent, _) | (_, Self::Silent) => Self::Silent,
            (Self::Sound, Self::Sound) => Self::Sound,
        }
    }
}

/// The phone's Sound, Silent or Off choice for each kind (`alerts` in its registration;
/// CDXC:Notifications 2026-11-11 in apps/mobile/app/src/notifications/settings.ts and 2026-11-27
/// in push/message.rs).
///
/// Phones that support separate needs-you choices send `approvals`, `questions`, `waiting` and
/// `workerQuestions`; older phones send `needsYou` alone (leaving the split choices `None`, which
/// read `needsYou` so existing registrations and older phones behave unchanged). The split
/// choices are kept in their own file, not in `push-registrations.json` (push/alert_kinds.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AlertChoices {
    /// Combined needs-you choice sent by older phones, and kept as the fallback (`sound` > `silent`
    /// > `off`) alongside the split choices.
    pub(crate) needs_you: AlertChoice,
    /// An agent waiting for user approval or permission (and the security notice's sound).
    #[serde(skip)]
    pub(crate) approvals: Option<AlertChoice>,
    /// An agent waiting for an answer to a question.
    #[serde(skip)]
    pub(crate) questions: Option<AlertChoice>,
    /// An agent waiting for user input that is neither an approval nor a question.
    #[serde(skip)]
    pub(crate) waiting: Option<AlertChoice>,
    /// Whether a coordinator's worker asking a question also follows `questions` (the more
    /// alerting of it and `thread_reports` decides).
    #[serde(skip)]
    pub(crate) worker_questions: bool,
    /// A finished turn the alert rule lets notify.
    pub(crate) finished: AlertChoice,
    /// An error that ended a turn, a stuck or a blocked session.
    pub(crate) errors: AlertChoice,
    /// A coordinator's worker's own news (finished turn, question, stall, error or memory stop).
    pub(crate) thread_reports: AlertChoice,
}

impl AlertChoices {
    pub(crate) fn approvals_choice(&self) -> AlertChoice {
        self.approvals.unwrap_or(self.needs_you)
    }

    pub(crate) fn questions_choice(&self) -> AlertChoice {
        self.questions.unwrap_or(self.needs_you)
    }

    pub(crate) fn waiting_choice(&self) -> AlertChoice {
        self.waiting.unwrap_or(self.needs_you)
    }
}

/// One phone's registration on this computer, keyed by the id the phone uses for this computer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PushRegistration {
    pub(crate) token: String,
    pub(crate) machine_id: String,
    pub(crate) kinds: PushKinds,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) device_id: Option<String>,
    /// The phone's "Show session names" switch: on, an alert's title leads with the session's title.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) session_names: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) hide_project_names: bool,
    /// The phone's choice for each kind; none from a phone older than the choices, which keeps `kinds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) alerts: Option<AlertChoices>,
    /// Optional phone-side "Quiet the phone while I'm at a computer" switch (`None` from older
    /// phones, which follow the computer's default-on setting; `Some(false)` opts that phone out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) quiet_while_active: Option<bool>,
    pub(crate) registered_at: String,
}

// The token is a send credential, so a debug print of a registration never shows it.
impl fmt::Debug for PushRegistration {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PushRegistration")
            .field("token", &"<redacted>")
            .field("machine_id", &self.machine_id)
            .field("kinds", &self.kinds)
            .field("device_id", &self.device_id)
            .field("session_names", &self.session_names)
            .field("alerts", &self.alerts)
            .field("quiet_while_active", &self.quiet_while_active)
            .field("registered_at", &self.registered_at)
            .finish()
    }
}

/// An Expo ticket whose receipt is still to be read, and the registration it was sent to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PendingReceipt {
    pub(crate) id: String,
    pub(crate) machine_id: String,
    pub(crate) token_hash: String,
    pub(crate) due_at: i64,
    pub(crate) expires_at: i64,
}

/// Everything the private file holds: the registrations, each phone's send budget, and the
/// receipts still to read; and, from their own files, the sound each phone chose for its pushes
/// (`push-sounds.json`, see push/sounds.rs), the channels an Android phone made for them
/// (`push-channels.json`, see push/channels.rs) and the registrations' separate Approvals,
/// Questions and Waiting choices (`push-alert-kinds.json`, see push/alert_kinds.rs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PushStoreData {
    pub(crate) registrations: Vec<PushRegistration>,
    pub(crate) budgets: BTreeMap<String, PhoneBudget>,
    pub(crate) receipts: Vec<PendingReceipt>,
    /// By computer id; only phones that sent `sounds`.
    pub(crate) sounds: BTreeMap<String, PushSounds>,
    /// By computer id; only phones that sent `channels` (Android).
    pub(crate) channels: BTreeMap<String, PushChannels>,
}

impl PushStoreData {
    pub(crate) fn registration(&self, machine_id: &str) -> Option<&PushRegistration> {
        self.registrations
            .iter()
            .find(|registration| registration.machine_id == machine_id)
    }

    /// Deletes `machine_id`'s registration only while it still holds the token that was sent to,
    /// so a dead-token report never removes the replacement a rotation registered.
    pub(crate) fn remove_if_token(&mut self, machine_id: &str, token_hash: &str) -> bool {
        let before = self.registrations.len();
        self.registrations.retain(|registration| {
            registration.machine_id != machine_id
                || token_fingerprint(&registration.token) != token_hash
        });
        self.registrations.len() != before
    }
}

/// The SHA-256 of a token: lets queued work and receipts name the token they were for without
/// keeping a second copy of it.
pub(crate) fn token_fingerprint(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreFile {
    version: u32,
    registrations: Vec<PushRegistration>,
    #[serde(default)]
    budgets: BTreeMap<String, PhoneBudget>,
    #[serde(default)]
    receipts: Vec<PendingReceipt>,
}

/// `StoreFile` borrowed from the data being written.
#[derive(Serialize)]
struct StoreFileOut<'a> {
    version: u32,
    registrations: &'a [PushRegistration],
    #[serde(skip_serializing_if = "no_budgets")]
    budgets: &'a BTreeMap<String, PhoneBudget>,
    #[serde(skip_serializing_if = "no_receipts")]
    receipts: &'a [PendingReceipt],
}

fn no_budgets(budgets: &&BTreeMap<String, PhoneBudget>) -> bool {
    budgets.is_empty()
}

fn no_receipts(receipts: &&[PendingReceipt]) -> bool {
    receipts.is_empty()
}

/// The bytes `push-registrations.json` holds for `data`.
fn registrations_bytes(data: &PushStoreData) -> Result<Vec<u8>, PushStoreError> {
    serde_json::to_vec(&StoreFileOut {
        version: STORE_VERSION,
        registrations: &data.registrations,
        budgets: &data.budgets,
        receipts: &data.receipts,
    })
    .map_err(|error| PushStoreError::WriteFailed(error.into()))
}

#[derive(Debug)]
pub(crate) enum PushStoreError {
    Unreadable(io::Error),
    Damaged,
    WriteFailed(io::Error),
    /// The write failed after `push-registrations.json` was already replaced.
    PartlySaved(io::Error),
}

impl fmt::Display for PushStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(error) => write!(
                formatter,
                "The phone push registrations in gxserver's auth folder could not be read ({error})."
            ),
            Self::Damaged => write!(
                formatter,
                "The phone push registrations file {STORE_FILE_NAME} in gxserver's auth folder is damaged. Delete it to reset every phone's push registration; the phones register again."
            ),
            Self::WriteFailed(error) => write!(
                formatter,
                "The phone push registrations could not be saved ({error}); the previous registrations are unchanged."
            ),
            Self::PartlySaved(error) => write!(
                formatter,
                "The phone push registrations were saved, but not completely ({error}): the previous registrations are already replaced, and a phone's separate Approvals, Questions and Waiting choices may read as its combined Needs you choice until it registers again."
            ),
        }
    }
}

impl std::error::Error for PushStoreError {}

impl From<ReplaceError> for PushStoreError {
    fn from(error: ReplaceError) -> Self {
        match error {
            ReplaceError::BeforeRename(error) => Self::WriteFailed(error),
            ReplaceError::AfterRename(error) => Self::PartlySaved(error),
        }
    }
}

/// Where replacing a file failed: before the rename, the earlier file is still in place and the
/// temporary file is removed; after it (flushing the folder), the new file is in place.
enum ReplaceError {
    BeforeRename(io::Error),
    AfterRename(io::Error),
}

impl ReplaceError {
    fn into_error(self) -> io::Error {
        match self {
            Self::BeforeRename(error) | Self::AfterRename(error) => error,
        }
    }
}

static STORE_LOCK: Mutex<()> = Mutex::new(());

/// CDXC:Notifications 2026-10-31 WHY:
/// Phone push tokens are send credentials, so they live in one private file next to gxserver's own auth token (folder 0700, file 0600 on macOS and Linux), keyed by the computer id each phone sends; the settings file, the state database and every endpoint stay free of them.
/// The same file keeps each phone's recent send times and the Expo receipts still to read, so a gxserver restart neither resets the rate limits nor forgets to check whether a token died. Receipts and queued work name a token by its SHA-256, never by a copy.
/// Unlike the work-mode credentials file, a damaged or unreadable file is reported instead of read as empty: reading it as empty would let the next registration overwrite every other phone's entry and would let an unpair report success while a token linked to that device stays behind.
/// Holding a store handle holds the one process-wide lock, so registration, unregistration, unpair cleanup and the sender read and replace the file one at a time; the sender never holds it during a network request.
/// A write replaces the file only after the new bytes and the rename are flushed to disk; a failed write removes its temporary file and leaves the previous file in place.
pub(crate) struct PushRegistrationStore {
    directory: PathBuf,
    file: PathBuf,
    temp_file: PathBuf,
    sounds_file: PathBuf,
    sounds_temp_file: PathBuf,
    channels_file: PathBuf,
    channels_temp_file: PathBuf,
    alert_kinds_file: PathBuf,
    alert_kinds_temp_file: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl PushRegistrationStore {
    pub(crate) fn open(paths: &GxserverPaths) -> Self {
        // The lock guards no data, so a panic in another holder leaves nothing inconsistent.
        let guard = STORE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        Self {
            directory: paths.auth_dir.clone(),
            file: paths.auth_dir.join(STORE_FILE_NAME),
            temp_file: paths.auth_dir.join(STORE_TEMP_FILE_NAME),
            sounds_file: paths.auth_dir.join(SOUNDS_FILE_NAME),
            sounds_temp_file: paths.auth_dir.join(SOUNDS_TEMP_FILE_NAME),
            channels_file: paths.auth_dir.join(CHANNELS_FILE_NAME),
            channels_temp_file: paths.auth_dir.join(CHANNELS_TEMP_FILE_NAME),
            alert_kinds_file: paths.auth_dir.join(ALERT_KINDS_FILE_NAME),
            alert_kinds_temp_file: paths.auth_dir.join(ALERT_KINDS_TEMP_FILE_NAME),
            _guard: guard,
        }
    }

    pub(crate) fn read(&self) -> Result<PushStoreData, PushStoreError> {
        let bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(PushStoreData {
                    sounds: read_push_sounds(&self.sounds_file),
                    channels: read_push_channels(&self.channels_file),
                    ..PushStoreData::default()
                })
            }
            Err(error) => return Err(PushStoreError::Unreadable(error)),
        };
        let store: StoreFile =
            serde_json::from_slice(&bytes).map_err(|_| PushStoreError::Damaged)?;
        if store.version != STORE_VERSION
            || !registrations_are_valid(&store.registrations)
            || !receipts_are_valid(&store.receipts)
            || !store.budgets.iter().all(|(machine_id, budget)| {
                is_printable_id(machine_id, MACHINE_ID_MAX) && budget.is_valid()
            })
        {
            return Err(PushStoreError::Damaged);
        }
        let mut registrations = store.registrations;
        apply_alert_kinds(
            &mut registrations,
            &read_alert_kinds(&self.alert_kinds_file),
        );
        Ok(PushStoreData {
            registrations,
            budgets: store.budgets,
            receipts: store.receipts,
            sounds: read_push_sounds(&self.sounds_file),
            channels: read_push_channels(&self.channels_file),
        })
    }

    /// Serializes `push-registrations.json` and `push-alert-kinds.json` before it touches either
    /// file (`push-sounds.json` and `push-channels.json`, written first, are compared with the files
    /// on disk before they are encoded), then replaces `push-registrations.json` before `push-alert-kinds.json`.
    /// A write that fails before `push-registrations.json` is renamed into place keeps the earlier
    /// registrations with their separate choices (`WriteFailed`). Once it is renamed, the separate
    /// choices are written even when flushing the folder failed, so they keep matching the new
    /// registrations; a failure from the rename on is `PartlySaved`, and a phone whose separate
    /// choices did not reach `push-alert-kinds.json` reads with its combined Needs you choice until
    /// it registers again (push/alert_kinds.rs). The sender's budget and receipt changes use
    /// `write_main_only` instead.
    pub(crate) fn write(&self, data: &PushStoreData) -> Result<(), PushStoreError> {
        let bytes = registrations_bytes(data)?;
        let alert_kinds = alert_kinds_of(&data.registrations);
        let alert_kinds_bytes =
            alert_kinds_bytes(&alert_kinds).map_err(PushStoreError::WriteFailed)?;
        self.write_sounds(data)
            .and_then(|()| self.write_channels(data))
            .map_err(PushStoreError::WriteFailed)?;
        let flushed = match self.replace_file(&self.file, &self.temp_file, &bytes) {
            Ok(()) => Ok(()),
            Err(ReplaceError::BeforeRename(error)) => {
                return Err(PushStoreError::WriteFailed(error))
            }
            Err(ReplaceError::AfterRename(error)) => Err(error),
        };
        let alert_kinds = self.write_alert_kinds(&alert_kinds, alert_kinds_bytes);
        flushed
            .and(alert_kinds)
            .map_err(PushStoreError::PartlySaved)
    }

    /// Replaces only `push-registrations.json`, for the sender's budget and receipt changes, which
    /// keep every registration as it is: it neither reads nor writes `push-sounds.json`,
    /// `push-channels.json` or `push-alert-kinds.json`, so separate choices that cannot be saved never stop a push or a
    /// receipt. Fails as `write` does (`WriteFailed` before the rename, `PartlySaved` after it).
    pub(crate) fn write_main_only(&self, data: &PushStoreData) -> Result<(), PushStoreError> {
        let bytes = registrations_bytes(data)?;
        self.replace_file(&self.file, &self.temp_file, &bytes)
            .map_err(PushStoreError::from)
    }

    /// Writes the registered phones' separate choices (`kinds`, serialized as `bytes`) to their own
    /// file, only when they changed, and removes it when none is left.
    fn write_alert_kinds(
        &self,
        kinds: &BTreeMap<String, SplitAlertChoices>,
        bytes: Option<Vec<u8>>,
    ) -> io::Result<()> {
        if *kinds == read_alert_kinds(&self.alert_kinds_file) {
            return Ok(());
        }
        match bytes {
            None => match fs::remove_file(&self.alert_kinds_file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
            Some(bytes) => self
                .replace_file(&self.alert_kinds_file, &self.alert_kinds_temp_file, &bytes)
                .map_err(ReplaceError::into_error),
        }
    }

    /// Writes the sound choices of the registered phones to their own file, only when they
    /// changed (the sender writes the store at every push), and removes it when none is left.
    fn write_sounds(&self, data: &PushStoreData) -> io::Result<()> {
        let sounds: BTreeMap<String, PushSounds> = data
            .sounds
            .iter()
            .filter(|(machine_id, _)| data.registration(machine_id).is_some())
            .map(|(machine_id, sounds)| (machine_id.clone(), sounds.clone()))
            .collect();
        if sounds == read_push_sounds(&self.sounds_file) {
            return Ok(());
        }
        match push_sounds_bytes(&sounds)? {
            None => match fs::remove_file(&self.sounds_file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
            Some(bytes) => self
                .replace_file(&self.sounds_file, &self.sounds_temp_file, &bytes)
                .map_err(ReplaceError::into_error),
        }
    }

    /// Writes the channels of the registered phones to their own file, as `write_sounds` does.
    fn write_channels(&self, data: &PushStoreData) -> io::Result<()> {
        let channels: BTreeMap<String, PushChannels> = data
            .channels
            .iter()
            .filter(|(machine_id, _)| data.registration(machine_id).is_some())
            .map(|(machine_id, channels)| (machine_id.clone(), channels.clone()))
            .collect();
        if channels == read_push_channels(&self.channels_file) {
            return Ok(());
        }
        match push_channels_bytes(&channels)? {
            None => match fs::remove_file(&self.channels_file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
            Some(bytes) => self
                .replace_file(&self.channels_file, &self.channels_temp_file, &bytes)
                .map_err(ReplaceError::into_error),
        }
    }

    /// Replaces `file` with `bytes` through `temp_file`, then flushes the folder.
    fn replace_file(
        &self,
        file: &Path,
        temp_file: &Path,
        bytes: &[u8],
    ) -> Result<(), ReplaceError> {
        if let Err(error) = self.rename_into_place(file, temp_file, bytes) {
            let _ = fs::remove_file(temp_file);
            return Err(ReplaceError::BeforeRename(error));
        }
        sync_directory(&self.directory).map_err(ReplaceError::AfterRename)
    }

    /// Writes and flushes `temp_file`, then renames it over `file`.
    fn rename_into_place(&self, file: &Path, temp_file: &Path, bytes: &[u8]) -> io::Result<()> {
        create_private_dir(&self.directory)?;
        match fs::remove_file(temp_file) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut handle = options.open(temp_file)?;
            crate::platform::owner_only::restrict_file(temp_file);
            handle.write_all(bytes)?;
            handle.sync_all()?;
        }
        fs::rename(temp_file, file)
    }
}

/// Removes every registration linked to a paired device. Returns how many were removed.
pub(crate) fn remove_device_push_registrations(
    store: &PushRegistrationStore,
    device_id: &str,
) -> Result<usize, PushStoreError> {
    let mut data = store.read()?;
    let before = data.registrations.len();
    data.registrations
        .retain(|registration| registration.device_id.as_deref() != Some(device_id));
    let removed = before - data.registrations.len();
    if removed > 0 {
        store.write(&data)?;
    }
    Ok(removed)
}

/// Each computer id, token and device id appears at most once, and every field has the shape
/// registration accepts.
fn registrations_are_valid(registrations: &[PushRegistration]) -> bool {
    registrations
        .iter()
        .enumerate()
        .all(|(index, registration)| {
            is_expo_push_token(&registration.token)
                && is_printable_id(&registration.machine_id, MACHINE_ID_MAX)
                && registration
                    .device_id
                    .as_deref()
                    .is_none_or(|device_id| is_printable_id(device_id, DEVICE_ID_MAX))
                && chrono::DateTime::parse_from_rfc3339(&registration.registered_at).is_ok()
                && registrations[..index].iter().all(|earlier| {
                    earlier.machine_id != registration.machine_id
                        && earlier.token != registration.token
                        && (earlier.device_id.is_none()
                            || earlier.device_id != registration.device_id)
                })
        })
}

fn receipts_are_valid(receipts: &[PendingReceipt]) -> bool {
    receipts.iter().all(|receipt| {
        is_printable_id(&receipt.id, RECEIPT_ID_MAX)
            && is_printable_id(&receipt.machine_id, MACHINE_ID_MAX)
            && receipt.token_hash.len() == 64
            && receipt
                .token_hash
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
    })
}

#[cfg(unix)]
fn create_private_dir(directory: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
}

#[cfg(not(unix))]
fn create_private_dir(directory: &Path) -> io::Result<()> {
    fs::create_dir_all(directory)
}

#[cfg(unix)]
fn sync_directory(directory: &Path) -> io::Result<()> {
    fs::File::open(directory)?.sync_all()
}

// Windows offers no directory handle to flush; the rename itself is the commit there.
#[cfg(not(unix))]
fn sync_directory(_directory: &Path) -> io::Result<()> {
    Ok(())
}
