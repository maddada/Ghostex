//! The usage of an account whose login here is a one-year token. Such a token may not read the
//! account's own usage page, so its numbers come from two other places, and the newest of each
//! limit counts:
//!
//! - the chats that run on it here: Claude Code reports the limits Claude sends with every answer;
//! - the user's other computers: one that is signed in normally reads the account's usage, one on
//!   a token has its own chats. Each hands over what it read itself, never what it was given, so
//!   nothing travels in circles.
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User (on the page about one-year sign-ins): "I'll keep logins on macbook 16 so i get usages […]
//! we can use the usage percentages from this machine for the others too", and "get usage from it
//! so i dont need to keep any pc on regular sign in". So any connected computer may send readings,
//! not only the one that made the token, and they stay with their age when it is off.
//!
//! CDXC:AgentProviders 2026-12-28 WHY:
//! No request is sent to Claude just to learn the numbers. A tiny one would answer, but it is
//! usage of its own and may start a 5-hour window nobody asked for.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::receive::{login, swap_allowed, swap_row, text, Login};
use super::send::{call, reachable, Failed, Key};
use crate::accounts::{
    endpoint, endpoint::account_id, helpers, model::*, recovery, store, usage_screen,
};
use crate::cloud_boxes::long_token as tokens;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

/// Claude Swap goes by a reading this long, so chats still see limits when one is late.
const USAGE_HOLD: Duration = Duration::from_secs(15 * 60);
/// A reading up to this old counts as current: the other computer sends one every 4 minutes.
const CURRENT_FOR: chrono::Duration = chrono::Duration::minutes(15);
/// A computer that has no token of the account is offered its readings again after this.
const OFFER_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);
/// Two resets of the same limit this close are the same window: they are rounded differently.
const SAME_WINDOW: chrono::Duration = chrono::Duration::minutes(10);
/// No limit of Claude's runs longer than a week.
const KEEP_FOR: chrono::Duration = chrono::Duration::days(8);
/// The most limits kept for one account: the two shared ones and some models' own.
const MOST_LIMITS: usize = 8;
/// Kept apart from the saved accounts, which an older Ghostex rewrites without unknown fields.
const KEY: &str = "accounts.longTokenUsage.v1";

/// The window id of Fable's own week, as the usage page names it.
pub(crate) const FABLE: &str = "Fable";

/// The computer a reading came from.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Sender {
    server_id: String,
    name: String,
}

/// One limit as last read.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Limit {
    used: f64,
    #[serde(default)]
    resets_at: Option<DateTime<Utc>>,
    read_at: DateTime<Utc>,
    /// `None`: a chat on this computer.
    #[serde(default)]
    from: Option<Sender>,
    /// Whether this reading was recorded with explicit account attribution (CDXC:AgentProviders
    /// 2026-12-30). Legacy `< 100%` readings stored before attribution existed are dropped on load
    /// so previously misattributed low percentages self-heal on update.
    #[serde(default)]
    verified: bool,
}

/// An account's limits by window id: `fiveHour`, `sevenDay`, or the model of a model's own week.
type Limits = BTreeMap<String, Limit>;

static KEPT: RwLock<BTreeMap<String, Limits>> = RwLock::new(BTreeMap::new());
static PATHS: OnceLock<GxserverPaths> = OnceLock::new();
/// One change of the kept limits at a time, so two never write each other's away.
static CHANGING: Mutex<()> = Mutex::new(());

/// What a computer said about an account's readings.
#[derive(Clone, Copy, PartialEq)]
enum Wants {
    Yes,
    NotUntil(Instant),
}
static WANTS: LazyLock<Mutex<HashMap<Key, Wants>>> = LazyLock::new(Default::default);

/// The computers that were there at the last look.
static SEEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn wants() -> std::sync::MutexGuard<'static, HashMap<Key, Wants>> {
    WANTS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn load(paths: &GxserverPaths, db: Option<&Connection>) {
    let _ = PATHS.set(paths.clone());
    let kept = db.and_then(|db| {
        db.query_row("SELECT value FROM metadata WHERE key = ?1", [KEY], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
    });
    if let Some(kept) =
        kept.and_then(|raw| serde_json::from_str::<BTreeMap<String, Limits>>(&raw).ok())
    {
        let cleaned = drop_unverified_legacy(kept.clone(), Utc::now());
        let changed = cleaned != kept;
        *KEPT.write().unwrap_or_else(|e| e.into_inner()) = cleaned.clone();
        if changed {
            if let Some(db) = db {
                let raw = serde_json::to_string(&cleaned).unwrap_or_default();
                let _ = db.execute(
                    "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
                    rusqlite::params![KEY, raw, Utc::now().to_rfc3339()],
                );
            }
        }
    }
}

/// Drops legacy readings written before account attribution (`!verified`) whenever they claim the
/// account still has room (`used < 100%`), keeping confirmed `100%` active limits so full accounts
/// stay blocked until reset.
fn drop_unverified_legacy(
    mut all: BTreeMap<String, Limits>,
    now: DateTime<Utc>,
) -> BTreeMap<String, Limits> {
    all.retain(|_, limits| {
        limits.retain(|_, limit| {
            limit.verified || (limit.used >= 100.0 && limit.resets_at.is_some_and(|at| at > now))
        });
        !limits.is_empty()
    });
    all
}

fn kept(id: &str) -> Limits {
    KEPT.read()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .cloned()
        .unwrap_or_default()
}

/// Where a limit was read, which decides when it counts as news.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Read {
    /// The account's usage itself: the newer one is right, also when it is lower, as after a used
    /// reset.
    Usage,
    /// A live usage-limit refusal seen on this account: beats any older better-looking reading,
    /// even if the older reading carried a later reset time from a stale/mismatched entry.
    Refusal,
    /// A chat's answer: a limit only fills up inside its window, so a lower one is older. The same
    /// number again says it still holds.
    Answer,
    /// A Terminal chat's status line, which repeats its last answer's numbers for as long as the
    /// chat is open: only a number that changed is an answer.
    StatusLine,
    /// A status line found after a restart: how old its numbers are is a guess, so they only fill
    /// what isn't known.
    Leftover,
    /// Claude Swap's own reading. One that was sent here is in it too, a moment apart.
    Swap,
}

/// Whether `new` says more than `known`.
fn says_more(new: &Limit, known: &Limit, read: Read) -> bool {
    let newer = new.read_at > known.read_at;
    match read {
        Read::Usage => return newer,
        Read::Refusal => {
            return new.read_at >= known.read_at
                || (known.used < 100.0
                    && new.read_at > known.read_at - chrono::Duration::seconds(60));
        }
        Read::Swap => {
            if known.used >= 100.0
                && known.resets_at.is_some_and(|at| at > new.read_at)
                && new.read_at <= known.read_at
            {
                return false;
            }
            return new.read_at - known.read_at > chrono::Duration::minutes(1);
        }
        Read::Answer | Read::StatusLine | Read::Leftover => {}
    }
    // Never let an older chat reading replace a newer active 100% refusal.
    if known.used >= 100.0
        && known.resets_at.is_some_and(|at| at > new.read_at)
        && new.read_at <= known.read_at
    {
        return false;
    }
    if let (Some(new_reset), Some(known_reset)) = (new.resets_at, known.resets_at) {
        if new_reset - known_reset > SAME_WINDOW {
            return true;
        }
        if known_reset - new_reset > SAME_WINDOW {
            return false;
        }
    }
    if read == Read::Leftover {
        return false;
    }
    new.used > known.used
        || (new.used == known.used && newer && read == Read::Answer)
        || (known.resets_at.is_none() && new.resets_at.is_some() && newer)
}

/// Whether a limit can be real: its reset is no further off than its window is long.
fn is_possible(window: &str, limit: &Limit, now: DateTime<Utc>) -> bool {
    let longest = if window == "fiveHour" {
        chrono::Duration::hours(6)
    } else {
        KEEP_FOR
    };
    limit
        .resets_at
        .is_none_or(|at| at - now <= longest && now - at <= KEEP_FOR)
}

fn is_shared(window: &str) -> bool {
    matches!(window, "fiveHour" | "sevenDay")
}

/// Keeps what is news in `limits`; false when nothing is.
fn keep(id: &str, mut limits: Limits, read: Read) -> bool {
    let now = Utc::now();
    limits.retain(|window, limit| is_possible(window, limit, now));
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = KEPT.read().unwrap_or_else(|e| e.into_inner()).clone();
    let known = all.entry(id.to_string()).or_default();
    // Some plans have no 5-hour limit, and Claude can stop sending it: an ended one that a newer
    // reading no longer names isn't shown as a fresh one.
    let read_at = limits.get("sevenDay").map(|limit| limit.read_at);
    let gone = !limits.contains_key("fiveHour")
        && known
            .get("fiveHour")
            .and_then(|limit| limit.resets_at)
            .is_some_and(|reset| read_at.is_some_and(|read_at| read_at > reset));
    let mut changed = gone && known.remove("fiveHour").is_some();
    // A model's week nobody named any more has ended by then.
    known.retain(|window, limit| is_shared(window) || now - limit.read_at < KEEP_FOR);
    // One line shows both shared limits of the same answer: when one moved, both are read.
    let answered = read == Read::StatusLine
        && limits.iter().any(|(window, limit)| {
            known
                .get(window)
                .is_none_or(|known| says_more(limit, known, read))
        });
    let read = if answered { Read::Answer } else { read };
    for (window, limit) in limits {
        if !known.contains_key(&window) && known.len() >= MOST_LIMITS {
            continue;
        }
        let contradicted_reset = read == Read::Refusal
            && known.get(&window).is_some_and(|prev| {
                prev.resets_at
                    .zip(limit.resets_at)
                    .is_some_and(|(old, new)| (old - new).abs() > SAME_WINDOW)
            });
        if known
            .get(&window)
            .is_none_or(|known| says_more(&limit, known, read))
        {
            let refusal_at = limit.read_at;
            known.insert(window.clone(), limit);
            if contradicted_reset {
                // Other unconfirmed shared windows from before this refusal came from a
                // contradictory reading and must not linger beside the live refusal.
                known.retain(|other, entry| {
                    other == &window
                        || !is_shared(other)
                        || entry.used >= 100.0
                        || entry.read_at > refusal_at
                });
            }
            changed = true;
        }
    }
    if !changed {
        return false;
    }
    let raw = serde_json::to_string(&all).unwrap_or_default();
    *KEPT.write().unwrap_or_else(|e| e.into_inner()) = all;
    // Only so that a restart doesn't forget it: the next reading replaces it anyway.
    if let Some(db) = PATHS
        .get()
        .and_then(|paths| crate::storage::open_gxserver_database(paths).ok())
    {
        if let Err(error) = db.execute(
            "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
            rusqlite::params![KEY, raw, Utc::now().to_rfc3339()],
        ) {
            eprintln!("Could not keep the usage of an account on a long-lasting token: {error}");
        }
    }
    true
}

/// A limit a chat on this computer reported: its window id, percentage and reset.
pub(crate) struct ChatLimit {
    pub(crate) window: String,
    pub(crate) used: f64,
    pub(crate) resets_at: Option<DateTime<Utc>>,
}

/// Limits a chat on account `id` reported, read at `read_at`.
pub(crate) fn note_chat(
    id: &str,
    limits: Vec<ChatLimit>,
    read_at: DateTime<Utc>,
    read: Read,
) -> bool {
    let limits = limits
        .into_iter()
        .map(|limit| {
            (
                limit.window,
                Limit {
                    used: limit.used.clamp(0., 100.),
                    resets_at: limit.resets_at,
                    read_at,
                    from: None,
                    verified: true,
                },
            )
        })
        .collect();
    keep(id, limits, read)
}

/// Claude refused a message at a usage limit, named by when it ends: that limit is full until then.
/// A Terminal chat's status line never shows Fable's week, so this is the only way to learn it.
pub(crate) fn note_refused(
    id: &str,
    model: &str,
    at: DateTime<Utc>,
    named_reset: DateTime<Utc>,
) -> bool {
    note_refused_with_notice(id, model, "", at, named_reset)
}

/// Like [`note_refused`], also using the limit notice wording and reset distance so a real refusal
/// beats an older, better-looking reading even when the stored reset time was missing or wrong.
pub(crate) fn note_refused_with_notice(
    id: &str,
    model: &str,
    notice_text: &str,
    at: DateTime<Utc>,
    named_reset: DateTime<Utc>,
) -> bool {
    if named_reset <= at || named_reset - at > KEEP_FOR {
        return false;
    }
    let known = kept(id);
    let same = |window: &str| {
        known.get(window).filter(|limit| {
            limit
                .resets_at
                .is_some_and(|reset| (reset - named_reset).abs() <= SAME_WINDOW)
        })
    };
    let lower = notice_text.to_ascii_lowercase();
    let explicit_weekly = lower.contains("weekly")
        || lower.contains("7-day")
        || lower.contains("7d")
        || lower.contains("current week");
    let explicit_five_hour = lower.contains("5-hour")
        || lower.contains("5h")
        || lower.contains("five-hour")
        || lower.contains("session limit");
    let explicit_fable = lower.contains("fable");
    let is_fable = has_own_week(model);
    let ahead = named_reset - at;
    let (window, reset) = if explicit_fable {
        (FABLE, Some(named_reset))
    } else if explicit_five_hour && ahead <= chrono::Duration::hours(6) {
        ("fiveHour", Some(named_reset))
    } else if let Some(limit) = same("fiveHour") {
        ("fiveHour", limit.resets_at)
    } else if let Some(limit) =
        same("sevenDay").filter(|limit| !is_fable || limit.used >= 95. || explicit_weekly)
    {
        // Fable's week can end together with the shared one, which is nearly full when it is meant.
        ("sevenDay", limit.resets_at)
    } else if is_fable && !explicit_weekly {
        (FABLE, Some(named_reset))
    } else if ahead > chrono::Duration::hours(6) || explicit_weekly {
        ("sevenDay", Some(named_reset))
    } else {
        ("fiveHour", Some(named_reset))
    };
    let limit = Limit {
        used: 100.,
        resets_at: reset,
        read_at: at,
        from: None,
        verified: true,
    };
    keep(
        id,
        BTreeMap::from([(window.to_string(), limit)]),
        Read::Refusal,
    )
}

/// Models with a weekly limit of their own, which only their own answers name.
fn has_own_week(model: &str) -> bool {
    model.to_lowercase().contains("fable")
}

/// When every limit that counts for a chat on `model` was read: the oldest of them. `None` when one
/// is unknown.
pub(crate) fn read_for(id: &str, model: &str) -> Option<DateTime<Utc>> {
    let limits = kept(id);
    if has_own_week(model) && !limits.contains_key(FABLE) {
        return None;
    }
    counting(&limits, model).map(|limit| limit.read_at).min()
}

/// The resets of the limits that count for a chat on `model` and were full when last read, also
/// those that passed since (the row shows them as empty).
pub(crate) fn full_until(id: &str, model: &str) -> Vec<Option<DateTime<Utc>>> {
    counting(&kept(id), model)
        .filter(|limit| limit.used >= 100.)
        .map(|limit| limit.resets_at)
        .collect()
}

fn counting<'a>(limits: &'a Limits, model: &'a str) -> impl Iterator<Item = &'a Limit> {
    limits
        .iter()
        .filter(move |(window, _)| is_shared(window) || recovery::model_counts(window, model))
        .map(|(_, limit)| limit)
}

/// Takes over what Claude Swap read of the account: before its sign-in ended, or a moment ago.
pub(crate) fn adopt(id: &str, account: &DiscoveredAccount) {
    if account.usage_stale || account.usage_error.is_some() {
        return;
    }
    let time = |at: &str| {
        DateTime::parse_from_rfc3339(at)
            .ok()
            .map(|at| at.with_timezone(&Utc))
    };
    let Some(read_at) = account.usage_updated_at.as_deref().and_then(time) else {
        return;
    };
    let limits: Limits = account
        .usage
        .iter()
        // A token can't read extra usage, so an old amount would stand there for good.
        .filter(|window| window.id != "spend")
        .map(|window| {
            let limit = Limit {
                used: window.used_percent,
                resets_at: window.resets_at.as_deref().and_then(time),
                read_at,
                from: None,
                verified: true,
            };
            (window.id.clone(), limit)
        })
        .collect();
    if !limits.is_empty() {
        keep(id, limits, Read::Swap);
    }
}

/// Whether any account-wide usage window is confirmed at 100% with a reset still in the future.
fn has_active_full_window(usage: &[UsageWindow], now: DateTime<Utc>) -> bool {
    usage.iter().any(|window| {
        is_shared(&window.id)
            && window.used_percent >= 100.0
            && window
                .resets_at
                .as_deref()
                .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at.with_timezone(&Utc) > now)
    })
}

/// Puts the kept limits of a token's account into its row.
pub(crate) fn apply(id: &str, account: &mut DiscoveredAccount, now: DateTime<Utc>) {
    let limits = kept(id);
    let Some(newest) = newest(&limits) else {
        // Without a verified kept reading on a one-year-token account, never resurrect a stale
        // `< 100%` `lastGoodUsage` fossil from Claude Swap (for example from before the token took
        // over or before legacy poisoned readings were dropped). Keep active 100% limits so a full
        // account stays blocked.
        if account.usage_stale && !has_active_full_window(&account.usage, now) {
            account.usage.clear();
            account.usage_updated_at = None;
            account.usage_stale = false;
            account.usage_error = Some(match super::held::find(id) {
                Some(held) => format!(
                    "Usage comes from {}, which hasn't sent any yet.",
                    held.from_name
                ),
                None => "A long-lasting token can't read its own usage.".into(),
            });
        }
        return;
    };
    let mut usage: Vec<UsageWindow> = limits
        .iter()
        .map(|(window, limit)| usage_window(window, limit, now))
        .collect();
    usage.sort_by_key(|window| match window.id.as_str() {
        "fiveHour" => 0,
        "sevenDay" => 1,
        _ => 2,
    });
    account.usage = usage;
    account.usage_updated_at = Some(newest.read_at.to_rfc3339());
    // A limit only fills up, so one seen full stays full until its reset, however old the reading:
    // chats waiting for it go by that time.
    let full = ["fiveHour", "sevenDay"].iter().any(|window| {
        limits
            .get(*window)
            .is_some_and(|limit| limit.used >= 100. && limit.resets_at.is_some_and(|at| at > now))
    });
    account.usage_stale = !full && now - newest.read_at > CURRENT_FOR;
    account.usage_error = account.usage_stale.then(|| {
        notice(
            newest.from.as_ref().map(|from| from.name.as_str()),
            now - newest.read_at,
        )
    });
}

/// The newest of the account's shared limits, which says how old its row is.
fn newest(limits: &Limits) -> Option<&Limit> {
    ["fiveHour", "sevenDay"]
        .iter()
        .filter_map(|window| limits.get(*window))
        .max_by_key(|limit| limit.read_at)
}

fn usage_window(window: &str, limit: &Limit, now: DateTime<Utc>) -> UsageWindow {
    // Its window ended since: what is used in the next one is what a chat or computer reports.
    let over = limit.resets_at.is_some_and(|at| at <= now);
    let (label, model) = match window {
        "fiveHour" => ("5h".to_string(), None),
        "sevenDay" => ("7d".to_string(), None),
        model => (format!("{model} 7d"), Some(model.to_string())),
    };
    UsageWindow {
        id: window.to_string(),
        label,
        used_percent: if over { 0. } else { limit.used },
        // Without a reset time the length says how much room an hour has (default_account.rs).
        limit_window_seconds: over.then_some(if window == "fiveHour" {
            18_000
        } else {
            604_800
        }),
        resets_at: limit.resets_at.filter(|_| !over).map(|at| at.to_rfc3339()),
        model,
    }
}

fn notice(from: Option<&str>, age: chrono::Duration) -> String {
    let age = helpers::age_text(age.num_seconds() as f64);
    match from {
        Some(from) => format!(
            "Usage is from {age} ago, read on {from}. It updates when a chat uses this account or {from} is on."
        ),
        None => format!("Usage is from {age} ago. It updates when a chat uses this account."),
    }
}

/// An account row's `usageFrom`: the computer its numbers were read on and when, or null when that
/// was this one.
pub(crate) fn from_value(account: &DiscoveredAccount, id: &str) -> Value {
    if !account.long_token {
        return Value::Null;
    }
    let limits = kept(id);
    match newest(&limits) {
        Some(Limit {
            read_at,
            from: Some(from),
            ..
        }) if account.usage_updated_at.as_deref() == Some(read_at.to_rfc3339().as_str()) => {
            json!({ "computer": from.name, "serverId": from.server_id, "readAt": read_at.to_rfc3339() })
        }
        _ => Value::Null,
    }
}

/// Whether a computer that gets readings is there again since the last look: it hears them at once,
/// not at the next round.
pub(super) fn someone_new(state: &AppState) -> bool {
    let there: HashSet<String> = computers(&tokens::computers_on_tokens(&state.paths))
        .into_iter()
        .map(|computer| computer.server_id)
        .collect();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let new: Vec<_> = there.difference(&seen).cloned().collect();
    wants().retain(|(_, server_id), _| !new.contains(server_id));
    *seen = there;
    !new.is_empty()
}

/// The computers that get readings and can be called now.
fn computers(ticked: &[Key]) -> Vec<crate::connected_computers::ConnectedComputer> {
    crate::connected_computers::list()
        .into_iter()
        .filter(|computer| {
            reachable(computer).is_ok()
                && (crate::connected_computers::app_connected(&computer.server_id)
                    || ticked.iter().any(|(_, id)| *id == computer.server_id))
        })
        .collect()
}

/// Hands what this computer read itself to the computers that run the account on a token: those it
/// gave one, and those the user connected in the app. A computer that was only linked for its
/// agents (`ghostex computers add`) neither gets readings nor may send any.
/// BLOCKING.
pub(super) fn push(state: &AppState) {
    let ticked = tokens::computers_on_tokens(&state.paths);
    let computers = computers(&ticked);
    if computers.is_empty() {
        return;
    }
    let waited_for = !ticked.is_empty() || wants().values().any(|wants| *wants == Wants::Yes);
    // Reads the accounts only when another computer goes by them.
    let snapshot = if waited_for {
        state.accounts.refresh(&state.paths.home_dir, false)
    } else {
        state.accounts.snapshot()
    };
    let now = Utc::now();
    let readings: Vec<(String, Value, f64, bool)> = snapshot
        .accounts
        .iter()
        .filter(|account| account.provider == Provider::Claude)
        .filter_map(|account| {
            let id = account_id(account);
            let (usage, age) = if account.long_token {
                chat_reading(&kept(&id), now)?
            } else {
                reading(account, now)?
            };
            Some((id, usage, age, !account.long_token))
        })
        .collect();
    std::thread::scope(|scope| {
        for computer in &computers {
            let (ticked, readings) = (&ticked, &readings);
            let started = std::thread::Builder::new()
                .name("gx-account-usage".to_string())
                .spawn_scoped(scope, move || {
                    for (id, usage, age, exact) in readings {
                        let key = (id.clone(), computer.server_id.clone());
                        let is_ticked = ticked.contains(&key);
                        if !is_ticked
                            && !crate::connected_computers::app_connected(&computer.server_id)
                        {
                            continue;
                        }
                        let not_yet = matches!(wants().get(&key), Some(Wants::NotUntil(at)) if *at > Instant::now());
                        if not_yet && !is_ticked {
                            continue;
                        }
                        let params = json!({
                            "op": "usage", "accountId": id, "usage": usage, "ageSeconds": age, "exact": exact, "attributed": true,
                        });
                        let answer = match call(computer, params) {
                            Ok(answer) => answer,
                            // It isn't there: the other readings wouldn't arrive either.
                            Err(Failed::Away(_)) => return,
                            Err(Failed::Older | Failed::Refused(_)) => Value::Null,
                        };
                        if answer["state"] == "taken" {
                            wants().insert(key, Wants::Yes);
                            continue;
                        }
                        wants().insert(
                            key,
                            Wants::NotUntil(Instant::now() + OFFER_AGAIN_AFTER),
                        );
                    }
                });
            if let Err(error) = started {
                eprintln!("Could not start sending usage to a computer: {error}");
            }
        }
    });
}

/// Sends the account's reading at the next push also where it wasn't wanted before: the computer
/// just got the token.
pub(super) fn offer_again(key: &Key) {
    wants().remove(key);
}

/// The account's live reading in `cswap list`'s shape, and its age in seconds.
fn reading(account: &DiscoveredAccount, now: DateTime<Utc>) -> Option<(Value, f64)> {
    if account.status != "ready" || account.usage_error.is_some() || account.usage_stale {
        return None;
    }
    let read_at = DateTime::parse_from_rfc3339(account.usage_updated_at.as_deref()?).ok()?;
    let age = (now - read_at.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.;
    let window =
        |window: &UsageWindow| json!({ "pct": window.used_percent, "resetsAt": window.resets_at });
    let mut usage = json!({});
    let mut scoped = Vec::new();
    for item in &account.usage {
        match (item.id.as_str(), &item.model) {
            (id @ ("fiveHour" | "sevenDay"), _) => usage[id] = window(item),
            (_, Some(model)) => {
                let mut row = window(item);
                row["name"] = json!(model);
                scoped.push(row);
            }
            // Extra usage is about paying, not room.
            _ => {}
        }
    }
    if !scoped.is_empty() {
        usage["scoped"] = json!(scoped);
    }
    (usage["fiveHour"].is_object() || usage["sevenDay"].is_object()).then_some((usage, age.max(0.)))
}

/// What the chats here reported lately about a token's account, in the same shape. Active local
/// refusals (`100%` until a future reset) stay shareable until their reset passes.
fn chat_reading(limits: &Limits, now: DateTime<Utc>) -> Option<(Value, f64)> {
    let (mut usage, mut scoped, mut read_at) = (json!({}), Vec::new(), None);
    for (window, limit) in limits {
        let active_refusal = limit.used >= 100.0 && limit.resets_at.is_some_and(|at| at > now);
        if limit.from.is_some() || (!active_refusal && now - limit.read_at > CURRENT_FOR) {
            continue;
        }
        let mut row =
            json!({ "pct": limit.used, "resetsAt": limit.resets_at.map(|at| at.to_rfc3339()) });
        if matches!(window.as_str(), "fiveHour" | "sevenDay") {
            usage[window.as_str()] = row;
        } else {
            row["name"] = json!(window);
            scoped.push(row);
        }
        // The oldest, so none is taken for newer than it is.
        read_at = Some(read_at.map_or(limit.read_at, |at: DateTime<Utc>| at.min(limit.read_at)));
    }
    if !scoped.is_empty() {
        usage["scoped"] = json!(scoped);
    }
    let age = (now - read_at?).num_milliseconds() as f64 / 1000.;
    Some((usage, age.max(0.)))
}

/// Takes the reading another of the user's computers has of an account that runs on a token here.
pub(super) fn take(
    state: &AppState,
    server_id: &str,
    from_name: &str,
    params: &Map<String, Value>,
) -> Result<&'static str, DomainStateError> {
    let home = &state.paths.home_dir;
    let id = text(params, "accountId");
    swap_allowed(home)?;
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    // Not in Ghostex here, so no chat runs on it.
    let Some(identity) = store::read(&db)?
        .accounts
        .into_iter()
        .find(|saved| saved.id == id)
        .map(|saved| saved.identity)
    else {
        return Ok("notHeld");
    };
    let Some(row) = swap_row(home, &identity) else {
        return Ok("notHeld");
    };
    let Login::Token(fingerprint) = login(home, &row)? else {
        // The normal sign-in reads its own usage, and the token here waits for it to end. A Ghostex
        // from before the wizard takes "notHeld" for a token that is gone.
        return Ok(if tokens::here(id).is_some() {
            "standsBy"
        } else {
            "notHeld"
        });
    };
    let held = super::held::find(id).filter(|held| held.token_sha256 == fingerprint);
    // The wizard keeps a sent token with this computer's own ones (night_cover.rs).
    let here = tokens::here(id).filter(|_| super::night_cover::on(id).is_some());
    let from_there = held.as_ref().is_some_and(|held| held.from == server_id)
        || here
            .as_ref()
            .and_then(|here| here.from.as_ref())
            .is_some_and(|from| from.server_id == server_id);
    if !from_there && !crate::connected_computers::app_connected(server_id) {
        return Ok("notHeld");
    }
    let age = params
        .get("ageSeconds")
        .and_then(Value::as_f64)
        .filter(|age| (0. ..=31. * 24. * 3600.).contains(age));
    let (Some(usage), Some(age)) = (params.get("usage").filter(|v| v.is_object()), age) else {
        return Err(incomplete());
    };
    let from = Sender {
        server_id: server_id.to_string(),
        name: from_name.to_string(),
    };
    let read_at = Utc::now() - chrono::Duration::milliseconds((age * 1000.) as i64);
    let limits = parse(usage, read_at, &from);
    if limits.is_empty() {
        return Err(incomplete());
    }
    // An older Ghostex sends only readings of the account's usage itself; an un-updated peer's
    // `exact: false` chat readings lacked account attribution and must never poison this computer.
    let exact = params.get("exact").and_then(Value::as_bool) != Some(false);
    let attributed = params.get("attributed").and_then(Value::as_bool) == Some(true);
    if !exact && !attributed {
        return Ok("taken");
    }
    let changed = keep_peer_reading(id, limits, exact);
    // For Claude Swap's own list. It names a token only while it holds no reading for it
    // (`says_token` in helpers.rs), so only an account known here to be on a sent one gets it.
    if exact && (held.is_some() || here.is_some()) {
        usage_screen::import(
            home,
            &json!({ "email": row.email, "organizationUuid": row.organization }),
            usage.clone(),
            age,
            Some(USAGE_HOLD),
        )
        .map_err(DomainStateError::bad_request)?;
    }
    if changed {
        // The next reader of the accounts shows it.
        state.accounts.invalidate();
        endpoint::meters_changed(state);
    }
    // A Ghostex from before the wizard sends readings only where it gave a token, and learns from
    // "notHeld" that it isn't used any more. A newer one asks `about` (about.rs).
    let is_older = !params.contains_key("exact");
    Ok(if is_older && !from_there {
        "notHeld"
    } else {
        "taken"
    })
}

fn incomplete() -> DomainStateError {
    DomainStateError::bad_request("The usage reading arrived incomplete.")
}

/// Applies limits received from another computer (via push `take()` or on-demand `pull_now()`):
/// authoritative (`exact: true`) readings use `Read::Usage`, while attributed `exact: false`
/// readings partition active 100% refusals onto `Read::Refusal` so they beat stale lower readings
/// and drop contradictory sibling windows.
fn keep_peer_reading(id: &str, limits: Limits, exact: bool) -> bool {
    if exact {
        keep(id, limits, Read::Usage)
    } else {
        let now = Utc::now();
        let (refusals, answers): (Limits, Limits) = limits.into_iter().partition(|(_, limit)| {
            limit.used >= 100.0 && limit.resets_at.is_some_and(|at| at > now)
        });
        let a = !refusals.is_empty() && keep(id, refusals, Read::Refusal);
        let b = !answers.is_empty() && keep(id, answers, Read::Answer);
        a || b
    }
}

/// Answers a connected computer's `op: "readUsage"` request for a Claude account on demand
/// (Settings' Refresh, the usage popup's Refresh, or `ghostex accounts --refresh`).
/// Only a computer holding a normal sign-in reads Claude's usage directly; one on a one-year
/// token replies `"token"` (or returns its own attributed local reading if it has one).
/// BLOCKING.
pub(super) fn answer_read_usage(
    state: &AppState,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let home = &state.paths.home_dir;
    let id = text(params, "accountId");
    if id.is_empty() {
        return Err(incomplete());
    }
    swap_allowed(home)?;
    let ticked = tokens::computers_on_tokens(&state.paths);
    let known_peer = crate::connected_computers::app_connected(server_id)
        || ticked
            .iter()
            .any(|(acct, srv)| acct == id && srv == server_id)
        || super::held::find(id).is_some_and(|held| held.from == server_id);
    if !known_peer {
        return Ok(json!({ "state": "notAuthorized" }));
    }
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let Some(identity) = store::read(&db)?
        .accounts
        .into_iter()
        .find(|saved| saved.id == id)
        .map(|saved| saved.identity)
    else {
        return Ok(json!({ "state": "notHere" }));
    };
    let Some(row) = swap_row(home, &identity) else {
        return Ok(json!({ "state": "notHere" }));
    };
    match login(home, &row)? {
        Login::Nothing | Login::SignedOut => Ok(json!({ "state": "signedOut" })),
        Login::Token(_) => {
            if let Some((usage, age)) = chat_reading(&kept(id), Utc::now()) {
                Ok(json!({
                    "state": "reading",
                    "usage": usage,
                    "ageSeconds": age,
                    "exact": false,
                    "attributed": true,
                }))
            } else {
                Ok(json!({ "state": "token" }))
            }
        }
        Login::SignIn => {
            let force = params.get("refresh").and_then(Value::as_bool) != Some(false);
            let snapshot = if force {
                // Coalesce parallel pulls from `pull_all_now` arriving within 2 seconds into one
                // discovery pass on this peer instead of running N back-to-back reads.
                let since = Instant::now()
                    .checked_sub(Duration::from_secs(2))
                    .unwrap_or_else(Instant::now);
                state.accounts.refresh_since(home, since)
            } else {
                state.accounts.refresh(home, false)
            };
            let found = snapshot
                .accounts
                .iter()
                .find(|account| account.provider == Provider::Claude && account_id(account) == id);
            let Some(account) = found else {
                return Ok(json!({ "state": "notHere" }));
            };
            if account.long_token {
                return Ok(json!({ "state": "token" }));
            }
            if let Some((usage, age)) = reading(account, Utc::now()) {
                Ok(json!({
                    "state": "reading",
                    "usage": usage,
                    "ageSeconds": age,
                    "exact": true,
                    "attributed": true,
                }))
            } else {
                Ok(json!({
                    "state": "unavailable",
                    "message": account
                        .usage_error
                        .clone()
                        .unwrap_or_else(|| "Could not read usage on this computer.".to_string()),
                }))
            }
        }
    }
}

/// Connected computers that may hold a normal sign-in for `account_id`: `(reachable, total)`.
fn pull_peers(
    state: &AppState,
    account_id: &str,
) -> (Vec<crate::connected_computers::ConnectedComputer>, usize) {
    let ticked = tokens::computers_on_tokens(&state.paths);
    let sender_id = super::held::find(account_id)
        .map(|held| held.from)
        .or_else(|| {
            tokens::here(account_id)
                .and_then(|here| here.from)
                .map(|from| from.server_id)
        });
    let mut total = 0usize;
    let mut ready = Vec::new();
    for computer in crate::connected_computers::list() {
        let relevant = crate::connected_computers::app_connected(&computer.server_id)
            || sender_id.as_deref() == Some(computer.server_id.as_str())
            || ticked
                .iter()
                .any(|(acct, srv)| acct == account_id && srv == &computer.server_id);
        if !relevant {
            continue;
        }
        total += 1;
        if reachable(&computer).is_ok() {
            ready.push(computer);
        }
    }
    (ready, total)
}

/// Asks connected computers for a fresh usage reading of one-year-token account `account_id`.
/// Returns `Ok(computer_name)` when a reading was pulled and applied, or a plain user-facing
/// explanation of why usage could not be refreshed.
/// BLOCKING.
pub(crate) fn pull_now(state: &AppState, account_id: &str) -> Result<String, String> {
    let (name, changed) = pull(state, account_id)?;
    if changed {
        state.accounts.invalidate();
        endpoint::meters_changed(state);
    }
    Ok(name)
}

fn pull(state: &AppState, account_id: &str) -> Result<(String, bool), String> {
    let (peers, total) = pull_peers(state, account_id);
    if total == 0 {
        return Err(
            "This account uses a one-year sign-in, which can't read Claude's usage directly. Connect another computer with a regular sign-in, or wait for a chat on this account to update it."
                .to_string(),
        );
    }
    if peers.is_empty() {
        return Err(
            "This account uses a one-year sign-in and couldn't reach another connected computer to refresh its usage."
                .to_string(),
        );
    }
    struct PullResult {
        server_id: String,
        name: String,
        usage: Value,
        age: f64,
        read_at: DateTime<Utc>,
        exact: bool,
    }
    enum PeerReply {
        Reading(PullResult),
        Older(String),
        Unavailable(String, String),
        Away,
        NoRegularSignIn,
    }
    let replies: Vec<PeerReply> = std::thread::scope(|scope| {
        let handles: Vec<_> = peers
            .iter()
            .map(|computer| {
                let id = account_id.to_string();
                std::thread::Builder::new()
                    .name("gx-account-pull".to_string())
                    .spawn_scoped(scope, move || {
                        let params = json!({
                            "op": "readUsage",
                            "accountId": id,
                            "refresh": true,
                        });
                        match call(computer, params) {
                            Ok(answer) => match answer["state"].as_str().unwrap_or_default() {
                                "reading" => {
                                    let age = answer["ageSeconds"]
                                        .as_f64()
                                        .filter(|age| (0. ..=31. * 24. * 3600.).contains(age));
                                    let usage = answer["usage"].clone();
                                    let exact =
                                        answer.get("exact").and_then(Value::as_bool) != Some(false);
                                    let attributed =
                                        answer.get("attributed").and_then(Value::as_bool)
                                            == Some(true);
                                    if usage.is_object() && age.is_some() && (exact || attributed) {
                                        let age = age.unwrap();
                                        let read_at = Utc::now()
                                            - chrono::Duration::milliseconds((age * 1000.) as i64);
                                        PeerReply::Reading(PullResult {
                                            server_id: computer.server_id.clone(),
                                            name: computer.name.clone(),
                                            usage,
                                            age,
                                            read_at,
                                            exact,
                                        })
                                    } else {
                                        PeerReply::NoRegularSignIn
                                    }
                                }
                                "unavailable" => PeerReply::Unavailable(
                                    computer.name.clone(),
                                    answer["message"]
                                        .as_str()
                                        .unwrap_or("couldn't read usage")
                                        .to_string(),
                                ),
                                _ => PeerReply::NoRegularSignIn,
                            },
                            Err(Failed::Older) => PeerReply::Older(computer.name.clone()),
                            Err(Failed::Refused(msg)) => {
                                let detail = msg
                                    .strip_prefix(&format!("{}: ", computer.name))
                                    .unwrap_or(&msg)
                                    .trim()
                                    .to_string();
                                PeerReply::Unavailable(computer.name.clone(), detail)
                            }
                            Err(Failed::Away(_)) => PeerReply::Away,
                        }
                    })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.ok()?.join().ok())
            .collect()
    });

    let mut best: Option<PullResult> = None;
    let mut older_peer: Option<String> = None;
    let mut unavailable: Option<(String, String)> = None;
    let mut any_away = false;
    for reply in replies {
        match reply {
            PeerReply::Reading(result) => {
                let better = best.as_ref().is_none_or(|current| {
                    (result.exact && !current.exact)
                        || (result.exact == current.exact && result.read_at > current.read_at)
                });
                if better {
                    best = Some(result);
                }
            }
            PeerReply::Older(name) => {
                older_peer.get_or_insert(name);
            }
            PeerReply::Unavailable(name, message) => {
                unavailable.get_or_insert((name, message));
            }
            PeerReply::Away => any_away = true,
            PeerReply::NoRegularSignIn => {}
        }
    }
    let Some(best) = best else {
        if let Some((name, msg)) = unavailable {
            let detail = msg
                .strip_prefix(&format!("{name}: "))
                .unwrap_or(&msg)
                .trim();
            return Err(format!(
                "This account uses a one-year sign-in. {name} couldn't read its usage: {detail}"
            ));
        }
        if let Some(name) = older_peer {
            return Err(format!(
                "This account uses a one-year sign-in. Update Ghostex on {name} to refresh usage from there."
            ));
        }
        if any_away {
            return Err(
                "This account uses a one-year sign-in and couldn't reach another connected computer to refresh its usage."
                    .to_string(),
            );
        }
        return Err(
            "This account uses a one-year sign-in, which can't read Claude's usage directly. None of the connected computers has an active regular sign-in for it right now."
                .to_string(),
        );
    };
    let from = Sender {
        server_id: best.server_id,
        name: best.name.clone(),
    };
    let limits = parse(&best.usage, best.read_at, &from);
    if limits.is_empty() {
        return Err(format!(
            "{} returned an empty usage reading for this account.",
            best.name
        ));
    }
    let changed = keep_peer_reading(account_id, limits, best.exact);
    let home = &state.paths.home_dir;
    if best.exact {
        let held_or_here =
            super::held::find(account_id).is_some() || tokens::here(account_id).is_some();
        if held_or_here {
            if let Some(row) = super::receive::slot_of(home, account_id) {
                let _ = usage_screen::import(
                    home,
                    &json!({ "email": row.email, "organizationUuid": row.organization }),
                    best.usage,
                    best.age,
                    Some(USAGE_HOLD),
                );
            }
        }
    }
    Ok((best.name, changed))
}

/// Pulls fresh usage from connected computers for every ready one-year-token Claude account in
/// `snapshot`. Returns `(any_changed, errors_by_account_id)`.
/// BLOCKING.
pub(crate) fn pull_all_now(
    state: &AppState,
    snapshot: &Snapshot,
) -> (bool, HashMap<String, String>) {
    let ids: Vec<String> = snapshot
        .accounts
        .iter()
        .filter(|account| {
            account.provider == Provider::Claude && account.long_token && account.status == "ready"
        })
        .map(account_id)
        .collect();
    if ids.is_empty() {
        return (false, HashMap::new());
    }
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = ids
            .iter()
            .map(|id| {
                std::thread::Builder::new()
                    .name("gx-account-pull-all".to_string())
                    .spawn_scoped(scope, move || (id.clone(), pull(state, id)))
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.ok()?.join().ok())
            .collect()
    });
    let mut any_changed = false;
    let mut errors = HashMap::new();
    for (id, result) in results {
        match result {
            Ok((_, changed)) => any_changed |= changed,
            Err(message) => {
                errors.insert(id, message);
            }
        }
    }
    (any_changed, errors)
}

/// The limits in a reading of `cswap list`'s shape.
fn parse(usage: &Value, read_at: DateTime<Utc>, from: &Sender) -> Limits {
    let limit = |value: &Value| {
        Some(Limit {
            used: value["pct"]
                .as_f64()
                .filter(|n| n.is_finite())?
                .clamp(0., 100.),
            resets_at: value["resetsAt"]
                .as_str()
                .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                .map(|at| at.with_timezone(&Utc)),
            read_at,
            from: Some(from.clone()),
            verified: true,
        })
    };
    let mut limits: Limits = ["fiveHour", "sevenDay"]
        .into_iter()
        .filter_map(|window| Some((window.to_string(), limit(&usage[window])?)))
        .collect();
    for row in usage["scoped"].as_array().into_iter().flatten().take(8) {
        let name = row["name"].as_str().map(str::trim).unwrap_or_default();
        if (1..=40).contains(&name.len()) && !matches!(name, "fiveHour" | "sevenDay") {
            if let Some(limit) = limit(row) {
                limits.insert(name.to_string(), limit);
            }
        }
    }
    limits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes_ago: i64) -> DateTime<Utc> {
        Utc::now() - chrono::Duration::minutes(minutes_ago)
    }

    fn chat(window: &str, used: f64, resets_in_minutes: i64) -> ChatLimit {
        ChatLimit {
            window: window.to_string(),
            used,
            resets_at: Some(at(-resets_in_minutes)),
        }
    }

    fn sent(used: f64, resets_in_minutes: i64, read_minutes_ago: i64) -> Limits {
        let window = json!({ "pct": used, "resetsAt": at(-resets_in_minutes).to_rfc3339() });
        let from = Sender {
            server_id: "S1".into(),
            name: "MacBook".into(),
        };
        parse(
            &json!({ "fiveHour": window, "sevenDay": window }),
            at(read_minutes_ago),
            &from,
        )
    }

    fn used(id: &str) -> f64 {
        kept(id)["fiveHour"].used
    }

    #[test]
    fn an_idle_chat_never_lowers_a_reading_and_a_later_window_replaces_it() {
        let id = "usage-test-idle";
        assert!(keep(id, sent(40., 120, 5), Read::Usage));
        // It repeats the numbers of its last answer.
        assert!(!note_chat(
            id,
            vec![chat("fiveHour", 12., 120)],
            at(0),
            Read::Answer
        ));
        assert_eq!(used(id), 40.);
        assert!(note_chat(
            id,
            vec![chat("fiveHour", 41., 120)],
            at(3),
            Read::Answer
        ));
        // An open Terminal chat shows its last number for hours: that isn't a new reading.
        let same = || vec![chat("fiveHour", 41., 120)];
        assert!(!note_chat(id, same(), at(0), Read::StatusLine));
        assert!(note_chat(id, same(), at(0), Read::Answer));
        assert!(note_chat(
            id,
            vec![chat("fiveHour", 3., 290)],
            at(0),
            Read::Answer
        ));
        assert_eq!(used(id), 3.);
    }

    #[test]
    fn the_newer_of_two_computers_readings_counts_whatever_order_they_arrive_in() {
        let id = "usage-test-order";
        assert!(keep(id, sent(80., 120, 2), Read::Usage));
        assert!(!keep(id, sent(70., 120, 9), Read::Usage));
        assert_eq!(used(id), 80.);
        // A used reset: lower, newer and read from the account itself.
        assert!(keep(id, sent(10., 120, 1), Read::Usage));
        assert_eq!(used(id), 10.);
    }

    #[test]
    fn what_another_computer_read_is_never_passed_on_as_read_here() {
        let id = "usage-test-circle";
        keep(id, sent(40., 120, 1), Read::Usage);
        assert!(chat_reading(&kept(id), Utc::now()).is_none());
        note_chat(id, vec![chat("fiveHour", 44., 120)], at(0), Read::Answer);
        let (usage, _) = chat_reading(&kept(id), Utc::now()).unwrap();
        assert_eq!(usage["fiveHour"]["pct"], json!(44.));
        assert!(usage["sevenDay"].is_null());
    }

    #[test]
    fn a_five_hour_limit_that_ended_and_is_no_longer_named_goes() {
        let id = "usage-test-gone";
        keep(id, sent(40., -10, 30), Read::Usage);
        assert!(note_chat(
            id,
            vec![chat("sevenDay", 50., 5000)],
            at(0),
            Read::Answer
        ));
        assert!(!kept(id).contains_key("fiveHour"));
    }

    #[test]
    fn each_limit_keeps_its_own_age_and_a_refusal_fills_fables_week() {
        let id = "usage-test-ages";
        keep(id, sent(40., 120, 60), Read::Usage);
        assert!(note_chat(
            id,
            vec![chat("fiveHour", 44., 120)],
            at(0),
            Read::Answer
        ));
        // The weekly limit was still read an hour ago.
        assert!(read_for(id, "opus").unwrap() < at(50));
        // Nothing has named Fable's week yet.
        assert!(read_for(id, "claude-fable-5-2").is_none());
        let reset = at(-3000);
        assert!(note_refused(id, "claude-fable-5-2", at(0), reset));
        assert_eq!(full_until(id, "claude-fable-5-2"), vec![Some(reset)]);
        assert!(full_until(id, "opus").is_empty());
        // A limit of the account itself, named by the time it ends.
        assert!(note_refused(id, "opus", at(0), at(-121)));
        assert_eq!(full_until(id, "opus").len(), 1);
    }

    #[test]
    fn an_impossible_reset_is_refused_and_a_new_usage_reading_always_wins() {
        let id = "usage-test-odd";
        assert!(!keep(id, sent(100., 60 * 24 * 365, 0), Read::Usage));
        assert!(keep(id, sent(100., 300, 5), Read::Usage));
        // Earlier reset, but read later from the account itself.
        assert!(keep(id, sent(10., 60, 1), Read::Usage));
        assert_eq!(used(id), 10.);
        // Found after a restart: it may be days old.
        assert!(!note_chat(
            id,
            vec![chat("fiveHour", 90., 60)],
            at(0),
            Read::Leftover
        ));
    }

    #[test]
    fn refusal_beats_older_better_looking_reading_and_drops_contradictory_sibling() {
        let id = "usage-test-refusal-beats-stale";
        // Stale lower reading with a later reset (e.g. from another account).
        assert!(note_chat(
            id,
            vec![
                chat("fiveHour", 15., 240),
                chat("sevenDay", 22., 6 * 24 * 60),
            ],
            at(5),
            Read::Answer
        ));
        // Live weekly limit refusal at an EARLIER reset (4.5 days ahead).
        let real_reset = at(-(4 * 24 * 60 + 12 * 60));
        assert!(note_refused_with_notice(
            id,
            "claude-opus-4-6",
            "You've hit your weekly limit, resets May 4, 12pm",
            at(0),
            real_reset
        ));
        let stored = kept(id);
        assert_eq!(stored["sevenDay"].used, 100.);
        assert_eq!(stored["sevenDay"].resets_at, Some(real_reset));
        // Contradictory low 5h window from the earlier mismatched reading was dropped.
        assert!(!stored.contains_key("fiveHour"));
        // An older chat reading from before the refusal cannot overwrite the 100% refusal.
        assert!(!note_chat(
            id,
            vec![chat("sevenDay", 22., 6 * 24 * 60)],
            at(1),
            Read::Answer
        ));
        assert_eq!(kept(id)["sevenDay"].used, 100.);
    }

    #[test]
    fn unverified_legacy_low_readings_drop_on_load_while_full_limits_stay() {
        let now = Utc::now();
        let make = |used: f64, verified: bool, resets_in_min: i64| Limit {
            used,
            resets_at: Some(now + chrono::Duration::minutes(resets_in_min)),
            read_at: now - chrono::Duration::minutes(10),
            from: None,
            verified,
        };
        let mut all = BTreeMap::new();
        all.insert(
            "legacy-low".to_string(),
            BTreeMap::from([
                ("fiveHour".to_string(), make(15., false, 240)),
                ("sevenDay".to_string(), make(22., false, 5000)),
            ]),
        );
        all.insert(
            "full-legacy".to_string(),
            BTreeMap::from([("sevenDay".to_string(), make(100., false, 5000))]),
        );
        all.insert(
            "verified-low".to_string(),
            BTreeMap::from([("sevenDay".to_string(), make(12., true, 5000))]),
        );
        let cleaned = drop_unverified_legacy(all, now);
        assert!(!cleaned.contains_key("legacy-low"));
        assert_eq!(cleaned["full-legacy"]["sevenDay"].used, 100.);
        assert_eq!(cleaned["verified-low"]["sevenDay"].used, 12.);
    }

    #[test]
    fn two_computers_with_different_readings_keep_newest_and_share_active_refusal() {
        let id = "usage-test-two-computers";
        let from_a = Sender {
            server_id: "S-laptop".into(),
            name: "Laptop".into(),
        };
        let from_b = Sender {
            server_id: "S-desktop".into(),
            name: "Desktop".into(),
        };
        let win_a = json!({
            "fiveHour": { "pct": 20., "resetsAt": at(-180).to_rfc3339() },
            "sevenDay": { "pct": 55., "resetsAt": at(-4000).to_rfc3339() },
        });
        let win_b = json!({
            "fiveHour": { "pct": 35., "resetsAt": at(-180).to_rfc3339() },
            "sevenDay": { "pct": 60., "resetsAt": at(-4000).to_rfc3339() },
        });
        // Older reading from Laptop arrives after newer reading from Desktop -> newer wins.
        assert!(keep(id, parse(&win_b, at(2), &from_b), Read::Usage));
        assert!(!keep(id, parse(&win_a, at(10), &from_a), Read::Usage));
        assert_eq!(kept(id)["sevenDay"].used, 60.);
        assert_eq!(
            kept(id)["sevenDay"].from.as_ref().map(|s| s.name.as_str()),
            Some("Desktop")
        );
        // Active local 100% refusal stays shareable via chat_reading even when older than 15m.
        let id_ref = "usage-test-share-refusal";
        let reset = at(-3000);
        assert!(note_refused_with_notice(
            id_ref,
            "opus",
            "weekly limit",
            at(30),
            reset
        ));
        let shared = chat_reading(&kept(id_ref), Utc::now()).expect("active refusal shared");
        assert_eq!(shared.0["sevenDay"]["pct"], json!(100.));
    }

    #[test]
    fn peer_pull_exact_false_refusal_beats_stale_and_exact_true_usage_supersedes_refusal() {
        let id = "usage-test-peer-refusal-and-reset";
        // Local stale lower reading with a later reset (e.g. +6 days).
        assert!(note_chat(
            id,
            vec![
                chat("fiveHour", 14., 240),
                chat("sevenDay", 18., 6 * 24 * 60),
            ],
            at(10),
            Read::Answer
        ));
        // Token-only peer shares an active 100% refusal at an earlier reset (+4 days) with exact=false.
        let refusal_reset = at(-(4 * 24 * 60));
        let peer_refusal = parse(
            &json!({
                "sevenDay": { "pct": 100., "resetsAt": refusal_reset.to_rfc3339() },
            }),
            at(2),
            &Sender {
                server_id: "S-token-peer".into(),
                name: "Workstation".into(),
            },
        );
        assert!(keep_peer_reading(id, peer_refusal, false));
        assert_eq!(kept(id)["sevenDay"].used, 100.);
        assert_eq!(kept(id)["sevenDay"].resets_at, Some(refusal_reset));
        // Contradictory 5h window from the earlier stale reading was dropped.
        assert!(!kept(id).contains_key("fiveHour"));

        // Later, a regular-sign-in peer reports a newer exact=true reading (e.g. after reset credit).
        let fresh_usage = parse(
            &json!({
                "fiveHour": { "pct": 1., "resetsAt": at(-290).to_rfc3339() },
                "sevenDay": { "pct": 2., "resetsAt": refusal_reset.to_rfc3339() },
            }),
            at(0),
            &Sender {
                server_id: "S-regular-peer".into(),
                name: "Laptop".into(),
            },
        );
        assert!(keep_peer_reading(id, fresh_usage, true));
        assert_eq!(kept(id)["sevenDay"].used, 2.);
        assert_eq!(kept(id)["fiveHour"].used, 1.);
    }

    #[test]
    fn apply_clears_stale_low_swap_fossil_on_token_account_when_no_verified_reading_kept() {
        let now = Utc::now();
        let id = "usage-test-clear-stale-fossil";
        let mut account = DiscoveredAccount {
            provider: Provider::Claude,
            selector: "1".into(),
            identity: "fossil@example.test:org".into(),
            name: "fossil".into(),
            email: "fossil@example.test".into(),
            status: "ready".into(),
            shared_history: true,
            usage: vec![UsageWindow {
                id: "sevenDay".into(),
                label: "7d".into(),
                used_percent: 31.0,
                limit_window_seconds: Some(604_800),
                resets_at: Some((now + chrono::Duration::days(4)).to_rfc3339()),
                model: None,
            }],
            reset_credits: None,
            reset_credit_details: None,
            reset_credits_error: None,
            usage_updated_at: Some((now - chrono::Duration::days(2)).to_rfc3339()),
            usage_error: Some("Usage is from 2 days ago.".into()),
            usage_stale: true,
            plan: None,
            login_ends_at: None,
            long_token: true,
        };
        apply(id, &mut account, now);
        assert!(account.usage.is_empty());
        assert!(account.usage_updated_at.is_none());
        assert!(!account.usage_stale);
        assert!(account
            .usage_error
            .as_deref()
            .is_some_and(|msg| msg.contains("can't read its own usage")));

        // An active 100% limit from Claude Swap stays so a full account remains blocked.
        account.usage = vec![UsageWindow {
            id: "sevenDay".into(),
            label: "7d".into(),
            used_percent: 100.0,
            limit_window_seconds: Some(604_800),
            resets_at: Some((now + chrono::Duration::days(4)).to_rfc3339()),
            model: None,
        }];
        account.usage_stale = true;
        apply(id, &mut account, now);
        assert_eq!(account.usage.len(), 1);
        assert_eq!(account.usage[0].used_percent, 100.0);
    }
}
