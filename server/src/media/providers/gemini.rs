//! Google AI Studio (Gemini API) backend:
//! - Nano Banana 3 / Gemini image & edit: `POST /v1beta/models/{model}:generateContent`
//! - Veo 3.1 async video: `POST /v1beta/models/{model}:predictLongRunning` -> operation poll -> download

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{decode_data_uri_or_b64, download_bytes, Failure, ProviderCallParams, ProviderOutput};
use crate::media::types::MediaKind;

const IMAGE_TIMEOUT: Duration = Duration::from_secs(180);
const VIDEO_MAX_WAIT: Duration = Duration::from_secs(12 * 60);
const VIDEO_POLL_EVERY: Duration = Duration::from_secs(6);

pub fn generate(api_key: &str, call: &ProviderCallParams<'_>) -> Result<ProviderOutput, Failure> {
    match call.kind {
        MediaKind::Image | MediaKind::Edit => generate_image(api_key, call),
        MediaKind::Video => generate_video(api_key, call),
        MediaKind::Audio => Err(Failure::unpaid(super::NOT_A_PICTURE)),
    }
}

fn generate_image(api_key: &str, call: &ProviderCallParams<'_>) -> Result<ProviderOutput, Failure> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(IMAGE_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .new_agent();

    let mut parts = vec![json!({ "text": call.prompt })];
    for img in call.input_images {
        parts.push(json!({
            "inlineData": {
                "mimeType": img.mime_type,
                "data": img.data_base64,
            }
        }));
    }

    let mut gen_config = json!({
        "responseModalities": ["IMAGE", "TEXT"]
    });
    if let Some(size) = call.size.filter(|s| !s.trim().is_empty()) {
        if size.contains(':') {
            gen_config["imageConfig"] = json!({ "aspectRatio": size.trim() });
        }
    }

    let payload = json!({
        "contents": [{ "role": "user", "parts": parts }],
        "generationConfig": gen_config,
    });

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        call.model.trim()
    );
    let mut resp = agent
        .post(&url)
        .header("x-goog-api-key", api_key.trim())
        .header("Content-Type", "application/json")
        .send(payload.to_string())
        .map_err(|e| Failure::unanswered(&e, format!("Google AI Studio request failed: {e}")))?;

    let status = resp.status().as_u16();
    let body: Value = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_json()
        .unwrap_or(Value::Null);

    if !(200..300).contains(&status) {
        let msg = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Google AI Studio rejected the request");
        return Err(Failure::refused(
            status,
            format!(
                "Google AI Studio ({}) returned HTTP {status}: {msg}",
                call.model
            ),
        ));
    }

    let candidates = body
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or_else(|| "Google AI Studio returned no candidates.".to_string())?;
    for cand in candidates {
        let Some(cparts) = cand.pointer("/content/parts").and_then(Value::as_array) else {
            continue;
        };
        for part in cparts {
            let inline = part.get("inlineData").or_else(|| part.get("inline_data"));
            if let Some(inline) = inline {
                if let Some(data) = inline.get("data").and_then(Value::as_str) {
                    let mime = inline
                        .get("mimeType")
                        .or_else(|| inline.get("mime_type"))
                        .and_then(Value::as_str)
                        .unwrap_or("image/png");
                    let (bytes, mime_type) = decode_data_uri_or_b64(data, mime)?;
                    return Ok(ProviderOutput {
                        bytes,
                        mime_type,
                        actual_cost_usd: None,
                        duration_secs: None,
                    });
                }
            }
        }
    }

    // Surface any safety / text refusal message cleanly.
    let text_reply = candidates
        .first()
        .and_then(|c| c.pointer("/content/parts/0/text"))
        .and_then(Value::as_str)
        .unwrap_or(
            "No image was returned (prompt may have been blocked or model returned text only).",
        );
    Err(format!("Google AI Studio did not return an image: {text_reply}").into())
}

fn generate_video(api_key: &str, call: &ProviderCallParams<'_>) -> Result<ProviderOutput, Failure> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build()
        .new_agent();

    let duration = call.duration_secs.unwrap_or(5);
    let mut instance = json!({ "prompt": call.prompt });
    if let Some(first_img) = call.input_images.first() {
        instance["image"] = json!({
            "bytesBase64Encoded": first_img.data_base64,
            "mimeType": first_img.mime_type,
        });
    }
    let mut parameters = json!({
        "durationSeconds": duration,
        "sampleCount": 1,
    });
    if let Some(aspect) = call.aspect.or(call.size).filter(|s| s.contains(':')) {
        parameters["aspectRatio"] = json!(aspect.trim());
    }
    if let Some(res) = call.resolution.filter(|s| !s.trim().is_empty()) {
        parameters["resolution"] = json!(res.trim());
    }

    let payload = json!({
        "instances": [instance],
        "parameters": parameters,
    });

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:predictLongRunning",
        call.model.trim()
    );
    let mut resp = agent
        .post(&url)
        .header("x-goog-api-key", api_key.trim())
        .header("Content-Type", "application/json")
        .send(payload.to_string())
        .map_err(|e| Failure::unanswered(&e, format!("Google Veo request failed: {e}")))?;

    let status = resp.status().as_u16();
    let body: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let msg = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Google AI Studio rejected the video request");
        return Err(Failure::refused(
            status,
            format!(
                "Google AI Studio ({}) returned HTTP {status}: {msg}",
                call.model
            ),
        ));
    }

    let op_name = body
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "Google Veo did not return an operation name.".to_string())?
        .to_string();

    let poll_url = format!("https://generativelanguage.googleapis.com/v1beta/{op_name}");
    let started = Instant::now();
    let done_body = loop {
        if started.elapsed() > VIDEO_MAX_WAIT {
            return Err(format!("Google Veo job `{op_name}` timed out after 12 minutes.").into());
        }
        thread::sleep(VIDEO_POLL_EVERY);
        let mut poll = agent
            .get(&poll_url)
            .header("x-goog-api-key", api_key.trim())
            .call()
            .map_err(|e| format!("Google Veo status check failed: {e}"))?;
        let pbody: Value = poll.body_mut().read_json().unwrap_or(Value::Null);
        if pbody.get("done").and_then(Value::as_bool) == Some(true) {
            if let Some(err) = pbody.pointer("/error/message").and_then(Value::as_str) {
                // Google doesn't say whether a failed one is free, so it counts.
                return Err(format!("Google Veo failed: {err}").into());
            }
            break pbody;
        }
    };

    let video_uri = done_body
        .pointer("/response/generateVideoResponse/generatedSamples/0/video/uri")
        .or_else(|| done_body.pointer("/response/videos/0/uri"))
        .and_then(Value::as_str);

    if let Some(uri) = video_uri {
        let (bytes, mime_type) = download_bytes(
            uri,
            Some(("x-goog-api-key", api_key.trim())),
            "video/mp4",
            180,
        )?;
        return Ok(ProviderOutput {
            bytes,
            mime_type,
            actual_cost_usd: None,
            duration_secs: Some(duration),
        });
    }

    if let Some(b64) = done_body
        .pointer("/response/videos/0/bytesBase64Encoded")
        .and_then(Value::as_str)
    {
        let (bytes, mime_type) = decode_data_uri_or_b64(b64, "video/mp4")?;
        return Ok(ProviderOutput {
            bytes,
            mime_type,
            actual_cost_usd: None,
            duration_secs: Some(duration),
        });
    }

    Err(
        "Google Veo finished without returning a downloadable video."
            .to_string()
            .into(),
    )
}
