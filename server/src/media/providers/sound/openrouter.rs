//! OpenRouter: voices and Seed Audio's scenes through `/api/v1/audio/speech`, which answers with the
//! sound itself; Google's music through chat completions, which only streams it.

use std::io::{BufReader, Read as _};

use base64::Engine as _;
use ghostex_gx_protocol::media_sound::SoundType;
use ghostex_gx_protocol::sound_file::MAX_SOUND_BYTES;
use serde_json::{json, Value};

use super::{agent, json_answer, plain_line, refusal, MadeSound, SoundCall, ANSWER_TIMEOUT};
use crate::media::providers::{endpoint, Failure};

const NAME: &str = "OpenRouter";

pub(super) fn make(key: &str, call: &SoundCall<'_>) -> Result<MadeSound, Failure> {
    if call.sound == SoundType::Music {
        music(key, call)
    } else {
        speech(key, call)
    }
}

fn post(key: &str, path: &str, body: &Value) -> Result<ureq::http::Response<ureq::Body>, Failure> {
    agent(ANSWER_TIMEOUT)
        .post(endpoint::openrouter(path))
        .header("Authorization", format!("Bearer {}", key.trim()))
        .header("HTTP-Referer", "https://ghostex.app")
        .header("X-Title", "Ghostex Media Gen")
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|error| {
            let why = plain_line(&error.to_string(), key);
            Failure::unanswered(&error, format!("{NAME} did not answer: {why}"))
        })
}

fn speech(key: &str, call: &SoundCall<'_>) -> Result<MadeSound, Failure> {
    // Google's voices have no MP3 here.
    let format = if call.model.starts_with("google/") {
        "wav"
    } else {
        "mp3"
    };
    let mut body = json!({
        "model": call.model,
        "input": call.text_with_length(),
        "response_format": format,
    });
    if let Some(voice) = call.voice {
        body["voice"] = json!(voice);
    }
    let answer = post(key, "/api/v1/audio/speech", &body)?;
    let status = answer.status().as_u16();
    let said = answer
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    if !(200..300).contains(&status) || said.starts_with("application/json") {
        return Err(refusal(NAME, status, &json_answer(answer), key));
    }
    let mut bytes = Vec::new();
    answer
        .into_body()
        .into_reader()
        .take(MAX_SOUND_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| format!("The connection to {NAME} broke off."))?;
    if bytes.len() as u64 > MAX_SOUND_BYTES {
        return Err(format!("The sound from {NAME} is too large.").into());
    }
    Ok(MadeSound::new(bytes, &said, None, NAME)?)
}

fn music(key: &str, call: &SoundCall<'_>) -> Result<MadeSound, Failure> {
    let body = json!({
        "model": call.model,
        "modalities": ["audio", "text"],
        "stream": true,
        "messages": [{ "role": "user", "content": call.text_with_length() }],
    });
    let answer = post(key, "/api/v1/chat/completions", &body)?;
    let status = answer.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(refusal(NAME, status, &json_answer(answer), key));
    }
    let most = MAX_SOUND_BYTES * 4 / 3 + 16 * 1024 * 1024;
    let (bytes, cost) = streamed(
        BufReader::new(answer.into_body().into_reader().take(most)),
        key,
    )?;
    if bytes.is_empty() {
        return Err(format!("{NAME} finished without a sound.").into());
    }
    Ok(MadeSound::new(bytes, "audio/mpeg", cost, NAME)?)
}

/// The sound in a stream of `data:` lines, and what it cost. Each piece is base64 of its own.
fn streamed(lines: impl std::io::BufRead, key: &str) -> Result<(Vec<u8>, Option<f64>), Failure> {
    let (mut bytes, mut cost) = (Vec::new(), None);
    for line in lines.lines() {
        let line = line.map_err(|_| format!("The connection to {NAME} broke off."))?;
        let Some(event) = line
            .strip_prefix("data:")
            .and_then(|event| serde_json::from_str::<Value>(event.trim()).ok())
        else {
            continue;
        };
        if event.get("error").is_some_and(|error| !error.is_null()) {
            let said = event.pointer("/error/message").and_then(Value::as_str);
            let said = plain_line(said.unwrap_or("the music could not be made."), key);
            return Err(Failure {
                why: format!("{NAME} stopped: {said}"),
                maybe_paid: !bytes.is_empty() || cost.is_some(),
            });
        }
        if let Some(piece) = event
            .pointer("/choices/0/delta/audio/data")
            .and_then(Value::as_str)
        {
            bytes.extend(
                base64::engine::general_purpose::STANDARD
                    .decode(piece.trim())
                    .map_err(|_| format!("{NAME} sent a sound that can't be read."))?,
            );
        }
        if let Some(usd) = event.pointer("/usage/cost").and_then(Value::as_f64) {
            cost = Some(usd);
        }
    }
    Ok((bytes, cost))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_music_is_put_together_piece_by_piece() {
        let stream = concat!(
            ": OPENROUTER PROCESSING\n\n",
            "data: {\"choices\":[{\"delta\":{\"audio\":{\"data\":\"SUQz\"}}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"audio\":{\"data\":\"BA==\"}}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"cost\":0.04}}\n\n",
            "data: [DONE]\n",
        );
        assert_eq!(
            streamed(stream.as_bytes(), "").unwrap(),
            (b"ID3\x04".to_vec(), Some(0.04))
        );
        let refused = "data: {\"error\":{\"message\":\"Blocked\"}}\n";
        assert_eq!(
            streamed(refused.as_bytes(), "").unwrap_err().why,
            "OpenRouter stopped: Blocked"
        );
        // What came before the end was made, so it may be charged.
        let paid = |stream: &str| streamed(stream.as_bytes(), "").unwrap_err().maybe_paid;
        assert!(!paid(refused));
        let begun = "data: {\"choices\":[{\"delta\":{\"audio\":{\"data\":\"SUQz\"}}}]}\n";
        assert!(paid(&format!("{begun}{refused}")));
    }
}
