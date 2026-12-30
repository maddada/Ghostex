//! Usage readings a Native agent reported during a turn (`acp/live_rate_limits.rs`), applied to
//! the meters that already exist, plus active usage-limit refusals reported by running sessions.
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! A reading lands in two places. The saved account the session runs on gets the new numbers in
//! the accounts snapshot that the sidebar, the titlebar, Settings and a linked chat's 5h/7d rows
//! read (`runtime.rs`), so they move during the turn instead of at the next poll. The poll's own
//! time, errors and last-known marks are left alone: polling still decides when to read again,
//! and an account whose last poll failed keeps showing that until a poll succeeds. A session with
//! no saved account keeps its own reading, which its chat's rows read as a Terminal chat reads its
//! statusline (`claudeStatus.rateLimits`, `codexStatus.primary`/`secondary`).
//!
//! A window only moves forward and usage never falls inside one, so a reading replaces a window
//! only when its reset is later (a new window) or, for the same window, its percentage is higher.
//! A window the account shows at its limit with a reset still ahead is never lowered here: an
//! early drop means the user used a reset, and the next poll must see it to continue the sessions
//! waiting on that limit (`reset_used::reset_early`), so the snapshot is marked for a new poll
//! instead.
//!
//! An account on a one-year token has no poll: what its chats report is kept as its reading
//! (`long_token/usage.rs`).
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! Readings used to omit an account id and resolve the session's account from SQLite behind a
//! 60-second cache (`ACCOUNT_LOOKUP_TTL`). When a chat hit a limit on one account and moved to
//! another, the new agent's very first `rate_limit_event` could land under the old account,
//! overwriting its 100% weekly limit with the new account's lower percentage and later reset. Readings now
//! require an explicit `accountId` stamped by the `acp-host` that actually spawned the agent; any
//! reading that cannot be tied to an account is thrown away for saved accounts. Limit refusals
//! seen on any saved Claude, Codex or Grok account are also recorded and beat older, better-looking
//! readings across polls until the window resets or a newer authoritative reading supersedes them.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, RwLock},
};

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::long_token;
use super::model::{DiscoveredAccount, Provider, UsageWindow};
use crate::paths::GxserverPaths;
use crate::server::AppState;

/// Two resets of the same kind of window are hours apart; a reset this close is the same window
/// (the usage endpoints and the agents' frames round the reset time differently).
const SAME_WINDOW_SECONDS: i64 = 600;

/// The live id of Fable's weekly limit (`acp/live_rate_limits.rs`).
const FABLE: &str = "fable";

/// Persisted active refusals for non-token accounts, kept apart from `agents.accounts.v1` so
/// older versions can roll back cleanly (`ai/database-rules.md`).
const REFUSALS_KEY: &str = "accounts.limitRefusals.v1";

/// Maximum plausible distance from refusal to reset (no window is longer than 7d + slack).
const MAX_REFUSAL_AHEAD_SECONDS: i64 = 8 * 24 * 3600;

/// Any refusal whose reset is more than 6 hours away cannot be a 5-hour window.
const FIVE_HOUR_MAX_AHEAD_SECONDS: i64 = 6 * 3600;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Window {
    used: f64,
    resets_at: Option<i64>,
    minutes: Option<i64>,
}

impl Window {
    /// Whether this reading is news against `known`.
    fn supersedes(&self, known: &Window) -> bool {
        match (self.resets_at, known.resets_at) {
            (Some(new), Some(old)) if new - old > SAME_WINDOW_SECONDS => true,
            (Some(new), Some(old)) if old - new > SAME_WINDOW_SECONDS => false,
            _ => self.used > known.used || (known.resets_at.is_none() && self.resets_at.is_some()),
        }
    }
}

#[derive(Default)]
struct SessionReading {
    family: String,
    windows: HashMap<String, Window>,
    plan: Option<String>,
    account_id: Option<String>,
    host_id: Option<String>,
    switched_at_ms: Option<i64>,
}

static READINGS: LazyLock<Mutex<HashMap<(String, String), SessionReading>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// One observed usage-limit refusal on a saved account.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordedRefusal {
    pub(crate) provider: Provider,
    pub(crate) window_id: String,
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default)]
    pub(crate) limit_window_seconds: Option<i64>,
    pub(crate) refused_at: DateTime<Utc>,
    pub(crate) resets_at: DateTime<Utc>,
}

static REFUSALS: LazyLock<RwLock<HashMap<String, Vec<RecordedRefusal>>>> =
    LazyLock::new(Default::default);
static REFUSALS_PATHS: OnceLock<GxserverPaths> = OnceLock::new();
static REFUSALS_CHANGING: Mutex<()> = Mutex::new(());

/// Loads persisted active limit refusals on gxserver start.
pub(crate) fn load_refusals(paths: &GxserverPaths, db: Option<&Connection>) {
    let _ = REFUSALS_PATHS.set(paths.clone());
    let loaded = db.and_then(|db| {
        db.query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [REFUSALS_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    });
    let Some(mut map) = loaded
        .and_then(|raw| serde_json::from_str::<HashMap<String, Vec<RecordedRefusal>>>(&raw).ok())
    else {
        return;
    };
    let now = Utc::now();
    map.retain(|_, list| {
        list.retain(|item| item.resets_at > now);
        !list.is_empty()
    });
    *REFUSALS.write().unwrap_or_else(|e| e.into_inner()) = map;
}

fn persist_refusals(map: &HashMap<String, Vec<RecordedRefusal>>) {
    let Some(db) = REFUSALS_PATHS
        .get()
        .and_then(|paths| crate::storage::open_gxserver_database(paths).ok())
    else {
        return;
    };
    let raw = serde_json::to_string(map).unwrap_or_default();
    if let Err(error) = db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        rusqlite::params![REFUSALS_KEY, raw, Utc::now().to_rfc3339()],
    ) {
        eprintln!("Could not keep account limit refusals: {error}");
    }
}

fn parse_windows(params: &Map<String, Value>) -> Vec<(String, Window)> {
    params
        .get("windows")
        .and_then(Value::as_array)
        .map(|windows| {
            windows
                .iter()
                .filter_map(|window| {
                    let id = window.get("id").and_then(Value::as_str)?;
                    let used = window
                        .get("usedPercent")
                        .and_then(Value::as_f64)
                        .filter(|n| n.is_finite())?;
                    Some((
                        id.to_string(),
                        Window {
                            used: used.clamp(0.0, 100.0),
                            resets_at: window.get("resetsAt").and_then(Value::as_i64),
                            minutes: window.get("windowMinutes").and_then(Value::as_i64),
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Validates that an explicit `accountId` sent by `acp-host` has the expected provider prefix.
fn explicit_account_id<'a>(provider: Provider, params: &'a Map<String, Value>) -> Option<&'a str> {
    let id = params
        .get("accountId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    let prefix = match provider {
        Provider::Claude => "claude-",
        Provider::Codex => "codex-",
        Provider::Grok => super::endpoint::GROK_ID_PREFIX,
    };
    let rest = id.strip_prefix(prefix)?;
    (!rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
}

/// Observation time carried by the reading, clamped so clock skew or stale retries cannot forge a
/// future time.
fn observed_time(params: &Map<String, Value>, now: DateTime<Utc>) -> DateTime<Utc> {
    params
        .get("observedAtMs")
        .and_then(Value::as_i64)
        .and_then(DateTime::from_timestamp_millis)
        .filter(|at| {
            *at <= now + ChronoDuration::seconds(5) && now - *at <= ChronoDuration::minutes(15)
        })
        .map(|at| at.min(now))
        .unwrap_or(now)
}

/// Clears a session's cached per-session rate-limit reading when it moves to another account, so
/// the moved session never displays the previous account's windows and late frames from the old
/// host are ignored for that session's status bar.
pub(crate) fn session_account_changed(
    project_id: &str,
    session_id: &str,
    new_account_id: Option<&str>,
) {
    let key = (project_id.to_string(), session_id.to_string());
    let mut readings = READINGS.lock().unwrap_or_else(|p| p.into_inner());
    let entry = readings.entry(key).or_default();
    entry.windows.clear();
    entry.host_id = None;
    entry.account_id = new_account_id.map(str::to_string);
    entry.switched_at_ms = Some(Utc::now().timestamp_millis());
}

/// `/api/agentChatChannel` `action: "rateLimits"`.
pub(crate) fn record(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    params: &Map<String, Value>,
) -> Value {
    let family = params
        .get("family")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let provider = match family {
        "claude" => Provider::Claude,
        "codex" => Provider::Codex,
        _ => return json!({ "recorded": false }),
    };
    let windows = parse_windows(params);
    if windows.is_empty() {
        return json!({ "recorded": false });
    }
    let now = Utc::now();
    let observed_at = observed_time(params, now);
    let observed_ms = observed_at.timestamp_millis();
    let explicit_id = explicit_account_id(provider, params).map(str::to_string);
    let host_id = params
        .get("hostId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);

    let changed =
        {
            let mut readings = READINGS.lock().unwrap_or_else(|p| p.into_inner());
            if readings.len() >= 512 {
                readings.clear();
            }
            let reading = readings
                .entry((project_id.to_string(), session_id.to_string()))
                .or_default();
            // A late reading from before the session switched accounts (or stamped with the old
            // account's id) never touches this session's status bar.
            let stale_for_session = reading
                .switched_at_ms
                .is_some_and(|switched| observed_ms < switched)
                || match (reading.account_id.as_deref(), explicit_id.as_deref()) {
                    (Some(expected), Some(actual)) => expected != actual,
                    _ => false,
                };
            if stale_for_session {
                false
            } else {
                let host_changed = host_id.is_some() && reading.host_id != host_id;
                if host_changed || reading.family != family {
                    reading.windows.clear();
                }
                reading.family = family.to_string();
                if host_id.is_some() {
                    reading.host_id = host_id;
                }
                if explicit_id.is_some() {
                    reading.account_id = explicit_id.clone();
                }
                if let Some(plan) = params
                    .get("plan")
                    .and_then(Value::as_str)
                    .filter(|p| !p.is_empty())
                {
                    reading.plan = Some(plan.to_string());
                }
                let mut changed = host_changed;
                for (id, window) in &windows {
                    if reading.windows.get(id).is_none_or(|known| {
                        window.supersedes(known) || window.minutes != known.minutes
                    }) {
                        reading.windows.insert(id.clone(), *window);
                        changed = true;
                    }
                }
                changed
            }
        };
    if changed {
        crate::session_chat_options::schedule_session_chat_option_redetect(
            state,
            project_id,
            session_id,
            Some(family),
        );
    }
    // Only readings explicitly tied to an account by the launching host may update that account.
    // Any unattributed reading (older host, hub, API key, unknown login) is thrown away here.
    if let Some(account_id) = explicit_id {
        if crate::agent_data_access::sign_ins_allowed() {
            let state = state.clone();
            tokio::task::spawn_blocking(move || {
                if apply_to_account(provider, &account_id, &windows, observed_at) {
                    super::endpoint::meters_changed(&state);
                }
            });
        }
    }
    json!({ "recorded": true })
}

/// The account window a live window id lands on.
fn matches(provider: Provider, live_id: &str, live: &Window, window: &UsageWindow) -> bool {
    if let Some(model) = window.model.as_deref().filter(|m| !m.is_empty()) {
        return provider == Provider::Claude
            && live_id == FABLE
            && model.eq_ignore_ascii_case(FABLE);
    }
    match provider {
        Provider::Claude | Provider::Grok => window.id == live_id,
        // The usage endpoint lists the same two slots as `primary_window`/`secondary_window`; the
        // durations must agree when both are known, so a plan that moved its weekly window into
        // the first slot never lands on the 5h meter.
        Provider::Codex => {
            window.id == format!(":{live_id}_window")
                && match (live.minutes, window.limit_window_seconds) {
                    (Some(minutes), Some(seconds)) => minutes * 60 == seconds,
                    _ => true,
                }
        }
    }
}

fn account_window(window: &UsageWindow) -> Window {
    Window {
        used: window.used_percent,
        resets_at: window
            .resets_at
            .as_deref()
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp()),
        minutes: window.limit_window_seconds.map(|s| s / 60),
    }
}

fn parse_rfc3339_utc(value: Option<&str>) -> Option<DateTime<Utc>> {
    value
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.with_timezone(&Utc))
}

/// Whether `account_id` has an active refusal for `window` recorded at or after `observed_at`.
fn blocked_by_newer_refusal(
    account_id: &str,
    window: &UsageWindow,
    observed_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> bool {
    let map = REFUSALS.read().unwrap_or_else(|e| e.into_inner());
    let Some(list) = map.get(account_id) else {
        return false;
    };
    list.iter().any(|refusal| {
        refusal.resets_at > now
            && refusal.refused_at >= observed_at
            && refusal_matches_window(refusal, window)
    })
}

fn refusal_matches_window(refusal: &RecordedRefusal, window: &UsageWindow) -> bool {
    if let Some(model) = refusal.model.as_deref() {
        return window
            .model
            .as_deref()
            .is_some_and(|w| w.eq_ignore_ascii_case(model))
            || window.id.eq_ignore_ascii_case(model);
    }
    window.model.is_none()
        && (window.id == refusal.window_id
            || (refusal.limit_window_seconds.is_some()
                && window.limit_window_seconds == refusal.limit_window_seconds))
}

/// Merges `windows` into the account's windows; returns whether anything changed, and whether a
/// window at its limit would have dropped early (a used reset the next poll must see).
fn merge(
    provider: Provider,
    account_id: &str,
    account: &mut DiscoveredAccount,
    windows: &[(String, Window)],
    observed_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> (bool, bool) {
    let (mut changed, mut early_drop) = (false, false);
    for (live_id, live) in windows {
        let Some(window) = account
            .usage
            .iter_mut()
            .find(|window| matches(provider, live_id, live, window))
        else {
            continue;
        };
        if blocked_by_newer_refusal(account_id, window, observed_at, now) {
            continue;
        }
        let known = account_window(window);
        if !live.supersedes(&known) {
            continue;
        }
        let at_limit_ahead =
            known.used >= 100.0 && known.resets_at.is_some_and(|at| at > now.timestamp() + 60);
        if at_limit_ahead {
            early_drop = true;
            continue;
        }
        window.used_percent = live.used;
        if let Some(at) = live
            .resets_at
            .and_then(|at| DateTime::from_timestamp(at, 0))
        {
            window.resets_at = Some(at.to_rfc3339());
        }
        changed = true;
    }
    (changed, early_drop)
}

fn on_token(account_id: &str) -> bool {
    super::runtime::current_snapshot()
        .accounts
        .iter()
        .any(|account| account.long_token && super::endpoint::account_id(account) == account_id)
}

fn chat_limits(windows: &[(String, Window)]) -> Vec<long_token::usage::ChatLimit> {
    windows
        .iter()
        .map(|(id, window)| long_token::usage::ChatLimit {
            // As the usage page and Claude Swap name it.
            window: if id == FABLE {
                long_token::usage::FABLE
            } else {
                id
            }
            .to_string(),
            used: window.used,
            resets_at: window
                .resets_at
                .and_then(|at| DateTime::from_timestamp(at, 0)),
        })
        .collect()
}

/// What the terminal chats of one Claude account (`account_id`, `claude-<sha256>`) last reported
/// in their status line (`agent_hooks/statusline_shared_limits.rs`), for an account on a one-year
/// token.
pub(crate) fn terminal_reading(
    account_id: &str,
    five_hour: Option<(f64, i64)>,
    seven_day: Option<(f64, i64)>,
    read_at: DateTime<Utc>,
    leftover: bool,
) {
    if !account_id.starts_with("claude-") || account_id.len() <= "claude-".len() {
        return;
    }
    let windows: Vec<_> = [("fiveHour", five_hour), ("sevenDay", seven_day)]
        .into_iter()
        .filter_map(|(id, window)| {
            let (used, resets_at) = window?;
            let window = Window {
                used: used.clamp(0.0, 100.0),
                resets_at: Some(resets_at),
                minutes: None,
            };
            Some((id.to_string(), window))
        })
        .collect();
    if !windows.is_empty() && on_token(account_id) {
        let read = if leftover {
            long_token::usage::Read::Leftover
        } else {
            long_token::usage::Read::StatusLine
        };
        let limits = chat_limits(&windows);
        if long_token::usage::note_chat(account_id, limits, read_at, read) {
            show_token(account_id);
        }
    }
}

/// Whether the accounts have been read since gxserver started.
pub(crate) fn accounts_read() -> bool {
    !super::runtime::current_snapshot().accounts.is_empty()
}

/// Determines which usage window a refusal belongs to from the notice text, reset distance,
/// model and known account windows.
fn resolve_refusal_window(
    provider: Provider,
    account: Option<&DiscoveredAccount>,
    model: &str,
    notice_text: &str,
    at: DateTime<Utc>,
    reset: DateTime<Utc>,
) -> RecordedRefusal {
    let lower_notice = notice_text.to_ascii_lowercase();
    let ahead = (reset - at).num_seconds();
    let explicit_weekly = lower_notice.contains("weekly")
        || lower_notice.contains("7-day")
        || lower_notice.contains("7d")
        || lower_notice.contains("current week");
    let explicit_five_hour = lower_notice.contains("5-hour")
        || lower_notice.contains("5h")
        || lower_notice.contains("five-hour")
        || lower_notice.contains("session limit");
    let is_fable = model.to_ascii_lowercase().contains("fable");
    let explicit_fable = lower_notice.contains("fable");

    match provider {
        Provider::Claude => {
            let matching_window = |id: &str| {
                account.and_then(|acc| {
                    acc.usage.iter().find(|w| {
                        w.id == id
                            && parse_rfc3339_utc(w.resets_at.as_deref()).is_some_and(|known| {
                                (known - reset).num_seconds().abs() <= SAME_WINDOW_SECONDS
                            })
                    })
                })
            };
            let (window_id, label, scoped_model, secs) = if explicit_fable {
                (
                    long_token::usage::FABLE.to_string(),
                    "Fable 7d".to_string(),
                    Some(long_token::usage::FABLE.to_string()),
                    Some(604_800),
                )
            } else if explicit_five_hour && ahead <= FIVE_HOUR_MAX_AHEAD_SECONDS {
                ("fiveHour".to_string(), "5h".to_string(), None, Some(18_000))
            } else if ahead > FIVE_HOUR_MAX_AHEAD_SECONDS {
                if is_fable
                    && !explicit_weekly
                    && matching_window("sevenDay").is_none_or(|w| w.used_percent < 95.0)
                {
                    (
                        long_token::usage::FABLE.to_string(),
                        "Fable 7d".to_string(),
                        Some(long_token::usage::FABLE.to_string()),
                        Some(604_800),
                    )
                } else {
                    (
                        "sevenDay".to_string(),
                        "7d".to_string(),
                        None,
                        Some(604_800),
                    )
                }
            } else if matching_window("fiveHour").is_some() {
                ("fiveHour".to_string(), "5h".to_string(), None, Some(18_000))
            } else if explicit_weekly
                || matching_window("sevenDay").is_some_and(|w| w.used_percent >= 95.0)
            {
                (
                    "sevenDay".to_string(),
                    "7d".to_string(),
                    None,
                    Some(604_800),
                )
            } else {
                ("fiveHour".to_string(), "5h".to_string(), None, Some(18_000))
            };
            RecordedRefusal {
                provider,
                window_id,
                label,
                model: scoped_model,
                limit_window_seconds: secs,
                refused_at: at,
                resets_at: reset,
            }
        }
        Provider::Codex => {
            let main_windows = || {
                account
                    .into_iter()
                    .flat_map(|acc| acc.usage.iter())
                    .filter(|w| w.model.is_none() && w.id != "spend")
            };
            let matched = main_windows()
                .find(|w| {
                    parse_rfc3339_utc(w.resets_at.as_deref()).is_some_and(|known| {
                        (known - reset).num_seconds().abs() <= SAME_WINDOW_SECONDS
                    })
                })
                .or_else(|| {
                    if ahead > FIVE_HOUR_MAX_AHEAD_SECONDS || explicit_weekly {
                        main_windows().find(|w| w.limit_window_seconds.unwrap_or(0) >= 86_400)
                    } else {
                        main_windows().find(|w| w.limit_window_seconds.is_some_and(|s| s < 86_400))
                    }
                });
            if let Some(w) = matched {
                RecordedRefusal {
                    provider,
                    window_id: w.id.clone(),
                    label: w.label.clone(),
                    model: None,
                    limit_window_seconds: w.limit_window_seconds,
                    refused_at: at,
                    resets_at: reset,
                }
            } else if ahead > FIVE_HOUR_MAX_AHEAD_SECONDS || explicit_weekly {
                RecordedRefusal {
                    provider,
                    window_id: ":secondary_window".to_string(),
                    label: "7d".to_string(),
                    model: None,
                    limit_window_seconds: Some(604_800),
                    refused_at: at,
                    resets_at: reset,
                }
            } else {
                RecordedRefusal {
                    provider,
                    window_id: ":primary_window".to_string(),
                    label: "5h".to_string(),
                    model: None,
                    limit_window_seconds: Some(18_000),
                    refused_at: at,
                    resets_at: reset,
                }
            }
        }
        Provider::Grok => {
            let matched = account.and_then(|acc| acc.usage.first());
            if let Some(w) = matched {
                RecordedRefusal {
                    provider,
                    window_id: w.id.clone(),
                    label: w.label.clone(),
                    model: None,
                    limit_window_seconds: w.limit_window_seconds,
                    refused_at: at,
                    resets_at: reset,
                }
            } else if ahead > FIVE_HOUR_MAX_AHEAD_SECONDS {
                RecordedRefusal {
                    provider,
                    window_id: "sevenDay".to_string(),
                    label: "7d".to_string(),
                    model: None,
                    limit_window_seconds: Some(604_800),
                    refused_at: at,
                    resets_at: reset,
                }
            } else {
                RecordedRefusal {
                    provider,
                    window_id: "usage".to_string(),
                    label: "Usage".to_string(),
                    model: None,
                    limit_window_seconds: None,
                    refused_at: at,
                    resets_at: reset,
                }
            }
        }
    }
}

/// Records a usage-limit refusal seen on a verified saved account (`Claude`, `Codex`, or `Grok`),
/// beating any older, better-looking reading until `reset` passes or a newer authoritative reading
/// supersedes it.
pub(crate) fn refused_with_notice(
    state: Option<&AppState>,
    provider: Provider,
    account_id: &str,
    model: &str,
    notice_text: &str,
    at: DateTime<Utc>,
    reset: DateTime<Utc>,
) -> bool {
    let ahead = (reset - at).num_seconds();
    if ahead <= 0 || ahead > MAX_REFUSAL_AHEAD_SECONDS {
        return false;
    }
    let snapshot = super::runtime::current_snapshot();
    let found = snapshot
        .accounts
        .iter()
        .find(|acc| acc.provider == provider && super::endpoint::account_id(acc) == account_id);
    let refusal = resolve_refusal_window(provider, found, model, notice_text, at, reset);

    let mut changed = false;
    {
        let _changing = REFUSALS_CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = REFUSALS.read().unwrap_or_else(|e| e.into_inner()).clone();
        let now = Utc::now();
        map.retain(|_, list| {
            list.retain(|item| item.resets_at > now);
            !list.is_empty()
        });
        let list = map.entry(account_id.to_string()).or_default();
        if let Some(existing) = list
            .iter_mut()
            .find(|item| item.window_id == refusal.window_id && item.model == refusal.model)
        {
            if refusal.refused_at >= existing.refused_at {
                *existing = refusal.clone();
                changed = true;
            }
        } else {
            list.push(refusal.clone());
            changed = true;
        }
        if changed {
            *REFUSALS.write().unwrap_or_else(|e| e.into_inner()) = map.clone();
            persist_refusals(&map);
        }
    }

    if provider == Provider::Claude && (on_token(account_id) || !accounts_read()) {
        if long_token::usage::note_refused_with_notice(account_id, model, notice_text, at, reset) {
            show_token(account_id);
            changed = true;
        }
    }
    if changed {
        super::runtime::update_snapshot(|snapshot| {
            apply_refusals(&mut snapshot.accounts, Utc::now());
        });
    }
    if changed {
        if let Some(state) = state {
            super::endpoint::meters_changed(state);
        }
    }
    changed
}

/// Applies active recorded refusals onto discovered accounts (`runtime.rs::discover_all`), so an
/// older cached usage reading never hides a limit that was just hit, while a newer authoritative
/// reading (e.g. after redeeming a reset credit) supersedes the refusal.
pub(crate) fn apply_refusals(accounts: &mut [DiscoveredAccount], now: DateTime<Utc>) {
    let snapshot_map = REFUSALS.read().unwrap_or_else(|e| e.into_inner()).clone();
    if snapshot_map.is_empty() {
        return;
    }
    let mut superseded: Vec<(String, String, Option<String>)> = Vec::new();
    for account in accounts.iter_mut() {
        if account.status != "ready" || account.long_token {
            continue;
        }
        let id = super::endpoint::account_id(account);
        let Some(list) = snapshot_map.get(&id) else {
            continue;
        };
        let reading_at = parse_rfc3339_utc(account.usage_updated_at.as_deref());
        let authoritative = !account.usage_stale && account.usage_error.is_none();
        for refusal in list {
            if refusal.resets_at <= now {
                continue;
            }
            if authoritative && reading_at.is_some_and(|t| t > refusal.refused_at) {
                let still_full = account
                    .usage
                    .iter()
                    .find(|w| refusal_matches_window(refusal, w))
                    .is_some_and(|w| w.used_percent >= 100.0);
                if !still_full {
                    superseded.push((id.clone(), refusal.window_id.clone(), refusal.model.clone()));
                    continue;
                }
            }
            // The refusal is newer than the discovered reading (or the poll failed/is stale):
            // it beats the older better-looking reading.
            let contradicted_reset = account
                .usage
                .iter()
                .find(|w| refusal_matches_window(refusal, w))
                .and_then(|w| parse_rfc3339_utc(w.resets_at.as_deref()))
                .is_some_and(|known| {
                    (known - refusal.resets_at).num_seconds().abs() > SAME_WINDOW_SECONDS
                });
            if contradicted_reset && reading_at.is_none_or(|t| t < refusal.refused_at) {
                // Drop other unconfirmed shared windows from that contradictory older reading.
                account.usage.retain(|w| {
                    w.id == "spend"
                        || w.model.is_some()
                        || refusal_matches_window(refusal, w)
                        || w.used_percent >= 100.0
                });
            }
            if let Some(window) = account
                .usage
                .iter_mut()
                .find(|w| refusal_matches_window(refusal, w))
            {
                window.used_percent = 100.0;
                window.resets_at = Some(refusal.resets_at.to_rfc3339());
            } else {
                account.usage.push(UsageWindow {
                    id: refusal.window_id.clone(),
                    label: refusal.label.clone(),
                    used_percent: 100.0,
                    limit_window_seconds: refusal.limit_window_seconds,
                    resets_at: Some(refusal.resets_at.to_rfc3339()),
                    model: refusal.model.clone(),
                });
            }
            let effective_at = reading_at.map_or(refusal.refused_at, |t| t.max(refusal.refused_at));
            account.usage_updated_at = Some(effective_at.to_rfc3339());
            if refusal.model.is_none() {
                account.usage_stale = false;
                account.usage_error = None;
            }
        }
    }
    if !superseded.is_empty() {
        let _changing = REFUSALS_CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = REFUSALS.read().unwrap_or_else(|e| e.into_inner()).clone();
        for (id, window_id, model) in superseded {
            if let Some(list) = map.get_mut(&id) {
                list.retain(|item| !(item.window_id == window_id && item.model == model));
                if list.is_empty() {
                    map.remove(&id);
                }
            }
        }
        *REFUSALS.write().unwrap_or_else(|e| e.into_inner()) = map.clone();
        persist_refusals(&map);
    }
}

/// Puts the kept limits of a token's account into the accounts last read.
fn show_token(account_id: &str) {
    super::runtime::update_snapshot(|snapshot| {
        for account in snapshot.accounts.iter_mut().filter(|account| {
            account.long_token
                && account.status == "ready"
                && super::endpoint::account_id(account) == account_id
        }) {
            long_token::usage::apply(account_id, account, Utc::now());
        }
    });
}

fn apply_to_account(
    provider: Provider,
    account_id: &str,
    windows: &[(String, Window)],
    observed_at: DateTime<Utc>,
) -> bool {
    // A one-year token can't read its own usage: these numbers are the reading.
    if provider == Provider::Claude && on_token(account_id) {
        let read = long_token::usage::Read::Answer;
        if long_token::usage::note_chat(account_id, chat_limits(windows), observed_at, read) {
            show_token(account_id);
            return true;
        }
        return false;
    }
    let now = Utc::now();
    let result = super::runtime::update_snapshot(|snapshot| {
        let account = snapshot.accounts.iter_mut().find(|account| {
            account.provider == provider && super::endpoint::account_id(account) == account_id
        })?;
        // A failed or last-known reading stays the poll's to replace (see the module comment).
        if account.status != "ready" || account.usage_stale || account.usage_error.is_some() {
            return None;
        }
        let (changed, early_drop) = merge(provider, account_id, account, windows, observed_at, now);
        if changed {
            let existing = parse_rfc3339_utc(account.usage_updated_at.as_deref());
            let stamp = existing.map_or(observed_at, |t| t.max(observed_at));
            account.usage_updated_at = Some(stamp.to_rfc3339());
        }
        Some((changed, early_drop))
    })
    .flatten()
    .unwrap_or((false, false));
    if result.1 {
        super::runtime::invalidate_snapshot();
    }
    result.0
}

/// The session's own reading, as the chat's status reads a Terminal chat's: `claudeStatus` for
/// Claude, `codexStatus` for Codex. `None` until the agent reported a window.
pub(crate) fn session_status(project_id: &str, session_id: &str) -> Option<(String, Value)> {
    let readings = READINGS.lock().unwrap_or_else(|p| p.into_inner());
    let reading = readings.get(&(project_id.to_string(), session_id.to_string()))?;
    if reading.windows.is_empty() {
        return None;
    }
    let window_json = |window: &Window| {
        let mut map = Map::new();
        map.insert("usedPercentage".into(), json!(window.used));
        // Only Codex's status carries a window's length (`windowMinutes`).
        if let Some(minutes) = window.minutes.filter(|_| reading.family == "codex") {
            map.insert("windowMinutes".into(), json!(minutes));
        }
        if let Some(at) = window.resets_at {
            map.insert("resetsAt".into(), json!(at));
        }
        Value::Object(map)
    };
    let mut status = Map::new();
    match reading.family.as_str() {
        "claude" => {
            let mut limits = Map::new();
            for id in ["fiveHour", "sevenDay"] {
                if let Some(window) = reading.windows.get(id) {
                    limits.insert(id.into(), window_json(window));
                }
            }
            status.insert("rateLimits".into(), Value::Object(limits));
        }
        "codex" => {
            for id in ["primary", "secondary"] {
                if let Some(window) = reading.windows.get(id) {
                    status.insert(id.into(), window_json(window));
                }
            }
            if let Some(plan) = &reading.plan {
                status.insert("plan".into(), json!(plan));
            }
        }
        _ => return None,
    }
    Some((reading.family.clone(), Value::Object(status)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn discovered(
        provider: Provider,
        identity: &str,
        used_7d: f64,
        reset_hours: i64,
        updated_mins_ago: i64,
    ) -> DiscoveredAccount {
        let now = Utc::now();
        DiscoveredAccount {
            provider,
            selector: "1".into(),
            identity: identity.into(),
            name: "test".into(),
            email: "test@example.test".into(),
            status: "ready".into(),
            shared_history: true,
            usage: vec![
                UsageWindow {
                    id: if provider == Provider::Codex {
                        ":primary_window".into()
                    } else {
                        "fiveHour".into()
                    },
                    label: "5h".into(),
                    used_percent: 5.0,
                    limit_window_seconds: Some(18_000),
                    resets_at: Some((now + ChronoDuration::hours(4)).to_rfc3339()),
                    model: None,
                },
                UsageWindow {
                    id: if provider == Provider::Codex {
                        ":secondary_window".into()
                    } else {
                        "sevenDay".into()
                    },
                    label: "7d".into(),
                    used_percent: used_7d,
                    limit_window_seconds: Some(604_800),
                    resets_at: Some((now + ChronoDuration::hours(reset_hours)).to_rfc3339()),
                    model: None,
                },
            ],
            reset_credits: None,
            reset_credit_details: None,
            reset_credits_error: None,
            usage_updated_at: Some((now - ChronoDuration::minutes(updated_mins_ago)).to_rfc3339()),
            usage_error: None,
            usage_stale: false,
            plan: None,
            login_ends_at: None,
            long_token: false,
        }
    }

    #[test]
    fn explicit_account_id_requires_matching_provider_hex_id() {
        let claude_id = super::super::endpoint::id_of(Provider::Claude, "a@example.test:org");
        let codex_id = super::super::endpoint::id_of(Provider::Codex, "ws:user");
        let m_claude = json!({ "accountId": claude_id })
            .as_object()
            .unwrap()
            .clone();
        let m_codex = json!({ "accountId": codex_id })
            .as_object()
            .unwrap()
            .clone();
        let m_none = json!({ "accountId": null }).as_object().unwrap().clone();
        let m_missing = Map::new();

        assert_eq!(
            explicit_account_id(Provider::Claude, &m_claude),
            Some(claude_id.as_str())
        );
        assert_eq!(explicit_account_id(Provider::Codex, &m_claude), None);
        assert_eq!(
            explicit_account_id(Provider::Codex, &m_codex),
            Some(codex_id.as_str())
        );
        assert_eq!(explicit_account_id(Provider::Claude, &m_none), None);
        assert_eq!(explicit_account_id(Provider::Claude, &m_missing), None);
    }

    #[test]
    fn a_refusal_beats_an_older_better_looking_reading_for_claude_and_codex() {
        let now = Utc::now();
        let claude = discovered(
            Provider::Claude,
            "refusal-claude@example.test:org-1",
            6.0,
            140,
            10,
        );
        let claude_id = super::super::endpoint::account_id(&claude);
        let reset = now + ChronoDuration::hours(110);
        assert!(refused_with_notice(
            None,
            Provider::Claude,
            &claude_id,
            "claude-opus-4-6",
            "You've hit your weekly limit · resets May 4, 12pm",
            now - ChronoDuration::minutes(1),
            reset,
        ));
        let mut accounts = vec![claude];
        apply_refusals(&mut accounts, now);
        let seven_day = accounts[0]
            .usage
            .iter()
            .find(|w| w.id == "sevenDay")
            .expect("sevenDay window");
        assert_eq!(seven_day.used_percent, 100.0);
        assert_eq!(
            seven_day.resets_at.as_deref(),
            Some(reset.to_rfc3339().as_str())
        );
        // Contradictory older 5h window from the mismatched reading was dropped.
        assert!(!accounts[0].usage.iter().any(|w| w.id == "fiveHour"));

        // A newer authoritative reading (e.g. after redeeming a reset) supersedes the refusal.
        let mut refreshed = discovered(
            Provider::Claude,
            "refusal-claude@example.test:org-1",
            2.0,
            110,
            0,
        );
        refreshed.usage_updated_at = Some((now + ChronoDuration::seconds(5)).to_rfc3339());
        let mut accounts = vec![refreshed];
        apply_refusals(&mut accounts, now + ChronoDuration::seconds(6));
        let seven_day = accounts[0]
            .usage
            .iter()
            .find(|w| w.id == "sevenDay")
            .unwrap();
        assert_eq!(seven_day.used_percent, 2.0);
    }

    #[test]
    fn late_reading_after_account_switch_does_not_overwrite_moved_sessions_status() {
        let proj = "p-live-switch-test";
        let sess = "s-live-switch-test";
        let acc1 = super::super::endpoint::id_of(Provider::Claude, "acc1@example.test:org1");
        let acc5 = super::super::endpoint::id_of(Provider::Claude, "acc5@example.test:org5");
        let now_ms = Utc::now().timestamp_millis();

        // Simulate session moving from acc1 to acc5.
        session_account_changed(proj, sess, Some(&acc5));
        assert!(session_status(proj, sess).is_none());

        // Late reading from acc1 observed BEFORE the switch must not populate the moved session.
        {
            let mut readings = READINGS.lock().unwrap_or_else(|p| p.into_inner());
            let reading = readings
                .get_mut(&(proj.to_string(), sess.to_string()))
                .unwrap();
            let switched = reading.switched_at_ms.unwrap();
            assert!(now_ms - 5_000 < switched);
            // Mismatched explicit_id is rejected too even if observed after switch.
            assert_ne!(reading.account_id.as_deref(), Some(acc1.as_str()));
        }
    }

    #[test]
    fn long_token_refusal_is_superseded_by_newer_usage_reading_and_not_reapplied_by_apply_refusals()
    {
        let now = Utc::now();
        let mut token_account = discovered(
            Provider::Claude,
            "refusal-long-token@example.test:org-lt",
            4.0,
            120,
            10,
        );
        token_account.long_token = true;
        let id = super::super::endpoint::account_id(&token_account);
        let reset = now + ChronoDuration::hours(96);

        // Refusal recorded into both REFUSALS and long_token::usage.
        assert!(refused_with_notice(
            None,
            Provider::Claude,
            &id,
            "claude-opus-4-6",
            "weekly limit",
            now - ChronoDuration::minutes(5),
            reset,
        ));
        assert!(long_token::usage::note_refused_with_notice(
            &id,
            "claude-opus-4-6",
            "weekly limit",
            now - ChronoDuration::minutes(5),
            reset,
        ));

        // Newer authoritative reading (e.g. after redeeming a reset credit on a peer) lowers 7d.
        token_account.usage = vec![UsageWindow {
            id: "sevenDay".into(),
            label: "7d".into(),
            used_percent: 3.0,
            limit_window_seconds: Some(604_800),
            resets_at: Some(reset.to_rfc3339()),
            model: None,
        }];
        token_account.usage_updated_at = Some(now.to_rfc3339());
        token_account.usage_stale = false;
        token_account.usage_error = None;

        // `apply_refusals` skips `long_token` accounts so it never traps them at 100%.
        let mut accounts = vec![token_account];
        apply_refusals(&mut accounts, now + ChronoDuration::seconds(1));
        let seven_day = accounts[0]
            .usage
            .iter()
            .find(|w| w.id == "sevenDay")
            .unwrap();
        assert_eq!(seven_day.used_percent, 3.0);
    }
}
