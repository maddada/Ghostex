//! The web build's twin of `engine.rs`: the browser's own audio element plays the sound, unseen.

use std::time::Duration;

use wasm_bindgen::JsCast as _;
use web_sys::{Blob, HtmlAudioElement, Url};

use super::{EngineState, SoundData, SoundFailure};

pub(super) struct Engine {
    audio: HtmlAudioElement,
    address: String,
}

impl Engine {
    pub(super) fn start(data: SoundData, at: Duration) -> Result<Self, SoundFailure> {
        // The page has no files of its own; whoever shows a sound here hands over its bytes.
        let SoundData::Bytes(bytes) = data else {
            return Err(SoundFailure::Gone);
        };
        let part = js_sys::Uint8Array::from(&bytes[..]);
        let blob = Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&part))
            .map_err(|_| SoundFailure::Unreadable)?;
        let address =
            Url::create_object_url_with_blob(&blob).map_err(|_| SoundFailure::Unreadable)?;
        let audio =
            HtmlAudioElement::new_with_src(&address).map_err(|_| SoundFailure::NoSpeakers)?;
        audio.set_current_time(at.as_secs_f64());
        play(&audio);
        Ok(Self { audio, address })
    }

    pub(super) fn state(&self) -> EngineState {
        if self.audio.error().is_some() {
            return EngineState::Failed(SoundFailure::Unreadable);
        }
        if self.audio.ended() {
            return EngineState::Ended;
        }
        // HAVE_CURRENT_DATA: there is something to hear.
        if self.audio.ready_state() < 2 {
            return EngineState::Opening;
        }
        let length = self.audio.duration();
        EngineState::Playing {
            length: (length.is_finite() && length > 0.0).then(|| Duration::from_secs_f64(length)),
        }
    }

    pub(super) fn position(&self) -> Duration {
        Duration::from_secs_f64(self.audio.current_time().max(0.0))
    }

    pub(super) fn set_paused(&self, paused: bool) {
        if paused {
            let _ = self.audio.pause();
        } else {
            play(&self.audio);
        }
    }

    pub(super) fn seek(&self, to: Duration) {
        self.audio.set_current_time(to.as_secs_f64());
    }
}

/// Plays, and takes the promise's refusal: `error` and `readyState` tell what became of it.
fn play(audio: &HtmlAudioElement) {
    if let Ok(started) = audio.play() {
        let started: js_sys::Promise = started.unchecked_into();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = wasm_bindgen_futures::JsFuture::from(started).await;
        });
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.audio.pause();
        let _ = Url::revoke_object_url(&self.address);
    }
}
