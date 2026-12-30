//! Usage readings a Native agent reported during a turn (`acp/live_rate_limits.rs`), applied to
//! the meters that already exist.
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

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde_json::{json, Map, Value};

use super::long_token;
use super::model::{DiscoveredAccount, Provider, UsageWindow};

/// Two resets of the same kind of window are hours apart; a reset this close is the same window
/// (the usage endpoints and the agents' frames round the reset time differently).
const SAME_WINDOW_SECONDS: i64 = 600;

/// The live id of Fable's weekly limit (`acp/live_rate_limits.rs`).
const FABLE: &str = "fable";

/// How long the account a session runs on is reused before it is looked up again.
const ACCOUNT_LOOKUP_TTL: Duration = Duration::from_secs(60);

/// How long "no saved account" is reused: a new chat links to its login only once its transcript
/// path is recorded, usually a moment after its first reading, which must not be held off a minute.
const NO_ACCOUNT_LOOKUP_TTL: Duration = Duration::from_secs(5);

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
    account: Option<(Instant, Option<String>)>,
}

static READINGS: LazyLock<Mutex<HashMap<(String, String), SessionReading>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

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

/// `/api/agentChatChannel` `action: "rateLimits"`.
pub(crate) fn record(
    state: &crate::server::AppState,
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
    let changed = {
        let mut readings = READINGS.lock().unwrap_or_else(|p| p.into_inner());
        if readings.len() >= 512 {
            readings.clear();
        }
        let reading = readings
            .entry((project_id.to_string(), session_id.to_string()))
            .or_default();
        reading.family = family.to_string();
        if let Some(plan) = params
            .get("plan")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
        {
            reading.plan = Some(plan.to_string());
        }
        let mut changed = false;
        for (id, window) in &windows {
            if reading
                .windows
                .get(id)
                .is_none_or(|known| window.supersedes(known) || window.minutes != known.minutes)
            {
                reading.windows.insert(id.clone(), *window);
                changed = true;
            }
        }
        changed
    };
    if changed {
        crate::session_chat_options::schedule_session_chat_option_redetect(
            state,
            project_id,
            session_id,
            Some(family),
        );
    }
    // Every reading goes to the account, not only a changed one: a poll may have put an older
    // reading back since, or the session was not linked to its account yet the first time.
    if crate::agent_data_access::sign_ins_allowed() {
        let paths = state.paths.clone();
        let server_id = state.metadata.server_id.clone();
        let (project, session) = (project_id.to_string(), session_id.to_string());
        tokio::task::spawn_blocking(move || {
            let Some(account_id) =
                session_account(&paths, &server_id, &project, &session, provider)
            else {
                return;
            };
            apply_to_account(provider, &account_id, &windows, chrono::Utc::now());
        });
    }
    json!({ "recorded": true })
}

/// The saved account the session runs on, looked up at most every [`ACCOUNT_LOOKUP_TTL`]
/// ([`NO_ACCOUNT_LOOKUP_TTL`] while none is found).
fn session_account(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    provider: Provider,
) -> Option<String> {
    let key = (project_id.to_string(), session_id.to_string());
    let cached = READINGS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key)
        .and_then(|reading| reading.account.clone());
    let first_lookup = cached.is_none();
    if let Some((at, account)) = cached {
        let ttl = if account.is_some() {
            ACCOUNT_LOOKUP_TTL
        } else {
            NO_ACCOUNT_LOOKUP_TTL
        };
        if at.elapsed() < ttl {
            return account;
        }
    }
    let mut account = lookup_session_account(paths, server_id, project_id, session_id, provider);
    // A new chat's first reading can come before its transcript path is recorded, which is what
    // links it to its login; and Claude repeats a reading only when it changes. Looked up once more.
    if account.is_none() && first_lookup {
        std::thread::sleep(Duration::from_secs(3));
        account = lookup_session_account(paths, server_id, project_id, session_id, provider);
    }
    if let Some(reading) = READINGS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_mut(&key)
    {
        reading.account = Some((Instant::now(), account.clone()));
    }
    account
}

fn lookup_session_account(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    provider: Provider,
) -> Option<String> {
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let repository = crate::domain::DomainRepository::new(&db, server_id);
    let session = repository.get_session(project_id, session_id).ok()??;
    let registry = super::store::read(&db).ok()?;
    super::session_identity::display_account_id(&registry, provider, &session, &paths.home_dir)
        .map(str::to_string)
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
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp()),
        minutes: window.limit_window_seconds.map(|s| s / 60),
    }
}

/// Merges `windows` into the account's windows; returns whether anything changed, and whether a
/// window at its limit would have dropped early (a used reset the next poll must see).
fn merge(
    provider: Provider,
    account: &mut DiscoveredAccount,
    windows: &[(String, Window)],
    now: chrono::DateTime<chrono::Utc>,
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
            .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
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
                .and_then(|at| chrono::DateTime::from_timestamp(at, 0)),
        })
        .collect()
}

/// What the terminal chats of one Claude login last reported in their status line
/// (`agent_hooks/statusline_shared_limits.rs`), for an account on a one-year token.
pub(crate) fn terminal_reading(
    login: &str,
    five_hour: Option<(f64, i64)>,
    seven_day: Option<(f64, i64)>,
    read_at: chrono::DateTime<chrono::Utc>,
    leftover: bool,
) {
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
    let id = super::endpoint::id_of(Provider::Claude, login);
    if !windows.is_empty() && on_token(&id) {
        let read = if leftover {
            long_token::usage::Read::Leftover
        } else {
            long_token::usage::Read::StatusLine
        };
        let limits = chat_limits(&windows);
        if long_token::usage::note_chat(&id, limits, read_at, read) {
            show_token(&id);
        }
    }
}

/// Whether the accounts have been read since gxserver started.
pub(crate) fn accounts_read() -> bool {
    !super::runtime::current_snapshot().accounts.is_empty()
}

/// Claude refused a message of a chat on `model` at a usage limit that ends at `reset`.
pub(super) fn refused(
    account_id: &str,
    model: &str,
    at: chrono::DateTime<chrono::Utc>,
    reset: chrono::DateTime<chrono::Utc>,
) {
    if on_token(account_id) && long_token::usage::note_refused(account_id, model, at, reset) {
        show_token(account_id);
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
            long_token::usage::apply(account_id, account, chrono::Utc::now());
        }
    });
}

fn apply_to_account(
    provider: Provider,
    account_id: &str,
    windows: &[(String, Window)],
    now: chrono::DateTime<chrono::Utc>,
) {
    // A one-year token can't read its own usage: these numbers are the reading.
    if provider == Provider::Claude && on_token(account_id) {
        let read = long_token::usage::Read::Answer;
        if long_token::usage::note_chat(account_id, chat_limits(windows), now, read) {
            show_token(account_id);
        }
        return;
    }
    let early_drop = super::runtime::update_snapshot(|snapshot| {
        let account = snapshot.accounts.iter_mut().find(|account| {
            account.provider == provider && super::endpoint::account_id(account) == account_id
        })?;
        // A failed or last-known reading stays the poll's to replace (see the module comment).
        if account.status != "ready" || account.usage_stale || account.usage_error.is_some() {
            return None;
        }
        let (changed, early_drop) = merge(provider, account, windows, now);
        if changed {
            account.usage_updated_at = Some(now.to_rfc3339());
        }
        Some(early_drop)
    })
    .flatten()
    .unwrap_or(false);
    if early_drop {
        super::runtime::invalidate_snapshot();
    }
}

/// The session's own reading, as the chat's status reads a Terminal chat's: `claudeStatus` for
/// Claude, `codexStatus` for Codex. `None` until the agent reported a window.
pub(crate) fn session_status(project_id: &str, session_id: &str) -> Option<(String, Value)> {
    let readings = READINGS.lock().unwrap_or_else(|p| p.into_inner());
    let reading = readings.get(&(project_id.to_string(), session_id.to_string()))?;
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
