//! Curated + live-refreshed Media Gen model catalog with transparent quality tiers and USD cost
//! estimates across OpenRouter, Google AI Studio, fal.ai, Antigravity, and Codex.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::paths::GxserverPaths;

use super::keys;
use super::providers::endpoint;
use super::types::{CatalogModel, MediaConfig, MediaKind, MediaProviderId, ModelRef};

const LIVE_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const CATALOG_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone)]
struct LiveCache {
    fetched_at: Instant,
    models: Vec<CatalogModel>,
}

static OPENROUTER_CACHE: Mutex<Option<LiveCache>> = Mutex::new(None);

fn row(
    provider: MediaProviderId,
    id: &str,
    label: &str,
    kinds: &[MediaKind],
    quality_tier: &str,
    price_label: &str,
    included_in_plan: bool,
    est_cost_usd: Option<f64>,
    est_cost_per_sec_usd: Option<f64>,
    notes: &str,
    recommended: bool,
) -> CatalogModel {
    CatalogModel {
        provider,
        id: id.to_string(),
        spec: format!("{}:{}", provider.id(), id),
        label: label.to_string(),
        kinds: kinds.to_vec(),
        quality_tier: quality_tier.to_string(),
        price_label: price_label.to_string(),
        included_in_plan,
        est_cost_usd,
        est_cost_per_sec_usd,
        sound: None,
        notes: notes.to_string(),
        recommended,
        live: false,
        price_is_a_guess: false,
    }
}

/// Curated, up-to-date Dec 2026 catalog across all five providers.
pub fn curated_models() -> Vec<CatalogModel> {
    let mut models = picture_and_video_models();
    models.extend(super::sound::models::curated());
    models
}

fn picture_and_video_models() -> Vec<CatalogModel> {
    vec![
        // --- Subscription workers (included in plan) ---
        row(
            MediaProviderId::Antigravity,
            "nano-banana",
            "Nano Banana (Antigravity worker)",
            &[MediaKind::Image, MediaKind::Edit],
            "High · Plan included",
            "Included in Antigravity plan",
            true,
            Some(0.0),
            None,
            "Runs official agy CLI headless with built-in image generator (~15-35s).",
            true,
        ),
        row(
            MediaProviderId::Codex,
            "gpt-image",
            "GPT Image (Codex worker)",
            &[MediaKind::Image, MediaKind::Edit],
            "High · Plan included",
            "Included in ChatGPT / Codex plan",
            true,
            Some(0.0),
            None,
            "Runs official codex CLI headless with built-in image_generation tool (~20-45s).",
            false,
        ),
        // --- Google AI Studio (Gemini API / monthly AI Pro & Ultra credits) ---
        row(
            MediaProviderId::Gemini,
            "gemini-3.1-flash-image-preview",
            "Nano Banana 3 (Google AI Studio)",
            &[MediaKind::Image, MediaKind::Edit],
            "Fast · Crisp text & alpha",
            "~$0.034/img (or AI Pro/Ultra credits)",
            false,
            Some(0.034),
            None,
            "Best fast default on Gemini API; supports edits & transparent backgrounds.",
            true,
        ),
        row(
            MediaProviderId::Gemini,
            "gemini-3-pro-image-preview",
            "Nano Banana 3 Pro (Google AI Studio)",
            &[MediaKind::Image, MediaKind::Edit],
            "Studio · Highest fidelity",
            "~$0.11/img (or AI Pro/Ultra credits)",
            false,
            Some(0.11),
            None,
            "Higher detail, complex layouts and typography.",
            false,
        ),
        row(
            MediaProviderId::Gemini,
            "gemini-2.5-flash-image",
            "Gemini 2.5 Flash Image (Google AI Studio)",
            &[MediaKind::Image, MediaKind::Edit],
            "Balanced",
            "~$0.039/img",
            false,
            Some(0.039),
            None,
            "Reliable general-purpose Gemini image & edit model.",
            false,
        ),
        row(
            MediaProviderId::Gemini,
            "veo-3.1-lite-generate-preview",
            "Veo 3.1 Lite (Google AI Studio)",
            &[MediaKind::Video],
            "Budget · Fast video",
            "~$0.06/s (~$0.30/5s)",
            false,
            None,
            Some(0.06),
            "Lowest-cost Google Veo 3.1 video clips; usable with monthly Cloud credits.",
            false,
        ),
        row(
            MediaProviderId::Gemini,
            "veo-3.1-fast-generate-preview",
            "Veo 3.1 Fast (Google AI Studio)",
            &[MediaKind::Video],
            "Balanced · Audio included",
            "~$0.15/s (~$0.75/5s)",
            false,
            None,
            Some(0.15),
            "Quick 720p/1080p video with synchronized audio.",
            true,
        ),
        row(
            MediaProviderId::Gemini,
            "veo-3.1-generate-preview",
            "Veo 3.1 Standard (Google AI Studio)",
            &[MediaKind::Video],
            "Cinema · Top quality + audio",
            "~$0.40/s (~$2.00/5s)",
            false,
            None,
            Some(0.40),
            "Highest-fidelity Google Veo video generation with audio.",
            false,
        ),
        // --- OpenRouter ---
        row(
            MediaProviderId::Openrouter,
            "google/gemini-3.1-flash-image-preview",
            "Nano Banana 3 (OpenRouter)",
            &[MediaKind::Image, MediaKind::Edit],
            "Fast · High detail",
            "~$0.04/img",
            false,
            Some(0.04),
            None,
            "Fast image generation & editing routed via OpenRouter.",
            true,
        ),
        row(
            MediaProviderId::Openrouter,
            "openai/gpt-image-1.5",
            "GPT Image 1.5 (OpenRouter)",
            &[MediaKind::Image, MediaKind::Edit],
            "Studio · Strong prompt adherence",
            "~$0.08/img",
            false,
            Some(0.08),
            None,
            "Strong text rendering, UI mocks, and faithful image edits.",
            false,
        ),
        row(
            MediaProviderId::Openrouter,
            "black-forest-labs/flux.2-pro",
            "FLUX.2 Pro (OpenRouter)",
            &[MediaKind::Image],
            "Studio · Photoreal",
            "~$0.05/img",
            false,
            Some(0.05),
            None,
            "Photorealistic lighting and rich composition.",
            false,
        ),
        row(
            MediaProviderId::Openrouter,
            "black-forest-labs/flux.2-klein-4b",
            "FLUX.2 Klein (OpenRouter)",
            &[MediaKind::Image],
            "Budget · Ultra fast",
            "~$0.01/img",
            false,
            Some(0.01),
            None,
            "Cheapest quick iteration model on OpenRouter.",
            false,
        ),
        row(
            MediaProviderId::Openrouter,
            "alibaba/wan-2.5-t2v",
            "Wan 2.5 (OpenRouter)",
            &[MediaKind::Video],
            "Budget · Fast draft",
            "~$0.05/s (~$0.25/5s)",
            false,
            None,
            Some(0.05),
            "Low-cost quick motion drafts on OpenRouter.",
            false,
        ),
        row(
            MediaProviderId::Openrouter,
            "google/veo-3.1-lite",
            "Veo 3.1 Lite (OpenRouter)",
            &[MediaKind::Video],
            "Budget · Clean motion",
            "~$0.07/s (~$0.35/5s)",
            false,
            None,
            Some(0.07),
            "Affordable Google Veo clips through OpenRouter.",
            true,
        ),
        row(
            MediaProviderId::Openrouter,
            "x-ai/grok-imagine-video",
            "Grok Imagine Video (OpenRouter)",
            &[MediaKind::Video],
            "Stylized · Fast",
            "~$0.08/s (~$0.40/5s)",
            false,
            None,
            Some(0.08),
            "Creative stylized video clips.",
            false,
        ),
        row(
            MediaProviderId::Openrouter,
            "kwaivgi/kling-2.1-master",
            "Kling 2.1 Master (OpenRouter)",
            &[MediaKind::Video],
            "Cinematic · Smooth camera",
            "~$0.14/s (~$0.70/5s)",
            false,
            None,
            Some(0.14),
            "Strong camera dolly, physics, and dramatic lighting.",
            false,
        ),
        row(
            MediaProviderId::Openrouter,
            "google/veo-3.1-fast",
            "Veo 3.1 Fast (OpenRouter)",
            &[MediaKind::Video],
            "High · Audio included",
            "~$0.15/s (~$0.75/5s)",
            false,
            None,
            Some(0.15),
            "High-quality video with native audio on OpenRouter.",
            false,
        ),
        // --- fal.ai ---
        row(
            MediaProviderId::Fal,
            "fal-ai/flux/schnell",
            "FLUX.1 Schnell (fal.ai)",
            &[MediaKind::Image],
            "Budget · ~2s draft",
            "~$0.003/img",
            false,
            Some(0.003),
            None,
            "Cheapest, fastest image draft model (~$0.003 per image).",
            false,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/flux/dev",
            "FLUX.1 Dev (fal.ai)",
            &[MediaKind::Image],
            "Balanced · High detail",
            "~$0.025/img",
            false,
            Some(0.025),
            None,
            "Great balance of detail and cost.",
            false,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/flux-pro/v1.1",
            "FLUX 1.1 Pro (fal.ai)",
            &[MediaKind::Image],
            "Studio · Photoreal",
            "~$0.04/img",
            false,
            Some(0.04),
            None,
            "Flagship photorealistic FLUX model on fal.ai.",
            true,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/flux-pro/kontext",
            "FLUX Kontext Pro (fal.ai)",
            &[MediaKind::Edit],
            "Studio · Precision edit",
            "~$0.04/img",
            false,
            Some(0.04),
            None,
            "Instruction-guided image editing preserving layout & subject.",
            true,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/nano-banana",
            "Nano Banana (fal.ai)",
            &[MediaKind::Image, MediaKind::Edit],
            "Fast · Crisp text",
            "~$0.04/img",
            false,
            Some(0.04),
            None,
            "Nano Banana hosted on fal.ai queue API.",
            false,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/wan-25-preview/text-to-video",
            "Wan 2.5 (fal.ai)",
            &[MediaKind::Video],
            "Budget · Fast draft",
            "~$0.05/s (~$0.25/5s)",
            false,
            None,
            Some(0.05),
            "Fast, low-cost 5s video drafts on fal.ai.",
            false,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/kling-video/v2.1/standard/text-to-video",
            "Kling 2.1 Standard (fal.ai)",
            &[MediaKind::Video],
            "Balanced · Great motion",
            "~$0.05/s (~$0.25/5s)",
            false,
            None,
            Some(0.05),
            "Smooth 720p motion at budget cost.",
            true,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/kling-video/v2.1/pro/text-to-video",
            "Kling 2.1 Pro (fal.ai)",
            &[MediaKind::Video],
            "Cinematic · High detail",
            "~$0.09/s (~$0.45/5s)",
            false,
            None,
            Some(0.09),
            "Cinematic 1080p camera control and rich textures.",
            false,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/veo3/fast",
            "Veo 3 Fast (fal.ai)",
            &[MediaKind::Video],
            "High · Audio included",
            "~$0.15/s (~$0.75/5s)",
            false,
            None,
            Some(0.15),
            "Google Veo 3 Fast hosted on fal.ai.",
            false,
        ),
        row(
            MediaProviderId::Fal,
            "fal-ai/veo3",
            "Veo 3 Standard (fal.ai)",
            &[MediaKind::Video],
            "Cinema · Top quality + audio",
            "~$0.40/s (~$2.00/5s)",
            false,
            None,
            Some(0.40),
            "Highest-quality Veo 3 video + audio on fal.ai.",
            false,
        ),
    ]
}

/// Fetches live OpenRouter image & video model lists (free read-only endpoints) and caches them.
pub fn fetch_live_openrouter_models(api_key: &str, force: bool) -> Vec<CatalogModel> {
    if !force {
        if let Some(cache) = OPENROUTER_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            if cache.fetched_at.elapsed() < LIVE_CACHE_TTL {
                return cache.models.clone();
            }
        }
    }

    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(CATALOG_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .new_agent();

    let mut out = Vec::new();
    for (url, kind) in [
        (
            endpoint::openrouter("/api/v1/images/models"),
            MediaKind::Image,
        ),
        (
            endpoint::openrouter("/api/v1/videos/models"),
            MediaKind::Video,
        ),
    ] {
        let Ok(mut resp) = agent
            .get(url)
            .header("Authorization", &format!("Bearer {}", api_key.trim()))
            .call()
        else {
            continue;
        };
        if !(200..300).contains(&resp.status().as_u16()) {
            continue;
        }
        let Ok(body) = resp.body_mut().read_json::<Value>() else {
            continue;
        };
        let Some(items) = body.get("data").and_then(Value::as_array) else {
            continue;
        };
        for item in items.iter().take(40) {
            let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim) else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            let price_img = item
                .pointer("/pricing/image")
                .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()));
            let price_sec = item
                .pointer("/pricing/video_per_second")
                .or_else(|| item.pointer("/pricing/per_second"))
                .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()));
            let kinds = if kind == MediaKind::Image {
                vec![MediaKind::Image, MediaKind::Edit]
            } else {
                vec![MediaKind::Video]
            };
            let price = if kind == MediaKind::Video {
                price_sec
            } else {
                price_img
            };
            let price_label = match (kind, price_img, price_sec) {
                (MediaKind::Video, _, Some(s)) if s > 0.0 => {
                    format!("~${s:.2}/s (~${:.2}/5s)", s * 5.0)
                }
                (MediaKind::Video, _, _) => "OpenRouter variable video pricing".to_string(),
                (_, Some(p), _) if p > 0.0 => format!("~${p:.3}/img"),
                _ => "OpenRouter per-image pricing".to_string(),
            };
            out.push(CatalogModel {
                provider: MediaProviderId::Openrouter,
                id: id.to_string(),
                spec: format!("openrouter:{id}"),
                label: format!("{name} (OpenRouter)"),
                kinds,
                quality_tier: "Live catalog".to_string(),
                price_label,
                included_in_plan: false,
                est_cost_usd: if kind == MediaKind::Image {
                    price_img.filter(|p| *p > 0.0).or(Some(0.05))
                } else {
                    None
                },
                est_cost_per_sec_usd: if kind == MediaKind::Video {
                    price_sec.filter(|p| *p > 0.0).or(Some(0.10))
                } else {
                    None
                },
                sound: None,
                notes: item
                    .get("description")
                    .and_then(Value::as_str)
                    .map(|s| s.chars().take(120).collect())
                    .unwrap_or_else(|| "Live model from OpenRouter catalog.".to_string()),
                recommended: false,
                live: true,
                price_is_a_guess: !price.is_some_and(|usd| usd > 0.0),
            });
        }
    }

    if !out.is_empty() {
        *OPENROUTER_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(LiveCache {
            fetched_at: Instant::now(),
            models: out.clone(),
        });
    }
    out
}

/// Returns merged curated + live models, optionally filtered by kind, provider, or ready status.
pub fn list_models(
    paths: &GxserverPaths,
    config: &MediaConfig,
    kind_filter: Option<MediaKind>,
    provider_filter: Option<MediaProviderId>,
    only_ready: bool,
    refresh_live: bool,
) -> Vec<CatalogModel> {
    let mut models = curated_models();
    if (refresh_live
        || OPENROUTER_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some())
        && (provider_filter.is_none() || provider_filter == Some(MediaProviderId::Openrouter))
    {
        if let Ok(Some(key)) = keys::read_key(paths, MediaProviderId::Openrouter) {
            let live = fetch_live_openrouter_models(&key, refresh_live);
            for item in live {
                if !models
                    .iter()
                    .any(|m| m.provider == item.provider && m.id == item.id)
                {
                    models.push(item);
                }
            }
        }
    }
    if kind_filter.is_none_or(|kind| kind == MediaKind::Audio) {
        models.extend(if refresh_live {
            super::sound::models::openrouter_voices(true)
        } else {
            super::sound::models::openrouter_voices_kept()
        });
    }
    models.retain(|m| {
        if let Some(k) = kind_filter {
            if !m.kinds.contains(&k) {
                return false;
            }
        }
        if let Some(p) = provider_filter {
            if m.provider != p {
                return false;
            }
        }
        if only_ready && !keys::provider_ready(paths, config, m.provider) {
            return false;
        }
        true
    });
    models
}

/// Looks up one model in curated + live cache, or synthesizes a conservative estimate for custom model IDs.
pub fn lookup_or_synthesize(model_ref: &ModelRef, kind: MediaKind) -> CatalogModel {
    if let Some(found) = curated_models()
        .into_iter()
        .find(|m| m.provider == model_ref.provider && m.id == model_ref.model)
    {
        return found;
    }
    if let Some(cache) = OPENROUTER_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        if let Some(found) = cache
            .models
            .iter()
            .find(|m| m.provider == model_ref.provider && m.id == model_ref.model)
        {
            return found.clone();
        }
    }
    let included = model_ref.provider.is_worker();
    CatalogModel {
        provider: model_ref.provider,
        id: model_ref.model.clone(),
        spec: model_ref.to_spec(),
        label: format!("{} ({})", model_ref.model, model_ref.provider.label()),
        kinds: vec![kind],
        quality_tier: "Custom model".to_string(),
        price_label: if included {
            model_ref.provider.cost_badge().to_string()
        } else if kind == MediaKind::Video {
            "~$0.10/s (estimated)".to_string()
        } else {
            "~$0.05/img (estimated)".to_string()
        },
        included_in_plan: included,
        est_cost_usd: if included {
            Some(0.0)
        } else if kind == MediaKind::Video {
            None
        } else {
            Some(0.05)
        },
        est_cost_per_sec_usd: if !included && kind == MediaKind::Video {
            Some(0.10)
        } else {
            None
        },
        sound: None,
        notes: "Custom model specified by user or agent.".to_string(),
        recommended: false,
        live: false,
        price_is_a_guess: !included,
    }
}
