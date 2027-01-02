//! Making one sound with one provider. The caller has already checked the text, the voice and the
//! price against what the model offers (`media/sound/run.rs`).

mod codex;
mod fal;
mod gemini;
mod openrouter;

use std::io::{Cursor, Read as _};
use std::time::Duration;

use ghostex_gx_protocol::media_sound::{SoundFacts, SoundType};
use ghostex_gx_protocol::sound_file::{self, MAX_SOUND_BYTES};
use serde_json::Value;

use crate::media::keys;
use crate::media::providers::Failure;
use crate::media::types::{MediaProviderId, ModelRef};
use crate::paths::GxserverPaths;

/// Google gives a long song up to five minutes.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5 * 60 + 20);

pub struct SoundCall<'a> {
    pub model: &'a str,
    pub facts: &'a SoundFacts,
    pub sound: SoundType,
    pub text: &'a str,
    /// Always one of the model's own voices, never a word of the caller.
    pub voice: Option<&'a str>,
    pub language: Option<&'a str>,
    /// For effects and music.
    pub seconds: Option<u32>,
}

impl SoundCall<'_> {
    /// The text with the length in it, for a model that has no field for one.
    fn text_with_length(&self) -> String {
        match (self.seconds, self.facts.seconds) {
            (Some(seconds), Some(range)) if range.wish => {
                format!("{}\n\nLength: about {seconds} seconds.", self.text)
            }
            _ => self.text.to_string(),
        }
    }
}

pub struct MadeSound {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub seconds: Option<f64>,
    /// What the provider says it cost, where it does.
    pub cost_usd: Option<f64>,
}

impl MadeSound {
    /// Checks that the bytes are a sound. `said` is what the provider calls them, which only counts
    /// for bare samples: they have no header to know them by.
    fn new(bytes: Vec<u8>, said: &str, cost_usd: Option<f64>, from: &str) -> Result<Self, String> {
        let bytes = match (sound_file::sniff(&bytes), bare_samples_rate(said)) {
            (None, Some(rate)) if !bytes.is_empty() => wav_of_samples(&bytes, rate),
            _ => bytes,
        };
        let extension = sound_file::sniff(&bytes)
            .ok_or_else(|| format!("{from} answered with something that is no sound."))?;
        Ok(Self {
            mime_type: sound_file::mime_for_path(&format!("x.{extension}"))
                .unwrap_or("audio/mpeg")
                .to_string(),
            seconds: sound_file::length(&mut Cursor::new(&bytes)).map(|it| it.as_secs_f64()),
            bytes,
            cost_usd,
        })
    }
}

/// The rate of 16-bit mono samples, `audio/pcm` or `audio/L16;rate=24000`.
fn bare_samples_rate(mime: &str) -> Option<u32> {
    let mime = mime.to_ascii_lowercase();
    if !mime.starts_with("audio/pcm") && !mime.starts_with("audio/l16") {
        return None;
    }
    let rate = mime
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("rate="))
        .find_map(|rate| rate.trim().parse().ok());
    Some(rate.unwrap_or(24_000).clamp(8_000, 192_000))
}

fn wav_of_samples(samples: &[u8], rate: u32) -> Vec<u8> {
    let size = samples.len() as u32;
    let mut wav = Vec::with_capacity(samples.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + size).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&size.to_le_bytes());
    wav.extend_from_slice(samples);
    wav
}

fn agent(timeout: Duration) -> ureq::Agent {
    crate::http_agent::build_agent(
        crate::http_agent::config()
            // The key goes to the provider alone, never on to where an answer points.
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .build(),
    )
}

fn json_answer(answer: ureq::http::Response<ureq::Body>) -> Value {
    let most = MAX_SOUND_BYTES * 4 / 3 + 1024 * 1024;
    serde_json::from_reader(answer.into_body().into_reader().take(most)).unwrap_or(Value::Null)
}

/// Why a provider said no, in its own words: one line, short, and never with the key in it.
fn refusal(from: &str, status: u16, body: &Value, key: &str) -> Failure {
    let said = body
        .pointer("/error/message")
        .or_else(|| body.pointer("/detail/0/msg"))
        .or_else(|| body.pointer("/detail/message"))
        .or_else(|| body.get("detail"))
        .or_else(|| body.get("message"))
        .or_else(|| body.get("error"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let said = plain_line(said, key);
    let why = if said.is_empty() {
        format!("{from} said no (HTTP {status}).")
    } else {
        format!("{from} said no (HTTP {status}): {said}")
    };
    Failure::refused(status, why)
}

/// Another program's words as one short line, without the key and without addresses: a link to a
/// sound can be opened by whoever reads it.
fn plain_line(said: &str, key: &str) -> String {
    let said = if key.trim().is_empty() {
        said.to_string()
    } else {
        said.replace(key.trim(), "[key]")
    };
    let words: Vec<&str> = said
        .split_whitespace()
        .map(|word| if word.contains("://") { "[link]" } else { word })
        .collect();
    words
        .join(" ")
        .chars()
        .filter(|character| !character.is_control())
        .take(300)
        .collect()
}

/// Makes the sound on the main computer. Blocking.
pub fn make(
    paths: &GxserverPaths,
    model: &ModelRef,
    call: &SoundCall<'_>,
) -> Result<MadeSound, Failure> {
    let provider = model.provider;
    if provider == MediaProviderId::Codex {
        return Ok(codex::make(call)?);
    }
    let key = keys::read_key(paths, provider)
        .map_err(Failure::unpaid)?
        .ok_or_else(|| {
            Failure::unpaid(format!(
                "{} has no API key yet. Add it in Settings > Media Gen.",
                provider.label()
            ))
        })?;
    match provider {
        MediaProviderId::Openrouter => openrouter::make(&key, call),
        MediaProviderId::Gemini => gemini::make(&key, call),
        MediaProviderId::Fal => fal::make(&key, call),
        MediaProviderId::Codex | MediaProviderId::Antigravity => Err(Failure::unpaid(format!(
            "{} can't make sound.",
            provider.label()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_refusal_never_repeats_the_key_or_a_link() {
        let body =
            json!({ "error": { "message": "Bad key sk-or-1234\nsee https://x.example/a?sig=1" } });
        assert_eq!(
            refusal("OpenRouter", 401, &body, "sk-or-1234").why,
            "OpenRouter said no (HTTP 401): Bad key [key] see [link]"
        );
    }

    #[test]
    fn only_a_sound_is_taken_for_one() {
        assert!(
            MadeSound::new(b"<html>not found</html>".to_vec(), "audio/mpeg", None, "X").is_err()
        );
        assert!(MadeSound::new(Vec::new(), "audio/pcm", None, "X").is_err());
        let made = MadeSound::new(vec![0; 48_000], "audio/pcm;rate=24000", None, "X").unwrap();
        assert_eq!(made.mime_type, "audio/wav");
        assert_eq!(made.seconds, Some(1.0));
    }
}
