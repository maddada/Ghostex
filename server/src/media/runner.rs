//! Core Media Gen orchestration: config/key operations, interactive model & spend cards,
//! the second model when the first fails (`second_model.rs`), main-computer execution, gallery
//! storage, and local `--out` delivery.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

use super::cards::{self, SpendDecision};
use super::catalog;
use super::keys;
use super::main_computer::forward::{call_main_if_remote, ForwardTarget};
use super::providers::{self, ProviderCallParams};
use super::second_model::{self, Limits, PaidTry, SecondModel};
use super::sound;
use super::store;
use super::types::{
    about_dollars, CatalogModel, GenerateInput, InlineImage, MediaConfig, MediaGeneration,
    MediaKind, MediaProviderId, ModelRef,
};

const REMOTE_CONFIG_TIMEOUT: Duration = Duration::from_secs(30);
const REMOTE_KEY_TIMEOUT: Duration = Duration::from_secs(90);
const REMOTE_GENERATE_TIMEOUT: Duration = Duration::from_secs(14 * 60);

pub(super) fn bad(msg: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(msg)
}

/// Reads the full Media Gen snapshot on THIS computer (called locally when main, or via `mediaRemote`).
pub(crate) fn local_read_state(paths: &GxserverPaths) -> Value {
    let config = store::load_config(paths);
    let providers = keys::provider_status_list(paths, &config);
    let models = catalog::list_models(paths, &config, None, None, false, false);
    let spend = store::spend_by_provider(paths);
    let today_spend = store::today_spend(paths);
    let total_items = store::total_count(paths);
    let of = |read: fn(&store::Spend) -> f64| -> Value {
        spend
            .iter()
            .map(|(provider, spend)| (provider.clone(), json!(read(spend))))
            .collect::<Map<_, _>>()
            .into()
    };
    let effective_dir = store::effective_files_dir(paths, &config)
        .to_string_lossy()
        .into_owned();
    let mut state = json!({
        "config": config,
        "providers": providers,
        "models": models,
        "todayByProvider": of(|spend| spend.today),
        "monthByProvider": of(|spend| spend.month),
        "totalCount": total_items,
        "madeCount": store::made_count(paths),
        "effectiveOutputDir": effective_dir,
        "computerName": crate::connected_computers::this_computer_name(),
    });
    if let (Some(state), Value::Object(spent)) = (
        state.as_object_mut(),
        second_model::spent_answer(today_spend),
    ) {
        state.extend(spent);
    }
    state
}

/// What gives Settings > Media Gen its shape, with the names [`local_read_state`] uses: which
/// services and plans are there, what was chosen, and whether something was made.
pub(super) fn local_read_shape(paths: &GxserverPaths) -> Value {
    let config = store::load_config(paths);
    json!({
        "providers": keys::saved_list(paths, &config),
        "config": config,
        "totalCount": store::total_count(paths),
        "madeCount": store::made_count(paths),
    })
}

/// [`local_read_state`] for `params`: with `checkSignIn` each plan's `signedIn` too, from its own
/// CLI's login, the one its pictures are made with. That asks the CLI, which takes seconds, so
/// only the Settings page wants it, after it has drawn the rest. Left out when the CLI can't say.
pub(crate) fn local_read_state_for(paths: &GxserverPaths, params: &Map<String, Value>) -> Value {
    let mut state = local_read_state(paths);
    if params.get("checkSignIn").and_then(Value::as_bool) != Some(true) {
        return state;
    }
    let home = paths.home_dir.as_path();
    std::thread::scope(|scope| {
        let checks: Vec<_> = state["providers"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|p| p["mode"] == "worker" && p["ready"] == true)
            .map(|provider| {
                scope.spawn(move || {
                    let id = provider["id"].as_str().unwrap_or_default();
                    if let Some(signed_in) = crate::agent_sign_in::chat_signed_in(home, id) {
                        provider["signedIn"] = json!(signed_in);
                    }
                })
            })
            .collect();
        for check in checks {
            let _ = check.join();
        }
    });
    state
}

/// Saves or removes one direct API provider key on THIS computer, validating it via a free endpoint.
pub(crate) fn local_set_key(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
    allow_reference: bool,
) -> Result<Value, DomainStateError> {
    let provider_str = params
        .get("provider")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("Missing provider name (openrouter, gemini, or fal)."))?;
    let provider = MediaProviderId::from_str_id(provider_str)
        .filter(|p| p.is_direct_api())
        .ok_or_else(|| {
            bad(format!(
                "Unsupported API key provider `{provider_str}`. Expected openrouter, gemini, or fal."
            ))
        })?;

    if params.get("remove").and_then(Value::as_bool) == Some(true) {
        keys::delete_key(paths, provider).map_err(bad)?;
        return Ok(json!({
            "saved": false,
            "removed": true,
            "provider": provider.id(),
            "detail": format!("Removed {} API key.", provider.label()),
        }));
    }

    let raw = params
        .get("apiKey")
        .or_else(|| params.get("key"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("Paste an API key or 1Password op:// reference first."))?;

    let skip_test = params
        .get("skipTest")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if let Some(ref_result) = crate::secret_providers::typed_reference(paths, raw) {
        if !allow_reference {
            return Err(DomainStateError {
                code: "forbidden",
                message: "1Password references can only be saved directly from an owner device."
                    .to_string(),
            });
        }
        let reference = ref_result.map_err(bad)?;
        let resolved = crate::secret_providers::resolve(paths, &reference).map_err(bad)?;
        let info = if skip_test {
            keys::KeyCheckInfo {
                detail: format!("1Password reference saved ({})", reference.reference),
                ..Default::default()
            }
        } else {
            keys::test_api_key(provider, &resolved).map_err(bad)?
        };
        keys::write_key_reference(paths, provider, &reference).map_err(bad)?;
        return Ok(json!({
            "saved": true,
            "provider": provider.id(),
            "reference": reference.reference,
            "detail": info.detail,
            "limitRemainingUsd": info.limit_remaining_usd,
        }));
    }

    let info = if skip_test {
        keys::KeyCheckInfo {
            detail: format!("{} API key saved.", provider.label()),
            ..Default::default()
        }
    } else {
        keys::test_api_key(provider, raw).map_err(bad)?
    };
    keys::write_key(paths, provider, raw).map_err(bad)?;
    Ok(json!({
        "saved": true,
        "provider": provider.id(),
        "detail": info.detail,
        "limitRemainingUsd": info.limit_remaining_usd,
    }))
}

fn parse_optional_model_patch(val: &Value) -> Result<Option<ModelRef>, DomainStateError> {
    if val.is_null() {
        return Ok(None);
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        return ModelRef::parse(trimmed, None)
            .map(Some)
            .ok_or_else(|| bad(format!("Invalid model `{trimmed}`. Use `provider:model`.")));
    }
    if let Some(obj) = val.as_object() {
        let prov_str = obj
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let model_str = obj
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if prov_str.is_empty() && model_str.is_empty() {
            return Ok(None);
        }
        let provider = MediaProviderId::from_str_id(prov_str)
            .ok_or_else(|| bad(format!("Unknown provider `{prov_str}`.")))?;
        if model_str.is_empty() {
            return Err(bad("Model id cannot be empty."));
        }
        return Ok(Some(ModelRef::new(provider, model_str)));
    }
    Err(bad("Invalid model value."))
}

/// Updates Media Gen config on THIS computer (defaults, spend caps, worker toggles, output dir).
pub(crate) fn local_set_config(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let mut cfg = store::load_config(paths);
    let video_before = cfg.video.primary.clone();
    let sounds_before = [&cfg.audio.primary, &cfg.audio.secondary]
        .into_iter()
        .flatten()
        .cloned()
        .collect::<Vec<_>>();

    // Shorthand per-kind update: `{ kind: "image", primary: "...", secondary: "..." }`
    if let Some(kind_str) = params.get("kind").and_then(Value::as_str) {
        let kind = MediaKind::from_str_id(kind_str)
            .ok_or_else(|| bad(format!("Unknown media kind `{kind_str}`.")))?;
        if let Some(v) = params.get("primary") {
            cfg.choice_mut(kind).primary = parse_optional_model_patch(v)?;
        }
        if let Some(v) = params.get("secondary") {
            cfg.choice_mut(kind).secondary = parse_optional_model_patch(v)?;
        }
    }

    // Structured per-kind objects: `{ image: { primary, secondary }, edit: ..., video: ... }`
    for (key, kind) in [
        ("image", MediaKind::Image),
        ("edit", MediaKind::Edit),
        ("video", MediaKind::Video),
        ("audio", MediaKind::Audio),
    ] {
        if let Some(obj) = params.get(key).and_then(Value::as_object) {
            if let Some(v) = obj.get("primary") {
                cfg.choice_mut(kind).primary = parse_optional_model_patch(v)?;
            }
            if let Some(v) = obj.get("secondary") {
                cfg.choice_mut(kind).secondary = parse_optional_model_patch(v)?;
            }
        }
    }

    // Each way to name a sound model has another price and other fields, so one Ghostex doesn't know
    // would only fail later, when somebody waits for the sound.
    for model in [&cfg.audio.primary, &cfg.audio.secondary]
        .into_iter()
        .flatten()
        .filter(|model| !sounds_before.contains(model))
    {
        if sound::models::find(model).is_none() {
            return Err(bad(sound::models::unknown_words(model)));
        }
    }

    if let Some(v) = params.get("videoAskBeforePick").and_then(Value::as_bool) {
        cfg.video_ask_before_pick = v;
    } else if cfg.video.primary.is_some() && cfg.video.primary != video_before {
        // A video model that was just picked is used, instead of asking each time.
        cfg.video_ask_before_pick = false;
    }
    if let Some(v) = params.get("antigravityEnabled").and_then(Value::as_bool) {
        cfg.antigravity_enabled = v;
    }
    if let Some(v) = params.get("codexEnabled").and_then(Value::as_bool) {
        cfg.codex_enabled = v;
    }
    if let Some(v) = params.get("confirmAboveUsd").and_then(Value::as_f64) {
        if !v.is_finite() || v < 0.0 || v > 1000.0 {
            return Err(bad("Type an amount between $0 and $1000."));
        }
        cfg.confirm_above_usd = (v * 100.0).round() / 100.0;
    }
    if let Some(v) = params.get("dailyCapUsd").and_then(Value::as_f64) {
        if !v.is_finite() || v < 0.0 || v > 10000.0 {
            return Err(bad("Type an amount between $0 and $10,000."));
        }
        cfg.daily_cap_usd = (v * 100.0).round() / 100.0;
    }
    if let Some(v) = params.get("outputDir") {
        if v.is_null() {
            cfg.output_dir = None;
        } else if let Some(s) = v.as_str() {
            let trimmed = s.trim();
            cfg.output_dir = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
    }

    store::save_config(paths, &cfg).map_err(bad)?;
    Ok(json!({
        "config": cfg,
        "effectiveOutputDir": store::effective_files_dir(paths, &cfg).to_string_lossy().into_owned(),
    }))
}

/// Saves default model choice back to the main computer (locally or via `/api/mediaRemote`).
pub(super) async fn save_defaults_on_main(
    state: &AppState,
    kind: MediaKind,
    primary: &ModelRef,
    secondary: Option<&ModelRef>,
    video_ask_before_pick: Option<bool>,
) {
    let mut patch = Map::new();
    patch.insert("kind".into(), json!(kind.id()));
    patch.insert("primary".into(), json!(primary.to_spec()));
    if let Some(sec) = secondary {
        patch.insert("secondary".into(), json!(sec.to_spec()));
    } else {
        patch.insert("secondary".into(), Value::Null);
    }
    if let Some(ask) = video_ask_before_pick {
        patch.insert("videoAskBeforePick".into(), json!(ask));
    }

    match call_main_if_remote(
        state,
        "setConfig",
        Value::Object(patch.clone()),
        REMOTE_CONFIG_TIMEOUT,
    )
    .await
    {
        Ok(ForwardTarget::Remote(_)) => {
            state
                .event_hub
                .broadcast(json!({ "type": "mediaGenChanged" }));
        }
        Ok(ForwardTarget::Local) => {
            let paths = state.paths.clone();
            let _ = tokio::task::spawn_blocking(move || local_set_config(&paths, &patch)).await;
            state
                .event_hub
                .broadcast(json!({ "type": "mediaGenChanged" }));
        }
        Err(_) => {}
    }
}

/// The setup on the main computer, as [`local_read_state`] tells it.
pub(super) async fn read_main_state(state: &AppState) -> Result<Value, DomainStateError> {
    // An older Ghostex can't read a list with sound in it, so the main computer leaves it out unless
    // it is asked for.
    let params = json!({ "audio": true });
    match call_main_if_remote(state, "readState", params, REMOTE_CONFIG_TIMEOUT).await? {
        ForwardTarget::Remote(val) => Ok(val),
        ForwardTarget::Local => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || local_read_state(&paths))
                .await
                .map_err(|_| bad("Failed reading Media Gen state."))
        }
    }
}

/// Full generation orchestration called by `/api/generateMedia` (CLI, Desktop UI, Web UI, Phone).
pub(crate) async fn run_generate(
    state: &Arc<AppState>,
    mut input: GenerateInput,
) -> Result<Value, DomainStateError> {
    let prompt = input.prompt.trim().to_string();
    if prompt.is_empty() {
        return Err(bad("Provide a prompt describing what to generate."));
    }
    let kind = input.kind.unwrap_or_else(|| {
        if !input.input_images.is_empty() || !input.input_images_base64.is_empty() {
            MediaKind::Edit
        } else {
            MediaKind::Image
        }
    });
    if kind == MediaKind::Audio {
        return sound::run::generate(state, input, prompt).await;
    }
    if kind == MediaKind::Edit
        && input.input_images.is_empty()
        && input.input_images_base64.is_empty()
    {
        return Err(bad(
            "Image editing needs at least one input image (`--image <path>`).",
        ));
    }

    let provider_filter = match input
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(MediaProviderId::from_str_id(raw).ok_or_else(|| {
            bad(format!(
                "Unknown provider `{raw}`. Choose openrouter, gemini, fal, antigravity, or codex."
            ))
        })?),
        None => None,
    };

    // 1. Read current state & ready models from the Main Computer.
    let main_state = read_main_state(state).await?;

    let config: MediaConfig =
        serde_json::from_value(main_state["config"].clone()).unwrap_or_default();
    let today_spend = second_model::spent_in(&main_state);

    let ready_providers: Vec<MediaProviderId> = main_state["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p.get("ready").and_then(Value::as_bool) == Some(true))
        .filter_map(|p| {
            p.get("id")
                .and_then(Value::as_str)
                .and_then(MediaProviderId::from_str_id)
        })
        .collect();

    let all_models: Vec<CatalogModel> = serde_json::from_value(main_state["models"].clone())
        .unwrap_or_else(|_| catalog::curated_models());

    let ready_models_for_kind: Vec<CatalogModel> = all_models
        .iter()
        .filter(|m| {
            m.kinds.contains(&kind)
                && ready_providers.contains(&m.provider)
                && provider_filter.is_none_or(|pf| m.provider == pf)
        })
        .cloned()
        .collect();

    let session_ctx = match (
        input
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        input
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        (Some(p), Some(s)) => Some((p.to_string(), s.to_string())),
        _ => None,
    };

    let duration_secs = if kind == MediaKind::Video {
        Some(input.duration_secs.unwrap_or(5).clamp(2, 20))
    } else {
        None
    };
    let resolution = if kind == MediaKind::Video {
        Some(
            input
                .resolution
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("720p")
                .to_string(),
        )
    } else {
        None
    };

    // 2. Resolve (primary, secondary) model pair — prompting interactively if unset or video-ask.
    let mut price_already_confirmed = input.spend_approved;
    let (mut primary, mut secondary): (ModelRef, Option<ModelRef>) = if let Some(explicit_raw) =
        input
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let parsed = ModelRef::parse(explicit_raw, provider_filter).ok_or_else(|| {
                bad(format!(
                    "Couldn't parse model `{explicit_raw}`. Use `provider:model`, e.g. `openrouter:google/gemini-3.1-flash-image-preview` or `fal:fal-ai/flux/schnell`."
                ))
            })?;
        let sec = config
            .choice(kind)
            .secondary
            .clone()
            .filter(|s| s != &parsed);
        (parsed, sec)
    } else if kind == MediaKind::Video
        && (input.ask
            || config.video_ask_before_pick
            || config.video.primary.is_none()
            || provider_filter.is_some())
    {
        // Video varies wildly in cost & quality across OpenRouter / fal.ai / Google AI Studio:
        // ask the user with real model options & prices!
        if let Some((ref pid, ref sid)) = session_ctx {
            let picked = cards::ask_video_model(
                state,
                pid,
                sid,
                &prompt,
                duration_secs.unwrap_or(5),
                resolution.as_deref().unwrap_or("720p"),
                &ready_models_for_kind,
                today_spend,
                config.daily_cap_usd,
            )
            .await
            .map_err(bad)?;
            if picked.save_as_default {
                save_defaults_on_main(
                    state,
                    MediaKind::Video,
                    &picked.model,
                    config.video.secondary.as_ref(),
                    Some(false),
                )
                .await;
            }
            price_already_confirmed = true;
            let sec = config
                .video
                .secondary
                .clone()
                .filter(|s| s != &picked.model);
            (picked.model, sec)
        } else {
            // Non-session CLI/API call: refuse to blindly guess a video model; print options!
            return Err(format_video_options_error(
                &ready_models_for_kind,
                duration_secs.unwrap_or(5),
                resolution.as_deref().unwrap_or("720p"),
            ));
        }
    } else if input.ask || config.choice(kind).primary.is_none() || provider_filter.is_some() {
        // Unset default (or caller passed `--ask` or `--provider` without `--model`):
        // ask the user to pick Main & Secondary (or write what they want) and save as default!
        if let Some((ref pid, ref sid)) = session_ctx {
            let picked = cards::ask_default_models(
                state,
                pid,
                sid,
                &format!("a {}", kind.noun()),
                true,
                &ready_models_for_kind,
            )
            .await
            .map_err(bad)?;
            if provider_filter.is_none() {
                save_defaults_on_main(
                    state,
                    kind,
                    &picked.primary,
                    picked.secondary.as_ref(),
                    None,
                )
                .await;
            }
            (picked.primary, picked.secondary)
        } else if let Some(first) = ready_models_for_kind
            .iter()
            .find(|m| m.recommended)
            .or_else(|| ready_models_for_kind.first())
            .filter(|_| provider_filter.is_some())
        {
            (ModelRef::new(first.provider, &first.id), None)
        } else {
            return Err(format_unset_defaults_error(kind, &ready_models_for_kind));
        }
    } else {
        let saved = config.choice(kind);
        let p = saved
            .primary
            .clone()
            .ok_or_else(|| format_unset_defaults_error(kind, &ready_models_for_kind))?;
        let sec = saved.secondary.clone().filter(|s| s != &p);
        (p, sec)
    };

    let cost_of =
        |model: &CatalogModel| model.estimate_cost_usd(kind, duration_secs, resolution.as_deref());
    // The computer that makes it may know a price this one doesn't.
    let info_of = |model: &ModelRef| {
        all_models
            .iter()
            .find(|known| known.provider == model.provider && known.id == model.model)
            .cloned()
            .map(|mut known| {
                // An older Ghostex there doesn't say that it guessed.
                known.price_is_a_guess |= known.live && !known.price_label.contains('$');
                known
            })
            .unwrap_or_else(|| catalog::lookup_or_synthesize(model, kind))
    };
    let first_info = info_of(&primary);
    // Then the second one steps in right away, if there is one.
    let first_not_ready = !ready_providers.contains(&primary.provider);
    if first_not_ready
        && !secondary
            .as_ref()
            .is_some_and(|s| ready_providers.contains(&s.provider))
    {
        return Err(bad(format!(
            "{} isn't ready on the computer that keeps your keys. Set it up in Settings > Media Gen, or pick another model.",
            primary.provider.label()
        )));
    }

    // 3. The user's two limits: what one may cost, and what a day may cost.
    let limits = Limits::of(&config, today_spend);
    let est_cost = cost_of(&first_info);
    if !first_not_ready && !price_already_confirmed && limits.needs_ok(&first_info, est_cost) {
        let cheaper_alt: Option<(CatalogModel, f64)> = secondary
            .as_ref()
            .filter(|s| ready_providers.contains(&s.provider))
            .map(info_of)
            .or_else(|| {
                ready_models_for_kind
                    .iter()
                    .filter(|m| m.spec != primary.to_spec())
                    .min_by(|a, b| cost_of(a).total_cmp(&cost_of(b)))
                    .cloned()
            })
            .and_then(|alt| {
                let c = cost_of(&alt);
                (!alt.price_is_a_guess && c + 0.001 < est_cost).then_some((alt, c))
            });

        if let Some((ref pid, ref sid)) = session_ctx {
            let decision = cards::ask_spend_approval(
                state,
                pid,
                sid,
                kind,
                &first_info,
                est_cost,
                &limits,
                &prompt,
                cheaper_alt.as_ref().map(|(m, c)| (m, *c)),
            )
            .await
            .map_err(bad)?;
            match decision {
                SpendDecision::Approve => {}
                SpendDecision::SwitchTo(alt_ref) => {
                    primary = alt_ref;
                    secondary = None;
                }
                SpendDecision::Cancel => {
                    return Err(bad(format!(
                        "The user said no, so no {} was made and nothing was spent.",
                        kind.noun()
                    )));
                }
            }
        } else {
            return Err(second_model::needs_yes(format!(
                "{} costs {}. {}",
                first_info.maker(),
                about_dollars(est_cost),
                limits.reason(est_cost)
            )));
        }
    }

    // If the first one fails, the computer that makes it starts the second one or answers that the
    // user has to be asked. One that already needs their yes isn't even sent along: an older
    // Ghostex there would start it at any price.
    let second_to_offer = secondary
        .clone()
        .filter(|s| ready_providers.contains(&s.provider))
        .map(|second| {
            let info = info_of(&second);
            let cost = cost_of(&info);
            SecondModel {
                needs_ok: limits.second_needs_ok(&info, cost),
                model: second,
                info,
                cost,
            }
        });
    if second_to_offer
        .as_ref()
        .is_some_and(|second| second.needs_ok)
    {
        secondary = None;
    }

    // 4. Load local input images into inline base64 (so forwarding to main computer works seamlessly).
    let mut inline_inputs = std::mem::take(&mut input.input_images_base64);
    if !input.input_images.is_empty() {
        let local_paths = input.input_images.clone();
        let loaded =
            tokio::task::spawn_blocking(move || providers::load_inline_images(&local_paths))
                .await
                .map_err(|_| bad("Failed reading input images."))?
                .map_err(bad)?;
        inline_inputs.extend(loaded);
    }

    let origin_computer = input
        .origin_computer
        .clone()
        .unwrap_or_else(crate::connected_computers::this_computer_name);
    let origin_server_id = input
        .origin_server_id
        .clone()
        .unwrap_or_else(|| state.metadata.server_id.clone());

    let exec_params = json!({
        "kind": kind.id(),
        "prompt": prompt,
        "primary": primary.to_spec(),
        "secondary": secondary.as_ref().map(ModelRef::to_spec),
        "reportFailure": second_to_offer.is_some(),
        "size": input.size,
        "aspect": input.aspect,
        "durationSecs": duration_secs,
        "resolution": resolution,
        "inputImagesBase64": inline_inputs,
        "originComputer": origin_computer,
        "originServerId": origin_server_id,
        "projectId": input.project_id,
        "sessionId": input.session_id,
        "includeFileBytes": input.out_path.is_some(),
    });

    execute_and_deliver(
        state,
        exec_params,
        Making {
            kind,
            first: &first_info,
            first_ready: !first_not_ready,
            second: second_to_offer,
            config: &config,
            spent_today: today_spend,
            session: session_ctx,
            out_path: input.out_path.as_deref(),
        },
    )
    .await
}

/// What [`execute_and_deliver`] knows besides what it sends to the main computer.
pub(super) struct Making<'a> {
    pub(super) kind: MediaKind,
    pub(super) first: &'a CatalogModel,
    /// Otherwise the second one steps in right away.
    pub(super) first_ready: bool,
    pub(super) second: Option<SecondModel>,
    pub(super) config: &'a MediaConfig,
    pub(super) spent_today: Option<f64>,
    /// The chat that can be asked: project and session.
    pub(super) session: Option<(String, String)>,
    pub(super) out_path: Option<&'a str>,
}

/// Runs a resolved generation on the main computer, asks before a second model that is above the
/// user's limits, and puts the file where the caller can use it: at `out_path`, or in a cache on
/// this computer when another one made it.
pub(super) async fn execute_and_deliver(
    state: &Arc<AppState>,
    mut exec_params: Value,
    making: Making<'_>,
) -> Result<Value, DomainStateError> {
    let kind = making.kind;
    let first = exec_params["primary"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // 5. Execute on Main Computer (remote or local).
    let not_ready = "it isn't ready";
    let mut exec_result = match &making.second {
        Some(second) if !making.first_ready && second.needs_ok => {
            json!({ "modelFailed": not_ready })
        }
        Some(second) if !making.first_ready => {
            let mut params = exec_params.clone();
            params["primary"] = json!(second.model.to_spec());
            params["secondary"] = Value::Null;
            params["fallbackFrom"] = json!(format!("{first} ({not_ready})"));
            params["reportFailure"] = json!(false);
            // The limits are checked again there, right before it is made.
            params["withinLimits"] = json!(true);
            let mut answer = execute_on_main_computer(state, &params).await?;
            if answer["modelFailed"].is_string() {
                answer["modelFailed"] = json!(not_ready);
            }
            answer
        }
        _ => execute_on_main_computer(state, &exec_params).await?,
    };
    let mut picked_second = false;
    if let Some(failure) = exec_result["modelFailed"].as_str().map(str::to_string) {
        // Only a model that said no gets here. A computer that can't be reached is an error, so
        // this one never starts a second, paid try because a connection was lost.
        let Some(second) = &making.second else {
            return Err(bad(failure));
        };
        let failed = making.first.maker();
        let limits = Limits {
            running: exec_result["runningUsd"].as_f64().unwrap_or(0.0),
            ..Limits::of(
                making.config,
                if exec_result["todaySpendUsd"].is_number() {
                    second_model::spent_in(&exec_result)
                } else {
                    making.spent_today
                },
            )
        };
        let Some((pid, sid)) = &making.session else {
            return Err(second_model::needs_yes(format!(
                "{failed} couldn't make it: {failure}\n{} Pick that model to use it.",
                limits.offer(&second.info, second.cost)
            )));
        };
        let yes = cards::ask_second_model(
            state,
            pid,
            sid,
            kind,
            &failed,
            &second.info,
            second.cost,
            &limits,
        )
        .await
        .map_err(bad)?;
        if !yes {
            return Err(bad(format!(
                "{failed} couldn't make it: {failure}\nThe user said no to {}, so it wasn't used.",
                second.info.maker()
            )));
        }
        picked_second = true;
        exec_params["fallbackFrom"] = json!(format!("{first} ({failure})"));
        exec_params["primary"] = json!(second.model.to_spec());
        exec_params["secondary"] = Value::Null;
        exec_params["reportFailure"] = json!(false);
        exec_result = execute_on_main_computer(state, &exec_params).await?;
    }
    let second = making.second.as_ref().map(|second| &second.info);
    if let Some((title, detail)) =
        second_model::stepped_in(making.first, second, &exec_result, kind)
    {
        exec_result["costNote"] = json!(format!("{title}. {detail}"));
        if let Some((pid, sid)) = making.session.clone().filter(|_| !picked_second) {
            second_model::tell_chat(state, pid, sid, title, detail).await;
        }
    }

    // 6. Write `--out` file (or local cache copy when generated on remote main computer).
    let returned_b64 = exec_result
        .as_object_mut()
        .and_then(|obj| obj.remove("fileDataBase64"))
        .and_then(|v| v.as_str().map(str::to_string));

    let main_file_path = exec_result
        .pointer("/item/filePath")
        .and_then(Value::as_str)
        .map(str::to_string);
    let file_name = exec_result
        .pointer("/item/fileName")
        .and_then(Value::as_str)
        .unwrap_or("output.png")
        .to_string();

    let is_sound = kind == MediaKind::Audio;
    let local_path = if let Some(out_raw) = making.out_path.map(str::trim).filter(|s| !s.is_empty())
    {
        let mut dest = PathBuf::from(out_raw);
        // The model decides between MP3 and WAV, and a player goes by the ending.
        if let Some(ending) = std::path::Path::new(&file_name)
            .extension()
            .filter(|_| is_sound)
        {
            if !dest
                .extension()
                .is_some_and(|asked| asked.eq_ignore_ascii_case(ending))
            {
                dest = if ghostex_gx_protocol::sound_file::is_sound_path(out_raw) {
                    dest.with_extension(ending)
                } else {
                    PathBuf::from(format!("{out_raw}.{}", ending.to_string_lossy()))
                };
            }
        }
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| bad(format!("Couldn't create output folder: {e}")))?;
            }
        }
        if let Some(ref b64) = returned_b64 {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| {
                    bad(format!(
                        "Couldn't decode media file from main computer: {e}"
                    ))
                })?;
            fs::write(&dest, bytes).map_err(|e| {
                bad(format!(
                    "Couldn't write output file {}: {e}",
                    dest.display()
                ))
            })?;
        } else if let Some(ref src) = main_file_path {
            fs::copy(src, &dest)
                .map_err(|e| bad(format!("Couldn't copy output to {}: {e}", dest.display())))?;
        }
        dest.to_string_lossy().into_owned()
    } else if let Some(ref b64) = returned_b64 {
        // Generated on remote main computer without `--out`: cache locally so agent has a local file path!
        let cache_dir = state.paths.root_dir.join("media").join("cache");
        fs::create_dir_all(&cache_dir)
            .map_err(|e| bad(format!("Couldn't create local media cache: {e}")))?;
        let dest = cache_dir.join(&file_name);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| {
                bad(format!(
                    "Couldn't decode media file from main computer: {e}"
                ))
            })?;
        fs::write(&dest, bytes)
            .map_err(|e| bad(format!("Couldn't save local media cache file: {e}")))?;
        dest.to_string_lossy().into_owned()
    } else {
        main_file_path.clone().unwrap_or_default()
    };

    if let Some(obj) = exec_result.as_object_mut() {
        obj.insert("localPath".into(), json!(local_path));
        obj.insert(
            "path".into(),
            json!(if local_path.is_empty() {
                main_file_path.unwrap_or_default()
            } else {
                local_path
            }),
        );
    }

    Ok(exec_result)
}

async fn execute_on_main_computer(
    state: &Arc<AppState>,
    exec_params: &Value,
) -> Result<Value, DomainStateError> {
    // When remote, ALWAYS request the file bytes back so the calling computer has a real local file!
    let mut remote_params = exec_params.clone();
    remote_params["includeFileBytes"] = json!(true);
    match call_main_if_remote(
        state,
        "executeGeneration",
        remote_params,
        REMOTE_GENERATE_TIMEOUT,
    )
    .await?
    {
        ForwardTarget::Remote(val) => {
            state
                .event_hub
                .broadcast(json!({ "type": "mediaGalleryChanged" }));
            Ok(val)
        }
        ForwardTarget::Local => {
            let map = exec_params.as_object().cloned().unwrap_or_default();
            execute_resolved_on_main(state, map).await
        }
    }
}

/// Runs a resolved generation directly on THIS computer (the Main Computer), going on to
/// `secondary` when `primary` fails, saving output + thumbnail + SQLite gallery record.
///
/// With `reportFailure` a model that couldn't make it is the answer `{ "modelFailed": why }`
/// instead of an error, so the asking computer can tell it from a lost connection.
pub(crate) async fn execute_resolved_on_main(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let kind_str = params
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("image");
    // Never a picture in place of something this version doesn't know yet.
    let kind = MediaKind::from_str_id(kind_str).ok_or_else(|| {
        bad(format!(
            "{} runs an older Ghostex that can't make `{kind_str}`. Update it, then try again.",
            crate::connected_computers::this_computer_name()
        ))
    })?;
    if kind == MediaKind::Audio {
        return sound::run::execute_on_main(state, params).await;
    }
    let prompt = params
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("Missing prompt."))?
        .to_string();
    let primary_str = params
        .get("primary")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("Missing primary model."))?;
    let primary = ModelRef::parse(primary_str, None)
        .ok_or_else(|| bad(format!("Invalid primary model `{primary_str}`.")))?;
    let secondary = params
        .get("secondary")
        .and_then(Value::as_str)
        .and_then(|s| ModelRef::parse(s, None))
        .filter(|s| s != &primary);
    let came_from = params
        .get("fallbackFrom")
        .and_then(Value::as_str)
        .map(str::to_string);
    let report_failure = params.get("reportFailure").and_then(Value::as_bool) == Some(true);
    let only_within_limits = params.get("withinLimits").and_then(Value::as_bool) == Some(true);

    let size = params
        .get("size")
        .and_then(Value::as_str)
        .map(str::to_string);
    let aspect = params
        .get("aspect")
        .and_then(Value::as_str)
        .map(str::to_string);
    let duration_secs = params
        .get("durationSecs")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let resolution = params
        .get("resolution")
        .and_then(Value::as_str)
        .map(str::to_string);
    let inline_inputs: Vec<InlineImage> = params
        .get("inputImagesBase64")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let origin_computer = params
        .get("originComputer")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(crate::connected_computers::this_computer_name);
    let origin_server_id = params
        .get("originServerId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| state.metadata.server_id.clone());
    let project_id = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let include_bytes = params
        .get("includeFileBytes")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let paths = state.paths.clone();
    let event_hub = state.event_hub.clone();

    tokio::task::spawn_blocking(move || {
        let config = store::load_config(&paths);
        let id = format!("mg-{}", &Uuid::new_v4().simple().to_string()[..12]);
        let created_at_ms = store::now_ms();
        let priced = |model: &ModelRef| {
            let info = catalog::lookup_or_synthesize(model, kind);
            let cost = info.estimate_cost_usd(kind, duration_secs, resolution.as_deref());
            (info, cost)
        };
        let (first_info, first_cost) = priced(&primary);
        let within_limits = |model: &CatalogModel, cost: f64| {
            PaidTry::start_second(model, cost, &store::load_config(&paths), || {
                store::today_spend(&paths)
            })
        };
        // A second model that is made first, because the first one isn't ready.
        let mut paid_try = if only_within_limits {
            match within_limits(&first_info, first_cost) {
                Ok(started) => started,
                Err(limits) => return Ok(limits.ask_first("")),
            }
        } else {
            PaidTry::start(&first_info, first_cost)
        };
        let failed_try = |error: String, fallback_from: Option<String>| MediaGeneration {
            id: id.clone(),
            kind,
            prompt: prompt.clone(),
            provider: primary.provider,
            model: primary.model.clone(),
            fallback_from,
            status: "failed".to_string(),
            error: Some(error),
            file_name: None,
            file_path: None,
            mime_type: None,
            has_thumb: false,
            bytes_len: 0,
            width: None,
            height: None,
            duration_secs,
            resolution: resolution.clone(),
            sound_type: None,
            voice: None,
            est_cost_usd: 0.0,
            actual_cost_usd: None,
            included_in_plan: primary.provider.is_worker(),
            origin_computer: origin_computer.clone(),
            origin_server_id: origin_server_id.clone(),
            project_id: project_id.clone(),
            session_id: session_id.clone(),
            created_at_ms,
            completed_at_ms: Some(store::now_ms()),
        };

        let call_primary = ProviderCallParams {
            kind,
            model: &primary.model,
            prompt: &prompt,
            size: size.as_deref(),
            aspect: aspect.as_deref(),
            duration_secs,
            resolution: resolution.as_deref(),
            input_images: &inline_inputs,
        };

        let (used_model, fallback_from, output) =
            match providers::execute_blocking(&paths, &primary, &call_primary) {
                Ok(out) => (primary.clone(), came_from, out),
                Err(failure) => {
                    let primary_err = second_model::count_failed(
                        &paths,
                        paid_try.take(),
                        &first_info,
                        first_cost,
                        failure,
                    );
                    // Saves the try that failed, so the user finds it in Media Gen.
                    let note_failure = |error: String, second: Option<&ModelRef>| {
                        let _ = store::save_generation(
                            &paths,
                            &failed_try(error, second.map(ModelRef::to_spec)),
                        );
                        event_hub.broadcast(json!({ "type": "mediaGalleryChanged" }));
                    };
                    let Some(sec) = &secondary else {
                        note_failure(primary_err.clone(), None);
                        if report_failure {
                            let limits = Limits::of(&config, store::today_spend(&paths));
                            return Ok(limits.ask_first(&primary_err));
                        }
                        return Err(bad(primary_err));
                    };
                    if !keys::provider_ready(&paths, &config, sec.provider) {
                        return Err(bad(format!(
                            "{} couldn't make it: {primary_err} (the second model, {}, isn't ready).",
                            primary.to_spec(),
                            sec.to_spec()
                        )));
                    }
                    let (sec_info, sec_cost) = priced(sec);
                    match within_limits(&sec_info, sec_cost) {
                        Ok(started) => paid_try = started,
                        Err(limits) => {
                            note_failure(primary_err.clone(), None);
                            if report_failure {
                                return Ok(limits.ask_first(&primary_err));
                            }
                            // An older Ghostex asked, which can't show the question.
                            return Err(bad(format!(
                                "{} couldn't make it: {primary_err} ({} wasn't used: the user has to say yes to it first.)",
                                first_info.maker(),
                                sec_info.maker()
                            )));
                        }
                    }
                    let call_sec = ProviderCallParams {
                        kind,
                        model: &sec.model,
                        prompt: &prompt,
                        size: size.as_deref(),
                        aspect: aspect.as_deref(),
                        duration_secs,
                        resolution: resolution.as_deref(),
                        input_images: &inline_inputs,
                    };
                    match providers::execute_blocking(&paths, sec, &call_sec) {
                        Ok(out) => (
                            sec.clone(),
                            Some(format!("{} ({primary_err})", primary.to_spec())),
                            out,
                        ),
                        Err(failure) => {
                            let sec_err = second_model::count_failed(
                                &paths,
                                paid_try.take(),
                                &sec_info,
                                sec_cost,
                                failure,
                            );
                            let error = format!(
                                "{} couldn't make it: {primary_err}; {} couldn't either: {sec_err}",
                                primary.to_spec(),
                                sec.to_spec()
                            );
                            note_failure(error.clone(), Some(sec));
                            return Err(bad(error));
                        }
                    }
                }
            };

        let (info, est_cost_usd) = priced(&used_model);
        let stored = store::store_output_bytes(
            &paths,
            &config,
            &id,
            kind,
            &output.mime_type,
            &output.bytes,
        )
        .map_err(|error| {
            // It is paid for all the same.
            if info.included_in_plan {
                return bad(error);
            }
            let cost = output.actual_cost_usd.unwrap_or(est_cost_usd);
            second_model::count_spent(&paths, paid_try.take(), &info, cost);
            let price = second_model::paid(&info, output.actual_cost_usd, cost);
            bad(format!(
                "The {} was made for {price}, but it couldn't be kept: {error}",
                kind.noun()
            ))
        })?;

        let item = MediaGeneration {
            id: id.clone(),
            kind,
            prompt,
            provider: used_model.provider,
            model: used_model.model.clone(),
            fallback_from,
            status: "completed".to_string(),
            error: None,
            file_name: Some(stored.file_name),
            file_path: Some(stored.file_path.to_string_lossy().into_owned()),
            mime_type: Some(stored.mime_type),
            has_thumb: stored.has_thumb,
            bytes_len: stored.bytes_len,
            width: stored.width,
            height: stored.height,
            duration_secs: output.duration_secs.or(duration_secs),
            resolution,
            sound_type: None,
            voice: None,
            est_cost_usd,
            actual_cost_usd: output.actual_cost_usd,
            included_in_plan: info.included_in_plan,
            origin_computer,
            origin_server_id,
            project_id,
            session_id,
            created_at_ms,
            completed_at_ms: Some(store::now_ms()),
        };

        if let Err(error) = store::save_generation(&paths, &item) {
            if !item.included_in_plan {
                let cost = item.actual_cost_usd.unwrap_or(item.est_cost_usd);
                second_model::count_spent(&paths, paid_try.take(), &info, cost);
            }
            return Err(bad(error));
        }
        drop(paid_try);
        let today_spend = store::today_spend_usd(&paths);
        event_hub.broadcast(json!({ "type": "mediaGalleryChanged", "id": item.id }));

        let mut response = json!({
            "item": item,
            "todaySpendUsd": today_spend,
            "dailyCapUsd": config.daily_cap_usd,
        });
        if include_bytes {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&output.bytes);
            response["fileDataBase64"] = json!(b64);
        }
        Ok(response)
    })
    .await
    .map_err(|_| bad("Media generation task failed unexpectedly."))?
}

fn format_video_options_error(
    options: &[CatalogModel],
    duration: u32,
    resolution: &str,
) -> DomainStateError {
    if options.is_empty() {
        return DomainStateError {
            code: "modelPickRequired",
            message: "Nothing is set up for video yet. The user can add an OpenRouter, fal.ai or Google AI Studio key in Settings > Media Gen."
                .to_string(),
        };
    }
    let lines: Vec<String> = options
        .iter()
        .take(10)
        .map(|m| {
            let est = m.estimate_cost_usd(MediaKind::Video, Some(duration), Some(resolution));
            format!(
                "  - {}  (~${est:.2} for {duration}s {resolution} · {})",
                m.spec, m.quality_tier
            )
        })
        .collect();
    DomainStateError {
        code: "modelPickRequired",
        message: format!(
            "Pick a video model, they differ a lot in price and quality. Run it again with `--model <provider:model>`, or from a Ghostex chat, where Ghostex asks the user:\n{}",
            lines.join("\n")
        ),
    }
}

fn format_unset_defaults_error(kind: MediaKind, options: &[CatalogModel]) -> DomainStateError {
    if options.is_empty() {
        return DomainStateError {
            code: "modelPickRequired",
            message: format!(
                "Nothing is set up for a {} yet. The user can sign in to Codex or Antigravity, or add an OpenRouter, fal.ai or Google AI Studio key, in Settings > Media Gen.",
                kind.noun()
            ),
        };
    }
    let lines: Vec<String> = options
        .iter()
        .take(8)
        .map(|m| format!("  - {}  ({} · {})", m.spec, m.price_label, m.quality_tier))
        .collect();
    DomainStateError {
        code: "modelPickRequired",
        message: format!(
            "No {} model is picked yet. Pick one in Settings > Media Gen, save it with `ghostex media defaults set --kind {} --primary <provider:model> --secondary <provider:model>`, or pass `--model <provider:model>`:\n{}",
            kind.label().to_lowercase(),
            kind.id(),
            lines.join("\n")
        ),
    }
}
