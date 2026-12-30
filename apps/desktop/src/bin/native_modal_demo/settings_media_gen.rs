//! Preview fixtures for Settings > Media Gen (tabs/media_gen.rs): a scripted `/api/readMediaGen`
//! with made-up spending. The model names and prices are the server's (server/src/media/catalog.rs).
//!
//! States: `media-gen` (in use, the keys on another computer), `media-gen-start` (nothing set up),
//! `media-gen-add-key` (the form of Google AI Studio's key), `media-gen-remove-key`,
//! `media-gen-limit` (today's limit is reached), `media-gen-unreadable` (a key that must be pasted
//! again), `media-gen-signed-out` (both plans need the user), `media-gen-away` (the computer with
//! the keys is off), `media-gen-offline` (no gxserver). What is changed on the page stays until the
//! preview ends.
use serde_json::{Value, json};
use std::cell::RefCell;

pub(super) fn owns(state: &str) -> bool {
    state.starts_with("media-gen") || state == "page-mediagen"
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    owns(state).then(|| json!({ "initialTab": "mediaGen" }))
}

pub(super) fn gxserver_rpc_available(state: &str) -> bool {
    state != "media-gen-offline"
}

thread_local! {
    static ANSWER: RefCell<Option<Value>> = const { RefCell::new(None) };
}

pub(super) fn rpc(state: &str, path: &str, params: &Value) -> Option<Result<Value, String>> {
    ANSWER.with(|answer| {
        let mut answer = answer.borrow_mut();
        let answer = answer.get_or_insert_with(|| read(state));
        Some(Ok(match path {
            "/api/readMediaGen" | "/api/readMediaGenShape" => answer.clone(),
            "/api/setMediaGenConfig" => {
                change_config(&mut answer["config"], params);
                if let Some(folder) = params.get("outputDir") {
                    answer["effectiveOutputDir"] = match folder.as_str() {
                        Some(folder) => json!(folder),
                        None => json!("/home/sam/.ghostex/media/files"),
                    };
                }
                json!({})
            }
            "/api/setMediaGenKey" => {
                let key = params["apiKey"].as_str().unwrap_or_default();
                let remove = params["remove"] == true;
                if !remove && key.len() < 8 {
                    return Some(Err(
                        "The service didn't accept this key. Check that you copied all of it."
                            .into(),
                    ));
                }
                for service in answer["providers"].as_array_mut()? {
                    if service["id"] == params["provider"] {
                        service["configured"] = json!(!remove);
                        service["ready"] = json!(!remove);
                        service["unreadable"] = json!(false);
                    }
                }
                json!({})
            }
            "/api/setMediaMainComputer" => json!({}),
            "/api/agentSignIn" => json!({ "signedIn": false, "signingIn": true }),
            _ => return None,
        }))
    })
}

fn change_config(config: &mut Value, params: &Value) {
    let Some(params) = params.as_object() else {
        return;
    };
    let kind = params
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("image");
    for (key, value) in params {
        match key.as_str() {
            "kind" => {}
            "primary" | "secondary" => config[kind][key] = model_ref(value),
            _ => config[key] = value.clone(),
        }
    }
}

fn model_ref(spec: &Value) -> Value {
    spec.as_str().and_then(|spec| spec.split_once(':')).map_or(
        Value::Null,
        |(provider, model)| json!({ "provider": provider, "model": model }),
    )
}

fn read(state: &str) -> Value {
    let start = state == "media-gen-start";
    let limit = state == "media-gen-limit";
    let signed_out = state == "media-gen-signed-out";
    let unreadable = state == "media-gen-unreadable";
    if state == "media-gen-away" {
        return json!({
            "paused": true, "providers": [], "mediaMain": main_computer("paused"),
        });
    }
    let key = |id: &str, label: &str, saved: bool, broken: bool| {
        json!({
            "id": id, "label": label, "mode": "api", "configured": saved && !broken,
            "ready": saved && !broken, "unreadable": broken, "enabled": true, "reference": null,
        })
    };
    let plan = |id: &str, label: &str, installed: bool, signed_in: bool| {
        json!({
            "id": id, "label": label, "mode": "worker", "configured": installed,
            "ready": installed, "unreadable": false, "enabled": true,
            "signedIn": installed.then_some(signed_in),
        })
    };
    let pick = |spec: &str| {
        if start {
            Value::Null
        } else {
            model_ref(&json!(spec))
        }
    };
    let (openrouter, fal) = match (start, limit) {
        (true, _) => (0.0, 0.0),
        (_, true) => (1.95, 3.05),
        _ => (0.2, 1.0),
    };
    json!({
        "config": {
            "image": {
                "primary": pick("antigravity:nano-banana"),
                "secondary": pick("openrouter:google/gemini-3.1-flash-image-preview"),
            },
            "edit": {
                "primary": pick("codex:gpt-image"),
                "secondary": pick("fal:fal-ai/flux-pro/kontext"),
            },
            "video": {
                "primary": null,
                "secondary": pick("fal:fal-ai/kling-video/v2.1/standard/text-to-video"),
            },
            "audio": {
                "primary": pick("openrouter:elevenlabs/eleven-v4"),
                "secondary": pick("codex:sound"),
            },
            "videoAskBeforePick": true, "confirmAboveUsd": 0.25, "dailyCapUsd": 5.0,
            "outputDir": null,
        },
        "providers": [
            key("openrouter", "OpenRouter", !start, unreadable),
            key("gemini", "Google AI Studio", false, false),
            key("fal", "fal.ai", !start, false),
            plan("antigravity", "Antigravity", !start, !signed_out),
            plan("codex", "Codex", !start && !signed_out, true),
        ],
        "models": models(),
        "todaySpendUsd": openrouter + fal,
        "todayByProvider": { "openrouter": openrouter, "fal": fal },
        "monthByProvider": { "openrouter": openrouter * 10.5, "fal": fal * 6.4 },
        "madeCount": if start { 0 } else { 48 },
        "totalCount": if start { 0 } else { 51 },
        "effectiveOutputDir": "/home/sam/.ghostex/media/files",
        "mediaMain": main_computer(if start { "here" } else { "there" }),
    })
}

fn main_computer(state: &str) -> Value {
    let here = state == "here";
    json!({
        "serverId": if here { "SHERE" } else { "SSTUDIO" },
        "name": if here { "Laptop" } else { "Studio PC" },
        "thisComputer": here, "pick": "auto", "state": state, "message": "",
        "syncMain": { "serverId": "SSTUDIO", "name": if here { "Laptop" } else { "Studio PC" } },
        "choices": [
            { "serverId": "SHERE", "name": "Laptop", "thisComputer": true, "connected": true },
            { "serverId": "SSTUDIO", "name": "Studio PC", "thisComputer": false, "connected": state != "paused" },
            { "serverId": "SMAC", "name": "Mac mini", "thisComputer": false, "connected": true },
        ],
    })
}

/// (service, model, label, what it makes, dollars for a picture or a second of video)
#[rustfmt::skip]
const MODELS: [(&str, &str, &str, &[&str], f64); 24] = [
    ("antigravity", "nano-banana", "Nano Banana (Antigravity worker)", &["image", "edit"], 0.0),
    ("codex", "gpt-image", "GPT Image (Codex worker)", &["image", "edit"], 0.0),
    ("gemini", "gemini-3.1-flash-image-preview", "Nano Banana 3 (Google AI Studio)", &["image", "edit"], 0.034),
    ("gemini", "gemini-3-pro-image-preview", "Nano Banana 3 Pro (Google AI Studio)", &["image", "edit"], 0.11),
    ("gemini", "veo-3.1-lite-generate-preview", "Veo 3.1 Lite (Google AI Studio)", &["video"], 0.06),
    ("gemini", "veo-3.1-generate-preview", "Veo 3.1 Standard (Google AI Studio)", &["video"], 0.40),
    ("openrouter", "google/gemini-3.1-flash-image-preview", "Nano Banana 3 (OpenRouter)", &["image", "edit"], 0.04),
    ("openrouter", "openai/gpt-image-1.5", "GPT Image 1.5 (OpenRouter)", &["image", "edit"], 0.08),
    ("openrouter", "black-forest-labs/flux.2-pro", "FLUX.2 Pro (OpenRouter)", &["image"], 0.05),
    ("openrouter", "black-forest-labs/flux.2-klein-4b", "FLUX.2 Klein (OpenRouter)", &["image"], 0.01),
    ("openrouter", "alibaba/wan-2.5-t2v", "Wan 2.5 (OpenRouter)", &["video"], 0.05),
    ("openrouter", "google/veo-3.1-lite", "Veo 3.1 Lite (OpenRouter)", &["video"], 0.07),
    ("openrouter", "x-ai/grok-imagine-video", "Grok Imagine Video (OpenRouter)", &["video"], 0.08),
    ("openrouter", "kwaivgi/kling-2.1-master", "Kling 2.1 Master (OpenRouter)", &["video"], 0.14),
    ("openrouter", "google/veo-3.1-fast", "Veo 3.1 Fast (OpenRouter)", &["video"], 0.15),
    ("fal", "fal-ai/flux/schnell", "FLUX.1 Schnell (fal.ai)", &["image"], 0.003),
    ("fal", "fal-ai/flux/dev", "FLUX.1 Dev (fal.ai)", &["image"], 0.025),
    ("fal", "fal-ai/flux-pro/v1.1", "FLUX 1.1 Pro (fal.ai)", &["image"], 0.04),
    ("fal", "fal-ai/flux-pro/kontext", "FLUX Kontext Pro (fal.ai)", &["edit"], 0.04),
    ("fal", "fal-ai/nano-banana", "Nano Banana (fal.ai)", &["image", "edit"], 0.04),
    ("fal", "fal-ai/wan-25-preview/text-to-video", "Wan 2.5 (fal.ai)", &["video"], 0.05),
    ("fal", "fal-ai/kling-video/v2.1/standard/text-to-video", "Kling 2.1 Standard (fal.ai)", &["video"], 0.05),
    ("fal", "fal-ai/kling-video/v2.1/pro/text-to-video", "Kling 2.1 Pro (fal.ai)", &["video"], 0.09),
    ("fal", "fal-ai/veo3", "Veo 3 Standard (fal.ai)", &["video"], 0.40),
];

type Sound = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    Option<(&'static str, f64)>,
);

#[rustfmt::skip]
const SOUNDS: [Sound; 4] = [
    ("codex", "sound", "Sound (Codex)", &["voice", "effect", "music"], None),
    ("openrouter", "elevenlabs/eleven-v4", "ElevenLabs v4 (OpenRouter)", &["voice"], Some(("character", 0.00008))),
    ("fal", "fal-ai/elevenlabs/sound-effects/v2", "ElevenLabs Sound Effects (fal.ai)", &["effect"], Some(("second", 0.002))),
    ("fal", "fal-ai/ace-step/prompt-to-audio", "ACE-Step (fal.ai)", &["music"], Some(("second", 0.0002))),
];

const RECOMMENDED: [&str; 3] = [
    "gemini-3.1-flash-image-preview",
    "google/gemini-3.1-flash-image-preview",
    "fal-ai/flux-pro/v1.1",
];

fn models() -> Vec<Value> {
    MODELS
        .iter()
        .map(|(service, id, label, kinds, usd)| {
            let video = kinds.contains(&"video");
            json!({
                "provider": service, "id": id, "spec": format!("{service}:{id}"), "label": label,
                "kinds": kinds, "includedInPlan": *usd == 0.0,
                "estCostUsd": (!video).then_some(usd),
                "estCostPerSecUsd": video.then_some(usd),
                "recommended": RECOMMENDED.contains(id), "live": false,
            })
        })
        .chain(SOUNDS.iter().map(|(service, id, label, makes, price)| {
            json!({
                "provider": service, "id": id, "spec": format!("{service}:{id}"), "label": label,
                "kinds": ["audio"], "includedInPlan": price.is_none(), "live": false,
                "sound": {
                    "makes": makes, "seconds": { "min": 1, "max": 180, "wish": false },
                    "price": price.map(|(unit, usd)| json!({ "unit": unit, "usd": usd })),
                },
            })
        }))
        .collect()
}
