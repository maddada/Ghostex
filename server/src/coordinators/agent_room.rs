//! Whether an agent's accounts have room for a new thread, and when they have it again: the one
//! rule behind `ghostex coordinator status`'s Usage room and `start-thread --work` (in the command
//! line's `ghostex_cli/coordinator/usage_room.rs`, which has the user's decisions on LOW, OUT and
//! "usable") and "No room" in Settings > Agents > Coordinators > Thread models.
//! It reads rows of the `/api/agentAccounts` `roster`.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

/// An account at this share of its 7d window (or any window longer than 5h, such as a usage-only
/// account's month) or more is close to out: days of work are gone when it fills.
pub const LONG_PERCENT: f64 = 80.0;

/// An account at this share of its 5h window or more is close to out, unless that window resets
/// within `SHORT_RESET_HOURS`: one long thread turn can take it from here to its limit.
pub const SHORT_PERCENT: f64 = 95.0;

/// A 5h window that resets sooner than this is waited out by Ghostex, not a LOW.
const SHORT_RESET_HOURS: i64 = 1;

pub fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// The roster provider an agent id runs on: a built-in id, or a custom launcher named after its
/// family (`custom-claude-70-…`).
pub fn provider_of(agent_id: &str) -> Option<&'static str> {
    let id = agent_id.strip_prefix("custom-").unwrap_or(agent_id);
    [
        ("claude", "claude"),
        ("codex", "codex"),
        ("antigravity", "antigravity"),
        ("agy", "antigravity"),
        ("cursor", "cursor"),
        ("copilot", "copilot"),
        ("grok", "grok"),
    ]
    .into_iter()
    .find(|(family, _)| id == *family || id.starts_with(&format!("{family}-")))
    .map(|(_, provider)| provider)
}

/// The roster's accounts that count: saved ones and the ones that only show usage, without those
/// the user turned off.
pub fn counted_rows(roster: &Value) -> Vec<&Value> {
    roster["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["registered"] == true)
        .chain(roster["usageAccounts"].as_array().into_iter().flatten())
        .filter(|row| row["userDisabled"] != true)
        .collect()
}

/// An account's windows for all its usage, without those of single models and its spending.
pub fn account_windows(row: &Value) -> Vec<&Value> {
    row["usage"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|window| window["model"].is_null() && window["id"] != "spend")
        .collect()
}

/// When a window resets, `None` when it doesn't say or that is past.
fn resets_at(window: &Value, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    window["resetsAt"]
        .as_str()
        .and_then(parse_time)
        .filter(|at| *at > now)
}

/// One account's room.
pub struct AccountRoom {
    pub ready: bool,
    /// Ghostex's automatic switching may pick it (ready or not).
    pub automatic: bool,
    /// Both: a thread may run on it without asking the user.
    pub usable: bool,
    pub signed_out: bool,
    /// The fullest account-wide window's percent, `None` with no reading.
    pub used: Option<f64>,
    /// The fullest window that is not the 5h one (7d, a month), `None` with none.
    long: Option<f64>,
    /// The 5h window's percent and when it resets, `None` with no 5h window.
    short: Option<(f64, Option<DateTime<Utc>>)>,
    /// The limits single models have of their own (Fable's week), by model name, each with when
    /// it resets.
    models: BTreeMap<String, (f64, Option<DateTime<Utc>>)>,
    /// When the last window that keeps new threads off it (full, or low as in [`Self::low`])
    /// resets; `None` without one, or when one doesn't say.
    room_at: Option<DateTime<Utc>>,
    /// The share of its longest window that is still unused at its reset when it goes on at the
    /// pace of that window so far; `None` when it says no percent or no reset.
    unused: Option<f64>,
    /// The same of the windows single models have of their own.
    unused_models: BTreeMap<String, f64>,
}

/// How long a usage window runs, from its label ("5h", "7d", "Mo").
fn window_hours(window: &Value) -> Option<f64> {
    if let Some(seconds) = window["limitWindowSeconds"].as_u64().filter(|s| *s > 0) {
        return Some(seconds as f64 / 3600.0);
    }
    // Model-scoped windows include the model name, e.g. "Claude/GPT 5h" or "Fable 7d".
    let label = window["label"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let label = label
        .rsplit_once(' ')
        .filter(|(_, tail)| {
            tail.starts_with(|c: char| c.is_ascii_digit()) || tail.starts_with("mo")
        })
        .map_or(label.as_str(), |(_, tail)| tail);
    if label.starts_with("mo") || window["id"] == "month" {
        return Some(30.0 * 24.0);
    }
    let digits = label.trim_end_matches(|c: char| !c.is_ascii_digit());
    let count: f64 = digits.parse().ok()?;
    match label[digits.len()..].trim() {
        "h" => Some(count),
        "d" => Some(count * 24.0),
        "w" => Some(count * 7.0 * 24.0),
        _ => None,
    }
}

/// What of a window is left at its reset when it goes on as it did so far, in percent.
///
/// CDXC:Coordinators 2027-01-02 DECISION:
/// User (Q4254, GitHub #3686): a kind of work can start with the model that has most left before its reset. What counts is what would be wasted, not what looks emptiest now: a week 40% used that resets tomorrow leaves half, one 20% used after a day runs out before its reset.
fn unused_at_reset(window: &Value, now: DateTime<Utc>) -> Option<f64> {
    let used = window["usedPercent"].as_f64()?;
    let length = window_hours(window)?;
    let to_go = (resets_at(window, now)? - now).num_seconds() as f64 / 3600.0;
    // A tenth of the window at least, so its first message isn't taken for its pace.
    let gone = (length - to_go).max(length / 10.0);
    Some((100.0 - used - used / gone * to_go).clamp(0.0, 100.0))
}

impl AccountRoom {
    pub fn of(row: &Value, now: DateTime<Utc>) -> Self {
        let usage_only = row["usageOnly"] == true;
        let windows = account_windows(row);
        let used = windows
            .iter()
            .filter_map(|window| window["usedPercent"].as_f64())
            .reduce(f64::max);
        let long = windows
            .iter()
            .filter(|window| window["label"] != "5h")
            .filter_map(|window| window["usedPercent"].as_f64())
            .reduce(f64::max);
        let short = windows
            .iter()
            .filter(|window| window["label"] == "5h")
            .filter_map(|window| {
                Some((
                    window["usedPercent"].as_f64()?,
                    window["resetsAt"].as_str().and_then(parse_time),
                ))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let room_at = windows
            .iter()
            .filter(|window| {
                let least = if window["label"] == "5h" {
                    SHORT_PERCENT
                } else {
                    LONG_PERCENT
                };
                window["usedPercent"].as_f64().unwrap_or(0.0) >= least
            })
            .map(|window| resets_at(window, now))
            .collect::<Option<Vec<_>>>()
            .and_then(|resets| resets.into_iter().max());
        // An older gxserver's roster has no `autoSwitchable`: `eligible` is the same setting.
        let automatic = usage_only
            || row
                .get("autoSwitchable")
                .and_then(Value::as_bool)
                .unwrap_or(row["eligible"] == true);
        let ready = if usage_only {
            // A failed read keeps its last numbers (`usageStale`); they still say how much is left.
            let read =
                row["status"] == "ready" || (row["status"] == "unavailable" && used.is_some());
            read && used.is_none_or(|used| used < 100.0)
        } else {
            row["state"] == "ready" && row["userDisabled"] != true
        };
        Self {
            ready,
            automatic,
            usable: ready && automatic,
            signed_out: if usage_only {
                row["status"] == "loginRequired"
            } else {
                row["state"] == "needsSignIn" || row["loginExpired"] == true
            },
            used,
            long,
            short,
            models: row["usage"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|window| window["id"] != "spend")
                .filter_map(|window| {
                    Some((
                        window["model"].as_str()?.trim().to_string(),
                        (window["usedPercent"].as_f64()?, resets_at(window, now)),
                    ))
                })
                .filter(|(model, _)| !model.is_empty())
                .collect(),
            room_at,
            unused: windows
                .iter()
                .filter_map(|window| Some((window_hours(window)?, unused_at_reset(window, now)?)))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, left)| left),
            unused_models: row["usage"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|window| window["id"] != "spend")
                .filter_map(|window| {
                    let model = window["model"].as_str()?.trim();
                    Some((model.to_string(), unused_at_reset(window, now)?))
                })
                .filter(|(model, _)| !model.is_empty())
                .collect(),
        }
    }

    /// Close to out: its long window is at `LONG_PERCENT`, or its 5h window at `SHORT_PERCENT`
    /// with an hour or more before it resets (no reset time counts as more than an hour).
    fn low(&self, now: DateTime<Utc>) -> bool {
        self.long.is_some_and(|used| used >= LONG_PERCENT)
            || self.short.is_some_and(|(used, resets)| {
                used >= SHORT_PERCENT
                    && resets
                        .is_none_or(|at| at - now >= chrono::Duration::hours(SHORT_RESET_HOURS))
            })
    }
}

/// What the accounts of one agent come to: `flag` (`out`, `low`, `lastAccount` or null), the same
/// for models with a limit of their own (`modelFlags`), when there is room again (`roomAt`,
/// `modelRoomAt`), whether only signing in helps (`signedOut`), and what its usable accounts would
/// waste together at their resets (`unused`, `unusedModels`).
pub fn agent_room(accounts: &[&AccountRoom], now: DateTime<Utc>) -> Value {
    let usable: Vec<&AccountRoom> = accounts.iter().copied().filter(|a| a.usable).collect();
    // The accounts a thread could ever run on without asking: one usable account left of
    // several of those is a warning; manual-only and turned-off ones never were in the pool.
    let pool: Vec<&AccountRoom> = accounts.iter().copied().filter(|a| a.automatic).collect();
    let all_read = usable.iter().all(|account| account.used.is_some());
    let flag = if accounts.is_empty() {
        None
    } else if usable.is_empty() {
        Some("out")
    } else if all_read && usable.iter().all(|a| a.low(now)) {
        Some("low")
    } else if usable.len() == 1 && pool.len() > 1 {
        Some("lastAccount")
    } else {
        None
    };
    // A model whose own limit is low or full on every account a thread may use.
    let mut model_flags = Map::new();
    let mut model_room_at = Map::new();
    for model in usable.first().into_iter().flat_map(|a| a.models.keys()) {
        let least = usable
            .iter()
            .map(|account| account.models.get(model).map_or(0.0, |(used, _)| *used))
            .fold(f64::INFINITY, f64::min);
        let flag = if least >= 100.0 {
            "out"
        } else if least >= LONG_PERCENT {
            "low"
        } else {
            continue;
        };
        model_flags.insert(model.clone(), json!(flag));
        let at = usable
            .iter()
            .filter_map(|account| account.models.get(model)?.1)
            .min();
        if let Some(at) = at {
            model_room_at.insert(model.clone(), json!(at.to_rfc3339()));
        }
    }
    let room_at = pool
        .iter()
        .filter(|account| !account.signed_out)
        .filter_map(|account| account.room_at)
        .min();
    let unused = usable
        .iter()
        .filter_map(|account| account.unused)
        .reduce(|a, b| a + b);
    let mut unused_models: BTreeMap<&str, f64> = BTreeMap::new();
    for (model, left) in usable.iter().flat_map(|account| &account.unused_models) {
        *unused_models.entry(model).or_default() += left;
    }
    json!({
        "unused": unused,
        "unusedModels": unused_models,
        "flag": flag,
        "modelFlags": model_flags,
        "roomAt": room_at.map(|at| at.to_rfc3339()),
        "modelRoomAt": model_room_at,
        "signedOut": !pool.is_empty() && pool.iter().all(|account| account.signed_out),
    })
}

/// Whether the limit called `name` ("Fable", "Claude/GPT") is one of `model`'s, in lower case.
fn names_model(name: &str, model: &str) -> bool {
    let name = name.to_lowercase();
    let mut parts = name.split('/').map(str::trim);
    parts.any(|part| !part.is_empty() && model.contains(part))
}

/// Antigravity's own numbers are Gemini's; its Claude and GPT models share the "Claude/GPT" limit
/// (accounts/usage_only `window_counts`).
fn shares_a_limit(provider: &str, model: &str) -> bool {
    provider == "antigravity" && ["claude", "gpt"].iter().any(|name| model.contains(name))
}

/// The roster's accounts of `provider` as one [`agent_room`].
fn room_of(rows: &[&Value], provider: &str, now: DateTime<Utc>) -> Value {
    let accounts: Vec<AccountRoom> = rows
        .iter()
        .filter(|row| row["provider"] == provider)
        .map(|row| AccountRoom::of(row, now))
        .collect();
    agent_room(&accounts.iter().collect::<Vec<_>>(), now)
}

/// What `pick`'s agent would waste, all accounts a thread may use together; a model with a limit of
/// its own wastes no more than that leaves. `agents` are [`agent_room`]s with their `agent`.
fn unused_of(agents: &[Value], pick: &Value) -> Option<f64> {
    let provider = provider_of(pick["agent"].as_str()?)?;
    let row = agents.iter().find(|row| row["agent"] == provider)?;
    let model = pick["model"].as_str().unwrap_or_default().to_lowercase();
    let own = row["unusedModels"].as_object().and_then(|models| {
        models
            .iter()
            .find(|(name, _)| names_model(name, &model))
            .and_then(|(_, left)| left.as_f64())
    });
    let all = row["unused"].as_f64();
    match (own, all) {
        (Some(own), Some(_)) if shares_a_limit(provider, &model) => Some(own),
        (Some(own), Some(all)) => Some(own.min(all)),
        (own, all) => own.or(all),
    }
}

/// `models` of a kind of work that starts with what would be wasted most, that one first. Agents
/// that don't say how much is used, or when it resets, come last; within one agent the order of the
/// list stays.
pub fn most_left_first(models: &[Value], agents: &[Value]) -> Vec<Value> {
    let mut ordered: Vec<_> = model_ranks(models, agents)
        .into_iter()
        .zip(models)
        .collect();
    ordered.sort_by_key(|(rank, _)| rank.unwrap_or(usize::MAX));
    ordered.into_iter().map(|(_, pick)| pick.clone()).collect()
}

fn model_ranks(models: &[Value], agents: &[Value]) -> Vec<Option<usize>> {
    let mut readings: Vec<_> = models
        .iter()
        .enumerate()
        .filter_map(|(i, model)| Some((i, unused_of(agents, model)?)))
        .collect();
    readings.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut ranks = vec![None; models.len()];
    for (rank, (index, _)) in readings.into_iter().enumerate() {
        ranks[index] = Some(rank);
    }
    ranks
}

/// [`most_left_first`] from the accounts as Ghostex keeps them (`roster`).
pub(crate) fn most_left_of_roster(
    models: &[Value],
    roster: &Value,
    now: DateTime<Utc>,
) -> Vec<Value> {
    most_left_first(models, &rooms_for_models(models, roster, now))
}

fn rooms_for_models(models: &[Value], roster: &Value, now: DateTime<Utc>) -> Vec<Value> {
    let rows = counted_rows(roster);
    let mut agents: Vec<Value> = Vec::new();
    let providers = models
        .iter()
        .filter_map(|pick| pick["agent"].as_str().and_then(provider_of));
    for provider in providers {
        if !agents.iter().any(|row| row["agent"] == provider) {
            let mut room = room_of(&rows, provider, now);
            room["agent"] = json!(provider);
            agents.push(room);
        }
    }
    agents
}

/// Why nothing new should start on `model` now (`low` or `out`) by its agent's [`agent_room`],
/// with `{ until, signedOut }`. `own` counts the model's own limit as well (Fable's), which the
/// next model of a list gets around.
pub fn model_room(room: &Value, provider: &str, model: &str, own: bool) -> Option<(String, Value)> {
    let model = model.to_lowercase();
    let shared = shares_a_limit(provider, &model);
    room["flag"]
        .as_str()
        .filter(|flag| !shared && matches!(*flag, "low" | "out"))
        .map(|flag| {
            let why = json!({ "until": room["roomAt"], "signedOut": room["signedOut"] == true });
            (flag.to_string(), why)
        })
        .or_else(|| {
            room["modelFlags"]
                .as_object()
                .filter(|_| own || shared)?
                .iter()
                .find(|(name, _)| names_model(name, &model))
                .and_then(|(name, flag)| {
                    let why = json!({ "until": room["modelRoomAt"][name], "signedOut": false });
                    Some((flag.as_str()?.to_string(), why))
                })
        })
}

/// Only the relative order and availability of the requested models cross a computer link.
/// No account, quota, timestamp, model name or session from the roster is returned.
pub const THREAD_ROOM_ENDPOINT: &str = "/api/readThreadModelRoom";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadModelRoom {
    /// None when there is no reset reading for this model.
    pub rank: Option<usize>,
    pub flag: Option<String>,
    pub single: Option<String>,
}

pub fn thread_model_room(models: &[Value], agents: &[Value]) -> Vec<ThreadModelRoom> {
    let ranks = model_ranks(models, agents);
    models
        .iter()
        .enumerate()
        .map(|(index, pick)| {
            let flag = |own| {
                let provider = provider_of(pick["agent"].as_str()?)?;
                let agent = agents.iter().find(|row| row["agent"] == provider)?;
                Some(
                    model_room(
                        agent,
                        provider,
                        pick["model"].as_str().unwrap_or_default(),
                        own,
                    )?
                    .0,
                )
            };
            ThreadModelRoom {
                rank: ranks[index],
                flag: flag(true),
                single: flag(false),
            }
        })
        .collect()
}

fn thread_roster(state: &crate::server::AppState) -> Option<Value> {
    #[cfg(test)]
    if let Some(roster) = state.accounts.thread_roster.get() {
        return Some(roster.clone());
    }
    let mut request = Map::new();
    request.insert("operation".into(), json!("roster"));
    request.insert("cachedOnly".into(), json!(true));
    crate::accounts::endpoint::dispatch(state, &request).ok()
}

pub(crate) fn read_thread_model_room(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, crate::domain::DomainStateError> {
    use crate::domain::DomainStateError;
    // A kind's models and the three possible low-usage alternatives. The request never
    // controls the operation or parameters passed to the local accounts service.
    let models = params
        .get("models")
        .and_then(Value::as_array)
        .filter(|models| !models.is_empty() && models.len() <= super::setup_lineup::MODELS_MAX + 3)
        .filter(|models| {
            models.iter().all(|pick| {
                ["agent", "model"]
                    .iter()
                    .all(|key| pick[*key].as_str().is_some_and(|v| v.len() <= 1024))
            })
        })
        .ok_or_else(|| DomainStateError::bad_request("Send a list of thread models."))?;
    let roster = thread_roster(state).ok_or_else(|| DomainStateError {
        code: "internalError",
        message: "Usage readings are unavailable on this computer.".into(),
    })?;
    let agents = rooms_for_models(models, &roster, Utc::now());
    Ok(json!({"models": thread_model_room(models, &agents)}))
}

/// The models of a setup (`allKinds`, kinds.rs) that new threads skip now, for Settings > Coordinators' Thread
/// models: `[{ agent, model, until, signedOut }]`. The same rule as `start-thread --work`, so a
/// row never says "No room" for a model that would get the thread.
pub(crate) fn models_without_room(setup: &Value, roster: &Value, now: DateTime<Utc>) -> Vec<Value> {
    let rows = counted_rows(roster);
    let mut found: Vec<Value> = Vec::new();
    for kind in setup["allKinds"].as_array().into_iter().flatten() {
        for pick in kind["models"].as_array().into_iter().flatten() {
            let same = |row: &Value| row["agent"] == pick["agent"] && row["model"] == pick["model"];
            let Some(provider) = pick["agent"].as_str().and_then(provider_of) else {
                continue;
            };
            if found.iter().any(same) {
                continue;
            }
            let room = room_of(&rows, provider, now);
            let model = pick["model"].as_str().unwrap_or_default();
            if let Some((_, mut row)) = model_room(&room, provider, model, true) {
                row["agent"] = pick["agent"].clone();
                row["model"] = pick["model"].clone();
                found.push(row);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(provider: &str, windows: Value, more: Value) -> Value {
        let mut row = json!({
            "provider": provider, "registered": true, "autoSwitchable": true, "state": "ready",
            "usage": windows,
        });
        for (key, value) in more.as_object().unwrap() {
            row[key] = value.clone();
        }
        row
    }

    #[test]
    fn a_model_has_no_room_until_an_account_of_its_agent_has_room_again() {
        let now = parse_time("2027-01-01T12:00:00Z").unwrap();
        let window = |label: &str, used: f64, resets: &str| json!({ "label": label, "usedPercent": used, "resetsAt": resets });
        let (soon, later, week) = (
            "2027-01-01T15:00:00+00:00",
            "2027-01-01T20:00:00+00:00",
            "2027-01-05T08:00:00+00:00",
        );
        let pick = |agent: &str, model: &str| json!({ "agent": agent, "model": model });
        let setup = json!({ "allKinds": [
            { "models": [pick("claude", "opus"), pick("claude", "claude-fable-5-2")] },
            { "models": [pick("codex", "gpt-6.2-sol")] },
            { "models": [pick("claude", "opus"), pick("grok", "grok-5")] },
        ] });
        let none =
            |accounts: Value| models_without_room(&setup, &json!({ "accounts": accounts }), now);

        // Fable's own week is full, Claude's other models have room.
        let mut fable = window("7d", 100.0, week);
        fable["model"] = json!("Fable");
        assert_eq!(
            none(json!([account(
                "claude",
                json!([window("5h", 20.0, soon), fable]),
                json!({})
            )])),
            [
                json!({ "agent": "claude", "model": "claude-fable-5-2", "until": week, "signedOut": false })
            ]
        );

        // Every Claude account is low or full: room comes with the first one that frees, which
        // for the second is its week, not its 5h window. Codex is only signed out.
        let found = none(json!([
            account(
                "claude",
                json!([window("5h", 97.0, later), window("7d", 30.0, week)]),
                json!({})
            ),
            account(
                "claude",
                json!([window("5h", 100.0, soon), window("7d", 90.0, week)]),
                json!({})
            ),
            account("codex", json!([]), json!({ "state": "needsSignIn" })),
        ]));
        assert_eq!(
            found,
            [
                json!({ "agent": "claude", "model": "opus", "until": later, "signedOut": false }),
                json!({ "agent": "claude", "model": "claude-fable-5-2", "until": later, "signedOut": false }),
                json!({ "agent": "codex", "model": "gpt-6.2-sol", "until": null, "signedOut": true }),
            ]
        );

        // Another account with room, and a 5h window that resets within the hour.
        assert!(none(json!([
            account("claude", json!([window("5h", 100.0, soon)]), json!({})),
            account(
                "claude",
                json!([window("5h", 96.0, "2027-01-01T12:40:00+00:00")]),
                json!({})
            ),
        ]))
        .is_empty());
    }

    /// Q4254: what would be wasted counts, not what looks emptiest now.
    #[test]
    fn the_model_that_would_waste_most_at_its_reset_goes_first() {
        let now = parse_time("2027-01-04T12:00:00Z").unwrap();
        assert_eq!(window_hours(&json!({"label":"Fable 7d"})), Some(168.0));
        assert_eq!(window_hours(&json!({"label":"Claude/GPT 5h"})), Some(5.0));
        assert_eq!(
            window_hours(&json!({"limitWindowSeconds": 7200})),
            Some(2.0)
        );
        let week = |used: f64, resets: &str| json!([{ "label": "7d", "usedPercent": used, "resetsAt": resets }]);
        let pick = |agent: &str| json!({ "agent": agent, "model": "" });
        let models = [
            pick("opencode"),
            pick("codex"),
            pick("claude"),
            pick("grok"),
        ];
        let first = |accounts: Value| -> Vec<String> {
            most_left_of_roster(&models, &json!({ "accounts": accounts }), now)
                .iter()
                .map(|pick| pick["agent"].as_str().unwrap().to_string())
                .collect()
        };
        let (tomorrow, in_six_days) = ("2027-01-05T12:00:00Z", "2027-01-10T12:00:00Z");
        // Codex looks emptier, but runs out at its pace; Claude's week is nearly over, half unused.
        let claude = account("claude", week(40.0, tomorrow), json!({}));
        let codex = account("codex", week(20.0, in_six_days), json!({}));
        let grok = account(
            "grok",
            json!([{ "label": "7d", "usedPercent": 10.0 }]),
            json!({}),
        );
        assert_eq!(
            first(json!([codex, claude, grok])),
            ["claude", "codex", "opencode", "grok"]
        );
        // An account only the user may pick doesn't count.
        let manual = account(
            "claude",
            week(40.0, tomorrow),
            json!({ "autoSwitchable": false }),
        );
        let codex = account("codex", week(20.0, tomorrow), json!({}));
        assert_eq!(first(json!([codex, manual]))[0], "codex");
    }
}
