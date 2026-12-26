//! A saved model pick follows the newest version of its family.
//!
//! CDXC:AgentProviders 2026-12-22 DECISION:
//! User: "we actually should just auto upgrade by default to newest model we see when newer one is available automatically so if user picked opus 5.5 but we see opus 5.6 available from claude then we pick that auto for all the places where user picks default model etc. the user shouldn't have to change this manually." A saved pick means "this family, newest version": Settings > Agents Default model, the last model picked in chat, a coordinator's last model, Autopilot's supervisor and its fallbacks, an automation's model, a GBot's model and the session title model. When it is used, it starts on the newest version of the same family and variant (Opus stays Opus, Sol stays Sol, 1M stays 1M) that this computer's agent lists, with the same effort when that model has it and the nearest level otherwise. It never moves to another family, a preview or a beta, or a model the agent's lineup here does not list: a Claude Code too old for the new model does not list it. On a CLIProxyAPI hub, the hub must list the new model too. The saved pick is kept as it is, a running or resumed conversation keeps its model, and a model typed with `--model` or `/model` runs exactly as typed. Settings > Agents "Follow new model versions" (`agentModelsFollowNewest`, on by default) turns it off.
//! SEE-ALSO: agent_model_pins.rs (`resolve_launch_default`), agents/launch_plan.rs (`pin_remembered_agent_model` and the hub check), packages/gx-chat-core/src/menus/catalog.rs (`family_and_version`, which compares versions as numbers).

use ghostex_gx_chat_core::menus::catalog::{
    canonical_model_family, family_and_version, humanize_raw_model_slug,
};
use serde_json::{json, Map, Value};

/// Settings key of the switch that turns following newer versions on (default) or off.
pub(crate) const SETTING_KEY: &str = "agentModelsFollowNewest";
/// Create parameter a launcher sets when its `agentModel` is a saved pick (an automation's, a
/// GBot's, a coordinator's, Autopilot's), not a model the user typed for this one start.
pub(crate) const SAVED_PICK_PARAM: &str = "agentModelSavedPick";
/// Key of a session's model pin marker naming the saved pick its newer model followed from.
pub(crate) const FOLLOWED_FROM_KEY: &str = "followedFrom";

/// Words that mark a model that is not a release yet.
const UNRELEASED_WORDS: [&str; 5] = ["preview", "beta", "alpha", "experimental", "exp"];
/// Effort levels from lowest to highest, for the nearest level a newer model has (the same order
/// as `EFFORT_RANK` in agent_model_lineups.rs).
const EFFORT_ORDER: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

/// The newer model a saved pick starts on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Followed {
    pub model: String,
    pub label: String,
    pub effort: Option<String>,
}

/// Whether saved picks follow newer versions: Settings' switch, on unless turned off.
pub(crate) fn enabled(settings: Option<&Map<String, Value>>) -> bool {
    if let Some(on) = settings
        .and_then(|map| map.get(SETTING_KEY))
        .and_then(Value::as_bool)
    {
        return on;
    }
    if cfg!(test) {
        return true;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    crate::shared_settings_file::read_shared_settings(&paths)
        .as_ref()
        .and_then(|value| value.get(SETTING_KEY))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// The newest model of `model`'s family and variant that `agent` lists on this computer, when it
/// is newer than `model`, with `effort` kept or moved to the nearest level that model has.
pub(crate) fn follow(
    agent: &str,
    model: &str,
    effort: Option<&str>,
    settings: Option<&Map<String, Value>>,
) -> Option<Followed> {
    if !enabled(settings) {
        return None;
    }
    let family = canonical_model_family(agent);
    let entry = crate::agent_model_catalog::catalog_agent(family)?;
    follow_in(family, &entry, model, effort)
}

/// [`follow`] over one agent's catalog entry (its `models` rows and `efforts`).
pub(crate) fn follow_in(
    agent: &str,
    entry: &Value,
    model: &str,
    effort: Option<&str>,
) -> Option<Followed> {
    let rows = entry.get("models")?.as_array()?;
    let model = model.trim();
    let (base, variant) = split_variant(model);
    let saved_label = row_label(rows, model)
        .or_else(|| row_label(rows, base))
        .or_else(|| humanize_raw_model_slug(base))?;
    let (family, version) = family_and_version(&saved_label)?;
    let mut newest: Option<(Vec<u32>, &Value, String)> = None;
    for row in rows {
        let (Some(value), Some(label)) = (text(row, "value"), text(row, "label")) else {
            continue;
        };
        if unreleased(value) || unreleased(label) {
            continue;
        }
        let Some((row_family, row_version)) = family_and_version(label) else {
            continue;
        };
        if row_family != family
            || row_version <= version
            || newest
                .as_ref()
                .is_some_and(|(found, ..)| row_version <= *found)
        {
            continue;
        }
        if let Some(target) = same_variant(agent, rows, value, &variant) {
            newest = Some((row_version, row, target));
        }
    }
    let (_, row, target) = newest?;
    Some(Followed {
        label: text(row, "label").unwrap_or(&target).to_string(),
        effort: effort.and_then(|effort| effort_on(entry, row, effort)),
        model: target,
    })
}

/// `effort` on the newer model's row: kept when it has it, else its nearest level (the higher of
/// two equally near), `None` when the model takes no effort, and kept when nothing lists levels.
fn effort_on(entry: &Value, row: &Value, effort: &str) -> Option<String> {
    let wanted = effort.trim().to_ascii_lowercase();
    let levels = row
        .get("efforts")
        .and_then(Value::as_array)
        .or_else(|| entry.get("efforts").and_then(Value::as_array));
    let Some(levels) = levels else {
        return Some(wanted);
    };
    let levels: Vec<String> = levels
        .iter()
        .filter_map(|level| {
            level
                .as_str()
                .or_else(|| level.get("value").and_then(Value::as_str))
        })
        .map(str::to_ascii_lowercase)
        .collect();
    if levels.contains(&wanted) {
        return Some(wanted);
    }
    let rank = |level: &str| EFFORT_ORDER.iter().position(|known| *known == level);
    let at = rank(&wanted)? as i64;
    levels
        .into_iter()
        .filter_map(|level| {
            Some((
                (rank(&level)? as i64 - at).abs(),
                -(rank(&level)? as i64),
                level,
            ))
        })
        .min_by_key(|(distance, higher, _)| (*distance, *higher))
        .map(|(_, _, level)| level)
}

/// The value that runs `value`'s model in the saved pick's variant: itself when its context
/// suffix (`[1m]`) matches, its 200K twin when the pick had none, a listed `[1m]` row when the
/// pick had one. `None` when that variant is not listed, so the saved pick stays.
fn same_variant(agent: &str, rows: &[Value], value: &str, variant: &str) -> Option<String> {
    let (base, own) = split_variant(value);
    if own == variant {
        return Some(value.to_string());
    }
    let listed = |wanted: &str| rows.iter().any(|row| text(row, "value") == Some(wanted));
    if variant.is_empty() {
        // Claude Code runs any model without its `[1m]` suffix on the standard context.
        return (listed(base) || agent == "claude").then(|| base.to_string());
    }
    let wanted = format!("{base}{variant}");
    listed(&wanted).then_some(wanted)
}

/// A model value without its bracketed context suffix, and the suffix in lower case.
fn split_variant(value: &str) -> (&str, String) {
    match value.find('[') {
        Some(at) if value.ends_with(']') => (&value[..at], value[at..].to_ascii_lowercase()),
        _ => (value, String::new()),
    }
}

fn row_label(rows: &[Value], value: &str) -> Option<String> {
    rows.iter()
        .find(|row| text(row, "value") == Some(value))
        .and_then(|row| text(row, "label"))
        .filter(|label| family_and_version(label).is_some())
        .map(str::to_string)
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn unreleased(text: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|word| UNRELEASED_WORDS.contains(&word.to_ascii_lowercase().as_str()))
}

/// A create whose `agentModel` is a saved pick ([`SAVED_PICK_PARAM`]), with that model and its
/// effort moved to the newest version of its family, and the saved pick it followed from. `None`
/// when the create named its model for this start only, or nothing newer is listed.
pub(crate) fn follow_saved_pick(
    params: &Map<String, Value>,
    family: Option<&str>,
    settings: &Map<String, Value>,
) -> Option<(Map<String, Value>, Value)> {
    if params.get(SAVED_PICK_PARAM).and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let model = params.get("agentModel").and_then(Value::as_str)?.trim();
    let effort = params.get("agentEffort").and_then(Value::as_str);
    let agent_id = params.get("agentId").and_then(Value::as_str);
    let key = crate::agent_model_pins::default_key(agent_id.unwrap_or_default(), family?);
    let newer = follow(key, model, effort, Some(settings))?;
    let mut params = params.clone();
    params.insert("agentModel".to_string(), json!(newer.model));
    match newer.effort.filter(|_| effort.is_some()) {
        Some(level) => params.insert("agentEffort".to_string(), json!(level)),
        None => params.remove("agentEffort"),
    };
    Some((params, saved_pick(model, effort)))
}

/// What [`FOLLOWED_FROM_KEY`] records: the saved model and effort.
pub(crate) fn saved_pick(model: &str, effort: Option<&str>) -> Value {
    let mut saved = Map::new();
    saved.insert("model".to_string(), json!(model));
    if let Some(effort) = effort {
        saved.insert("effort".to_string(), json!(effort));
    }
    Value::Object(saved)
}

/// Notes in a new session's model pin marker that its model followed `saved` to a newer version.
pub(crate) fn mark_followed(runtime: &mut Map<String, Value>, saved: Value) {
    if let Some(marker) = runtime
        .get_mut(crate::agent_model_pins::SESSION_PIN_KEY)
        .and_then(Value::as_object_mut)
    {
        marker.insert(FOLLOWED_FROM_KEY.to_string(), saved);
    }
}

/// The saved model and effort a session on a hub went back to ([`keep_on_hub`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeptOnHub {
    pub model: String,
    pub effort: Option<String>,
}

/// A session starting on CLIProxyAPI hub `hub_id` whose model followed a newer version goes back
/// to the saved pick when the hub does not list that newer model (or can't say which it lists): a
/// hub refuses a model its own list lacks, even when Claude Code asks for it. Returns the command,
/// and the saved model and effort when it went back, for the launch's other model arguments.
pub(crate) fn keep_on_hub(
    paths: &crate::paths::GxserverPaths,
    hub_id: &str,
    family: &str,
    command: Option<String>,
    runtime: &mut Map<String, Value>,
) -> (Option<String>, Option<KeptOnHub>) {
    let Some(marker) = runtime
        .get_mut(crate::agent_model_pins::SESSION_PIN_KEY)
        .and_then(Value::as_object_mut)
    else {
        return (command, None);
    };
    let (Some(saved), Some(model)) = (
        marker.get(FOLLOWED_FROM_KEY).cloned(),
        marker
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string),
    ) else {
        return (command, None);
    };
    if hub_offers(paths, hub_id, family, &model) {
        return (command, None);
    }
    let Some(saved_model) = saved.get("model").and_then(Value::as_str) else {
        return (command, None);
    };
    // A saved pick without an effort keeps the level the launch gave the newer model, in the
    // command and the marker alike: the command helper can replace an effort, not take one out.
    let effort = saved
        .get("effort")
        .and_then(Value::as_str)
        .or_else(|| marker.get("effort").and_then(Value::as_str))
        .map(str::to_string);
    let Some(back) = command.as_deref().and_then(|command| {
        crate::agents::with_agent_model_options(
            command,
            family,
            Some(saved_model),
            effort.as_deref(),
        )
        .ok()
    }) else {
        return (command, None);
    };
    marker.insert("model".to_string(), json!(saved_model));
    if let Some(effort) = &effort {
        marker.insert("effort".to_string(), json!(effort));
    }
    marker.remove(FOLLOWED_FROM_KEY);
    let kept = KeptOnHub {
        model: saved_model.to_string(),
        effort,
    };
    (Some(back), Some(kept))
}

/// Whether CLIProxyAPI hub `hub_id` lists the model Claude Code or Codex asks it for when it runs
/// `model`; `false` when the hub can't say which it lists.
pub(crate) fn hub_offers(
    paths: &crate::paths::GxserverPaths,
    hub_id: &str,
    family: &str,
    model: &str,
) -> bool {
    let family = canonical_model_family(family);
    let wanted = hub_model_id(family, model, &model_label(family, model));
    crate::accounts::hub::launch::offered_models(paths, hub_id)
        .is_some_and(|ids| ids.iter().any(|id| id.eq_ignore_ascii_case(&wanted)))
}

/// The label of `model`'s catalog row; a standard-context alias Ghostex made from a listed
/// `[1m]` row (`opus` from `opus[1m]`) takes that row's label, which names its version.
pub(crate) fn model_label(family: &str, model: &str) -> String {
    let label = |value: &str| {
        crate::agent_model_catalog::catalog_model(family, value)
            .and_then(|row| row.get("label").and_then(Value::as_str).map(str::to_string))
    };
    label(model)
        .or_else(|| {
            split_variant(model)
                .1
                .is_empty()
                .then(|| label(&format!("{model}[1m]")))
                .flatten()
        })
        .unwrap_or_else(|| model.to_string())
}

/// The model id a hub is asked for when Claude Code runs `model` named `label`: a full
/// `claude-…` id without its context suffix as it is, an alias by the version its label names
/// (`opus[1m]` "Opus 5.6" is `claude-opus-5-6`). Other agents send their value as it is.
pub(crate) fn hub_model_id(agent: &str, model: &str, label: &str) -> String {
    let (base, _) = split_variant(model);
    if canonical_model_family(agent) != "claude" || base.starts_with("claude-") {
        return base.to_string();
    }
    let words: Vec<String> = label
        .split_whitespace()
        .map(|word| word.to_ascii_lowercase().replace('.', "-"))
        .collect();
    format!("claude-{}", words.join("-"))
}

#[cfg(test)]
#[path = "agent_model_follow_tests.rs"]
mod tests;
