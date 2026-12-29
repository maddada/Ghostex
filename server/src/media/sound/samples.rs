//! A short sample of a voice, where its maker publishes one for free: ElevenLabs names them in its
//! public voice list, Google keeps them beside AI Studio. Nothing of the user is sent for it, no key
//! and no text, and a sample is kept once it was heard.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use ghostex_gx_protocol::sound_file;
use serde_json::{json, Value};

use crate::media::providers::fetch::{fetch_sound, Hosts};
use crate::media::store;
use crate::paths::GxserverPaths;

const NO_SAMPLE: &str = "There is no sample of this voice right now.";
const MAX_SAMPLE_BYTES: u64 = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);
const ELEVENLABS_VOICES: &str = "https://api.elevenlabs.io/v1/voices";
const SAMPLE_HOSTS: Hosts = Hosts(&["storage.googleapis.com", "elevenlabs.io", "www.gstatic.com"]);

pub(super) fn elevenlabs_id(name: &str) -> String {
    format!("elevenlabs-{}", name.to_ascii_lowercase())
}

pub(super) fn google_id(name: &str) -> String {
    format!("google-{}", name.to_ascii_lowercase())
}

/// The voice a sample id stands for: one of the known ones, or nothing. The id becomes a file name
/// and part of an address, so no other word may pass.
fn known(id: &str) -> Option<(bool, String)> {
    let voices = [
        (true, super::voices::elevenlabs_on_openrouter()),
        (false, super::voices::gemini()),
    ];
    voices.into_iter().find_map(|(elevenlabs, voices)| {
        voices
            .into_iter()
            .find(|voice| voice.sample.as_deref() == Some(id))
            .map(|voice| (elevenlabs, voice.label))
    })
}

fn elevenlabs_address(name: &str) -> Result<String, String> {
    let agent = crate::http_agent::build_agent(
        crate::http_agent::config()
            .https_only(true)
            .timeout_global(Some(TIMEOUT))
            .build(),
    );
    let list: Value = agent
        .get(ELEVENLABS_VOICES)
        .call()
        .ok()
        .and_then(|mut answer| answer.body_mut().read_json().ok())
        .ok_or(NO_SAMPLE)?;
    let words = format!("{name} -");
    list["voices"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|voice| {
            voice["name"]
                .as_str()
                .is_some_and(|said| said == name || said.starts_with(&words))
        })
        .and_then(|voice| voice["preview_url"].as_str())
        .map(str::to_string)
        .ok_or_else(|| NO_SAMPLE.to_string())
}

/// The sample `id` as `readMediaVoiceSample` answers it. Blocking.
pub(crate) fn read(paths: &GxserverPaths, id: &str) -> Result<Value, String> {
    let (elevenlabs, name) = known(id).ok_or(NO_SAMPLE)?;
    let kept: PathBuf = store::media_root(paths).join("voice-samples").join(id);
    let bytes = match fs::read(&kept) {
        Ok(bytes) if sound_file::sniff(&bytes).is_some() => bytes,
        _ => {
            let address = if elevenlabs {
                elevenlabs_address(&name)?
            } else {
                format!("https://www.gstatic.com/aistudio/voices/samples/{name}.wav")
            };
            let bytes = fetch_sound(&address, &SAMPLE_HOSTS, MAX_SAMPLE_BYTES, TIMEOUT)
                .map_err(|_| NO_SAMPLE.to_string())?;
            if let Some(folder) = kept.parent() {
                let _ = fs::create_dir_all(folder).and_then(|()| fs::write(&kept, &bytes));
            }
            bytes
        }
    };
    let extension = sound_file::sniff(&bytes).ok_or(NO_SAMPLE)?;
    Ok(json!({
        "sample": id,
        "mimeType": sound_file::mime_for_path(&format!("x.{extension}")),
        "dataBase64": base64::engine::general_purpose::STANDARD.encode(&bytes),
    }))
}
