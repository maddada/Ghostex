//! From "make this sound" to a file in the gallery: which model, whether it can do what is asked,
//! what it costs against the user's limits, and the fallback when it fails.

use std::sync::Arc;

use base64::Engine as _;
use ghostex_gx_protocol::media_sound::{usd_words, SoundFacts, SoundType};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::models;
use crate::domain::DomainStateError;
use crate::media::cards::{self, SpendDecision};
use crate::media::providers::sound::{make, MadeSound, SoundCall};
use crate::media::runner::{bad, execute_and_deliver, read_main_state, save_defaults_on_main};
use crate::media::types::{
    CatalogModel, GenerateInput, MediaConfig, MediaGeneration, MediaKind, MediaProviderId, ModelRef,
};
use crate::media::{keys, store};
use crate::server::AppState;

/// What somebody wants to hear.
#[derive(Clone, Debug)]
struct Ask {
    sound: SoundType,
    text: String,
    voice: Option<String>,
    language: Option<String>,
    seconds: Option<u32>,
}

/// The same in the words of one model.
#[derive(Debug, PartialEq)]
struct Settled {
    voice: Option<String>,
    language: Option<String>,
    seconds: Option<u32>,
}

fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The start of a list, for a message.
fn some_of(names: impl ExactSizeIterator<Item = String>) -> String {
    let all = names.len();
    let mut shown: Vec<String> = names.take(30).collect();
    if all > shown.len() {
        shown.push(format!("and {} more", all - shown.len()));
    }
    shown.join(", ")
}

fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn what(sound: SoundType) -> &'static str {
    match sound {
        SoundType::Voice => "voice",
        SoundType::Effect => "sound effect",
        SoundType::Music => "music",
    }
}

/// Checks `ask` against what the model offers. A fallback takes its own usual voice where it doesn't
/// have the one that was asked for: the names are each provider's own.
fn settle(label: &str, facts: &SoundFacts, ask: &Ask, fallback: bool) -> Result<Settled, String> {
    if !facts.can_make(ask.sound) {
        let made: Vec<&str> = facts.makes.iter().map(|sound| what(*sound)).collect();
        return Err(format!(
            "{label} can't make {}. It makes: {}.",
            what(ask.sound),
            made.join(", ")
        ));
    }
    let length = ask.text.chars().count();
    if let Some(most) = facts.max_characters.filter(|most| length > *most as usize) {
        return Err(format!(
            "{label} takes up to {} characters at once, and this text has {}.",
            thousands(most as usize),
            thousands(length)
        ));
    }
    if ask.sound != SoundType::Voice {
        let range = facts
            .seconds
            .ok_or_else(|| format!("{label} says nothing about its length."))?;
        if let Some(wanted) = ask
            .seconds
            .filter(|wanted| !(range.min..=range.max).contains(wanted))
        {
            return Err(if range.min == range.max {
                format!("{label} always makes {} seconds.", range.min)
            } else {
                format!(
                    "{label} makes {} to {} seconds, not {wanted}.",
                    range.min, range.max
                )
            });
        }
        if ask.voice.is_some() || ask.language.is_some() {
            return Err(
                "A voice and a language can only be picked for a text that is read aloud.".into(),
            );
        }
        return Ok(Settled {
            voice: None,
            language: None,
            seconds: facts.seconds_for(ask.sound, ask.seconds),
        });
    }
    if ask.seconds.is_some() {
        return Err("A voice takes as long as its text, so leave the length out.".into());
    }
    let usual = || facts.voices.first().map(|voice| voice.id.clone());
    let voice = match ask.voice.as_deref() {
        None => usual(),
        Some(wanted) => match facts.voice(wanted) {
            Some(voice) => Some(voice.id.clone()),
            None if fallback => usual(),
            None if facts.voices.is_empty() => {
                return Err(format!(
                    "{label} picks the voice itself. Say in the text how it should sound."
                ))
            }
            None => {
                return Err(format!(
                    "{label} has no voice called `{wanted}`. It has: {}.",
                    some_of(facts.voices.iter().map(|voice| voice.id.clone()))
                ))
            }
        },
    };
    let language = match ask.language.as_deref() {
        None => None,
        Some(_) if facts.languages.is_empty() && fallback => None,
        Some(_) if facts.languages.is_empty() => {
            return Err(format!(
                "{label} hears the language from the text, so leave it out."
            ))
        }
        Some(wanted) => {
            let known = facts.languages.iter().find(|language| {
                language.code.eq_ignore_ascii_case(wanted)
                    || language.label.eq_ignore_ascii_case(wanted)
            });
            Some(
                known
                    .ok_or_else(|| {
                        format!(
                            "{label} doesn't offer the language `{wanted}`. It has: {}.",
                            some_of(facts.languages.iter().map(|language| language.code.clone()))
                        )
                    })?
                    .code
                    .clone(),
            )
        }
    };
    Ok(Settled {
        voice,
        language,
        seconds: None,
    })
}

/// The user's limits and what is spent today.
struct Limits {
    confirm_above: f64,
    daily_cap: f64,
    today: f64,
}

impl Limits {
    fn allow(&self, usd: f64) -> bool {
        usd <= 0.0 || (usd <= self.confirm_above && self.today + usd <= self.daily_cap)
    }
}

/// Whether a fallback may run without asking: what it costs has to be within the limits, or no more
/// than the price the user said yes to.
fn fallback_allowed(limits: &Limits, usd: f64, approved: Option<f64>) -> bool {
    limits.allow(usd) || approved.is_some_and(|yes| usd <= yes)
}

fn facts_of(model: &CatalogModel) -> SoundFacts {
    model.sound.clone().unwrap_or_default()
}

fn price_of(model: &CatalogModel, ask: &Ask) -> f64 {
    facts_of(model).estimate_usd(ask.sound, &ask.text, ask.seconds)
}

async fn find(model: ModelRef) -> Result<CatalogModel, DomainStateError> {
    tokio::task::spawn_blocking(move || {
        models::find(&model).ok_or_else(|| bad(models::unknown_words(&model)))
    })
    .await
    .map_err(|_| bad("Couldn't look the model up."))?
}

fn reference(model: &CatalogModel) -> ModelRef {
    ModelRef::new(model.provider, &model.id)
}

fn pick_words(sound: SoundType, ask: &Ask, offers: &[CatalogModel]) -> DomainStateError {
    let message = if offers.is_empty() {
        format!(
            "Nothing that makes {} is set up yet. Add an OpenRouter, Google AI Studio or fal.ai key in Settings > Media Gen, or turn on Codex there.",
            what(sound)
        )
    } else {
        let lines: Vec<String> = offers
            .iter()
            .take(10)
            .map(|model| {
                let price = if model.included_in_plan {
                    "included in the plan".to_string()
                } else {
                    format!("about {}", usd_words(price_of(model, ask)))
                };
                format!("  - {}  ({price})", model.spec)
            })
            .collect();
        format!(
            "Pick a model for {} with `--model <provider:model>`, or set your usual one in Settings > Media Gen:\n{}",
            what(sound),
            lines.join("\n")
        )
    };
    DomainStateError {
        code: "modelPickRequired",
        message,
    }
}

/// `/api/generateMedia` for sound: settles everything here, then has the main computer make it.
pub(crate) async fn generate(
    state: &Arc<AppState>,
    input: GenerateInput,
    text: String,
) -> Result<Value, DomainStateError> {
    let sound = match clean(input.sound_type.as_deref()) {
        None => SoundType::Voice,
        Some(raw) => SoundType::from_str_id(&raw).ok_or_else(|| {
            bad(format!(
                "Unknown sound `{raw}`. Choose voice, effect or music."
            ))
        })?,
    };
    if !input.input_images.is_empty() || !input.input_images_base64.is_empty() {
        return Err(bad("Sound is made from a text alone, without a picture."));
    }
    let ask = Ask {
        sound,
        text,
        voice: clean(input.voice.as_deref()),
        language: clean(input.language.as_deref()),
        seconds: input.duration_secs,
    };
    let provider = match clean(input.provider.as_deref()) {
        None => None,
        Some(raw) => Some(MediaProviderId::from_str_id(&raw).ok_or_else(|| {
            bad(format!(
                "Unknown provider `{raw}`. Choose openrouter, gemini, fal or codex."
            ))
        })?),
    };

    let main = read_main_state(state).await?;
    if main.pointer("/config/audio").is_none() {
        // It would take the unknown word for a picture and make, and charge for, one.
        let name = main["computerName"].as_str().unwrap_or("The main computer");
        return Err(bad(format!(
            "{name} keeps your Media Gen keys and runs an older Ghostex without sound. Update it, then try again."
        )));
    }
    let config: MediaConfig = serde_json::from_value(main["config"].clone()).unwrap_or_default();
    let limits = Limits {
        confirm_above: config.confirm_above_usd,
        daily_cap: config.daily_cap_usd,
        today: main["todaySpendUsd"].as_f64().unwrap_or(0.0),
    };
    let ready: Vec<MediaProviderId> = main["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["ready"].as_bool() == Some(true))
        .filter_map(|entry| MediaProviderId::from_str_id(entry["id"].as_str()?))
        .collect();
    let mut offers: Vec<CatalogModel> =
        serde_json::from_value::<Vec<CatalogModel>>(main["models"].clone())
            .unwrap_or_else(|_| models::curated())
            .into_iter()
            .filter(|model| {
                ready.contains(&model.provider)
                    && provider.is_none_or(|provider| provider == model.provider)
                    && model
                        .sound
                        .as_ref()
                        .is_some_and(|facts| facts.can_make(sound))
            })
            .collect();
    offers.sort_by_key(|model| !model.recommended);
    let session = clean(input.project_id.as_deref()).zip(clean(input.session_id.as_deref()));

    // 1. The model, and the fallback behind it.
    let usable = |model: Option<&ModelRef>| {
        model
            .filter(|model| ready.contains(&model.provider))
            .cloned()
    };
    let (main_choice, second_choice) = (&config.audio.primary, &config.audio.secondary);
    let can = |model: CatalogModel| facts_of(&model).can_make(sound).then_some(model);
    let explicit = clean(input.model.as_deref());
    let (mut picked, mut fallback): (CatalogModel, Option<CatalogModel>) = if let Some(raw) =
        explicit
    {
        // A provider's bare name stands for its first model that makes this.
        let bare = MediaProviderId::from_str_id(&raw);
        let picked = match bare {
            Some(bare) => offers
                .iter()
                .find(|model| model.provider == bare)
                .cloned()
                .ok_or_else(|| {
                    bad(format!(
                        "{} makes no {}, or is not set up in Settings > Media Gen.",
                        bare.label(),
                        what(sound)
                    ))
                })?,
            None => {
                let model = ModelRef::parse(&raw, provider)
                    .ok_or_else(|| bad(format!("Unknown model `{raw}`. Use `provider:model`.")))?;
                find(model).await?
            }
        };
        let fallback = match usable(second_choice.as_ref()) {
            Some(second) => find(second).await.ok().and_then(can),
            None => None,
        };
        (picked, fallback)
    } else {
        let mut chosen = Vec::new();
        if provider.is_none() && !input.ask {
            for choice in [main_choice, second_choice] {
                if let Some(model) = usable(choice.as_ref()) {
                    chosen.extend(find(model).await.ok().and_then(can));
                }
            }
        }
        let mut chosen = chosen.into_iter();
        match chosen.next() {
            Some(first) => (first, chosen.next()),
            None if provider.is_some() && !input.ask && !offers.is_empty() => {
                (offers[0].clone(), None)
            }
            None => {
                let Some((project, chat)) = session.as_ref().filter(|_| !offers.is_empty()) else {
                    return Err(pick_words(sound, &ask, &offers));
                };
                // A usual model that makes other sounds stays the usual one.
                let saved = main_choice.is_none() && provider.is_none();
                let answer =
                    cards::ask_default_models(state, project, chat, what(sound), saved, &offers)
                        .await
                        .map_err(bad)?;
                let first = find(answer.primary).await?;
                let second = match answer.secondary {
                    Some(second) => find(second).await.ok().and_then(can),
                    None => None,
                };
                if saved {
                    save_defaults_on_main(
                        state,
                        MediaKind::Audio,
                        &reference(&first),
                        second.as_ref().map(reference).as_ref(),
                        None,
                    )
                    .await;
                }
                (first, second)
            }
        }
    };
    if !ready.contains(&picked.provider) {
        return Err(bad(format!(
            "{} is not set up yet. Add it in Settings > Media Gen, or pick another model.",
            picked.provider.label()
        )));
    }
    settle(&picked.label, &facts_of(&picked), &ask, false).map_err(bad)?;

    // 2. What it costs, against the user's limits.
    let usd = price_of(&picked, &ask);
    let mut approved = input.spend_approved.then_some(usd);
    if approved.is_none() && !limits.allow(usd) {
        let cheaper = fallback
            .iter()
            .chain(offers.iter())
            .filter(|model| ready.contains(&model.provider) && model.spec != picked.spec)
            .filter(|model| settle(&model.label, &facts_of(model), &ask, true).is_ok())
            .map(|model| (model.clone(), price_of(model, &ask)))
            .filter(|(_, other)| *other + 0.001 < usd)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((project, chat)) = &session else {
            return Err(DomainStateError {
                code: "spendApprovalRequired",
                message: format!(
                    "{} would cost about {} for this. You asked to be asked above {}, and {} of {} are spent today.",
                    picked.label,
                    usd_words(usd),
                    usd_words(limits.confirm_above),
                    usd_words(limits.today),
                    usd_words(limits.daily_cap)
                ),
            });
        };
        let decision = cards::ask_spend_approval(
            state,
            project,
            chat,
            what(sound),
            &picked,
            usd,
            limits.today,
            limits.daily_cap,
            &ask.text,
            cheaper.as_ref().map(|(model, usd)| (model, *usd)),
        )
        .await
        .map_err(bad)?;
        match decision {
            SpendDecision::Approve => approved = Some(usd),
            SpendDecision::SwitchTo(_) => {
                let (model, usd) = cheaper.ok_or_else(|| bad("That model is gone."))?;
                approved = Some(usd);
                picked = model;
                fallback = None;
            }
            SpendDecision::Cancel => return Err(bad("Not made: you said no to the price.")),
        }
    }

    let mut without_fallback = None;
    let fallback = fallback.filter(|model| {
        if model.spec == picked.spec {
            return false;
        }
        if let Err(why) = settle(&model.label, &facts_of(model), &ask, true) {
            without_fallback = Some(why);
            return false;
        }
        let usd = price_of(model, &ask);
        if fallback_allowed(&limits, usd, approved) {
            return true;
        }
        without_fallback = Some(format!(
            "The fallback {} was left out: at about {} it needs your yes.",
            model.label,
            usd_words(usd)
        ));
        false
    });

    let exec_params = json!({
        "kind": MediaKind::Audio.id(),
        "prompt": ask.text,
        "soundType": sound,
        "voice": ask.voice,
        "language": ask.language,
        "durationSecs": ask.seconds,
        "primary": picked.spec,
        "secondary": fallback.map(|model| model.spec),
        "withoutSecondary": without_fallback,
        "originComputer": input
            .origin_computer
            .clone()
            .unwrap_or_else(crate::connected_computers::this_computer_name),
        "originServerId": input
            .origin_server_id
            .clone()
            .unwrap_or_else(|| state.metadata.server_id.clone()),
        "projectId": input.project_id,
        "sessionId": input.session_id,
        "includeFileBytes": input.out_path.is_some(),
    });
    execute_and_deliver(state, exec_params, input.out_path.as_deref()).await
}

/// Makes a settled sound on THIS computer, the main one. What another computer asks for is checked
/// against the model again here, so only a model's own voices ever reach a provider.
pub(crate) async fn execute_on_main(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| clean(params.get(key).and_then(Value::as_str));
    let ask = Ask {
        sound: text("soundType")
            .and_then(|raw| SoundType::from_str_id(&raw))
            .ok_or_else(|| bad("Missing what kind of sound to make."))?,
        text: text("prompt").ok_or_else(|| bad("Missing prompt."))?,
        voice: text("voice"),
        language: text("language"),
        seconds: params
            .get("durationSecs")
            .and_then(Value::as_u64)
            .and_then(|seconds| u32::try_from(seconds).ok()),
    };
    let model = |key: &str| text(key).and_then(|raw| ModelRef::parse(&raw, None));
    let first = model("primary").ok_or_else(|| bad("Missing primary model."))?;
    let second = model("secondary").filter(|second| second != &first);
    let without_second = text("withoutSecondary");
    let origin_computer =
        text("originComputer").unwrap_or_else(crate::connected_computers::this_computer_name);
    let origin_server_id =
        text("originServerId").unwrap_or_else(|| state.metadata.server_id.clone());
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    let with_bytes = params.get("includeFileBytes").and_then(Value::as_bool) == Some(true);
    let paths = state.paths.clone();
    let event_hub = state.event_hub.clone();

    tokio::task::spawn_blocking(move || {
        let config = store::load_config(&paths);
        let attempt = |model: &ModelRef,
                       fallback: bool|
         -> Result<(SoundFacts, Settled, MadeSound), String> {
            let found = models::find(model).ok_or_else(|| models::unknown_words(model))?;
            let facts = facts_of(&found);
            let settled = settle(&found.label, &facts, &ask, fallback)?;
            let made = make(
                &paths,
                model,
                &SoundCall {
                    model: &model.model,
                    facts: &facts,
                    sound: ask.sound,
                    text: &ask.text,
                    voice: settled.voice.as_deref(),
                    language: settled.language.as_deref(),
                    seconds: settled.seconds,
                },
            )?;
            Ok((facts, settled, made))
        };

        let mut item = MediaGeneration {
            id: format!("mg-{}", &Uuid::new_v4().simple().to_string()[..12]),
            kind: MediaKind::Audio,
            prompt: ask.text.clone(),
            provider: first.provider,
            model: first.model.clone(),
            fallback_from: None,
            status: "failed".to_string(),
            error: None,
            file_name: None,
            file_path: None,
            mime_type: None,
            has_thumb: false,
            bytes_len: 0,
            width: None,
            height: None,
            duration_secs: None,
            resolution: None,
            sound_type: Some(ask.sound),
            voice: None,
            est_cost_usd: 0.0,
            actual_cost_usd: None,
            included_in_plan: first.provider.is_worker(),
            origin_computer,
            origin_server_id,
            project_id,
            session_id,
            created_at_ms: store::now_ms(),
            completed_at_ms: None,
        };

        let mut outcome = attempt(&first, false).map(|made| (first.clone(), made));
        if let (Err(why), Some(second)) = (&outcome, &second) {
            let why = why.clone();
            if keys::provider_ready(&paths, &config, second.provider) {
                item.fallback_from = Some(format!("{} ({why})", first.to_spec()));
                outcome = attempt(second, true)
                    .map(|made| (second.clone(), made))
                    .map_err(|also| {
                        format!(
                            "{why}\nThe fallback {} failed too: {also}",
                            second.to_spec()
                        )
                    });
            }
        } else if let (Err(why), Some(left_out)) = (&mut outcome, &without_second) {
            why.push('\n');
            why.push_str(left_out);
        }

        let stored = outcome.and_then(|(model, (facts, settled, made))| {
            let stored = store::store_output_bytes(
                &paths,
                &config,
                &item.id,
                MediaKind::Audio,
                &made.mime_type,
                &made.bytes,
            )?;
            Ok((model, facts, settled, made, stored))
        });
        item.completed_at_ms = Some(store::now_ms());
        let (model, facts, settled, made, stored) = match stored {
            Ok(stored) => stored,
            Err(why) => {
                item.fallback_from = second.map(|second| second.to_spec());
                item.error = Some(why.clone());
                let _ = store::save_generation(&paths, &item);
                event_hub.broadcast(json!({ "type": "mediaGalleryChanged" }));
                return Err(bad(why));
            }
        };

        item.status = "completed".to_string();
        item.provider = model.provider;
        item.model = model.model;
        item.voice = settled.voice.as_deref().map(|id| {
            facts
                .voice(id)
                .map_or_else(|| id.to_string(), |voice| voice.label.clone())
        });
        item.included_in_plan = facts.price.is_none();
        item.est_cost_usd = facts.estimate_usd(ask.sound, &ask.text, ask.seconds);
        item.actual_cost_usd = made
            .cost_usd
            .or_else(|| facts.cost_of_seconds(made.seconds?));
        item.duration_secs = made.seconds.map(|seconds| seconds.round().max(1.0) as u32);
        item.file_name = Some(stored.file_name);
        item.file_path = Some(stored.file_path.to_string_lossy().into_owned());
        item.mime_type = Some(stored.mime_type);
        item.bytes_len = stored.bytes_len;
        store::save_generation(&paths, &item).map_err(bad)?;
        event_hub.broadcast(json!({ "type": "mediaGalleryChanged", "id": item.id }));

        let mut answer = json!({
            "item": item,
            "todaySpendUsd": store::today_spend_usd(&paths),
            "dailyCapUsd": config.daily_cap_usd,
        });
        if with_bytes {
            answer["fileDataBase64"] =
                json!(base64::engine::general_purpose::STANDARD.encode(&made.bytes));
        }
        Ok(answer)
    })
    .await
    .map_err(|_| bad("Making the sound stopped unexpectedly."))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(sound: SoundType, text: &str) -> Ask {
        Ask {
            sound,
            text: text.to_string(),
            voice: None,
            language: None,
            seconds: None,
        }
    }

    fn facts(spec: &str) -> SoundFacts {
        facts_of(&models::find(&ModelRef::parse(spec, None).unwrap()).unwrap())
    }

    /// A voice id that is not on the list may be one made from somebody's recording.
    #[test]
    fn only_a_models_own_voices_get_through() {
        let facts = facts("fal:elevenlabs/tts/eleven-v4");
        let mut ask = ask(SoundType::Voice, "Hello");
        ask.voice = Some("george".into());
        assert_eq!(
            settle("X", &facts, &ask, false).unwrap().voice.as_deref(),
            Some("George")
        );
        ask.voice = Some("JBFqnCBsd6RMkjVDRZzb".into());
        assert!(settle("X", &facts, &ask, false).is_err());
        assert_eq!(
            settle("X", &facts, &ask, true).unwrap().voice.as_deref(),
            Some("George")
        );
    }

    #[test]
    fn a_model_is_only_asked_for_what_it_makes() {
        let effects = facts("fal:fal-ai/elevenlabs/sound-effects/v2");
        assert!(settle("X", &effects, &ask(SoundType::Voice, "Hi"), true).is_err());
        assert!(settle(
            "X",
            &effects,
            &ask(SoundType::Effect, &"a".repeat(451)),
            true
        )
        .is_err());
        let mut long = ask(SoundType::Effect, "Rain");
        assert_eq!(
            settle("X", &effects, &long, false).unwrap().seconds,
            Some(5)
        );
        long.seconds = Some(23);
        assert!(settle("X", &effects, &long, true).is_err());
    }

    #[test]
    fn a_fallback_never_costs_more_than_the_user_allowed() {
        let limits = Limits {
            confirm_above: 0.25,
            daily_cap: 5.0,
            today: 4.9,
        };
        assert!(fallback_allowed(&limits, 0.0, None));
        assert!(fallback_allowed(&limits, 0.05, None));
        // Under the price to ask at, but past the day's limit.
        assert!(!fallback_allowed(&limits, 0.20, None));
        assert!(!fallback_allowed(&limits, 0.60, None));
        assert!(!fallback_allowed(&limits, 0.60, Some(0.40)));
        assert!(fallback_allowed(&limits, 0.60, Some(0.60)));
    }
}
