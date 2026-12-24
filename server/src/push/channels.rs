//! The Android notification channels each phone made for its pushes (`channels` in
//! `/api/registerPushToken`).
//!
//! CDXC:Notifications 2026-12-24 WHY: on Android the channel, not the push, decides whether a
//! notice sounds and which sound it plays, and Firebase shows a push that names no channel, or one
//! the phone does not have, in one stand-in channel that always sounds. So the phone makes its
//! channels first
//! (apps/mobile/app/src/notifications/androidChannels.ts) and sends their ids with its
//! registration, and a push only ever names an id its phone sent; an iPhone sends none and its
//! pushes carry no channel. The ids live in their own file next to the registrations for the reason
//! push/sounds.rs gives. An unreadable file only costs the channels: the push then lands in that
//! stand-in channel.

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use super::message::AlertKind;

pub(crate) const CHANNELS_FILE_NAME: &str = "push-channels.json";
pub(crate) const CHANNELS_TEMP_FILE_NAME: &str = "push-channels.json.tmp";
const CHANNEL_ID_MAX: usize = 64;

/// The ids of one phone's channels: one for each sound it chose, and one without a sound.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PushChannels {
    pub(crate) finished: String,
    pub(crate) needs_you: String,
    pub(crate) silent: String,
}

impl PushChannels {
    pub(crate) fn is_valid(&self) -> bool {
        [&self.finished, &self.needs_you, &self.silent]
            .into_iter()
            .all(|id| is_channel_id(id))
    }

    /// The channel a push of `kind` goes to: the one without a sound when this push `plays` none.
    pub(crate) fn for_push(&self, kind: AlertKind, plays: bool) -> &str {
        if !plays {
            &self.silent
        } else if kind.sounds_as_needs_you() {
            &self.needs_you
        } else {
            &self.finished
        }
    }
}

/// 1 to 64 letters, digits, `_` and `-`.
fn is_channel_id(value: &str) -> bool {
    (1..=CHANNEL_ID_MAX).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// The phones' channels by computer id; none when the file is missing or unreadable.
pub(crate) fn read_push_channels(file: &Path) -> BTreeMap<String, PushChannels> {
    let Ok(bytes) = fs::read(file) else {
        return BTreeMap::new();
    };
    serde_json::from_slice::<BTreeMap<String, PushChannels>>(&bytes)
        .map(|channels| {
            channels
                .into_iter()
                .filter(|(_, channels)| channels.is_valid())
                .collect()
        })
        .unwrap_or_default()
}

/// The bytes to write for `channels`, or `None` when the file should not exist.
pub(crate) fn push_channels_bytes(
    channels: &BTreeMap<String, PushChannels>,
) -> io::Result<Option<Vec<u8>>> {
    if channels.is_empty() {
        return Ok(None);
    }
    serde_json::to_vec(channels)
        .map(Some)
        .map_err(io::Error::from)
}
