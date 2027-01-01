//! Direct API and official subscription-worker execution backends for Media Gen.

pub mod endpoint;
pub mod failure;
pub mod fal;
pub mod fetch;
pub mod gemini;
pub mod openrouter;
pub mod sound;
pub mod workers;

use base64::Engine as _;
use std::fs;
use std::path::Path;

use crate::paths::GxserverPaths;

pub use failure::Failure;

use super::types::{InlineImage, MediaKind, MediaProviderId, ModelRef};

/// Sound has its own calls (`sound`); the picture and film calls never get one.
pub const NOT_A_PICTURE: &str = "Sound is made through Media Gen's Audio, not as a picture.";

/// Raw generated media output from a provider before persisting to the gallery.
pub struct ProviderOutput {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub actual_cost_usd: Option<f64>,
    pub duration_secs: Option<u32>,
}

/// Parameters passed to a single provider backend call.
pub struct ProviderCallParams<'a> {
    pub kind: MediaKind,
    pub model: &'a str,
    pub prompt: &'a str,
    pub size: Option<&'a str>,
    pub aspect: Option<&'a str>,
    pub duration_secs: Option<u32>,
    pub resolution: Option<&'a str>,
    pub input_images: &'a [InlineImage],
}

/// Loads local image paths into `InlineImage` payloads (for direct APIs and remote forwarding).
pub fn load_inline_images(paths: &[String]) -> Result<Vec<InlineImage>, String> {
    let mut out = Vec::new();
    for raw in paths {
        let p = Path::new(raw);
        let bytes =
            fs::read(p).map_err(|e| format!("Couldn't read input image {}: {e}", p.display()))?;
        let mime_type = mime_for_path(p).to_string();
        let data_base64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let file_name = p.file_name().map(|n| n.to_string_lossy().into_owned());
        out.push(InlineImage {
            mime_type,
            data_base64,
            file_name,
        });
    }
    Ok(out)
}

pub fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        _ => "image/png",
    }
}

/// Decodes a `data:<mime>;base64,<data>` URI or plain base64 string into `(bytes, mime)`.
pub fn decode_data_uri_or_b64(raw: &str, default_mime: &str) -> Result<(Vec<u8>, String), String> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("data:") {
        let (meta, payload) = rest
            .split_once(',')
            .ok_or_else(|| "Malformed data URI returned by provider.".to_string())?;
        let mime = meta
            .split(';')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(default_mime);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .map_err(|e| format!("Couldn't decode base64 media data: {e}"))?;
        return Ok((bytes, mime.to_string()));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .map_err(|e| format!("Couldn't decode base64 media data: {e}"))?;
    Ok((bytes, default_mime.to_string()))
}

/// Downloads raw media bytes from an HTTP(S) URL with optional auth header.
pub fn download_bytes(
    url: &str,
    auth_header: Option<(&str, &str)>,
    default_mime: &str,
    timeout_secs: u64,
) -> Result<(Vec<u8>, String), String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut req = agent.get(url);
    if let Some((name, val)) = auth_header {
        req = req.header(name, val);
    }
    let mut resp = req
        .call()
        .map_err(|e| format!("Couldn't download generated media: {e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("Media download failed with HTTP {status}."));
    }
    let mime = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| {
            s.split(';')
                .next()
                .unwrap_or(default_mime)
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_mime.to_string());
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(256 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("Couldn't read downloaded media bytes: {e}"))?;
    if bytes.is_empty() {
        return Err("Provider returned an empty media file.".to_string());
    }
    Ok((bytes, mime))
}

/// Dispatches one blocking provider execution on the main computer.
pub fn execute_blocking(
    paths: &GxserverPaths,
    model_ref: &ModelRef,
    call: &ProviderCallParams<'_>,
) -> Result<ProviderOutput, Failure> {
    match model_ref.provider {
        MediaProviderId::Openrouter => {
            let key = super::keys::read_key(paths, MediaProviderId::Openrouter)
                .map_err(Failure::unpaid)?
                .ok_or_else(|| {
                    Failure::unpaid(
                        "OpenRouter API key is not set. Add it in Settings > Media Gen.",
                    )
                })?;
            openrouter::generate(&key, call)
        }
        MediaProviderId::Gemini => {
            let key = super::keys::read_key(paths, MediaProviderId::Gemini)
                .map_err(Failure::unpaid)?
                .ok_or_else(|| {
                    Failure::unpaid(
                        "Google AI Studio API key is not set. Add it in Settings > Media Gen.",
                    )
                })?;
            gemini::generate(&key, call)
        }
        MediaProviderId::Fal => {
            let key = super::keys::read_key(paths, MediaProviderId::Fal)
                .map_err(Failure::unpaid)?
                .ok_or_else(|| {
                    Failure::unpaid("fal.ai API key is not set. Add it in Settings > Media Gen.")
                })?;
            fal::generate(&key, call)
        }
        MediaProviderId::Antigravity => Ok(workers::run_antigravity(call)?),
        MediaProviderId::Codex => Ok(workers::run_codex(call)?),
    }
}
