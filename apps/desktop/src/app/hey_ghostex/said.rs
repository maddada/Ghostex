//! Which word a drawing's number goes behind: Hex writes down the sound up to the moment it was drawn,
//! and the end of those words is found again in the sentence.
//!
//! CDXC:HeyGhostex 2026-12-24 WHY: counting the words written so far puts the number wrong, since
//! they are written up to seconds after they were spoken, later still on a busy computer, and sharing
//! them out over that time was a word or two off. Hex can tell when it heard each word, but only with
//! a Labs switch that is off for most people, and about 0.3 s late. In 139 tries the way it is done
//! here was never more than one word off, and on the word itself in 133.

use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use ghostex_hey_ghostex::{To16k, words};
use serde_json::json;

use crate::app::voice_agent::recorder;

/// The recording's samples a second.
const RATE: usize = 24_000;
/// 20 ms, and how many of them beside a voice belong to it.
const STEP: usize = RATE / 50;
const BESIDE: usize = 10;
/// Eight seconds of the voice before a drawing are enough to find it in a long request.
const VOICE_BEFORE: usize = 8 * 50;
/// The recording is read back this far for it: quiet parts are left out.
const READ_BACK: Duration = Duration::from_secs(40);
/// Hex hears a word at the very end better with a little quiet after it.
const QUIET_AFTER: usize = RATE * 3 / 10;
/// The root mean square of a voice's 20 ms, of 32,768 (`QUIET` in gxserver's hex_live.rs).
const VOICE: f32 = 120.0;
/// Longer than gxserver waits for Hex.
const TIMEOUT: Duration = Duration::from_secs(10);
const TRIES: u32 = 3;

/// What had been said when something was drawn.
pub(super) enum Said {
    /// That moment isn't in the recording yet.
    Waiting,
    /// Hex is writing it down.
    Asked,
    Known(Words),
    /// Hex didn't answer.
    Unknown,
}

pub(super) struct Words {
    text: String,
    /// From the first word of the request on.
    whole: bool,
}

impl Said {
    /// How many words of `text` that is.
    pub(super) fn count_in(&self, text: &str) -> Option<usize> {
        match self {
            Said::Known(said) => words::said_by(&said.text, text, said.whole),
            _ => None,
        }
    }
}

/// The recording before a drawing.
pub(super) struct Before {
    samples: Vec<i16>,
    /// It goes back to the recording's beginning.
    whole: bool,
}

impl Before {
    pub(super) fn read(path: &Path, at: Duration) -> Option<Self> {
        let from = at.saturating_sub(READ_BACK);
        Some(Self {
            samples: recorder::read_sound(path, from, at).ok()?,
            whole: from.is_zero(),
        })
    }

    /// Only the voice, and of that the last seconds.
    fn voice(&self) -> (Vec<i16>, bool) {
        let steps: Vec<&[i16]> = self.samples.chunks(STEP).collect();
        let loud: Vec<bool> = steps
            .iter()
            .map(|step| {
                let sum: f32 = step.iter().map(|s| f32::from(*s).powi(2)).sum();
                (sum / step.len() as f32).sqrt() >= VOICE
            })
            .collect();
        let voice: Vec<&[i16]> = (0..steps.len())
            .filter(|index| {
                let beside = index.saturating_sub(BESIDE)..(index + BESIDE + 1).min(steps.len());
                loud[beside].iter().any(|loud| *loud)
            })
            .map(|index| steps[index])
            .collect();
        let skipped = voice.len().saturating_sub(VOICE_BEFORE);
        let mut voice = voice[skipped..].concat();
        voice.resize(voice.len() + QUIET_AFTER, 0);
        (voice, self.whole && skipped == 0)
    }

    /// Asks Hex. Blocking. `like` is how it writes the name in this user's voice.
    pub(super) fn said(self, like: &[String]) -> Said {
        let (voice, whole) = self.voice();
        let mut sound = Vec::with_capacity(voice.len());
        To16k::default().push(&voice, &mut sound);
        let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
        let sound = base64::engine::general_purpose::STANDARD.encode(bytes);
        for _ in 0..TRIES {
            let answer = recorder::rpc_waiting(
                "heyGhostexCheck",
                json!({"sound": sound, "words": true}),
                TIMEOUT,
                Duration::ZERO,
            );
            let Ok(answer) = answer else {
                continue;
            };
            let text = answer["text"].as_str().unwrap_or_default().trim();
            // The name at least was said.
            if text.is_empty() {
                return Said::Unknown;
            }
            let text = if whole {
                words::without_name(text, like)
            } else {
                text
            };
            return Said::Known(Words {
                text: text.to_string(),
                whole,
            });
        }
        Said::Unknown
    }
}
