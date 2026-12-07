//! API prices for the Usage window's cost (usage_summary.rs): the public LiteLLM price list,
//! fetched at most once a day and kept on disk, and the user's own prices for models it lacks.
//!
//! CDXC:AgentProviders 2026-12-03 DECISION:
//! User (Q5827, "api prices"): a subscription has no per-token bill, so the Usage window's Cost is
//! what the same tokens would cost at the public API prices, and it says so ("at API prices").
//! User (Q5864, "own prices"): a model the list has no price for shows as Unpriced, and the user
//! can give it prices of their own (per million tokens), which win over the list.
//! User, 2026-12-05 ("do the 6 u recommend", the research's recommendation): Cost stays this
//! API-price estimate for every agent; the cost an agent records itself (OpenCode, Pi, OMP, Grok
//! Build) counts only for a model the list has no price for (usage_summary.rs `aggregate`), and a
//! model with neither stays Unpriced.
//! WHY the LiteLLM list: it is the public, maintained price table the other agent GUI's Usage page
//! reads (Q5826 note: "same thing basically with all the features there"); it carries cache read
//! and write prices and the long-prompt tiers. GHOSTEX_USAGE_PRICES_REMOTE=off stops the fetch.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{OnceLock, RwLock},
    time::{Duration, SystemTime},
};

use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;

const PRICE_LIST_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";
const OPT_OUT_ENV: &str = "GHOSTEX_USAGE_PRICES_REMOTE";
const REFRESH_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);
const MAX_LIST_BYTES: u64 = 32 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const OVERRIDES_FILE: &str = "usage-model-prices.json";
/// Claude's own aliases name no single model, so they are never priced.
const NEVER_PRICED: [&str; 6] = [
    "opus",
    "sonnet",
    "haiku",
    "fable",
    "synthetic",
    "<synthetic>",
];

/// A model's prices in dollars per token.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

/// A model's prices, with the higher prices that apply once a request's prompt passes a size.
#[derive(Clone, Debug, Default)]
pub(super) struct Price {
    pub base: Rates,
    /// (prompt tokens above which these apply, the prices), smallest first.
    pub tiers: Vec<(u64, Rates)>,
}

impl Price {
    /// The prices for one request whose prompt (all input, cached or not) is `prompt` tokens.
    pub fn for_prompt(&self, prompt: u64) -> Rates {
        self.tiers
            .iter()
            .rev()
            .find(|(above, _)| prompt > *above)
            .map(|(_, rates)| *rates)
            .unwrap_or(self.base)
    }
}

#[derive(Default)]
struct PriceState {
    list: HashMap<String, Price>,
    list_updated: Option<SystemTime>,
    overrides: HashMap<String, Rates>,
    overrides_loaded: bool,
    fetching: bool,
    last_attempt: Option<SystemTime>,
    loaded_from_disk: bool,
}

fn state() -> &'static RwLock<PriceState> {
    static STATE: OnceLock<RwLock<PriceState>> = OnceLock::new();
    STATE.get_or_init(|| RwLock::new(PriceState::default()))
}

fn list_path(paths: &GxserverPaths) -> PathBuf {
    paths
        .app_cache_dir
        .join("usage-prices")
        .join("litellm.json")
}

fn overrides_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_config_dir.join(OVERRIDES_FILE)
}

fn number(entry: &Value, key: &str) -> Option<f64> {
    entry.get(key).and_then(Value::as_f64).filter(|v| *v >= 0.0)
}

/// One LiteLLM entry's prices; None when it has no token prices (an image or audio model).
fn parse_price(entry: &Value) -> Option<Price> {
    let input = number(entry, "input_cost_per_token")?;
    let output = number(entry, "output_cost_per_token").unwrap_or(0.0);
    // A missing cache price is charged as input, as the API does for models without caching.
    let base = Rates {
        input,
        output,
        cache_read: number(entry, "cache_read_input_token_cost").unwrap_or(input),
        cache_write: number(entry, "cache_creation_input_token_cost").unwrap_or(input),
    };
    let mut tiers: Vec<(u64, Rates)> = Vec::new();
    for key in entry.as_object()?.keys() {
        let Some(rest) = key.strip_prefix("input_cost_per_token_above_") else {
            continue;
        };
        let Some(size) = rest.strip_suffix("_tokens") else {
            continue;
        };
        let Some(above) = size
            .strip_suffix('k')
            .and_then(|k| k.parse::<u64>().ok())
            .map(|k| k * 1000)
        else {
            continue;
        };
        let tier_input = number(entry, key).unwrap_or(base.input);
        let tier = Rates {
            input: tier_input,
            output: number(entry, &format!("output_cost_per_token_above_{size}_tokens"))
                .unwrap_or(base.output),
            cache_read: number(
                entry,
                &format!("cache_read_input_token_cost_above_{size}_tokens"),
            )
            .unwrap_or(base.cache_read),
            cache_write: number(
                entry,
                &format!("cache_creation_input_token_cost_above_{size}_tokens"),
            )
            .unwrap_or(base.cache_write),
        };
        tiers.push((above, tier));
    }
    tiers.sort_by_key(|(above, _)| *above);
    Some(Price { base, tiers })
}

fn parse_list(text: &str) -> Option<HashMap<String, Price>> {
    let value: Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    let list: HashMap<String, Price> = object
        .iter()
        .filter_map(|(name, entry)| Some((name.to_ascii_lowercase(), parse_price(entry)?)))
        .collect();
    (!list.is_empty()).then_some(list)
}

fn load_disk(paths: &GxserverPaths, state: &mut PriceState) {
    if !state.loaded_from_disk {
        state.loaded_from_disk = true;
        let path = list_path(paths);
        if let Some(list) = fs::read_to_string(&path).ok().and_then(|t| parse_list(&t)) {
            state.list = list;
            state.list_updated = fs::metadata(&path).and_then(|m| m.modified()).ok();
        }
    }
    if !state.overrides_loaded {
        state.overrides_loaded = true;
        state.overrides = read_overrides(&overrides_path(paths));
    }
}

fn read_overrides(path: &Path) -> HashMap<String, Rates> {
    let Some(value) = fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return HashMap::new();
    };
    value["models"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(model, row)| Some((model.to_ascii_lowercase(), per_million(row)?)))
        .collect()
}

/// A row of the user's prices (dollars per million tokens) as per-token rates.
fn per_million(row: &Value) -> Option<Rates> {
    let input = number(row, "input")?;
    let output = number(row, "output")?;
    let million = 1_000_000.0;
    Some(Rates {
        input: input / million,
        output: output / million,
        cache_read: number(row, "cacheRead").unwrap_or(input) / million,
        cache_write: number(row, "cacheWrite").unwrap_or(input) / million,
    })
}

fn rates_json(rates: &Rates) -> Value {
    let million = 1_000_000.0;
    json!({
        "input": rates.input * million,
        "output": rates.output * million,
        "cacheRead": rates.cache_read * million,
        "cacheWrite": rates.cache_write * million,
    })
}

/// Starts a fetch of the price list when the copy on disk is older than a day (or missing), at
/// most every ten minutes after a failure. Never waits for it.
fn refresh_in_background(paths: &GxserverPaths) {
    if std::env::var(OPT_OUT_ENV).is_ok_and(|v| v.eq_ignore_ascii_case("off")) {
        return;
    }
    let now = SystemTime::now();
    {
        let mut state = state().write().unwrap_or_else(|e| e.into_inner());
        let fresh = state
            .list_updated
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age < REFRESH_EVERY);
        let tried_lately = state
            .last_attempt
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age < RETRY_AFTER);
        if fresh || tried_lately || state.fetching {
            return;
        }
        state.fetching = true;
        state.last_attempt = Some(now);
    }
    let path = list_path(paths);
    std::thread::spawn(move || {
        let fetched = fetch_list();
        let mut state = state().write().unwrap_or_else(|e| e.into_inner());
        state.fetching = false;
        if let Some((text, list)) = fetched {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = write_atomic(&path, text.as_bytes());
            state.list = list;
            state.list_updated = Some(SystemTime::now());
        }
    });
}

fn fetch_list() -> Option<(String, HashMap<String, Price>)> {
    let agent: ureq::Agent = crate::http_agent::config()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .user_agent("ghostex-gxserver")
        .build()
        .into();
    let response = agent.get(PRICE_LIST_URL).call().ok()?;
    let text = response
        .into_body()
        .with_config()
        .limit(MAX_LIST_BYTES)
        .read_to_string()
        .ok()?;
    let list = parse_list(&text)?;
    Some((text, list))
}

/// Writes `path` whole or not at all (a sibling file renamed over it).
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path)
}

/// The names to look a transcript's model up by, most specific first: as written, without a
/// context suffix (`[1m]`), a date (`-20251101`) or Antigravity's thinking level (`-high`), and
/// with the providers' prefixes.
///
/// CDXC:AgentProviders 2026-12-04 WHY:
/// Antigravity's step log names the model with its thinking level (`gemini-4-neon-high`), which
/// LiteLLM does not list; the level changes how many tokens are spent, not their price, so it is
/// priced as the base model. LiteLLM keeps Google's own API prices (Google AI Studio) under
/// `gemini/` (`gemini/gemini-4-neon`), so that prefix is tried with the others.
///
/// CDXC:AgentProviders 2026-12-05 WHY:
/// OpenCode, Grok Build, Pi and OMP run models of many makers, and LiteLLM keeps each maker's own
/// API prices under the maker's prefix (`xai/grok-build-0.1`, `deepseek/deepseek-flash`,
/// `moonshot/kimi-k3`, `zai/glm-5.3`, ...), so those prefixes are tried too, after the bare name
/// and the earlier three. A name the agent wrote with a reseller's prefix (`moonshotai/kimi-k3`)
/// is looked up by its bare name under each maker. `opencode_go/` (OpenCode's own paid models) is
/// last, as it only holds names the makers' lists don't.
const PREFIXES: [&str; 12] = [
    "anthropic",
    "openai",
    "gemini",
    "xai",
    "deepseek",
    "moonshot",
    "zai",
    "minimax",
    "xiaomi_mimo",
    "mistral",
    "dashscope",
    "opencode_go",
];

fn model_alias(name: &str) -> Option<&'static str> {
    match name {
        "gemini-pro-default" => Some("gemini-3.1-pro"),
        "gemini-3.7-flash-control" => Some("gemini-3.7-flash"),
        "claude-4-sonnet" => Some("claude-sonnet-4"),
        "claude-4.5-haiku" | "claude-4-5-haiku" => Some("claude-haiku-4-5"),
        "claude-4.5-opus" | "claude-4-5-opus" => Some("claude-opus-4-5"),
        "claude-4.5-sonnet" | "claude-4-5-sonnet" => Some("claude-sonnet-4-5"),
        "claude-4.6-opus" | "claude-4-6-opus" => Some("claude-opus-4-6"),
        "claude-4.6-sonnet" | "claude-4-6-sonnet" => Some("claude-sonnet-4-6"),
        "claude-4.7-opus" | "claude-4-7-opus" => Some("claude-opus-4-7"),
        "claude-4.8-opus" | "claude-4-8-opus" => Some("claude-opus-4-8"),
        _ => None,
    }
}

fn candidates(model: &str) -> Vec<String> {
    let mut names = Vec::new();
    let lower = model.trim().to_ascii_lowercase();
    let without_suffix = lower
        .split_once('[')
        .map(|(name, _)| name.trim().to_string())
        .unwrap_or_else(|| lower.clone());
    let bare = without_suffix
        .rsplit_once('/')
        .map(|(_, name)| name.to_string())
        .unwrap_or_else(|| without_suffix.clone());
    let unprefixed = ["antigravity-", "cursor-", "openai-", "xai-"]
        .iter()
        .find_map(|prefix| bare.strip_prefix(prefix))
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let working = unprefixed.as_deref().unwrap_or(&bare);
    let undated = working
        .rsplit_once('-')
        .filter(|(_, date)| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
        .map(|(name, _)| name.to_string());
    let base_level = [
        "-minimal",
        "-xhigh",
        "-low",
        "-medium",
        "-high",
        "-thinking",
        "-control",
    ]
    .iter()
    .find_map(|level| working.strip_suffix(level))
    .filter(|name| !name.is_empty())
    .map(str::to_string);
    let aliased = [Some(working), base_level.as_deref(), undated.as_deref()]
        .into_iter()
        .flatten()
        .find_map(model_alias)
        .map(str::to_string);
    for name in [
        Some(lower.clone()),
        Some(without_suffix),
        Some(bare),
        unprefixed,
        undated,
        base_level,
        aliased,
    ]
    .into_iter()
    .flatten()
    {
        let prefixed = PREFIXES.iter().map(|prefix| format!("{prefix}/{name}"));
        for candidate in std::iter::once(name.clone()).chain(prefixed) {
            if !names.contains(&candidate) {
                names.push(candidate);
            }
        }
    }
    names
}

/// The prices in effect: the list (from disk at first, then the day's fetch) and the user's own.
pub(super) struct PriceBook {
    list: HashMap<String, Price>,
    overrides: HashMap<String, Rates>,
    pub list_updated: Option<SystemTime>,
}

impl PriceBook {
    /// The prices for `model`, None when it has no known price.
    pub fn price(&self, model: &str) -> Option<Price> {
        let key = model.trim().to_ascii_lowercase();
        if let Some(rates) = self.overrides.get(&key) {
            return Some(Price {
                base: *rates,
                tiers: Vec::new(),
            });
        }
        if key.is_empty() || NEVER_PRICED.contains(&key.as_str()) {
            return None;
        }
        candidates(&key)
            .iter()
            .find_map(|name| self.list.get(name).cloned())
    }

    /// The user's prices, for the window's prices editor.
    pub fn overrides_json(&self) -> Value {
        let mut models: Vec<_> = self.overrides.iter().collect();
        models.sort_by(|a, b| a.0.cmp(b.0));
        Value::Object(
            models
                .into_iter()
                .map(|(model, rates)| (model.clone(), rates_json(rates)))
                .collect::<Map<String, Value>>(),
        )
    }

    /// The list's prices for `model` per million tokens, for the editor's "Automatic" row.
    pub fn list_json(&self, model: &str) -> Value {
        let key = model.trim().to_ascii_lowercase();
        candidates(&key)
            .iter()
            .find_map(|name| self.list.get(name))
            .map(|price| rates_json(&price.base))
            .unwrap_or(Value::Null)
    }
}

/// The prices in effect now, starting a fetch of the list when it is due. With no list on disk
/// yet (the first open on a computer), waits up to `first_wait` for that fetch, so the window's
/// first answer is not all "no price".
pub(super) fn book(paths: &GxserverPaths, first_wait: Duration) -> PriceBook {
    {
        let mut state = state().write().unwrap_or_else(|e| e.into_inner());
        load_disk(paths, &mut state);
    }
    refresh_in_background(paths);
    let deadline = std::time::Instant::now() + first_wait;
    while std::time::Instant::now() < deadline {
        let state = state().read().unwrap_or_else(|e| e.into_inner());
        if !state.list.is_empty() || !state.fetching {
            break;
        }
        drop(state);
        std::thread::sleep(Duration::from_millis(100));
    }
    let state = state().read().unwrap_or_else(|e| e.into_inner());
    PriceBook {
        list: state.list.clone(),
        overrides: state.overrides.clone(),
        list_updated: state.list_updated,
    }
}

/// Sets or clears (`remove`) the user's own prices for one model, in dollars per million tokens.
pub(super) fn set_override(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, String> {
    let model = params
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty() && m.len() < 256)
        .ok_or("Choose a model.")?
        .to_ascii_lowercase();
    let mut state = state().write().unwrap_or_else(|e| e.into_inner());
    load_disk(paths, &mut state);
    if params.get("remove").and_then(Value::as_bool) == Some(true) {
        state.overrides.remove(&model);
    } else {
        let row = Value::Object(params.clone());
        let rates = per_million(&row).ok_or("Enter the input and output prices.")?;
        state.overrides.insert(model, rates);
    }
    let models: Map<String, Value> = state
        .overrides
        .iter()
        .map(|(model, rates)| (model.clone(), rates_json(rates)))
        .collect();
    let path = overrides_path(paths);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text =
        serde_json::to_vec_pretty(&json!({ "models": models })).map_err(|e| e.to_string())?;
    write_atomic(&path, &text).map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true }))
}
