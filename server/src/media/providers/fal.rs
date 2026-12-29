//! fal.ai Queue API backend for FLUX images, FLUX Kontext edits, and Kling / Wan / Veo 3 video.

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::{download_bytes, Failure, ProviderCallParams, ProviderOutput};
use crate::media::types::MediaKind;

const SUBMIT_TIMEOUT: Duration = Duration::from_secs(45);
const IMAGE_MAX_WAIT: Duration = Duration::from_secs(4 * 60);
const VIDEO_MAX_WAIT: Duration = Duration::from_secs(12 * 60);

pub fn generate(api_key: &str, call: &ProviderCallParams<'_>) -> Result<ProviderOutput, Failure> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(SUBMIT_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .new_agent();

    let auth = format!("Key {}", api_key.trim());
    let mut payload = Map::new();
    payload.insert("prompt".into(), json!(call.prompt));

    match call.kind {
        MediaKind::Audio => return Err(Failure::unpaid(super::NOT_A_PICTURE)),
        MediaKind::Image | MediaKind::Edit => {
            if let Some(size) = call.size.filter(|s| !s.trim().is_empty()) {
                let s = size.trim();
                if let Some((w, h)) = s.split_once('x').or_else(|| s.split_once('X')) {
                    if let (Ok(wi), Ok(hi)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
                        payload.insert("image_size".into(), json!({ "width": wi, "height": hi }));
                    }
                } else if s.contains(':') {
                    payload.insert("aspect_ratio".into(), json!(s));
                } else {
                    payload.insert("image_size".into(), json!(s));
                }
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
        }
        MediaKind::Video => {
            let dur = call.duration_secs.unwrap_or(5);
            payload.insert("duration".into(), json!(dur.to_string()));
            if let Some(aspect) = call.aspect.or(call.size).filter(|s| s.contains(':')) {
                payload.insert("aspect_ratio".into(), json!(aspect.trim()));
            }
            if let Some(res) = call.resolution.filter(|s| !s.trim().is_empty()) {
                payload.insert("resolution".into(), json!(res.trim()));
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
        }
    }

    let model_id = call.model.trim().trim_start_matches('/');
    let submit_url = format!("https://queue.fal.run/{model_id}");
    let mut resp = agent
        .post(&submit_url)
        .header("Authorization", &auth)
        .header("Content-Type", "application/json")
        .send(Value::Object(payload).to_string())
        .map_err(|e| Failure::unanswered(&e, format!("fal.ai submit failed: {e}")))?;

    let status = resp.status().as_u16();
    let body: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let msg = body
            .get("detail")
            .and_then(Value::as_str)
            .or_else(|| body.get("message").and_then(Value::as_str))
            .unwrap_or("fal.ai rejected the request");
        return Err(Failure::refused(
            status,
            format!("fal.ai ({model_id}) returned HTTP {status}: {msg}"),
        ));
    }

    let status_url = body
        .get("status_url")
        .and_then(Value::as_str)
        .map(str::to_string);
    let response_url = body
        .get("response_url")
        .and_then(Value::as_str)
        .map(str::to_string);

    let result_json = if let (Some(s_url), Some(r_url)) = (status_url, response_url) {
        let max_wait = if call.kind == MediaKind::Video {
            VIDEO_MAX_WAIT
        } else {
            IMAGE_MAX_WAIT
        };
        let poll_every = if call.kind == MediaKind::Video {
            Duration::from_secs(4)
        } else {
            Duration::from_secs(2)
        };
        let started = Instant::now();
        loop {
            if started.elapsed() > max_wait {
                return Err(format!("fal.ai job for `{model_id}` timed out.").into());
            }
            thread::sleep(poll_every);
            let mut poll = agent
                .get(&s_url)
                .header("Authorization", &auth)
                .call()
                .map_err(|e| format!("fal.ai status poll failed: {e}"))?;
            let pbody: Value = poll.body_mut().read_json().unwrap_or(Value::Null);
            let st = pbody
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_uppercase();
            match st.as_str() {
                "COMPLETED" => break,
                "FAILED" | "CANCELLED" => {
                    let msg = pbody
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("fal.ai job failed.");
                    // It says itself that it made nothing.
                    return Err(Failure::unpaid(format!(
                        "fal.ai ({model_id}) failed: {msg}"
                    )));
                }
                _ => continue,
            }
        }
        let mut res_resp = agent
            .get(&r_url)
            .header("Authorization", &auth)
            .call()
            .map_err(|e| format!("fal.ai result fetch failed: {e}"))?;
        let rstatus = res_resp.status().as_u16();
        let rbody: Value = res_resp.body_mut().read_json().unwrap_or(Value::Null);
        if !(200..300).contains(&rstatus) {
            let msg = rbody
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("Couldn't fetch fal.ai result");
            return Err(format!("fal.ai result fetch HTTP {rstatus}: {msg}").into());
        }
        rbody
    } else {
        body
    };

    let media_url = if call.kind == MediaKind::Video {
        result_json
            .pointer("/video/url")
            .or_else(|| result_json.pointer("/videos/0/url"))
            .or_else(|| result_json.get("url"))
            .and_then(Value::as_str)
    } else {
        result_json
            .pointer("/images/0/url")
            .or_else(|| result_json.pointer("/image/url"))
            .or_else(|| result_json.get("url"))
            .and_then(Value::as_str)
    };

    let url = media_url
        .ok_or_else(|| format!("fal.ai ({model_id}) completed without returning a media URL."))?;
    let default_mime = if call.kind == MediaKind::Video {
        "video/mp4"
    } else {
        "image/png"
    };
    let (bytes, mime_type) = download_bytes(url, None, default_mime, 180)?;
    Ok(ProviderOutput {
        bytes,
        mime_type,
        actual_cost_usd: None,
        duration_secs: if call.kind == MediaKind::Video {
            Some(call.duration_secs.unwrap_or(5))
        } else {
            None
        },
    })
}
