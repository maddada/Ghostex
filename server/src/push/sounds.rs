//! The notification sound each phone chose for its pushes (`sounds` in `/api/registerPushToken`).
//!
//! CDXC:Notifications 2026-11-29 WHY: the phone's Agent finished sound and Agent needs you sound
//! (apps/mobile/app/src/notifications/sounds.ts) are bundled sound files, and a push sounds before
//! the app runs, so the push names the file (`aps.sound`). A phone that sends no `sounds` (every
//! phone without the bundled files) keeps the standard `default` sound. The choices live in their
//! own file next to the registrations, not in `push-registrations.json`: that file is read with
//! unknown fields refused, so a new field there would make an older gxserver (after going back a
//! version) read every phone's registration as damaged and stop all pushes. An unreadable sounds
//! file only costs the custom sound, so it reads as none.
//! SEE-ALSO: apps/mobile/app/modules/ghostex-native/ios/Sounds/ (the files the names point at).

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use super::message::AlertKind;

pub(crate) const SOUNDS_FILE_NAME: &str = "push-sounds.json";
pub(crate) const SOUNDS_TEMP_FILE_NAME: &str = "push-sounds.json.tmp";
/// The standard notification sound (Expo's `sound: "default"`).
pub(crate) const DEFAULT_SOUND: &str = "default";
const SOUND_NAME_MAX: usize = 64;

/// The sound file a push of each kind plays on one phone: a bundled file name with its
/// extension, or `default`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PushSounds {
    /// Every kind that does not wait on the person: finished turns, errors, thread reports.
    pub(crate) finished: String,
    /// A question, an approval or a wait (and the security notice, which takes Needs you's sound).
    pub(crate) needs_you: String,
}

impl PushSounds {
    pub(crate) fn is_valid(&self) -> bool {
        is_sound_name(&self.finished) && is_sound_name(&self.needs_you)
    }

    /// The sound a push of `kind` plays on this phone.
    pub(crate) fn for_kind(&self, kind: AlertKind) -> &str {
        if kind.sounds_as_needs_you() {
            &self.needs_you
        } else {
            &self.finished
        }
    }
}

impl AlertKind {
    /// Whether a push of this kind takes the phone's Agent needs you sound instead of its Agent
    /// finished sound.
    pub(crate) fn sounds_as_needs_you(self) -> bool {
        match self {
            AlertKind::Approval
            | AlertKind::Question
            | AlertKind::NeedsInput
            | AlertKind::Security
            | AlertKind::ApprovalWaiting => true,
            AlertKind::Finished
            | AlertKind::Failed
            | AlertKind::Stuck
            | AlertKind::Blocked
            | AlertKind::ThreadReport
            | AlertKind::OutOfMemory
            | AlertKind::UsageLow
            | AlertKind::SignInEnds
            | AlertKind::LowDisk
            | AlertKind::ComputerLoad => false,
        }
    }
}

/// `default`, or a file name of letters, digits, `_` and `-` ending in `.caf`, `.wav` or `.aiff`
/// (the formats iOS plays for a notification), at most 64 characters.
pub(crate) fn is_sound_name(value: &str) -> bool {
    if value == DEFAULT_SOUND {
        return true;
    }
    let Some((base, extension)) = value.rsplit_once('.') else {
        return false;
    };
    value.len() <= SOUND_NAME_MAX
        && !base.is_empty()
        && matches!(extension, "caf" | "wav" | "aiff")
        && base
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// The phones' sound choices by computer id; none when the file is missing or unreadable.
pub(crate) fn read_push_sounds(file: &Path) -> BTreeMap<String, PushSounds> {
    let Ok(bytes) = fs::read(file) else {
        return BTreeMap::new();
    };
    serde_json::from_slice::<BTreeMap<String, PushSounds>>(&bytes)
        .map(|sounds| {
            sounds
                .into_iter()
                .filter(|(_, sounds)| sounds.is_valid())
                .collect()
        })
        .unwrap_or_default()
}

/// The bytes to write for `sounds`, or `None` when the file should not exist.
pub(crate) fn push_sounds_bytes(
    sounds: &BTreeMap<String, PushSounds>,
) -> io::Result<Option<Vec<u8>>> {
    if sounds.is_empty() {
        return Ok(None);
    }
    serde_json::to_vec(sounds)
        .map(Some)
        .map_err(io::Error::from)
}
