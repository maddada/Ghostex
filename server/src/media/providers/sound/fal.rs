//! fal.ai: ElevenLabs' voices, sound effects and music, and ACE-Step, each through fal's queue.

use std::thread;
use std::time::{Duration, Instant};

use ghostex_gx_protocol::sound_file::MAX_SOUND_BYTES;
use serde_json::{json, Value};

use super::{agent, json_answer, plain_line, refusal, MadeSound, SoundCall};
use crate::media::providers::endpoint;
use crate::media::providers::fetch::{fetch_sound, PUBLIC_HOSTS};
use crate::media::providers::Failure;

const NAME: &str = "fal.ai";
const CALL_TIMEOUT: Duration = Duration::from_secs(45);
const LONGEST_WAIT: Duration = Duration::from_secs(8 * 60);
const ASK_EVERY: Duration = Duration::from_secs(2);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);

/// What each model calls the text and the length.
fn body(call: &SoundCall<'_>) -> Value {
    match call.model {
        "fal-ai/elevenlabs/sound-effects/v2" => {
            json!({ "text": call.text, "duration_seconds": call.seconds })
        }
        "fal-ai/elevenlabs/music" => json!({
            "prompt": call.text,
            "music_length_ms": call.seconds.map(|seconds| seconds * 1000),
        }),
        "fal-ai/ace-step/prompt-to-audio" => {
            json!({ "prompt": call.text, "duration": call.seconds })
        }
        _ => {
            let mut body = json!({ "text": call.text, "voice": call.voice });
            if let Some(language) = call.language {
                body["language_code"] = json!(language);
            }
            body
        }
    }
}

pub(super) fn make(key: &str, call: &SoundCall<'_>) -> Result<MadeSound, Failure> {
    let agent = agent(CALL_TIMEOUT);
    let auth = format!("Key {}", key.trim());
    let away = |error: &ureq::Error| {
        format!(
            "{NAME} did not answer: {}",
            plain_line(&error.to_string(), key)
        )
    };
    let answer = agent
        .post(endpoint::fal_queue(&format!("/{}", call.model)))
        .header("Authorization", &auth)
        .header("Content-Type", "application/json")
        .send(body(call).to_string())
        .map_err(|error| Failure::unanswered(&error, away(&error)))?;
    let status = answer.status().as_u16();
    let job = json_answer(answer);
    if !(200..300).contains(&status) {
        return Err(refusal(NAME, status, &job, key));
    }
    // The key goes along when asking for the job, so only to fal.ai's own queue.
    let queue = endpoint::fal_queue("/");
    let place = |name: &str| {
        job[name]
            .as_str()
            .filter(|address| address.starts_with(&queue))
            .map(str::to_string)
            .ok_or_else(|| format!("{NAME} took the job but didn't say where to follow it."))
    };
    let (status_url, response_url) = (place("status_url")?, place("response_url")?);

    let started = Instant::now();
    loop {
        if started.elapsed() > LONGEST_WAIT {
            return Err(
                format!("{NAME} took longer than 8 minutes, so Ghostex stopped waiting.").into(),
            );
        }
        thread::sleep(ASK_EVERY);
        // One lost answer is no reason to give up a sound that is being paid for.
        let Ok(answer) = agent.get(&status_url).header("Authorization", &auth).call() else {
            continue;
        };
        let state = json_answer(answer);
        // A job that failed is "completed" too, with the error beside it.
        if let Some(said) = state["error"].as_str().filter(|said| !said.is_empty()) {
            return Err(Failure::unpaid(format!(
                "{NAME} could not make it: {}",
                plain_line(said, key)
            )));
        }
        match state["status"].as_str() {
            Some("COMPLETED") => break,
            Some("FAILED" | "CANCELLED") => {
                return Err(Failure::unpaid(format!("{NAME} could not make it.")))
            }
            _ => {}
        }
    }
    let answer = agent
        .get(&response_url)
        .header("Authorization", &auth)
        .call()
        .map_err(|error| away(&error))?;
    let status = answer.status().as_u16();
    let result = json_answer(answer);
    if !(200..300).contains(&status) {
        let refused = refusal(NAME, status, &result, key);
        return Err(Failure {
            // The job is done by now. Only a request it calls wrong was never made.
            maybe_paid: status != 422,
            ..refused
        });
    }
    let address = result
        .pointer("/audio/url")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{NAME} finished without a sound."))?;
    let fetch = || fetch_sound(address, &PUBLIC_HOSTS, MAX_SOUND_BYTES, DOWNLOAD_TIMEOUT);
    // It is paid for by now, so a broken download gets a second chance.
    let bytes = fetch()
        .or_else(|_| fetch())
        .map_err(|why| format!("{NAME} made the sound, but it couldn't be fetched: {why}."))?;
    Ok(MadeSound::new(bytes, "", None, NAME)?)
}
