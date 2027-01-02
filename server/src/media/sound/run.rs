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
use crate::media::providers::Failure;
use crate::media::runner::{
    bad, execute_and_deliver, read_main_state, save_defaults_on_main, Making,
};
use crate::media::second_model::{self, Limits, PaidTry, SecondModel};
use crate::media::types::{
    about_dollars, CatalogModel, GenerateInput, MediaConfig, MediaGeneration, MediaKind,
    MediaProviderId, ModelRef,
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

/// Whether the user is asked first. One that costs nothing never is, also past the day's limit.
fn needs_ok(limits: &Limits, model: &CatalogModel, usd: f64) -> bool {
    usd > 0.0 && limits.needs_ok(model, usd)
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

/// "a voice", "music".
fn one(sound: SoundType) -> &'static str {
    match sound {
        SoundType::Voice => "a voice",
        SoundType::Effect => "a sound effect",
        SoundType::Music => "music",
    }
}

fn pick_words(sound: SoundType, ask: &Ask, offers: &[CatalogModel]) -> DomainStateError {
    let message = if offers.is_empty() {
        format!(
            "Nothing is set up for {} yet. The user can sign in to Codex, or add an OpenRouter, fal.ai or Google AI Studio key, in Settings > Media Gen.",
            one(sound)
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
            "Pick a model for {} with `--model <provider:model>`, or the one that comes first in Settings > Media Gen:\n{}",
            one(sound),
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
    let spent_today = second_model::spent_in(&main);
    let limits = Limits::of(&config, spent_today);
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
    let mut first_ready = true;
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
            for choice in [main_choice, second_choice].into_iter().flatten() {
                chosen.extend(find(choice.clone()).await.ok().and_then(can));
            }
            // The second one steps in for a first one that isn't ready.
            let is_ready = |model: &CatalogModel| ready.contains(&model.provider);
            first_ready = chosen.first().is_none_or(is_ready);
            if !first_ready && !chosen.get(1).is_some_and(is_ready) {
                chosen.clear();
                first_ready = true;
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
                    cards::ask_default_models(state, project, chat, one(sound), saved, &offers)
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
    if first_ready && !ready.contains(&picked.provider) {
        return Err(bad(format!(
            "{} isn't ready on the computer that keeps your keys. Set it up in Settings > Media Gen, or pick another model.",
            picked.provider.label()
        )));
    }
    if first_ready {
        settle(&picked.label, &facts_of(&picked), &ask, false).map_err(bad)?;
    }

    // 2. What it costs, against the user's limits.
    let usd = price_of(&picked, &ask);
    if first_ready && !input.spend_approved && needs_ok(&limits, &picked, usd) {
        let cheaper = fallback
            .iter()
            .chain(offers.iter())
            .filter(|model| ready.contains(&model.provider) && model.spec != picked.spec)
            .filter(|model| settle(&model.label, &facts_of(model), &ask, true).is_ok())
            .map(|model| (model.clone(), price_of(model, &ask)))
            .filter(|(_, other)| *other + 0.001 < usd)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((project, chat)) = &session else {
            return Err(second_model::needs_yes(format!(
                "{} costs {}. {}",
                picked.maker(),
                about_dollars(usd),
                limits.reason(usd)
            )));
        };
        let decision = cards::ask_spend_approval(
            state,
            project,
            chat,
            MediaKind::Audio,
            &picked,
            usd,
            &limits,
            &ask.text,
            cheaper.as_ref().map(|(model, usd)| (model, *usd)),
        )
        .await
        .map_err(bad)?;
        match decision {
            SpendDecision::Approve => {}
            SpendDecision::SwitchTo(_) => {
                (picked, _) = cheaper.ok_or_else(|| bad("That model is gone."))?;
                fallback = None;
            }
            SpendDecision::Cancel => {
                return Err(bad(
                    "The user said no, so no sound was made and nothing was spent.",
                ))
            }
        }
    }

    // 3. The second one, where it can make the same. One above the limits is asked about first.
    let mut without_fallback = None;
    let second = fallback
        .filter(|model| model.spec != picked.spec && ready.contains(&model.provider))
        .filter(|model| {
            let fits = settle(&model.label, &facts_of(model), &ask, true);
            without_fallback = fits.err();
            without_fallback.is_none()
        })
        .map(|model| {
            let cost = price_of(&model, &ask);
            SecondModel {
                needs_ok: needs_ok(&limits, &model, cost),
                model: reference(&model),
                cost,
                info: model,
            }
        });
    if !first_ready && second.is_none() {
        return Err(bad(format!(
            "{} isn't ready.{}",
            picked.maker(),
            without_fallback.map_or_else(String::new, |why| format!(" {why}"))
        )));
    }

    let exec_params = json!({
        "kind": MediaKind::Audio.id(),
        "prompt": ask.text,
        "soundType": sound,
        "voice": ask.voice,
        "language": ask.language,
        "durationSecs": ask.seconds,
        "primary": picked.spec,
        "secondary": second
            .as_ref()
            .filter(|second| !second.needs_ok)
            .map(|second| second.model.to_spec()),
        "reportFailure": second.is_some(),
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
    execute_and_deliver(
        state,
        exec_params,
        Making {
            kind: MediaKind::Audio,
            first: &picked,
            first_ready,
            second,
            config: &config,
            spent_today,
            session,
            out_path: input.out_path.as_deref(),
        },
    )
    .await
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
    let came_from = text("fallbackFrom");
    let yes_to = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    let report_failure = yes_to("reportFailure");
    let only_within_limits = yes_to("withinLimits");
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
        let known = |model: &ModelRef| {
            let info = models::find(model).ok_or_else(|| bad(models::unknown_words(model)))?;
            let cost = price_of(&info, &ask);
            Ok::<_, DomainStateError>((info, cost))
        };
        // The limits are read again right before a paid second try.
        let within_limits = |info: &CatalogModel, cost: f64| {
            if cost <= 0.0 {
                return Ok(None);
            }
            PaidTry::start_second(info, cost, &store::load_config(&paths), || {
                store::today_spend(&paths)
            })
        };
        // `fallback` is a model nobody picked for this voice.
        let attempt = |info: &CatalogModel,
                       fallback: bool|
         -> Result<(Settled, MadeSound), Failure> {
            let facts = facts_of(info);
            let settled = settle(&info.label, &facts, &ask, fallback).map_err(Failure::unpaid)?;
            let made = make(
                &paths,
                &reference(info),
                &SoundCall {
                    model: &info.id,
                    facts: &facts,
                    sound: ask.sound,
                    text: &ask.text,
                    voice: settled.voice.as_deref(),
                    language: settled.language.as_deref(),
                    seconds: settled.seconds,
                },
            )?;
            Ok((settled, made))
        };

        let (first_info, first_cost) = known(&first)?;
        let mut paid_try = if only_within_limits {
            match within_limits(&first_info, first_cost) {
                Ok(started) => started,
                Err(limits) => return Ok(limits.ask_first("")),
            }
        } else {
            PaidTry::start(&first_info, first_cost)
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

        let mut fail = |error: &str, second: Option<&ModelRef>| {
            item.fallback_from = second.map(ModelRef::to_spec);
            item.error = Some(error.to_string());
            item.completed_at_ms = Some(store::now_ms());
            let _ = store::save_generation(&paths, &item);
            event_hub.broadcast(json!({ "type": "mediaGalleryChanged" }));
        };
        let (used, cost, fallback_from, settled, made) =
            match attempt(&first_info, came_from.is_some()) {
                Ok((settled, made)) => (first_info, first_cost, came_from, settled, made),
                Err(failure) => {
                    let mut why = second_model::count_failed(
                        &paths,
                        paid_try.take(),
                        &first_info,
                        first_cost,
                        failure,
                    );
                    let Some(second) = &second else {
                        if let Some(left_out) = &without_second {
                            why = format!("{why}\n{left_out}");
                        }
                        fail(&why, None);
                        if report_failure {
                            let limits = Limits::of(&config, store::today_spend(&paths));
                            return Ok(limits.ask_first(&why));
                        }
                        return Err(bad(why));
                    };
                    if !keys::provider_ready(&paths, &config, second.provider) {
                        fail(&why, None);
                        return Err(bad(format!(
                            "{} couldn't make it: {why} (the second model, {}, isn't ready).",
                            first.to_spec(),
                            second.to_spec()
                        )));
                    }
                    let (info, cost) = known(second)?;
                    match within_limits(&info, cost) {
                        Ok(started) => paid_try = started,
                        Err(limits) => {
                            fail(&why, None);
                            return Ok(limits.ask_first(&why));
                        }
                    }
                    match attempt(&info, true) {
                        Ok((settled, made)) => {
                            let from = format!("{} ({why})", first.to_spec());
                            (info, cost, Some(from), settled, made)
                        }
                        Err(failure) => {
                            let also = second_model::count_failed(
                                &paths,
                                paid_try.take(),
                                &info,
                                cost,
                                failure,
                            );
                            let error = format!(
                                "{} couldn't make it: {why}; {} couldn't either: {also}",
                                first.to_spec(),
                                second.to_spec()
                            );
                            fail(&error, Some(second));
                            return Err(bad(error));
                        }
                    }
                }
            };

        let facts = facts_of(&used);
        let told_cost = made
            .cost_usd
            .or_else(|| facts.cost_of_seconds(made.seconds?));
        let stored = store::store_output_bytes(
            &paths,
            &config,
            &item.id,
            MediaKind::Audio,
            &made.mime_type,
            &made.bytes,
        )
        .map_err(|error| {
            // It is paid for all the same.
            if used.included_in_plan {
                return bad(error);
            }
            let cost = told_cost.unwrap_or(cost);
            second_model::count_spent(&paths, paid_try.take(), &used, cost);
            bad(format!(
                "The sound was made for {}, but it couldn't be kept: {error}",
                about_dollars(cost)
            ))
        })?;

        item.status = "completed".to_string();
        item.fallback_from = fallback_from;
        item.provider = used.provider;
        item.model = used.id.clone();
        item.voice = settled.voice.as_deref().map(|id| {
            facts
                .voice(id)
                .map_or_else(|| id.to_string(), |voice| voice.label.clone())
        });
        item.included_in_plan = used.included_in_plan;
        item.est_cost_usd = cost;
        item.actual_cost_usd = told_cost;
        item.duration_secs = made.seconds.map(|seconds| seconds.round().max(1.0) as u32);
        item.file_name = Some(stored.file_name);
        item.file_path = Some(stored.file_path.to_string_lossy().into_owned());
        item.mime_type = Some(stored.mime_type);
        item.bytes_len = stored.bytes_len;
        item.completed_at_ms = Some(store::now_ms());
        if let Err(error) = store::save_generation(&paths, &item) {
            if !item.included_in_plan {
                let cost = item.actual_cost_usd.unwrap_or(item.est_cost_usd);
                second_model::count_spent(&paths, paid_try.take(), &used, cost);
            }
            return Err(bad(error));
        }
        drop(paid_try);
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
}
