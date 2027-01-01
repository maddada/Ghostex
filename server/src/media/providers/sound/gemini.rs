//! Google AI Studio: Gemini's voices and Lyria's music, both through `generateContent`, which answers
//! with the sound as base64.

use base64::Engine as _;
use ghostex_gx_protocol::media_sound::SoundType;
use serde_json::{json, Value};

use super::{agent, json_answer, plain_line, refusal, MadeSound, SoundCall, ANSWER_TIMEOUT};
use crate::media::providers::{endpoint, Failure};

const NAME: &str = "Google AI Studio";

pub(super) fn make(key: &str, call: &SoundCall<'_>) -> Result<MadeSound, Failure> {
    let mut body = json!({
        "contents": [{ "role": "user", "parts": [{ "text": call.text_with_length() }] }],
    });
    if call.sound == SoundType::Voice {
        body["generationConfig"] = json!({
            "responseModalities": ["AUDIO"],
            "speechConfig": { "voiceConfig": { "voice": call.voice } },
        });
    }
    let answer = agent(ANSWER_TIMEOUT)
        .post(endpoint::gemini(&format!(
            "/v1beta/models/{}:generateContent",
            call.model
        )))
        .header("x-goog-api-key", key.trim())
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|error| {
            let why = plain_line(&error.to_string(), key);
            Failure::unanswered(&error, format!("{NAME} did not answer: {why}"))
        })?;
    let status = answer.status().as_u16();
    let body = json_answer(answer);
    if !(200..300).contains(&status) {
        return Err(refusal(NAME, status, &body, key));
    }
    let parts = body
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array);
    let sound = parts.into_iter().flatten().find_map(|part| {
        let inline = part.get("inlineData").or_else(|| part.get("inline_data"))?;
        let mime = inline.get("mimeType").or_else(|| inline.get("mime_type"));
        Some((
            inline.get("data")?.as_str()?,
            mime.and_then(Value::as_str).unwrap_or_default(),
        ))
    });
    let Some((data, mime)) = sound else {
        if let Some(why) = body
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
        {
            let why = plain_line(why, key);
            return Err(Failure::unpaid(format!("{NAME} made no sound ({why}).")));
        }
        let why = body
            .pointer("/candidates/0/finishReason")
            .and_then(Value::as_str)
            .filter(|why| *why != "STOP");
        return Err(match why {
            Some(why) => format!("{NAME} made no sound ({}).", plain_line(why, key)),
            None => format!("{NAME} made no sound of this text."),
        }
        .into());
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| format!("{NAME} sent a sound that can't be read."))?;
    Ok(MadeSound::new(bytes, mime, None, NAME)?)
}
