//! The model and effort Ghostex starts Claude, Codex, Cursor, OpenCode and the other pinned agents' sessions on.
//!
//! CDXC:AgentProviders 2026-10-07 DECISION:
//! User: the chat's model pill must show the model at once, because "if we don't have the model name showing and show a skeleton, the user will be afraid to hit Enter". Ghostex pins `--model`/`--effort` at create, resume and wake: "we pin based on what the user last selected basically u know? (unless he picks a model just for a session then we don't save that one). Also for cursor u can do last used I think they dont have selecting model for 1 session only." When the agent's own settings file changes outside Ghostex, the next launch is not pinned and the agent's own report becomes the new default. The pin is launch evidence the agent obeys, so the pill names the model the agent runs; nothing is guessed from settings files (CDXC:AgentScreenDetection 2026-10-04), whose values are only compared to see that they changed.
//! CDXC:AgentProviders 2026-12-26 DECISION:
//! User (Q3058, GitHub #2640, "Should Hermes start on its own model?"): "Yes". Hermes starts on the model in its own settings (`model.default` in its config.yaml) unless the user chose one in Settings > Agents; Ghostex remembers no last-used model for it. This narrows the 2026-10-07 decision above for Hermes only ([`starts_on_own_default`]).
//! SEE-ALSO: agents/launch_plan.rs (create), agents/resume_plan.rs (resume and wake), session_chat_codex_picker.rs (a chat pick records the default), session_chat_options/detector.rs (a live report teaches it), session_chat_options/launch_selection.rs (the pill's launch value and labels).

use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use ghostex_gx_protocol::agent_presets::{
    is_neon_hub, preset_agent_family, NEON_HUB_AGENT_ID, NEON_HUB_DEFAULT_MODEL,
    NEON_HUB_DEFAULT_MODEL_LABEL,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::session_chat_options::{
    SessionChatDetectedChoice, SessionChatOptionEvidence, SessionChatTerminalDetection,
};

/// `runtimeSettings` key recording why a session runs the model it was started on.
pub(crate) const SESSION_PIN_KEY: &str = "agentModelPin";
/// Started on the user's default (the pin), or moved to a new default by a chat pick.
pub(crate) const ORIGIN_DEFAULT: &str = "default";
/// A model chosen for this session alone: never taught to the default.
pub(crate) const ORIGIN_SESSION: &str = "session";
/// Started without a pin, so the agent's own report is the default.
pub(crate) const ORIGIN_LEARN: &str = "learn";

const STORE_FILE: &str = "agent-model-pins.json";
const MAX_SESSION_READINGS: usize = 2000;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelPin {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_label: Option<String>,
}

impl ModelPin {
    fn same_choice(&self, other: &ModelPin) -> bool {
        self.model == other.model && self.effort == other.effort
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DefaultPin {
    pin: ModelPin,
    /// The model-related values of the agent's settings file when this default was learned.
    #[serde(default)]
    settings: Value,
    #[serde(default)]
    recorded_at: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionReading {
    #[serde(default)]
    family: String,
    pin: ModelPin,
    #[serde(default)]
    recorded_at: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PinFile {
    #[serde(default)]
    defaults: BTreeMap<String, DefaultPin>,
    #[serde(default)]
    sessions: BTreeMap<String, SessionReading>,
    /// The model and effort the user last switched a coordinator to, per agent family (any agent
    /// whose coordinator launch takes a model, not only the pinned families).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    coordinators: BTreeMap<String, ModelPin>,
}

struct PinStore {
    path: Option<PathBuf>,
    /// Where Claude's statusline payloads land, read by [`session_choice`].
    hook_state_directory: Option<PathBuf>,
    file: PinFile,
}

fn store() -> &'static Mutex<PinStore> {
    static STORE: OnceLock<Mutex<PinStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(PinStore {
            path: None,
            hook_state_directory: None,
            file: PinFile::default(),
        })
    })
}

/// Loads the remembered defaults; until this runs (unit tests) nothing is pinned.
pub(crate) fn init(paths: &crate::paths::GxserverPaths) {
    let path = paths.app_state_dir.join(STORE_FILE);
    let mut file = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<PinFile>(&text).ok())
        .unwrap_or_default();
    let healed = drop_unlaunchable_pins(&mut file);
    if let Ok(mut store) = store().lock() {
        store.path = Some(path);
        store.hook_state_directory =
            Some(crate::session_chat_options::session_chat_hook_state_directory(paths));
        store.file = file;
        if healed {
            save(&store);
        }
    }
}

/// Whether `model` is something the family's CLI takes as `--model`.
///
/// CDXC:AgentProviders 2026-11-05 WHY:
/// GitHub #422: with Cursor on Auto with the Balance setting, its footer says "Auto Balance", a name the model catalog does not list, so the screen reading kept the name itself as the model and Ghostex pinned it: every new Cursor session ran `cursor-agent --model "Auto Balance"`, which exits with "Cannot use this model: Auto Balance. Available models: auto, …", and the next session that did start re-learned the name. Cursor's model ids (`--list-models`) are lowercase words without spaces (`auto`, `grok-4.7`, `claude-opus-4-8[context=1m]`); its names have capitals and spaces ("Auto Balance", "Grok 4.7  High Fast" with zero-width spaces). Only an id is pinned. A name is not translated: `auto-smart`, the id `cli-config.json` keeps for Auto Balance, is refused by `--model` too (2026.10.22 and 2026.11.05), `--model auto` would drop the Balance setting, and any `--model` launch rewrites Cursor's saved default (`cli-config.json` `model`, measured 2026-11-05). Without a pin Cursor starts on that saved default, which is the model the user last used, so nothing is lost.
/// Claude and Codex readings already map to their CLI values, so they keep every pin.
pub(crate) fn launchable_model(family: &str, model: &str) -> bool {
    let trimmed = model.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return false;
    }
    match family {
        "cursor" => trimmed
            .chars()
            .all(|ch| ch.is_ascii_graphic() && !ch.is_ascii_uppercase()),
        _ => {
            !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(trimmed)
                && ghostex_gx_protocol::agent_presets::agent_offers_model(family, trimmed)
        }
    }
}

/// Clears any poisoned placeholder model label (such as `"Default (recommended)"`) on `pin`.
/// Returns true if the pin was modified.
fn sanitize_pin(pin: &mut ModelPin) -> bool {
    if pin
        .model_label
        .as_deref()
        .is_some_and(ghostex_gx_chat_core::menus::catalog::is_placeholder_model_label)
    {
        pin.model_label = None;
        return true;
    }
    false
}

/// Drops remembered models the agent's CLI refuses, and strips poisoned placeholder labels
/// (such as `"Default (recommended)"`), so a pin learned before [`launchable_model`] or from an
/// unresolved ACP alias stops poisoning launches or labels. Also drops the default remembered for
/// Hermes before [`starts_on_own_default`]. Answers whether anything changed.
fn drop_unlaunchable_pins(file: &mut PinFile) -> bool {
    let defaults = file.defaults.len();
    let sessions = file.sessions.len();
    let coordinators = file.coordinators.len();
    let mut sanitized = false;
    file.defaults.retain(|family, default| {
        if starts_on_own_default(family) || !launchable_model(family, &default.pin.model) {
            return false;
        }
        sanitized |= sanitize_pin(&mut default.pin);
        true
    });
    file.sessions.retain(|_, reading| {
        if !reading.family.is_empty() && !launchable_model(&reading.family, &reading.pin.model) {
            return false;
        }
        sanitized |= sanitize_pin(&mut reading.pin);
        true
    });
    file.coordinators.retain(|family, pin| {
        if !launchable_model(family, &pin.model) {
            return false;
        }
        sanitized |= sanitize_pin(pin);
        true
    });
    sanitized
        || file.defaults.len() != defaults
        || file.sessions.len() != sessions
        || file.coordinators.len() != coordinators
}

fn save(store: &PinStore) {
    let Some(path) = store.path.as_ref() else {
        return;
    };
    let Ok(text) = serde_json::to_string_pretty(&store.file) else {
        return;
    };
    let _ = ghostex_paths::durable_file::write_durably(path, text.as_bytes());
}

/// Lets a client distinguish a newer saved pick from a pin already considered
/// (and possibly rejected because the agent's settings changed) by the HUD.
pub(crate) fn default_recorded_at(family: &str) -> Option<String> {
    let family = pin_family(family)?;
    Some(
        store()
            .lock()
            .ok()?
            .file
            .defaults
            .get(family)?
            .recorded_at
            .clone(),
    )
}

/// Every agent's remembered default (model, effort and their labels) as settings sync carries it.
pub(crate) fn default_pins() -> BTreeMap<String, Value> {
    let Ok(store) = store().lock() else {
        return BTreeMap::new();
    };
    store
        .file
        .defaults
        .iter()
        .filter_map(|(family, default)| {
            Some((family.clone(), serde_json::to_value(&default.pin).ok()?))
        })
        .collect()
}

static DEFAULTS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Monotonic counter bumped whenever remembered per-agent default model pins change.
pub(crate) fn defaults_generation() -> u64 {
    DEFAULTS_GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

fn bump_defaults_generation() {
    DEFAULTS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// Another computer's remembered default for `family`, brought by settings sync (`None` forgets
/// this computer's). The agent's own settings file is snapshotted here, as for a pick made here.
pub(crate) fn set_synced_default(family: &str, pin: Option<&Value>) {
    match pin.and_then(|pin| serde_json::from_value::<ModelPin>(pin.clone()).ok()) {
        Some(pin) => record_default(family, pin),
        None => {
            let Ok(mut store) = store().lock() else {
                return;
            };
            if store.file.defaults.remove(family).is_some() {
                bump_defaults_generation();
                save(&store);
            }
        }
    }
}

/// Hermes starts on its own configured model, so no default is remembered for it
/// (CDXC:AgentProviders 2026-12-26 above).
fn starts_on_own_default(family: &str) -> bool {
    pin_family(family) == Some("hermes-agent")
}

/// The agent families whose launch Ghostex pins.
pub(crate) fn pin_family(family: &str) -> Option<&'static str> {
    match family.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some("claude"),
        "codex" | "codex-cli" => Some("codex"),
        "antigravity" | "antigravity-cli" | "agy" => Some("antigravity"),
        "cursor" | "cursor-cli" | "cursor-agent" => Some("cursor"),
        "grok" | "grok-build" => Some("grok"),
        "copilot" => Some("copilot"),
        "pi" => Some("pi"),
        "omp" => Some("omp"),
        "hermes" | "hermes-agent" => Some("hermes-agent"),
        "opencode" => Some("opencode"),
        NEON_HUB_AGENT_ID => Some(NEON_HUB_AGENT_ID),
        _ => None,
    }
}

/// The key the default model of agent `agent_id`, which runs `family`, is kept under: its family,
/// except Neon Hub, whose default is its own.
///
/// CDXC:AgentProviders 2026-12-22 WHY:
/// Every configuration of a family shares that family's default model. Neon Hub runs OpenCode on one provider, so a shared default would start Neon Hub on another provider's model and plain OpenCode on the gateway's. Only new-session defaults split: what a conversation last ran stays under its family (`session_choice`), as the CLI is the same.
pub(crate) fn default_key<'a>(agent_id: &str, family: &'a str) -> &'a str {
    if is_neon_hub(agent_id) {
        NEON_HUB_AGENT_ID
    } else {
        family
    }
}

/// [`default_key`] for a stored session.
pub(crate) fn session_default_key<'a>(session: &Value, family: &'a str) -> &'a str {
    default_key(
        session
            .get("agentId")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        family,
    )
}

/// Settings key for per-agent explicit default model overrides (`{ "<family>": "<modelValue>" }`).
pub(crate) const AGENT_DEFAULT_MODELS_SETTING_KEY: &str = "agentDefaultModels";

fn read_explicit_model_from_map(settings: &Map<String, Value>, family: &str) -> Option<String> {
    let map = settings
        .get(AGENT_DEFAULT_MODELS_SETTING_KEY)
        .and_then(Value::as_object)?;
    let canonical = ghostex_gx_chat_core::menus::catalog::canonical_model_family(family);
    map.get(canonical)
        .or_else(|| map.get(family))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| {
            !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(value)
                && launchable_model(family, value)
        })
        .map(str::to_string)
}

/// Settings key for per-agent explicit default efforts (`{ "<family>": "<effort>" }`), used only
/// with that agent's explicit default model. Settings > Agents offers it for OpenCode.
pub(crate) const AGENT_DEFAULT_EFFORTS_SETTING_KEY: &str = "agentDefaultEfforts";

fn read_explicit_effort_from_map(settings: &Map<String, Value>, family: &str) -> Option<String> {
    let map = settings
        .get(AGENT_DEFAULT_EFFORTS_SETTING_KEY)
        .and_then(Value::as_object)?;
    let canonical = ghostex_gx_chat_core::menus::catalog::canonical_model_family(family);
    map.get(canonical)
        .or_else(|| map.get(family))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Explicit per-agent default effort set in Settings > Agents (`agentDefaultEfforts.<family>`).
fn explicit_settings_default_effort(
    family: &str,
    settings: Option<&Map<String, Value>>,
) -> Option<String> {
    if let Some(found) = settings.and_then(|map| read_explicit_effort_from_map(map, family)) {
        return Some(found);
    }
    if cfg!(test) {
        return None;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    crate::shared_settings_file::read_shared_settings(&paths)
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|map| read_explicit_effort_from_map(map, family))
}

/// Whether the catalog row of a model lists `effort` among its levels. A row that names none
/// (Claude's) has its agent's.
pub(crate) fn model_offers_effort(family: &str, entry: Option<&Value>, effort: &str) -> bool {
    let Some(row) = entry else {
        return false;
    };
    row.get("efforts")
        .cloned()
        .or_else(|| {
            crate::agent_model_catalog::catalog_agent(family)?
                .get("efforts")
                .cloned()
        })
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|efforts| {
            efforts.iter().any(|level| {
                level
                    .as_str()
                    .or_else(|| level.get("value").and_then(Value::as_str))
                    .is_some_and(|value| value.eq_ignore_ascii_case(effort))
            })
        })
}

/// Explicit per-agent default model set in Settings > Agents (`agentDefaultModels.<family>`).
/// Wins over the last-used chat pick and over the catalog's newest default.
pub(crate) fn explicit_settings_default_model(
    family: &str,
    settings: Option<&Map<String, Value>>,
) -> Option<String> {
    if let Some(found) = settings.and_then(|map| read_explicit_model_from_map(map, family)) {
        return Some(found);
    }
    if cfg!(test) {
        return None;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    crate::shared_settings_file::read_shared_settings(&paths)
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|map| read_explicit_model_from_map(map, family))
}

/// Resolves the concrete launch default `(model, effort, label)` for a new session or thread of
/// `family`, in priority order:
/// - For Cursor:
///   1. User's own concrete default in Cursor's `cli-config.json` (returns `None` so Ghostex
///      does not override Cursor's config with `--model` and lets `cursor-agent` start on it)
///   2. Explicit Settings > Agents default (`agentDefaultModels.cursor`)
///   3. Remembered "last used" choice picked in a chat (`launch_default("cursor")`)
///   4. Otherwise `None` (never forces a hard-coded fallback at launch; `resolve_acp_model`
///      uses Composer 2.5 only if `cursor-agent` also reports no concrete model).
/// - For other families:
///   1. Explicit per-agent Settings > Agents choice (`agentDefaultModels.<family>`), with its
///      `agentDefaultEfforts.<family>` when that model has the level, else the model's own level
///   2. Remembered "last used" choice picked in a chat (`launch_default(family)`)
///   3. For Codex, the model its own `config.toml` names (`codex_config_default_model`)
///   4. Concrete default from the agent's live model list (`preferred_default_model`), except
///      OpenCode, whose own default is that model already, so its launch is left alone, and
///      Neon Hub, which starts on `NEON_HUB_DEFAULT_MODEL`.
/// - Hermes takes only the first of these, else `None`: it starts on its own configured model.
///
/// A saved pick (1 and 2) starts on the newest version of its family this computer lists
/// (agent_model_follow.rs).
pub(crate) fn resolve_launch_default(
    family: &str,
    settings: Option<&Map<String, Value>>,
) -> Option<ModelPin> {
    launch_default_and_saved_pick(family, settings).map(|(pin, _)| pin)
}

/// [`resolve_launch_default`], and the saved model and effort it followed from when the saved
/// pick moved to a newer version of its family.
pub(crate) fn launch_default_and_saved_pick(
    family: &str,
    settings: Option<&Map<String, Value>>,
) -> Option<(ModelPin, Option<Value>)> {
    let family = pin_family(family)?;
    if family == "cursor" {
        // Cursor's own configured default outranks Settings > Agents and never gets overridden
        // with `--model` (which would also rewrite `~/.cursor/cli-config.json`).
        if cursor_config_default_model().is_some() {
            return None;
        }
    }
    if let Some(saved) = explicit_settings_default_model(family, settings) {
        let saved_effort = explicit_settings_default_effort(family, settings);
        let followed =
            crate::agent_model_follow::follow(family, &saved, saved_effort.as_deref(), settings);
        let model = followed
            .as_ref()
            .map_or_else(|| saved.clone(), |newer| newer.model.clone());
        let entry = crate::agent_model_catalog::catalog_model(family, &model);
        let label = followed
            .as_ref()
            .map(|newer| newer.label.clone())
            .or_else(|| {
                entry
                    .as_ref()
                    .and_then(|row| row.get("label").and_then(Value::as_str))
                    .map(str::to_string)
            })
            .filter(|l| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_label(l));
        let followed_from = followed
            .as_ref()
            .map(|_| crate::agent_model_follow::saved_pick(&saved, saved_effort.as_deref()));
        let explicit_effort = match &followed {
            Some(newer) => newer.effort.clone(),
            None => {
                saved_effort.filter(|effort| model_offers_effort(family, entry.as_ref(), effort))
            }
        };
        let effort = explicit_effort
            .or_else(|| {
                entry
                    .as_ref()
                    .and_then(|row| row.get("defaultEffort").and_then(Value::as_str))
                    .map(|e| e.to_ascii_lowercase())
            })
            .or_else(|| {
                crate::agent_model_catalog::catalog_agent(family).and_then(|a| {
                    a.get("defaultEffort")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
            });
        let pin = ModelPin {
            model,
            effort,
            model_label: label,
            effort_label: None,
        };
        return Some((pin, followed_from));
    }
    if let Some(pin) = launch_default(family) {
        if !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(&pin.model) {
            return Some(
                match crate::agent_model_follow::follow(
                    family,
                    &pin.model,
                    pin.effort.as_deref(),
                    settings,
                ) {
                    Some(newer) => {
                        let effort_label = pin.effort_label.filter(|_| newer.effort == pin.effort);
                        let followed = ModelPin {
                            model: newer.model,
                            effort: newer.effort,
                            model_label: Some(newer.label),
                            effort_label,
                        };
                        let saved = crate::agent_model_follow::saved_pick(
                            &pin.model,
                            pin.effort.as_deref(),
                        );
                        (followed, Some(saved))
                    }
                    None => (pin, None),
                },
            );
        }
    }
    if family == "codex" {
        if let Some((model, effort)) = codex_config_default_model() {
            return Some((
                enriched_preview_pin(family, model, effort, None, None),
                None,
            ));
        }
    }
    // Cursor's `--model` flag rewrites `~/.cursor/cli-config.json` and rejects non-CLI names
    // (CDXC:AgentProviders 2026-11-05), so never force a hard-coded fallback at launch.
    if matches!(family, "cursor" | "opencode" | "hermes-agent") {
        return None;
    }
    if is_neon_hub(family) {
        let pin = ModelPin {
            model: NEON_HUB_DEFAULT_MODEL.to_string(),
            model_label: Some(NEON_HUB_DEFAULT_MODEL_LABEL.to_string()),
            ..ModelPin::default()
        };
        return Some((pin, None));
    }
    // Wait until pins are initialized in production so unit tests that don't seed pins keep their
    // minimal command assertions unless they test Claude/Codex/Antigravity explicit launches.
    let (model, label, effort) = crate::agent_model_catalog::preferred_default_model(family)?;
    if !launchable_model(family, &model) {
        return None;
    }
    let pin = ModelPin {
        model,
        effort,
        model_label: Some(label),
        effort_label: None,
    };
    Some((pin, None))
}

/// Fills human-readable display labels for a resolved launch default pin using the live catalog
/// and remembered agent labels, matching `launch_selection.rs`.
fn enriched_preview_pin(
    family: &str,
    model: String,
    effort: Option<String>,
    model_label: Option<String>,
    effort_label: Option<String>,
) -> ModelPin {
    use ghostex_gx_chat_core::menus::catalog::{
        humanize_raw_model_slug, is_placeholder_model_label,
    };
    let entry = crate::agent_model_catalog::catalog_model(family, &model);
    let model_label = model_label
        .filter(|l| !l.trim().is_empty() && !is_placeholder_model_label(l))
        .or_else(|| {
            entry
                .as_ref()
                .and_then(|row| row.get("label").and_then(Value::as_str))
                .filter(|l| !l.trim().is_empty() && !is_placeholder_model_label(l))
                .map(str::to_string)
        })
        .or_else(|| remembered_model_label(family, &model))
        .or_else(|| humanize_raw_model_slug(&model))
        .or_else(|| Some(model.clone()));
    let effort = effort
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| {
            !e.is_empty() && !ghostex_gx_chat_core::menus::catalog::is_placeholder_effort_value(e)
        })
        .or_else(|| {
            entry
                .as_ref()
                .and_then(|row| row.get("defaultEffort").and_then(Value::as_str))
                .map(|e| e.trim().to_ascii_lowercase())
                .filter(|e| !e.is_empty())
        });
    let effort_label = effort.as_deref().map(|eff| {
        effort_label
            .filter(|l| !l.trim().is_empty())
            .or_else(|| remembered_effort_label(family, eff))
            .unwrap_or_else(|| crate::agent_model_catalog::effort_display_label(eff))
    });
    ModelPin {
        model,
        effort,
        model_label,
        effort_label,
    }
}

/// Resolves the concrete `(model, effort)` and display labels a new session of `(agent_id,
/// family, command)` will start on, for instant New Session model-pill display in `/api/readSidebarHud`
/// and mobile summary without waiting for process boot or screen capture.
pub(crate) fn preview_launch_default(
    agent_id: &str,
    family: &str,
    command: Option<&str>,
    settings: Option<&Map<String, Value>>,
) -> Option<ModelPin> {
    let family = pin_family(family)?;
    // 1. Explicit model/effort flags baked into the configured command always win at launch.
    if let Some(cmd) = command.map(str::trim).filter(|c| !c.is_empty()) {
        if let Some(option_agent) =
            crate::session_chat_options::session_chat_option_agent(Some(family))
        {
            if let Some(parsed) =
                crate::session_chat_options::launch_command_selection(option_agent, cmd)
            {
                if let Some(model_choice) = parsed.model {
                    return Some(enriched_preview_pin(
                        family,
                        model_choice.value,
                        parsed.effort.map(|e| e.value),
                        Some(model_choice.label),
                        None,
                    ));
                }
            }
        }
        // A custom agent that runs its own Command starts on that profile's model, not the
        // built-in family default (`launch_plan.rs:pin_remembered_agent_model`).
        if agent_id.starts_with("custom-")
            && crate::acp::custom_command::runs_own_command(family, cmd)
        {
            return None;
        }
    }
    // 2. Authoritative launch default (`agentDefaultModels` -> remembered pin -> catalog).
    if let Some(pin) = resolve_launch_default(family, settings) {
        return Some(enriched_preview_pin(
            family,
            pin.model,
            pin.effort,
            pin.model_label,
            pin.effort_label,
        ));
    }
    // 3. Families that don't force `--model` at launch (Cursor, OpenCode, Hermes): surface their own
    //    configured default for instant display without pinning the CLI command.
    if family == "cursor" {
        if let Some((model, effort)) = cursor_config_default_model() {
            return Some(enriched_preview_pin(family, model, effort, None, None));
        }
    }
    if family == "hermes-agent" {
        if let Some((model, effort)) =
            crate::session_chat_hermes_status::hermes_config_default(command)
        {
            // Hermes' own name for it, as its model picker and status bar show.
            let label = Some(model.clone());
            return Some(enriched_preview_pin(family, model, effort, label, None));
        }
    }
    if family == "opencode" {
        if let Some((model, effort)) = opencode_config_default_model() {
            return Some(enriched_preview_pin(family, model, effort, None, None));
        }
        if let Some((model, label, effort)) =
            crate::agent_model_catalog::preferred_default_model("opencode")
        {
            if launchable_model("opencode", &model) {
                return Some(enriched_preview_pin(
                    family,
                    model,
                    effort,
                    Some(label),
                    None,
                ));
            }
        }
    }
    None
}

fn session_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

/// The default a new session of this family starts on, or `None` when none is known yet or the
/// agent's settings file changed since it was learned (that launch runs the agent's own default
/// and teaches the new one). Always `None` for Hermes, which starts on its own.
pub(crate) fn launch_default(family: &str) -> Option<ModelPin> {
    let family = pin_family(family).filter(|family| !starts_on_own_default(family))?;
    let remembered = store().lock().ok()?.file.defaults.get(family).cloned()?;
    (remembered.settings == settings_snapshot(family)
        && launchable_model(family, &remembered.pin.model))
    .then_some(remembered.pin)
}

/// The model and effort this conversation runs next: what it last ran, or what the user last
/// picked for it. Its resume and wake are launched on it and its pill shows it, so both agree
/// before the agent reports anything.
///
/// CDXC:SessionChat 2026-10-08 DECISION:
/// User: "we should cache the last used model and effort in each conversation fam for the composer since we basically keep that when we resume right?" Each conversation keeps its own last model and effort, here in gxserver so desktop, web and phone read the same value: the last live reading, a chat pick for it (a session-only pick included) the moment it is applied, and a `/model` typed in its terminal ("follow the outside change"). It beats the `--model`/`--effort` its saved command was launched with, which only a chat pick rewrote, so before this a slept conversation could come back on its launch model. New sessions still start on the agent-wide default (CDXC:AgentProviders 2026-10-07 above).
/// SEE-ALSO: agents/resume_plan.rs `with_resume_model_pin` (the relaunch), session_chat_options/launch_selection.rs (the pill), session_chat_codex_picker.rs (a pick records it).
pub(crate) fn session_choice(
    project_id: &str,
    session_id: &str,
    family: &str,
    agent_session_id: Option<&str>,
) -> Option<ModelPin> {
    let family = pin_family(family)?;
    let (reading, hook_state_directory) = {
        let store = store().lock().ok()?;
        let reading = store
            .file
            .sessions
            .get(&session_key(project_id, session_id))
            .filter(|reading| reading.family.is_empty() || reading.family == family)
            .cloned();
        (reading, store.hook_state_directory.clone())
    };
    // Claude writes its statusline on every model or effort change, also while no chat follows the
    // session (a `/model` typed in the terminal pane), so a payload newer than the reading wins.
    let statusline = (family == "claude")
        .then_some(())
        .and(hook_state_directory.zip(agent_session_id))
        .and_then(|(directory, agent_session_id)| {
            crate::session_chat_options::read_claude_statusline_reading(
                &directory,
                agent_session_id,
                false,
            )
        })
        .filter(|(_, written_at)| {
            reading
                .as_ref()
                .is_none_or(|reading| written_at.as_str() > reading.recorded_at.as_str())
        })
        .and_then(|(selection, _)| live_pin(&selection.model, &selection.effort));
    match (statusline, reading) {
        (Some(mut newer), reading) => {
            let same_model = reading
                .filter(|reading| reading.pin.model == newer.model)
                .map(|reading| reading.pin);
            if newer.effort.is_none() || keeps_ultracode(family, same_model.as_ref()) {
                if let Some(remembered) = same_model {
                    newer.effort = remembered.effort;
                    newer.effort_label = remembered.effort_label;
                }
            }
            Some(newer)
        }
        (None, reading) => reading.map(|reading| reading.pin),
    }
    .filter(|pin| launchable_model(family, &pin.model))
}

/// Whether a Claude conversation remembered on Ultracode stays on it although its newer statusline
/// names a rail level.
///
/// CDXC:AgentProviders 2026-12-04 WHY:
/// GitHub #1149: Claude sessions on Ultracode came back on xHigh after the app was updated. Claude's statusline JSON names only the rail level under the Ultracode switch (the 2026-09-29 WHY on `claude_ultracode_on` in session_chat_options/detection.rs), and Claude writes it on every repaint, so it was always newer than the remembered Ultracode and replaced it with that level. The next resume or wake was launched with `--effort xhigh`, which also turns the switch off (claude_launch_ultracode.rs), so the session lost Ultracode, and a coordinator's pickers, which list Low to XHigh plus the level the session is on, no longer offered it. The statusline cannot say the switch went off (`/effort high` leaves it on), so only an input box on screen that shows the switch off (`claude_ultracode` `Some(false)`, also under a custom statusLine that prints no effort) or a chat pick move a conversation off Ultracode. A screen with no input box (asleep, a dialog, an approval, a turn running) proves nothing, so the live readings recorded in `observe_detection` keep Ultracode through it too ([`with_ultracode_kept`]).
fn keeps_ultracode(family: &str, remembered: Option<&ModelPin>) -> bool {
    family == "claude"
        && remembered.and_then(|pin| pin.effort.as_deref()) == Some(CLAUDE_ULTRACODE_EFFORT)
}

/// The effort the chat calls Ultracode, which Claude's statusline never names.
const CLAUDE_ULTRACODE_EFFORT: &str = "ultracode";

/// A live reading of a Claude conversation remembered on Ultracode keeps Ultracode unless the input
/// box shows the switch off (`switch == Some(false)`). With no input box on screen (asleep, a
/// dialog, an approval, a turn running) the effort comes from the statusline or a footer alone,
/// neither of which can name Ultracode, so it proves nothing (the WHY on [`keeps_ultracode`]).
fn with_ultracode_kept(
    agent: Option<&str>,
    project_id: &str,
    session_id: &str,
    mut pin: ModelPin,
    switch: Option<bool>,
) -> ModelPin {
    let Some(family) = agent.map(str::trim).and_then(pin_family) else {
        return pin;
    };
    if family != "claude" || switch == Some(false) {
        return pin;
    }
    let key = session_key(project_id, session_id);
    let remembered = store().lock().ok().and_then(|store| {
        store
            .file
            .sessions
            .get(&key)
            .filter(|reading| reading.pin.model == pin.model)
            .map(|reading| reading.pin.clone())
    });
    if let Some(remembered) =
        remembered.filter(|remembered| keeps_ultracode(family, Some(remembered)))
    {
        pin.effort = remembered.effort;
        pin.effort_label = remembered.effort_label;
    }
    pin
}

/// A pick applied in the chat is this conversation's choice at once, so a session slept before
/// the agent repaints still comes back on it.
pub(crate) fn record_session_choice(
    project_id: &str,
    session_id: &str,
    family: &str,
    pin: ModelPin,
) {
    let Some(family) = pin_family(family) else {
        return;
    };
    let Ok(mut store) = store().lock() else {
        return;
    };
    let key = session_key(project_id, session_id);
    let old = store
        .file
        .sessions
        .get(&key)
        .map(|reading| reading.pin.clone());
    store.file.sessions.insert(
        key,
        SessionReading {
            family: family.to_string(),
            pin: with_known_labels(pin, old.as_ref()),
            recorded_at: crate::agents::now_iso(),
        },
    );
    prune_sessions(&mut store.file.sessions);
    save(&store);
}

/// A closed session restored from Previous Sessions comes back on the model its conversation last
/// ran, which is remembered under the closed session's key.
pub(crate) fn carry_session_choice(from: (&str, &str), to: (&str, &str)) {
    let Ok(mut store) = store().lock() else {
        return;
    };
    let to_key = session_key(to.0, to.1);
    if store.file.sessions.contains_key(&to_key) {
        return;
    }
    let Some(reading) = store
        .file
        .sessions
        .get(&session_key(from.0, from.1))
        .cloned()
    else {
        return;
    };
    store.file.sessions.insert(to_key, reading);
    save(&store);
}

/// The label the agent itself shows for this model, so a launch value reads exactly like the
/// report that later confirms it. Never returns a placeholder ("Default", "Auto", etc.).
pub(crate) fn remembered_model_label(family: &str, model: &str) -> Option<String> {
    remembered_label(family, |pin| {
        (pin.model == model)
            .then(|| pin.model_label.clone())
            .flatten()
            .filter(|label| {
                !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_label(label)
            })
    })
}

pub(crate) fn remembered_effort_label(family: &str, effort: &str) -> Option<String> {
    remembered_label(family, |pin| {
        (pin.effort.as_deref() == Some(effort))
            .then(|| pin.effort_label.clone())
            .flatten()
    })
}

fn remembered_label(family: &str, pick: impl Fn(&ModelPin) -> Option<String>) -> Option<String> {
    let family = pin_family(family)?;
    let store = store().lock().ok()?;
    store
        .file
        .defaults
        .get(family)
        .and_then(|default| pick(&default.pin))
        .or_else(|| {
            store
                .file
                .sessions
                .values()
                .filter(|reading| reading.family == family)
                .find_map(|reading| pick(&reading.pin))
        })
}

/// A chat pick saved as the agent's default. Nothing is kept for Hermes, also not a default an
/// older Ghostex on another computer syncs here.
pub(crate) fn record_default(family: &str, pin: ModelPin) {
    let Some(family) = pin_family(family).filter(|family| !starts_on_own_default(family)) else {
        return;
    };
    let settings = settings_snapshot(family);
    let Ok(mut store) = store().lock() else {
        return;
    };
    let labels = store.file.defaults.get(family).map(|old| old.pin.clone());
    let pin = with_known_labels(pin, labels.as_ref());
    store.file.defaults.insert(
        family.to_string(),
        DefaultPin {
            pin,
            settings,
            recorded_at: crate::agents::now_iso(),
        },
    );
    bump_defaults_generation();
    save(&store);
}

/// Keep labels a pick does not carry when the choice itself is unchanged.
fn with_known_labels(mut pin: ModelPin, old: Option<&ModelPin>) -> ModelPin {
    sanitize_pin(&mut pin);
    if let Some(old) = old {
        if pin.model_label.is_none() && old.model == pin.model {
            pin.model_label = old.model_label.clone().filter(|label| {
                !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_label(label)
            });
        }
        if pin.effort_label.is_none() && old.effort == pin.effort {
            pin.effort_label = old.effort_label.clone();
        }
    }
    pin
}

/// The `runtimeSettings` marker for a session started on `pin` (or on nothing, to learn).
pub(crate) fn session_marker(origin: &str, pin: Option<&ModelPin>) -> Value {
    let mut marker = Map::new();
    marker.insert("origin".to_string(), json!(origin));
    if let Some(pin) = pin {
        marker.insert("model".to_string(), json!(pin.model));
        if let Some(effort) = pin.effort.as_deref() {
            marker.insert("effort".to_string(), json!(effort));
        }
    }
    Value::Object(marker)
}

/// The model and level a live reading (the agent's statusline or screen) names.
pub(crate) fn live_reading(detected: &SessionChatTerminalDetection) -> Option<ModelPin> {
    let options = detected.options.as_ref().filter(|_| detected.attempted)?;
    live_pin(&options.selection.model, &options.selection.effort)
}

/// The model `agent`'s session was last known to run, remembered across gxserver restarts.
pub(crate) fn last_session_model(
    project_id: &str,
    session_id: &str,
    agent: &str,
) -> Option<ModelPin> {
    let store = store().lock().ok()?;
    let reading = store
        .file
        .sessions
        .get(&session_key(project_id, session_id))?;
    (pin_family(agent) == Some(reading.family.as_str())).then(|| reading.pin.clone())
}

/// A live reading (the agent's statusline or screen) teaches the session's last model, and the
/// default when the session runs the agent's own choice. Cheap when nothing changed: the session
/// row is read only for a reading that differs from the remembered one.
pub(crate) fn observe_detection(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    agent: Option<&str>,
    detected: &SessionChatTerminalDetection,
) {
    if !detected.attempted {
        return;
    }
    let Some(pin) = detected.options.as_ref().and_then(|options| {
        let pin = live_pin(&options.selection.model, &options.selection.effort)?;
        Some(with_ultracode_kept(
            agent,
            project_id,
            session_id,
            pin,
            options.selection.claude_ultracode,
        ))
    }) else {
        return;
    };
    if let Some(agent) = agent.map(str::trim).filter(|agent| !agent.is_empty()) {
        observe_coordinator_switch(paths, server_id, project_id, session_id, agent, &pin);
    }
    let Some(family) = agent.map(str::trim).and_then(pin_family) else {
        return;
    };
    let key = session_key(project_id, session_id);
    // A model the CLI would refuse is never remembered (the 2026-11-05 WHY on `launchable_model`),
    // and it replaces what was: kept, the old model would come back on resume, and as Cursor's
    // default on every new session.
    if !launchable_model(family, &pin.model) {
        let (has_reading, has_default) = store().lock().ok().map_or((false, false), |store| {
            (
                store.file.sessions.contains_key(&key),
                store.file.defaults.contains_key(family),
            )
        });
        if !has_reading && !has_default {
            return;
        }
        let forget_default = has_default
            && teaches_default(
                family,
                session_pin_marker(paths, server_id, project_id, session_id).as_ref(),
                &pin,
            );
        let Ok(mut store) = store().lock() else {
            return;
        };
        store.file.sessions.remove(&key);
        if forget_default {
            store.file.defaults.remove(family);
            bump_defaults_generation();
        }
        save(&store);
        return;
    }
    let changed = store().lock().ok().is_some_and(|store| {
        store
            .file
            .sessions
            .get(&key)
            .is_none_or(|reading| reading.pin != pin)
    });
    if !changed {
        return;
    }
    let marker = session_pin_marker(paths, server_id, project_id, session_id);
    let teaches_default = teaches_default(family, marker.as_ref(), &pin);
    let settings = teaches_default.then(|| settings_snapshot(family));
    let Ok(mut store) = store().lock() else {
        return;
    };
    store.file.sessions.insert(
        key,
        SessionReading {
            family: family.to_string(),
            pin: pin.clone(),
            recorded_at: crate::agents::now_iso(),
        },
    );
    prune_sessions(&mut store.file.sessions);
    if let Some(settings) = settings {
        store.file.defaults.insert(
            family.to_string(),
            DefaultPin {
                pin,
                settings,
                recorded_at: crate::agents::now_iso(),
            },
        );
        bump_defaults_generation();
    }
    save(&store);
}

/// The `coordinator` field of a create that sent its client's default model and effort
/// (`agentModel`/`agentEffort`), asking gxserver to start the coordinator on the ones the user
/// last switched a coordinator of that agent to instead ([`apply_coordinator_choice`]). An older
/// gxserver ignores it and starts on the defaults sent.
pub(crate) const COORDINATOR_LAST_MODEL_KEY: &str = "useLastModel";

/// Whether a coordinator of `family` starts on a chosen model, so one is worth remembering.
fn coordinator_family_takes_model(family: &str) -> bool {
    ghostex_gx_chat_core::protocol::coordinator_launch_takes_model(
        preset_agent_family(family).unwrap_or(family),
    )
}

fn coordinator_family_takes_effort(family: &str) -> bool {
    ghostex_gx_chat_core::protocol::coordinator_launch_takes_effort(
        preset_agent_family(family).unwrap_or(family),
    )
}

/// The model and effort the user last switched a coordinator of `family` to, if any.
///
/// CDXC:Coordinators 2026-11-18 DECISION:
/// User (follow-up to GitHub #658): a new coordinator starts on the model and effort the user last switched a coordinator of the same agent (Claude, Codex, OMP, ...) to, in the first-message card's pickers or in the agent's own model switch while it runs; with nothing remembered it keeps today's default (Opus 5.5 High for Claude). The computer that runs the coordinator decides, so it applies to coordinators started from the desktop, web, CLI and phone: their creates send their defaults with `coordinator.useLastModel` ([`COORDINATOR_LAST_MODEL_KEY`]) and gxserver swaps the remembered pair in ([`apply_coordinator_choice`]). It is kept apart from the agent-wide defaults above: a coordinator pick never changes what other sessions start on, and settings sync does not carry it.
/// SEE-ALSO: server/src/coordinators/create.rs (`coordinator_create_params`, the CLI, phone and voice), apps/desktop/src/app/gx_store/create/coordinator.rs (the desktop and web dialog), server/src/session_chat_codex_picker.rs (a chat pick records it), packages/gx-chat-core/src/composer/first_message.rs (the card's confirm line for a low-end pick).
pub(crate) fn coordinator_choice(family: &str) -> Option<ModelPin> {
    let store = store().lock().ok()?;
    store
        .file
        .coordinators
        .get(family)
        .filter(|pin| launchable_model(family, &pin.model))
        .cloned()
}

/// Remembers `pin` as the last model and effort a coordinator of `family` was switched to. A
/// reading without an effort keeps the remembered effort of the same model.
pub(crate) fn record_coordinator_choice(family: &str, mut pin: ModelPin) {
    if !coordinator_family_takes_model(family) || !launchable_model(family, &pin.model) {
        return;
    }
    if !coordinator_family_takes_effort(family) {
        pin.effort = None;
        pin.effort_label = None;
    }
    let Ok(mut store) = store().lock() else {
        return;
    };
    let old = store.file.coordinators.get(family).cloned();
    if pin.effort.is_none() {
        if let Some(old) = old.as_ref().filter(|old| old.model == pin.model) {
            pin.effort = old.effort.clone();
            pin.effort_label = old.effort_label.clone();
        }
    }
    let pin = with_known_labels(pin, old.as_ref());
    if old.as_ref() == Some(&pin) {
        return;
    }
    store.file.coordinators.insert(family.to_string(), pin);
    save(&store);
}

/// The model a coordinator, Ghostex AI or a GBot on agent `agent_id` starts on when none is named:
/// its family's catalog default, and for Neon Hub the default its other new chats start on.
pub(crate) fn coordinator_default_model(agent_id: &str, family: &str) -> Option<String> {
    let key = default_key(agent_id, family);
    if is_neon_hub(key) {
        return resolve_launch_default(key, None).map(|pin| pin.model);
    }
    crate::agent_model_catalog::preferred_default_model(key).map(|(model, _, _)| model)
}

/// A create that asked for it ([`COORDINATOR_LAST_MODEL_KEY`]) starts its coordinator on the
/// remembered model and effort of its agent instead of the defaults it sent; with nothing
/// remembered the defaults stay.
pub(crate) fn apply_coordinator_choice(params: &mut Map<String, Value>, family: Option<&str>) {
    let asked = params
        .get("coordinator")
        .and_then(|coordinator| coordinator.get(COORDINATOR_LAST_MODEL_KEY))
        .and_then(Value::as_bool)
        == Some(true);
    let Some(family) = family.filter(|_| asked) else {
        return;
    };
    let agent_id = params.get("agentId").and_then(Value::as_str);
    let family = default_key(agent_id.unwrap_or_default(), family);
    // The defaults a client sends are its family's, which for Neon Hub is any OpenCode model.
    let neon_hub_default = || {
        is_neon_hub(family)
            .then(|| resolve_launch_default(family, None))
            .flatten()
    };
    let Some(pin) = coordinator_choice(family).or_else(neon_hub_default) else {
        return;
    };
    params.insert("agentModel".to_string(), json!(pin.model));
    params.insert(
        crate::agent_model_follow::SAVED_PICK_PARAM.to_string(),
        json!(true),
    );
    if let Some(effort) = pin
        .effort
        .filter(|effort| {
            ghostex_gx_chat_core::menus::orchestrator_effort::orchestrator_may_use(effort)
        })
        .filter(|_| coordinator_family_takes_effort(family))
    {
        params.insert("agentEffort".to_string(), json!(effort));
    }
}

/// Whether a session's `runtimeSettings` mark it as a coordinator.
fn runtime_is_coordinator(session: &Value) -> bool {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .is_some_and(crate::agents::session_is_coordinator)
}

/// A model pick applied in a coordinator's chat (the first-message card's pickers included)
/// becomes the model its agent's next coordinator starts on. An effort-only pick keeps the model
/// the session was last seen on.
pub(crate) fn record_coordinator_pick(session: &Value, family: &str, model: &str, effort: &str) {
    if !runtime_is_coordinator(session) {
        return;
    }
    let family = session_default_key(session, family);
    let project_id = session.get("projectId").and_then(Value::as_str);
    let session_id = session.get("sessionId").and_then(Value::as_str);
    let model = Some(model.trim())
        .filter(|model| !model.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let key = session_key(project_id?, session_id?);
            coordinator_readings()
                .lock()
                .ok()?
                .get(&key)
                .map(|pin| pin.model.clone())
        });
    let Some(model) = model else {
        return;
    };
    let effort = Some(effort.trim())
        .filter(|effort| !effort.is_empty())
        .map(str::to_string);
    if let (Some(project_id), Some(session_id)) = (project_id, session_id) {
        if let Ok(mut readings) = coordinator_readings().lock() {
            readings.insert(
                session_key(project_id, session_id),
                ModelPin {
                    model: model.clone(),
                    effort: effort.clone(),
                    ..ModelPin::default()
                },
            );
        }
    }
    record_coordinator_choice(
        family,
        ModelPin {
            model,
            effort,
            ..ModelPin::default()
        },
    );
}

/// The last live reading of each session, kept to notice a switch (the first reading is the
/// launch, not a switch).
fn coordinator_readings() -> &'static Mutex<std::collections::HashMap<String, ModelPin>> {
    static READINGS: OnceLock<Mutex<std::collections::HashMap<String, ModelPin>>> = OnceLock::new();
    READINGS.get_or_init(Default::default)
}

/// A coordinator whose live reading moved to another model or effort (a `/model` typed in its
/// terminal, the agent's own switch) teaches its agent's next coordinator. The session row is
/// read only on a change.
fn observe_coordinator_switch(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    family: &str,
    pin: &ModelPin,
) {
    if !coordinator_family_takes_model(family) {
        return;
    }
    let previous = {
        let Ok(mut readings) = coordinator_readings().lock() else {
            return;
        };
        if readings.len() > MAX_SESSION_READINGS {
            readings.clear();
        }
        readings.insert(session_key(project_id, session_id), pin.clone())
    };
    let Some(previous) = previous else {
        return;
    };
    let switched =
        previous.model != pin.model || (pin.effort.is_some() && previous.effort != pin.effort);
    if !switched {
        return;
    }
    let coordinator = crate::storage::open_gxserver_database(paths)
        .ok()
        .and_then(|db| {
            crate::domain::DomainRepository::new(&db, server_id)
                .get_session(project_id, session_id)
                .ok()
                .flatten()
        })
        .filter(|session| {
            runtime_is_coordinator(session) && !moved_by_safety_check(family, session)
        });
    if let Some(session) = coordinator {
        record_coordinator_choice(session_default_key(&session, family), pin.clone());
    }
}

/// Whether the chat runs its model because a safety check stopped Claude, not because someone
/// picked it. BLOCKING (reads the end of the transcript); asked only when a reading changed.
///
/// CDXC:Coordinators 2026-12-24 DECISION:
/// User (Q2705, "Keep my default"): the other model a safety check moved a chat to stays that chat's own. It never replaces the model the user picked for coordinators, whether Claude switched by itself or the user chose to go on with it. Before, a coordinator on Fable that was moved once made the next one start on Opus. Other chats teach no default this way: Claude's always start on a named model.
fn moved_by_safety_check(family: &str, session: &Value) -> bool {
    family == "claude"
        && session
            .pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str)
            .is_some_and(crate::session_chat_claude_model_change::runs_on_fallback_model)
}

/// The session's `runtimeSettings` record of what it was started on.
fn session_pin_marker(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<Value> {
    crate::storage::open_gxserver_database(paths)
        .ok()
        .and_then(|db| {
            crate::domain::DomainRepository::new(&db, server_id)
                .get_session(project_id, session_id)
                .ok()
                .flatten()
        })
        .and_then(|session| {
            session
                .pointer(&format!("/runtimeSettings/{SESSION_PIN_KEY}"))
                .cloned()
        })
}

/// Claude and Codex learn only from a session started without a pin; a pick in the chat records
/// its own default. Cursor has no session-only pick, so its last used model is the default:
/// any session whose report moved away from what it was started on teaches it. Hermes never does.
fn teaches_default(family: &str, marker: Option<&Value>, pin: &ModelPin) -> bool {
    if starts_on_own_default(family) {
        return false;
    }
    let origin = marker
        .and_then(|marker| marker.get("origin"))
        .and_then(Value::as_str);
    if origin == Some(ORIGIN_LEARN) {
        return true;
    }
    if family != "cursor" {
        return false;
    }
    let Some(marker) = marker else {
        return true;
    };
    let started = ModelPin {
        model: marker
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        effort: marker
            .get("effort")
            .and_then(Value::as_str)
            .map(str::to_string),
        ..ModelPin::default()
    };
    !started.same_choice(pin)
}

fn live_pin(
    model: &Option<SessionChatDetectedChoice>,
    effort: &Option<SessionChatDetectedChoice>,
) -> Option<ModelPin> {
    let live = |choice: &SessionChatDetectedChoice| {
        matches!(
            choice.source,
            SessionChatOptionEvidence::Terminal | SessionChatOptionEvidence::Statusline
        )
    };
    let model = model.as_ref().filter(|choice| live(choice))?;
    let effort = effort.as_ref().filter(|choice| live(choice));
    Some(ModelPin {
        model: model.value.clone(),
        effort: effort.map(|choice| choice.value.clone()),
        model_label: Some(model.label.clone()).filter(|label| {
            !label.is_empty()
                && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_label(label)
        }),
        effort_label: effort
            .map(|choice| choice.label.clone())
            .filter(|label| !label.is_empty()),
    })
}

fn prune_sessions(sessions: &mut BTreeMap<String, SessionReading>) {
    while sessions.len() > MAX_SESSION_READINGS {
        let Some(oldest) = sessions
            .iter()
            .min_by(|left, right| left.1.recorded_at.cmp(&right.1.recorded_at))
            .map(|(key, _)| key.clone())
        else {
            return;
        };
        sessions.remove(&oldest);
    }
}

/// The model-related values of the agent's own settings, compared only to notice a change made
/// outside Ghostex (never shown).
pub(crate) fn cursor_cli_config_path() -> PathBuf {
    if let Ok(dir) = std::env::var("CURSOR_CONFIG_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("cli-config.json");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("cursor")
                .join("cli-config.json");
        }
    }
    crate::resume_lookup::home_dir()
        .join(".cursor")
        .join("cli-config.json")
}

fn parse_cursor_cli_config_default(config: &Value) -> Option<(String, Option<String>)> {
    let selected_id = config
        .pointer("/selectedModel/modelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let model_id = selected_id.or_else(|| {
        config
            .pointer("/model/modelId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })?;
    let base = model_id.split_once('[').map_or(model_id, |(b, _)| b.trim());
    if base.is_empty()
        || base.eq_ignore_ascii_case("auto-smart")
        || ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(base)
        || !launchable_model("cursor", model_id)
    {
        return None;
    }
    let params = selected_id
        .and_then(|_| config.pointer("/selectedModel/parameters"))
        .or_else(|| config.pointer(&format!("/modelParameters/{base}")))
        .and_then(Value::as_array);
    let effort = params.and_then(|entries| {
        entries.iter().find_map(|entry| {
            let key = entry.get("id").and_then(Value::as_str)?.trim();
            if matches!(
                key.to_ascii_lowercase().as_str(),
                "effort" | "reasoning" | "reasoning_effort" | "thought_level"
            ) {
                entry
                    .get("value")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(|v| v.to_ascii_lowercase())
            } else {
                None
            }
        })
    });
    Some((model_id.to_string(), effort))
}

/// Concrete default `(model, effort)` configured in Cursor's own `cli-config.json`, or `None`
/// when Cursor has no config file or is set to a placeholder (`auto`, `default`, `auto-smart`).
pub(crate) fn cursor_config_default_model() -> Option<(String, Option<String>)> {
    if cfg!(test) {
        return None;
    }
    let config = fs::read_to_string(cursor_cli_config_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())?;
    parse_cursor_cli_config_default(&config)
}

/// Concrete default `(model, variant)` configured in OpenCode's global config file, for display.
fn opencode_config_default_model() -> Option<(String, Option<String>)> {
    if cfg!(test) {
        return None;
    }
    let path = crate::session_chat_opencode::global_config_path()?;
    let text = fs::read_to_string(path).ok()?;
    let config = crate::session_chat_opencode::read_config(&text).ok()?;
    let model = config
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty() && launchable_model("opencode", v))?
        .to_string();
    let variant = config
        .get("variant")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.to_ascii_lowercase());
    Some((model, variant))
}

/// The `(model, effort)` Codex's `config.toml` names, its active profile first.
///
/// CDXC:AgentProviders 2026-12-24 WHY: with no pick remembered (a new install, or `config.toml` edited since the last one) a new Codex chat was launched with `--model` on the newest Sol, so the model the user set in Codex itself never ran. It is pinned rather than left out of the launch because a Native Codex start without a model also takes the newest Sol (acp/driver_codex/). It is the user's exact choice, so it does not follow newer versions.
fn codex_config_default_model() -> Option<(String, Option<String>)> {
    if cfg!(test) {
        return None;
    }
    let config = settings_snapshot("codex");
    let first = |keys: [&str; 2]| {
        keys.into_iter()
            .filter_map(|key| config.get(key).and_then(Value::as_str))
            .map(str::trim)
            .find(|value| !value.is_empty())
            .map(str::to_string)
    };
    let model =
        first(["profileModel", "model"]).filter(|model| launchable_model("codex", model))?;
    Some((model, first(["profileEffort", "effort"])))
}

fn settings_snapshot(family: &str) -> Value {
    let home = crate::accounts::launch::home().ok();
    let dir = |variable: &str, folder: &str| {
        std::env::var_os(variable)
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(folder)))
    };
    match family {
        "claude" => {
            let settings = dir("CLAUDE_CONFIG_DIR", ".claude")
                .and_then(|dir| fs::read_to_string(dir.join("settings.json")).ok())
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .unwrap_or(Value::Null);
            json!({
                "model": settings.get("model"),
                "effortLevel": settings.get("effortLevel"),
            })
        }
        "codex" => {
            let config = std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    home.as_ref()
                        .map(|home| ghostex_paths::agent_homes::codex_default_home(home))
                })
                .and_then(|dir| fs::read_to_string(dir.join("config.toml")).ok())
                .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok());
            let text = |table: &toml_edit::Item, key: &str| {
                table
                    .get(key)
                    .and_then(|item| item.as_str())
                    .map(str::to_string)
            };
            let Some(config) = config else {
                return Value::Null;
            };
            let root = config.as_item();
            let profile = text(root, "profile");
            let profile_table = profile
                .as_deref()
                .and_then(|name| root.get("profiles").and_then(|profiles| profiles.get(name)));
            json!({
                "model": text(root, "model"),
                "effort": text(root, "model_reasoning_effort"),
                "profile": profile,
                "profileModel": profile_table.and_then(|table| text(table, "model")),
                "profileEffort": profile_table.and_then(|table| text(table, "model_reasoning_effort")),
            })
        }
        "cursor" => {
            let config = fs::read_to_string(cursor_cli_config_path())
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .unwrap_or(Value::Null);
            let model = config
                .pointer("/selectedModel/modelId")
                .or_else(|| config.pointer("/model/modelId"))
                .cloned()
                .unwrap_or(Value::Null);
            let parameters = config
                .pointer("/selectedModel/parameters")
                .or_else(|| {
                    model
                        .as_str()
                        .and_then(|id| config.pointer(&format!("/modelParameters/{id}")))
                })
                .cloned()
                .unwrap_or(Value::Null);
            json!({ "model": model, "parameters": parameters })
        }
        // OpenCode's own default (`model` in its global config, plus a separate `variant` some
        // configs keep); Ghostex never writes it (CDXC:AgentProviders 2026-12-05 in
        // session_chat_opencode/controls.rs), so a change here was made in OpenCode.
        "opencode" => {
            let config = crate::session_chat_opencode::global_config_path()
                .and_then(|path| fs::read_to_string(path).ok())
                .and_then(|text| crate::session_chat_opencode::read_config(&text).ok())
                .unwrap_or(Value::Null);
            json!({ "model": config.get("model"), "variant": config.get("variant") })
        }
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(model: &str, effort: Option<&str>) -> ModelPin {
        ModelPin {
            model: model.to_string(),
            effort: effort.map(str::to_string),
            ..ModelPin::default()
        }
    }

    #[test]
    fn claude_and_codex_learn_only_from_sessions_started_without_a_pin() {
        let learn = session_marker(ORIGIN_LEARN, None);
        let default = session_marker(ORIGIN_DEFAULT, Some(&pin("opus[1m]", Some("high"))));
        let session = session_marker(ORIGIN_SESSION, Some(&pin("sonnet", Some("low"))));
        for family in ["claude", "codex"] {
            assert!(teaches_default(family, Some(&learn), &pin("opus", None)));
            assert!(!teaches_default(
                family,
                Some(&default),
                &pin("sonnet", None)
            ));
            assert!(!teaches_default(family, Some(&session), &pin("opus", None)));
            assert!(!teaches_default(family, None, &pin("opus", None)));
        }
    }

    #[test]
    fn cursor_learns_its_last_used_model() {
        let started = session_marker(ORIGIN_DEFAULT, Some(&pin("grok-4.7", Some("high"))));
        assert!(!teaches_default(
            "cursor",
            Some(&started),
            &pin("grok-4.7", Some("high"))
        ));
        assert!(teaches_default(
            "cursor",
            Some(&started),
            &pin("gpt-6", Some("high"))
        ));
        assert!(teaches_default(
            "cursor",
            Some(&started),
            &pin("grok-4.7", Some("low"))
        ));
        assert!(teaches_default("cursor", None, &pin("grok-4.7", None)));
    }

    #[test]
    fn a_cursor_model_name_is_never_launched_as_its_model() {
        for name in [
            "Auto Balance",
            "Grok 4.7  High Fast\u{200b}\u{200b}",
            "Auto",
            "",
        ] {
            assert!(!launchable_model("cursor", name), "{name:?}");
        }
        for id in [
            "auto",
            "grok-4.7",
            "composer-2.5",
            "claude-opus-4-8[context=1m,effort=high,fast=false]",
        ] {
            assert!(launchable_model("cursor", id), "{id}");
        }
        assert!(launchable_model("claude", "opus[1m]"));
        assert!(launchable_model("codex", "gpt-5.6-sol"));
    }

    /// GitHub #422's `agent-model-pins.json`: the Auto Balance name learned as Cursor's default
    /// and a session's reading, beside pins that launch.
    #[test]
    fn loading_drops_the_pins_the_cli_refuses() {
        let mut file: PinFile = serde_json::from_value(json!({
            "defaults": {
                "cursor": { "pin": { "model": "Auto Balance", "modelLabel": "Auto Balance" },
                            "settings": { "model": "auto-smart", "parameters": [{ "id": "optimize_for", "value": "balanced" }] } },
                "claude": { "pin": { "model": "opus[1m]", "effort": "high" } }
            },
            "sessions": {
                "P1:G1": { "family": "cursor", "pin": { "model": "Auto Balance", "modelLabel": "Auto Balance" } },
                "P1:G2": { "family": "cursor", "pin": { "model": "grok-4.7", "effort": "medium" } },
                "P1:G3": { "family": "codex", "pin": { "model": "gpt-5.6-sol", "effort": "high" } }
            }
        }))
        .expect("the reported file parses");
        assert!(drop_unlaunchable_pins(&mut file));
        assert_eq!(file.defaults.keys().collect::<Vec<_>>(), ["claude"]);
        assert_eq!(file.sessions.keys().collect::<Vec<_>>(), ["P1:G2", "P1:G3"]);
        assert!(!drop_unlaunchable_pins(&mut file));
    }

    /// The footer the reporter's Cursor drew: its reading keeps the name, which is never pinned.
    #[test]
    fn the_auto_balance_footer_makes_no_launchable_pin() {
        let selection = crate::session_chat_options::match_cursor_statusline(
            "  New Agent \u{b7} Auto Balance \u{b7} 0 used",
        )
        .expect("the footer reads");
        let pin = live_pin(&selection.model, &selection.effort).expect("a live reading");
        assert_eq!(pin.model, "Auto Balance");
        assert!(!launchable_model("cursor", &pin.model));
    }

    #[test]
    fn only_live_evidence_makes_a_reading() {
        let choice = |source| SessionChatDetectedChoice {
            value: "opus[1m]".to_string(),
            label: "Opus 5.5 (1M)".to_string(),
            source,
        };
        assert!(live_pin(&Some(choice(SessionChatOptionEvidence::Launch)), &None).is_none());
        assert!(live_pin(&Some(choice(SessionChatOptionEvidence::Transcript)), &None).is_none());
        let reading = live_pin(&Some(choice(SessionChatOptionEvidence::Statusline)), &None)
            .expect("statusline reading");
        assert_eq!(reading.model_label.as_deref(), Some("Opus 5.5 (1M)"));
    }
}
