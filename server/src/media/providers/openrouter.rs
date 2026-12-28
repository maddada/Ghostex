//! OpenRouter direct API backend:
//! - Images & edits: `POST https://openrouter.ai/api/v1/images` (plus `input_references` for edits)
//! - Video (async):  `POST https://openrouter.ai/api/v1/videos` -> poll -> download `/content`

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::{decode_data_uri_or_b64, download_bytes, Failure, ProviderCallParams, ProviderOutput};
use crate::media::types::MediaKind;

const IMAGE_TIMEOUT: Duration = Duration::from_secs(180);
const VIDEO_MAX_WAIT: Duration = Duration::from_secs(12 * 60);
const VIDEO_POLL_EVERY: Duration = Duration::from_secs(5);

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

    let mut payload = Map::new();
    payload.insert("model".into(), json!(call.model));
    payload.insert("prompt".into(), json!(call.prompt));
    payload.insert("n".into(), json!(1));
    if let Some(size) = call.size.filter(|s| !s.trim().is_empty()) {
        if size.contains(':') {
            payload.insert("aspect_ratio".into(), json!(size.trim()));
        } else {
            payload.insert("size".into(), json!(size.trim()));
        }
    }
    if !call.input_images.is_empty() {
        let refs: Vec<Value> = call
            .input_images
            .iter()
            .map(|img| {
                json!({
                    "type": "image_url",
                    "image_url": {
                        "url": format!("data:{};base64,{}", img.mime_type, img.data_base64)
                    }
                })
            })
            .collect();
        payload.insert("input_references".into(), Value::Array(refs));
    }

    let mut resp = agent
        .post("https://openrouter.ai/api/v1/images")
        .header("Authorization", &format!("Bearer {}", api_key.trim()))
        .header("HTTP-Referer", "https://ghostex.app")
        .header("X-Title", "Ghostex Media Gen")
        .header("Content-Type", "application/json")
        .send(Value::Object(payload).to_string())
        .map_err(|e| Failure::unanswered(&e, format!("OpenRouter image request failed: {e}")))?;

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
            .or_else(|| body.get("message").and_then(Value::as_str))
            .unwrap_or("OpenRouter rejected the image request");
        return Err(Failure::refused(
            status,
            format!("OpenRouter ({}) returned HTTP {status}: {msg}", call.model),
        ));
    }

    let actual_cost_usd = body
        .pointer("/usage/cost")
        .or_else(|| body.pointer("/usage/total_cost"))
        .and_then(Value::as_f64);

    let first = body
        .get("data")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| "OpenRouter returned no image data.".to_string())?;

    if let Some(b64) = first
        .get("b64_json")
        .or_else(|| first.get("base64"))
        .and_then(Value::as_str)
    {
        let (bytes, mime_type) = decode_data_uri_or_b64(b64, "image/png")?;
        return Ok(ProviderOutput {
            bytes,
            mime_type,
            actual_cost_usd,
            duration_secs: None,
        });
    }

    if let Some(url) = first.get("url").and_then(Value::as_str) {
        if url.starts_with("data:") {
            let (bytes, mime_type) = decode_data_uri_or_b64(url, "image/png")?;
            return Ok(ProviderOutput {
                bytes,
                mime_type,
                actual_cost_usd,
                duration_secs: None,
            });
        }
        let (bytes, mime_type) = download_bytes(url, None, "image/png", 90)?;
        return Ok(ProviderOutput {
            bytes,
            mime_type,
            actual_cost_usd,
            duration_secs: None,
        });
    }

    Err(
        "OpenRouter image response contained neither base64 data nor a URL."
            .to_string()
            .into(),
    )
}

fn generate_video(api_key: &str, call: &ProviderCallParams<'_>) -> Result<ProviderOutput, Failure> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build()
        .new_agent();

    let duration = call.duration_secs.unwrap_or(5);
    let mut payload = Map::new();
    payload.insert("model".into(), json!(call.model));
    payload.insert("prompt".into(), json!(call.prompt));
    payload.insert("duration".into(), json!(duration));
    if let Some(res) = call.resolution.filter(|s| !s.trim().is_empty()) {
        payload.insert("resolution".into(), json!(res.trim()));
    }
    if let Some(aspect) = call.aspect.or(call.size).filter(|s| !s.trim().is_empty()) {
        payload.insert("aspect_ratio".into(), json!(aspect.trim()));
    }
    if let Some(first_img) = call.input_images.first() {
        payload.insert(
            "image_url".into(),
            json!(format!(
                "data:{};base64,{}",
                first_img.mime_type, first_img.data_base64
            )),
        );
    }

    let auth = format!("Bearer {}", api_key.trim());
    let mut resp = agent
        .post("https://openrouter.ai/api/v1/videos")
        .header("Authorization", &auth)
        .header("HTTP-Referer", "https://ghostex.app")
        .header("X-Title", "Ghostex Media Gen")
        .header("Content-Type", "application/json")
        .send(Value::Object(payload).to_string())
        .map_err(|e| Failure::unanswered(&e, format!("OpenRouter video submit failed: {e}")))?;

    let status = resp.status().as_u16();
    let body: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let msg = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .or_else(|| body.get("message").and_then(Value::as_str))
            .unwrap_or("OpenRouter rejected the video request");
        return Err(Failure::refused(
            status,
            format!("OpenRouter ({}) returned HTTP {status}: {msg}", call.model),
        ));
    }

    let job_id = body
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "OpenRouter video response did not include a job id.".to_string())?
        .to_string();
    let poll_url = body
        .get("polling_url")
        .and_then(Value::as_str)
        .map(|u| {
            if u.starts_with("http") {
                u.to_string()
            } else {
                format!("https://openrouter.ai{}", u)
            }
        })
        .unwrap_or_else(|| format!("https://openrouter.ai/api/v1/videos/{job_id}"));

    let started = Instant::now();
    let mut actual_cost_usd = None;
    let direct_download_url: Option<String>;

    loop {
        if started.elapsed() > VIDEO_MAX_WAIT {
            return Err(
                format!("OpenRouter video job `{job_id}` timed out after 12 minutes.").into(),
            );
        }
        thread::sleep(VIDEO_POLL_EVERY);
        let mut poll = agent
            .get(&poll_url)
            .header("Authorization", &auth)
            .call()
            .map_err(|e| format!("OpenRouter video status check failed: {e}"))?;
        let pstatus = poll.status().as_u16();
        let pbody: Value = poll.body_mut().read_json().unwrap_or(Value::Null);
        if !(200..300).contains(&pstatus) {
            continue;
        }
        if let Some(cost) = pbody
            .pointer("/usage/cost")
            .or_else(|| pbody.get("cost"))
            .and_then(Value::as_f64)
        {
            actual_cost_usd = Some(cost);
        }
        let state = pbody
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        match state.as_str() {
            "completed" | "succeeded" | "done" => {
                direct_download_url = pbody
                    .pointer("/unsigned_urls/0")
                    .or_else(|| pbody.pointer("/output/url"))
                    .or_else(|| pbody.pointer("/video/url"))
                    .or_else(|| pbody.get("url"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                break;
            }
            "failed" | "error" | "cancelled" | "canceled" => {
                let err = pbody
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .or_else(|| pbody.get("error").and_then(Value::as_str))
                    .unwrap_or("Video generation failed on OpenRouter.");
                // It says itself that it made nothing.
                return Err(Failure::unpaid(format!("OpenRouter video failed: {err}")));
            }
            _ => continue,
        }
    }

    let (bytes, mime_type) = if let Some(url) = direct_download_url {
        download_bytes(&url, None, "video/mp4", 180)?
    } else {
        let content_url = format!("https://openrouter.ai/api/v1/videos/{job_id}/content");
        download_bytes(
            &content_url,
            Some(("Authorization", &auth)),
            "video/mp4",
            180,
        )?
    };

    Ok(ProviderOutput {
        bytes,
        mime_type,
        actual_cost_usd,
        duration_secs: Some(duration),
    })
}
