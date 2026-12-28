//! The models that make sound, each checked against its provider's own documentation (29 Dec 2026).
//!
//! A sound costs by character, second, minute or piece and every endpoint takes other fields, so
//! only models Ghostex knows are offered. OpenRouter's voices are the exception: one endpoint, and
//! a public list with each one's voices and price.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ghostex_gx_protocol::media_sound::{
    SoundFacts, SoundPrice, SoundPriceUnit, SoundSeconds, SoundType, SoundVoice,
};
use serde_json::Value;

use super::voices;
use crate::media::providers::endpoint;
use crate::media::types::{CatalogModel, MediaKind, MediaProviderId, ModelRef};

const LIST_KEPT_FOR: Duration = Duration::from_secs(15 * 60);
const LIST_TIMEOUT: Duration = Duration::from_secs(12);

/// The model id of Codex's Sound plugin.
pub(crate) const CODEX_SOUND: &str = "sound";
pub(crate) const CODEX_MAX_SECONDS: u32 = 180;

/// Gemini's voices cost $18 and $12 per million sound tokens from 1 January 2027 (half of it until
/// then), at 25 tokens a second.
const GEMINI_FLASH_SECOND: f64 = 0.00045;
const GEMINI_LITE_SECOND: f64 = 0.0003;

struct Row {
    provider: MediaProviderId,
    id: &'static str,
    label: &'static str,
    price_label: &'static str,
    notes: &'static str,
    recommended: bool,
    facts: SoundFacts,
}

fn price(unit: SoundPriceUnit, usd: f64) -> Option<SoundPrice> {
    Some(SoundPrice { unit, usd })
}

fn seconds(min: u32, max: u32, wish: bool) -> Option<SoundSeconds> {
    Some(SoundSeconds { min, max, wish })
}

fn voice_facts(voices: Vec<SoundVoice>, most: u32, unit: SoundPriceUnit, usd: f64) -> SoundFacts {
    SoundFacts {
        makes: vec![SoundType::Voice],
        voices,
        max_characters: Some(most),
        price: price(unit, usd),
        ..SoundFacts::default()
    }
}

fn made_facts(
    makes: SoundType,
    most: Option<u32>,
    length: Option<SoundSeconds>,
    unit: SoundPriceUnit,
    usd: f64,
) -> SoundFacts {
    SoundFacts {
        makes: vec![makes],
        max_characters: most,
        seconds: length,
        price: price(unit, usd),
        ..SoundFacts::default()
    }
}

fn rows() -> Vec<Row> {
    use MediaProviderId::{Codex, Fal, Gemini, Openrouter};
    use SoundPriceUnit::{Character, Piece, Second, SpokenSecond, StartedMinute};
    let on_fal = |usd| SoundFacts {
        languages: voices::languages(),
        ..voice_facts(voices::elevenlabs_on_fal(), 5_000, Character, usd)
    };
    vec![
        Row {
            provider: Codex,
            id: CODEX_SOUND,
            label: "Sound (Codex)",
            price_label: "Included in ChatGPT / Codex plan",
            notes: "Codex's own Sound plugin. Say in the text how a voice should sound.",
            recommended: true,
            facts: SoundFacts {
                makes: SoundType::ALL.to_vec(),
                // 180 seconds of speech; Codex names no limit for the text itself.
                max_characters: Some(2_700),
                seconds: seconds(1, CODEX_MAX_SECONDS, true),
                ..SoundFacts::default()
            },
        },
        Row {
            provider: Openrouter,
            id: "elevenlabs/eleven-v4",
            label: "ElevenLabs v4 (OpenRouter)",
            price_label: "$0.08 per 1,000 characters",
            notes: "ElevenLabs' most expressive voice.",
            recommended: true,
            facts: voice_facts(
                voices::elevenlabs_on_openrouter(),
                10_000,
                Character,
                0.00008,
            ),
        },
        Row {
            provider: Openrouter,
            id: "elevenlabs/eleven-v4-turbo",
            label: "ElevenLabs v4 Turbo (OpenRouter)",
            price_label: "$0.04 per 1,000 characters",
            notes: "Faster, at half the price.",
            recommended: false,
            facts: voice_facts(
                voices::elevenlabs_on_openrouter(),
                10_000,
                Character,
                0.00004,
            ),
        },
        Row {
            provider: Openrouter,
            id: "google/gemini-3.8-flash-tts",
            label: "Gemini 3.8 Flash voice (OpenRouter)",
            price_label: "about $0.03 per minute",
            notes: "Follows directions in the text, such as a mood or an accent.",
            recommended: false,
            facts: voice_facts(voices::gemini(), 8_000, SpokenSecond, GEMINI_FLASH_SECOND),
        },
        Row {
            provider: Openrouter,
            id: "hexgrad/kokoro-82m",
            label: "Kokoro (OpenRouter)",
            price_label: "$0.001 per 1,000 characters",
            notes: "A small open voice for a tiny price.",
            recommended: false,
            facts: voice_facts(voices::kokoro(), 4_000, Character, 0.000_000_99),
        },
        Row {
            provider: Openrouter,
            id: "bytedance-seed/seed-audio-1-0",
            label: "Seed Audio 1.0 (OpenRouter)",
            price_label: "$0.0025 per second, up to $0.30",
            notes: "Sound effects and whole scenes. It decides the length itself.",
            recommended: false,
            facts: made_facts(
                SoundType::Effect,
                Some(3_000),
                seconds(1, 120, true),
                Second,
                0.0025,
            ),
        },
        Row {
            provider: Openrouter,
            id: "google/lyria-3-clip-preview",
            label: "Lyria 3 Clip (OpenRouter)",
            price_label: "$0.04 per clip",
            notes: "Music clips of 30 seconds.",
            recommended: false,
            facts: made_facts(SoundType::Music, None, seconds(30, 30, false), Piece, 0.04),
        },
        Row {
            provider: Openrouter,
            id: "google/lyria-3-pro-preview",
            label: "Lyria 3 Pro (OpenRouter)",
            price_label: "$0.08 per song",
            notes: "Whole songs.",
            recommended: false,
            facts: made_facts(SoundType::Music, None, seconds(30, 180, true), Piece, 0.08),
        },
        Row {
            provider: Gemini,
            id: "gemini-3.8-flash-tts",
            label: "Gemini 3.8 Flash voice (Google AI Studio)",
            price_label: "about $0.03 per minute",
            notes: "Follows directions in the text, such as a mood or an accent.",
            recommended: true,
            facts: voice_facts(voices::gemini(), 8_000, SpokenSecond, GEMINI_FLASH_SECOND),
        },
        Row {
            provider: Gemini,
            id: "gemini-3.8-flash-lite-tts",
            label: "Gemini 3.8 Flash-Lite voice (Google AI Studio)",
            price_label: "about $0.02 per minute",
            notes: "Cheaper, for plain reading.",
            recommended: false,
            facts: voice_facts(voices::gemini(), 8_000, SpokenSecond, GEMINI_LITE_SECOND),
        },
        Row {
            provider: Gemini,
            id: "lyria-4",
            label: "Lyria 4 (Google AI Studio)",
            price_label: "$0.10 per song",
            notes: "Google's best music, 45 seconds to 5 minutes.",
            recommended: true,
            facts: made_facts(SoundType::Music, None, seconds(45, 300, true), Piece, 0.10),
        },
        Row {
            provider: Gemini,
            id: "lyria-3-clip-preview",
            label: "Lyria 3 Clip (Google AI Studio)",
            price_label: "$0.04 per clip",
            notes: "Music clips of 30 seconds.",
            recommended: false,
            facts: made_facts(SoundType::Music, None, seconds(30, 30, false), Piece, 0.04),
        },
        Row {
            provider: Fal,
            id: "elevenlabs/tts/eleven-v4",
            label: "ElevenLabs v4 (fal.ai)",
            price_label: "$0.08 per 1,000 characters",
            notes: "ElevenLabs' most expressive voice, with a choice of language.",
            recommended: true,
            facts: on_fal(0.00008),
        },
        Row {
            provider: Fal,
            id: "fal-ai/elevenlabs/tts/turbo-v2.5",
            label: "ElevenLabs Turbo v2.5 (fal.ai)",
            price_label: "$0.05 per 1,000 characters",
            notes: "Quick voices in 32 languages.",
            recommended: false,
            facts: on_fal(0.00005),
        },
        Row {
            provider: Fal,
            id: "fal-ai/elevenlabs/sound-effects/v2",
            label: "ElevenLabs Sound Effects (fal.ai)",
            price_label: "$0.002 per second",
            notes: "Any sound you can describe, up to 22 seconds.",
            recommended: true,
            facts: made_facts(
                SoundType::Effect,
                Some(450),
                seconds(1, 22, false),
                Second,
                0.002,
            ),
        },
        Row {
            provider: Fal,
            id: "fal-ai/ace-step/prompt-to-audio",
            label: "ACE-Step (fal.ai)",
            price_label: "$0.0002 per second",
            notes: "Open music model for a tiny price.",
            recommended: true,
            facts: made_facts(
                SoundType::Music,
                None,
                seconds(5, 240, false),
                Second,
                0.0002,
            ),
        },
        Row {
            provider: Fal,
            id: "fal-ai/elevenlabs/music",
            label: "ElevenLabs Music (fal.ai)",
            price_label: "$0.60 per started minute",
            notes: "Studio music with or without singing, up to 10 minutes.",
            recommended: false,
            facts: made_facts(
                SoundType::Music,
                None,
                seconds(3, 600, false),
                StartedMinute,
                0.60,
            ),
        },
    ]
}

/// What a model makes, for lists that show a word or two: `Voice`, `Voice, sound effects, music`.
fn makes_words(facts: &SoundFacts) -> String {
    let words: Vec<&str> = facts
        .makes
        .iter()
        .map(|sound| match sound {
            SoundType::Voice => "voice",
            SoundType::Effect => "sound effects",
            SoundType::Music => "music",
        })
        .collect();
    let mut joined = words.join(", ");
    if let Some(first) = joined.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    joined
}

fn catalog_model(row: Row) -> CatalogModel {
    CatalogModel {
        provider: row.provider,
        id: row.id.to_string(),
        spec: format!("{}:{}", row.provider.id(), row.id),
        label: row.label.to_string(),
        kinds: vec![MediaKind::Audio],
        quality_tier: makes_words(&row.facts),
        price_label: row.price_label.to_string(),
        included_in_plan: row.facts.price.is_none(),
        est_cost_usd: None,
        est_cost_per_sec_usd: None,
        sound: Some(row.facts),
        notes: row.notes.to_string(),
        recommended: row.recommended,
        live: false,
        price_is_a_guess: false,
    }
}

pub(crate) fn curated() -> Vec<CatalogModel> {
    rows().into_iter().map(catalog_model).collect()
}

static OPENROUTER_VOICES: Mutex<Option<(Instant, Vec<CatalogModel>)>> = Mutex::new(None);

/// OpenRouter's other voice models as last read, without asking again.
pub(crate) fn openrouter_voices_kept() -> Vec<CatalogModel> {
    OPENROUTER_VOICES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|(_, models)| models.clone())
        .unwrap_or_default()
}

/// OpenRouter's public list of voice models; no key and nothing of the user goes with it. Blocking.
pub(crate) fn openrouter_voices(again: bool) -> Vec<CatalogModel> {
    if !again {
        if let Some((read, models)) = OPENROUTER_VOICES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            if read.elapsed() < LIST_KEPT_FOR {
                return models.clone();
            }
        }
    }
    let agent = crate::http_agent::build_agent(
        crate::http_agent::config()
            .timeout_global(Some(LIST_TIMEOUT))
            .build(),
    );
    let list: Option<Value> = agent
        .get(endpoint::openrouter(
            "/api/v1/models?output_modalities=speech",
        ))
        .call()
        .ok()
        .and_then(|mut answer| answer.body_mut().read_json().ok());
    let Some(list) = list else {
        return openrouter_voices_kept();
    };
    let models = voices_in(&list);
    *OPENROUTER_VOICES
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), models.clone()));
    models
}

/// The models of the list that read a text for a price per character, with voices to choose from.
/// One that also counts the sound it makes, or anything else, is left out: its price can't be told
/// before the start.
fn voices_in(list: &Value) -> Vec<CatalogModel> {
    let known = rows();
    let amount = |value: &Value| {
        value
            .as_f64()
            .or_else(|| value.as_str()?.parse::<f64>().ok())
            .filter(|usd| usd.is_finite() && *usd >= 0.0)
    };
    list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model["id"].as_str()?.trim();
            let plain = |word: &str| {
                !word.is_empty() && word.len() <= 160 && !word.chars().any(char::is_control)
            };
            if !plain(id)
                || known
                    .iter()
                    .any(|row| row.provider == MediaProviderId::Openrouter && row.id == id)
            {
                return None;
            }
            let usd = amount(&model["pricing"]["prompt"])?;
            if amount(&model["pricing"]["completion"]) != Some(0.0) {
                return None;
            }
            let costs_more = model["pricing"].as_object()?.iter().any(|(name, price)| {
                name != "prompt" && !price.is_null() && amount(price) != Some(0.0)
            });
            if costs_more {
                return None;
            }
            let voices: Vec<SoundVoice> = model["supported_voices"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .filter(|voice| plain(voice))
                .take(400)
                .map(|voice| SoundVoice {
                    id: voice.to_string(),
                    label: voice.to_string(),
                    note: None,
                    sample: None,
                })
                .collect();
            if voices.is_empty() {
                return None;
            }
            let name = model["name"].as_str().filter(|name| plain(name));
            Some(CatalogModel {
                provider: MediaProviderId::Openrouter,
                id: id.to_string(),
                spec: format!("openrouter:{id}"),
                label: format!("{} (OpenRouter)", name.unwrap_or(id)),
                kinds: vec![MediaKind::Audio],
                quality_tier: "Voice".to_string(),
                price_label: if usd == 0.0 {
                    "Free".to_string()
                } else {
                    format!("${:.3} per 1,000 characters", usd * 1000.0)
                },
                included_in_plan: false,
                est_cost_usd: None,
                est_cost_per_sec_usd: None,
                sound: Some(SoundFacts {
                    makes: vec![SoundType::Voice],
                    voices,
                    price: price(SoundPriceUnit::Character, usd),
                    ..SoundFacts::default()
                }),
                notes: "From OpenRouter's list.".to_string(),
                recommended: false,
                live: true,
                price_is_a_guess: false,
            })
        })
        .take(80)
        .collect()
}

/// The model a reference names, or `None` when Ghostex can't make sound with it. Blocking: an
/// OpenRouter voice that is not in the list above is looked up in OpenRouter's.
pub(crate) fn find(model: &ModelRef) -> Option<CatalogModel> {
    let found = |models: Vec<CatalogModel>| {
        models
            .into_iter()
            .find(|row| row.provider == model.provider && row.id == model.model)
    };
    found(curated()).or_else(|| {
        (model.provider == MediaProviderId::Openrouter)
            .then(|| found(openrouter_voices(false)))
            .flatten()
    })
}

pub(crate) fn unknown_words(model: &ModelRef) -> String {
    format!(
        "Ghostex can't make sound with {}. `ghostex media models --kind audio` lists the models it can use.",
        model.to_spec()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_model_says_what_it_costs_and_how_much_it_takes() {
        for model in curated() {
            let facts = model.sound.expect("a sound model has facts");
            let spec = &model.spec;
            assert_eq!(
                ModelRef::parse(spec, None).map(|r| r.to_spec()).as_ref(),
                Some(spec)
            );
            assert_eq!(facts.price.is_none(), model.included_in_plan, "{spec}");
            assert_eq!(model.included_in_plan, model.provider.is_worker(), "{spec}");
            for sound in &facts.makes {
                match sound {
                    SoundType::Voice => assert!(facts.max_characters.is_some(), "{spec}"),
                    _ => assert!(facts.seconds.is_some(), "{spec}"),
                }
            }
        }
    }

    /// A model whose price can't be told before the start must not slip past the user's limits.
    #[test]
    fn openrouters_list_only_brings_voices_with_a_price_per_character() {
        let model = |id: &str, prompt: &str, completion: &str, voices: Value| {
            json!({ "id": id, "name": id, "supported_voices": voices,
                "pricing": { "prompt": prompt, "completion": completion } })
        };
        let mut per_request = model("free/at-first-sight", "0", "0", json!(["x"]));
        per_request["pricing"]["request"] = json!("0.02");
        let mut aura = model("deepgram/aura-2", "0.00003", "0", json!(["thalia"]));
        aura["pricing"]["request"] = json!("0");
        aura["pricing"]["image"] = Value::Null;
        let list = json!({ "data": [
            per_request,
            aura,
            model("google/gemini-2.5-pro-tts", "0.000001", "0.00002", json!(["Kore"])),
            model("some/clone-only", "0.00001", "0", json!([])),
            model("bad/price", "-1", "0", json!(["x"])),
            model("elevenlabs/eleven-v4", "0.00008", "0", json!(["george"])),
        ]});
        let found = voices_in(&list);
        assert_eq!(
            found.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["deepgram/aura-2"]
        );
        let cost = found[0].sound.as_ref().unwrap().estimate_usd(
            SoundType::Voice,
            &"a".repeat(1000),
            None,
        );
        assert!((cost - 0.03).abs() < 1e-9);
    }
}
